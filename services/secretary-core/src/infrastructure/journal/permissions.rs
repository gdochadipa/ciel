use super::{conflict, storage, Journal, JournalOpenProfile};
use crate::{
    application::{
        permissions::{PermissionClock, PermissionLedger},
        ports::PortFuture,
    },
    domain::{
        error::{CoreError, ErrorKind},
        operation::digest,
        permission::*,
    },
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, Transaction};
mod decisions;
mod migration;
mod proposals;
mod resources;

const MAX_RECORD_BYTES: usize = 32 * 1024;
const MAX_DELIVERIES: i64 = 16;

const SCHEMA: &str = include_str!("permissions/v1.sql");

/// Permission rows share the journal lock and SQLite transaction discipline.
pub struct JournalPermissions {
    journal: Journal,
    binding: PermissionBinding,
}
impl Journal {
    /// Adopt an owner-bound journal forward; legacy startup is refused afterwards.
    /// # Errors
    /// Rejects foreign/unqualified bindings, partial schemas or failed durable backup.
    pub async fn open_permission_bound(
        directory: &std::path::Path,
        binding: &PermissionBinding,
    ) -> Result<Self, CoreError> {
        binding.validate()?;
        let journal = Self::open_profile(directory, false, JournalOpenProfile::Permission).await?;
        migration::adopt(&journal, binding).await?;
        journal.recover().await?;
        Ok(journal)
    }
    /// Requires prior permission-profile adoption; execution checks the persisted binding.
    /// # Errors
    /// Rejects invalid binding inputs. The persisted binding is checked on each command.
    pub fn permission_ledger(
        &self,
        binding: PermissionBinding,
    ) -> Result<JournalPermissions, CoreError> {
        binding.validate()?;
        Ok(JournalPermissions {
            journal: self.clone(),
            binding,
        })
    }
    pub(super) async fn deny_permission_legacy(&self) -> Result<(), CoreError> {
        let bound:i64=sqlx::query_scalar("SELECT COUNT(*)
                FROM sqlite_master
                WHERE type='table'
                AND name IN ('permission_runtime_binding','agentic_schema_versions','permission_grants')")
            .fetch_one(&self.pool).await.map_err(|_|storage())?;
        if bound != 0 {
            return Err(CoreError(
                ErrorKind::Forbidden,
                "permission_profile_required",
            ));
        }
        Ok(())
    }
}
impl PermissionLedger for JournalPermissions {
    fn binding(&self) -> &PermissionBinding {
        &self.binding
    }
    fn execute<'a>(
        &'a self,
        command: PermissionCommand,
        clock: &'a PermissionClock,
        timezone: &'a str,
    ) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move {
            let mut tx = self.journal.pool.begin().await.map_err(|_| storage())?;
            // Serialize before sampling time: a reply queued behind a writer must
            // not use its pre-wait timestamp to pass a now-expired proposal.
            let locked = sqlx::query(
                "UPDATE permission_runtime_binding
                SET last_observed_at=last_observed_at
                WHERE singleton=1
                AND owner=?
                AND agent=?
                AND deployment=?",
            )
            .bind(&self.binding.owner)
            .bind(&self.binding.agent)
            .bind(&self.binding.deployment)
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
            if locked.rows_affected() != 1 {
                return Err(CoreError(
                    ErrorKind::Conflict,
                    "permission_binding_mismatch",
                ));
            }
            let now = clock();
            migration::check_binding(&mut tx, &self.binding).await?;
            let last: i64 = sqlx::query_scalar(
                "SELECT last_observed_at FROM permission_runtime_binding WHERE singleton=1",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| storage())?;
            if chrono::DateTime::from_timestamp(now, 0).is_none() || now <= 0 {
                return Err(CoreError(
                    ErrorKind::Unavailable,
                    "permission_clock_invalid",
                ));
            }
            if now < last {
                return Err(CoreError(
                    ErrorKind::Unavailable,
                    "permission_clock_regressed",
                ));
            }
            let result = match command {
                PermissionCommand::Register { resource } => {
                    self.register(&mut tx, resource, now).await?
                }
                PermissionCommand::Propose(request) => {
                    self.propose(&mut tx, request, now, timezone).await?
                }
                PermissionCommand::Delivery(delivery) => self.delivery(&mut tx, delivery).await?,
                PermissionCommand::Decide(reply) => self.decide(&mut tx, reply, now).await?,
                PermissionCommand::Inspect { resource_id } => {
                    self.inspect(&mut tx, &resource_id, now).await?
                }
                PermissionCommand::Revoke { resource_id } => {
                    self.revoke(&mut tx, &resource_id, now).await?
                }
            };
            sqlx::query(
                "UPDATE permission_runtime_binding SET last_observed_at=? WHERE singleton=1",
            )
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
            tx.commit().await.map_err(|_| storage())?;
            Ok(result)
        })
    }
}
fn encode<T: Serialize>(value: &T) -> Result<String, CoreError> {
    let body = serde_json::to_string(value).map_err(|_| storage())?;
    if body.len() > MAX_RECORD_BYTES {
        return Err(invalid());
    }
    Ok(body)
}
fn decode<T: DeserializeOwned>(value: &str) -> Result<T, CoreError> {
    if value.len() > MAX_RECORD_BYTES {
        return Err(storage());
    }
    serde_json::from_str(value).map_err(|_| storage())
}
async fn audit(
    tx: &mut Transaction<'_, Sqlite>,
    subject: &str,
    event: &'static str,
    now: i64,
) -> Result<(), CoreError> {
    let result = sqlx::query("INSERT INTO audit(operation_id,event,occurred_at) VALUES(NULL,?,?)")
        .bind(event)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(|_| storage())?;
    sqlx::query("INSERT INTO agentic_audit_links(audit_sequence,subject_id) VALUES(?,?)")
        .bind(result.last_insert_rowid())
        .bind(subject)
        .execute(&mut **tx)
        .await
        .map_err(|_| storage())?;
    Ok(())
}
async fn resource(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    binding: &PermissionBinding,
) -> Result<Resource, CoreError> {
    let row = sqlx::query("SELECT * FROM permission_resources WHERE resource_id=?")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| storage())?
        .ok_or(CoreError(
            ErrorKind::NotFound,
            "permission_resource_not_found",
        ))?;
    let definition: ResourceDefinition = decode(row.get("definition"))?;
    definition.validate().map_err(|_| storage())?;
    let expected = request_digest(
        "ciel.permission.resource.v1",
        &json!({"binding":binding,"physical_id":definition.physical_id,"principal":definition.principal}),
    );
    if definition.physical_id != row.get::<String, _>("physical_id")
        || definition.principal != row.get::<String, _>("principal")
        || definition.alias != row.get::<String, _>("alias")
        || expected != row.get::<String, _>("binding_digest")
    {
        return Err(storage());
    }
    Ok(Resource {
        resource_id: id.into(),
        definition,
        epoch: row.get("epoch"),
        binding_digest: row.get("binding_digest"),
    })
}
async fn head(
    tx: &mut Transaction<'_, Sqlite>,
    resource_id: &str,
) -> Result<Option<Grant>, CoreError> {
    let row = sqlx::query(
        "SELECT g.*
                FROM permission_heads h
                JOIN permission_grants g ON g.grant_id=h.grant_id
                AND g.resource_id=h.resource_id
                WHERE h.resource_id=?",
    )
    .bind(resource_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| storage())?;
    row.map(|row| {
        let grant: Grant = decode(row.get("body"))?;
        if grant.resource.resource_id != resource_id
            || grant.grant_id != row.get::<String, _>("grant_id")
            || grant.source_receipt_id != row.get::<String, _>("source_receipt_id")
            || grant.starts_at != row.get::<i64, _>("starts_at")
            || grant.expires_at != row.get::<i64, _>("expires_at")
            || request_digest("ciel.permission.grant.v1", &grant)
                != row.get::<String, _>("body_digest")
        {
            return Err(storage());
        }
        Ok(grant)
    })
    .transpose()
}
async fn proposal(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
) -> Result<(Proposal, ProposalState), CoreError> {
    let row = sqlx::query("SELECT * FROM permission_proposals WHERE proposal_id=?")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| storage())?
        .ok_or(CoreError(
            ErrorKind::NotFound,
            "permission_proposal_not_found",
        ))?;
    let value: Proposal = decode(row.get("body"))?;
    if value.proposal_id != id
        || value.seal() != row.get::<String, _>("proposal_digest")
        || value.proposal_digest != value.seal()
        || value.resource.resource_id != row.get::<String, _>("resource_id")
        || value.request.route.key() != row.get::<String, _>("conversation_key")
        || request_digest("ciel.permission.propose.v1", &value.request)
            != row.get::<String, _>("request_digest")
    {
        return Err(storage());
    }
    let state =
        serde_json::from_value(json!(row.get::<String, _>("state"))).map_err(|_| storage())?;
    Ok((value, state))
}
