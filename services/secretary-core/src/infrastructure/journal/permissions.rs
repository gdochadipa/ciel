use super::{conflict, storage, Journal, JournalOpenProfile};
use crate::{
    application::{
        permissions::{
            PermissionLedger, PermissionTransaction, PermissionUpdate, ProposalHistory,
            ReplyEvidence,
        },
        ports::PortFuture,
    },
    domain::{
        error::{CoreError, ErrorKind},
        operation::digest,
        permission::*,
    },
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;
use sqlx::{Row, Sqlite, Transaction};
mod decisions;
mod jobs;
use crate::domain::permission::jobs::Job;
mod migration;
mod proposals;
mod resources;

const MAX_RECORD_BYTES: usize = 32 * 1024;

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
    /// Explicitly adopt durable jobs. Once upgraded the consent-only profile is refused.
    ///
    /// # Errors
    /// Rejects incompatible bindings, partial schema, failed backup or recovery.
    pub async fn open_job_bound(
        directory: &std::path::Path,
        binding: &PermissionBinding,
    ) -> Result<Self, CoreError> {
        binding.validate()?;
        let journal = Self::open_profile(directory, false, JournalOpenProfile::Job).await?;
        migration::adopt(&journal, binding).await?;
        jobs::recover(&journal, binding).await?;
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
                AND name IN ('permission_runtime_binding','agentic_schema_versions','permission_grants','agentic_jobs','agentic_job_checkpoints')")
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
struct SqlitePermissionTransaction {
    transaction: Transaction<'static, Sqlite>,
    journal_guard: Journal,
    binding: PermissionBinding,
    last_observed_at: i64,
}

impl SqlitePermissionTransaction {
    fn require_jobs(&self) -> Result<(), CoreError> {
        if self.journal_guard.profile != JournalOpenProfile::Job {
            return Err(CoreError(
                ErrorKind::Forbidden,
                "permission_job_profile_required",
            ));
        }
        Ok(())
    }
}

impl PermissionLedger for JournalPermissions {
    fn binding(&self) -> &PermissionBinding {
        &self.binding
    }
    fn begin(&self) -> PortFuture<'_, Result<Box<dyn PermissionTransaction>, CoreError>> {
        Box::pin(async move {
            let mut transaction = self.journal.pool.begin().await.map_err(|_| storage())?;
            // Acquire the SQLite write reservation before application code samples time.
            let locked = sqlx::query(
                "UPDATE permission_runtime_binding SET last_observed_at=last_observed_at
                 WHERE singleton=1 AND owner=? AND agent=? AND deployment=?",
            )
            .bind(&self.binding.owner)
            .bind(&self.binding.agent)
            .bind(&self.binding.deployment)
            .execute(&mut *transaction)
            .await
            .map_err(|_| storage())?;
            if locked.rows_affected() != 1 {
                return Err(CoreError(
                    ErrorKind::Conflict,
                    "permission_binding_mismatch",
                ));
            }
            migration::check_binding(&mut transaction, &self.binding, self.journal.profile).await?;
            let last_observed_at = sqlx::query_scalar(
                "SELECT last_observed_at FROM permission_runtime_binding WHERE singleton=1",
            )
            .fetch_one(&mut *transaction)
            .await
            .map_err(|_| storage())?;
            Ok(Box::new(SqlitePermissionTransaction {
                transaction,
                journal_guard: self.journal.clone(),
                binding: self.binding.clone(),
                last_observed_at,
            }) as Box<dyn PermissionTransaction>)
        })
    }
}

impl PermissionTransaction for SqlitePermissionTransaction {
    fn last_observed_at(&self) -> i64 {
        self.last_observed_at
    }
    fn resource<'a>(&'a mut self, id: &'a str) -> PortFuture<'a, Result<Resource, CoreError>> {
        Box::pin(resource(&mut self.transaction, id, &self.binding))
    }
    fn find_resource<'a>(
        &'a mut self,
        physical: &'a str,
    ) -> PortFuture<'a, Result<Option<Resource>, CoreError>> {
        Box::pin(resources::find_resource(
            &mut self.transaction,
            physical,
            &self.binding,
        ))
    }
    fn alias_physical<'a>(
        &'a mut self,
        alias: &'a str,
    ) -> PortFuture<'a, Result<Option<String>, CoreError>> {
        Box::pin(resources::alias_physical(&mut self.transaction, alias))
    }
    fn historical_grant<'a>(
        &'a mut self,
        resource_id: &'a str,
        id: &'a str,
    ) -> PortFuture<'a, Result<Grant, CoreError>> {
        Box::pin(async move {
            self.require_jobs()?;
            let row =
                sqlx::query("SELECT * FROM permission_grants WHERE resource_id=? AND grant_id=?")
                    .bind(resource_id)
                    .bind(id)
                    .fetch_one(&mut *self.transaction)
                    .await
                    .map_err(|_| storage())?;
            decode_grant(row, resource_id)
        })
    }
    fn head<'a>(
        &'a mut self,
        resource_id: &'a str,
    ) -> PortFuture<'a, Result<Option<Grant>, CoreError>> {
        Box::pin(head(&mut self.transaction, resource_id))
    }
    fn replay_proposal<'a>(
        &'a mut self,
        id: &'a str,
        digest: &'a str,
    ) -> PortFuture<'a, Result<Option<Proposal>, CoreError>> {
        Box::pin(proposals::replay_proposal(
            &mut self.transaction,
            id,
            digest,
        ))
    }
    fn proposal<'a>(
        &'a mut self,
        id: &'a str,
    ) -> PortFuture<'a, Result<(Proposal, ProposalState), CoreError>> {
        Box::pin(proposal(&mut self.transaction, id))
    }
    fn proposal_history<'a>(
        &'a mut self,
        route: &'a PrivateRoute,
    ) -> PortFuture<'a, Result<ProposalHistory, CoreError>> {
        Box::pin(proposals::history(&mut self.transaction, route))
    }
    fn replay_delivery<'a>(
        &'a mut self,
        delivery: &'a DeliveryReceipt,
    ) -> PortFuture<'a, Result<bool, CoreError>> {
        Box::pin(proposals::replay_delivery(&mut self.transaction, delivery))
    }
    fn delivery_history<'a>(
        &'a mut self,
        proposal: &'a Proposal,
    ) -> PortFuture<'a, Result<Vec<DeliveryReceipt>, CoreError>> {
        Box::pin(decisions::read_deliveries(
            &mut self.transaction,
            proposal,
            false,
        ))
    }
    fn delivery_count<'a>(
        &'a mut self,
        proposal_id: &'a str,
    ) -> PortFuture<'a, Result<i64, CoreError>> {
        Box::pin(proposals::delivery_count(
            &mut self.transaction,
            proposal_id,
        ))
    }
    fn replay_decision<'a>(
        &'a mut self,
        inbound: &'a str,
        digest: &'a str,
    ) -> PortFuture<'a, Result<Option<DecisionReceipt>, CoreError>> {
        Box::pin(decisions::replay_decision(
            &mut self.transaction,
            inbound,
            digest,
        ))
    }
    fn reply_evidence<'a>(
        &'a mut self,
        reply: &'a OwnerReply,
    ) -> PortFuture<'a, Result<ReplyEvidence, CoreError>> {
        Box::pin(decisions::reply_evidence(&mut self.transaction, reply))
    }
    fn job<'a>(&'a mut self, id: &'a str) -> PortFuture<'a, Result<Option<Job>, CoreError>> {
        Box::pin(async move {
            self.require_jobs()?;
            jobs::load(&mut self.transaction, id).await
        })
    }
    fn job_receipt<'a>(
        &'a mut self,
        id: &'a str,
        digest: &'a str,
    ) -> PortFuture<'a, Result<Option<Job>, CoreError>> {
        Box::pin(async move {
            self.require_jobs()?;
            jobs::replay(&mut self.transaction, id, digest).await
        })
    }
    fn open_jobs(&mut self) -> PortFuture<'_, Result<i64, CoreError>> {
        Box::pin(async move {
            self.require_jobs()?;
            sqlx::query_scalar("SELECT count(*) FROM agentic_jobs WHERE state IN ('queued','running','paused','unknown')")
                .fetch_one(&mut *self.transaction)
                .await
                .map_err(|_| storage())
        })
    }
    fn job_candidates<'a>(
        &'a mut self,
        physical_id: Option<&'a str>,
        after: Option<i64>,
    ) -> PortFuture<'a, Result<Vec<(i64, String)>, CoreError>> {
        Box::pin(async move {
            self.require_jobs()?;
            jobs::candidates(&mut self.transaction, physical_id, after).await
        })
    }
    fn persist<'a>(
        &'a mut self,
        update: PermissionUpdate<'a>,
        now: i64,
    ) -> PortFuture<'a, Result<(), CoreError>> {
        Box::pin(async move {
            if matches!(update, PermissionUpdate::Job { .. }) {
                self.require_jobs()?;
            }
            let transaction = &mut self.transaction;
            match update {
                PermissionUpdate::Job {
                    job,
                    request_id,
                    request_digest,
                } => jobs::save(transaction, job, Some((request_id, request_digest)), now).await,
                PermissionUpdate::Registered {
                    resource,
                    revoked_previous,
                } => {
                    if revoked_previous {
                        resources::save_revocation(
                            transaction,
                            &resource.resource_id,
                            resource.epoch,
                            now,
                        )
                        .await?;
                    }
                    resources::save_resource(transaction, resource, now).await
                }
                PermissionUpdate::Proposed {
                    proposal,
                    sequence,
                    previous_resolution,
                } => {
                    if let Some((id, state)) = previous_resolution {
                        proposals::resolve(transaction, id, state, now).await?;
                    }
                    proposals::save_proposal(transaction, proposal, sequence, now).await
                }
                PermissionUpdate::Delivered(delivery) => {
                    proposals::save_delivery(transaction, delivery).await
                }
                PermissionUpdate::Decided {
                    receipt,
                    inbound_key,
                    grant,
                    resolution,
                } => {
                    decisions::save_decision(
                        transaction,
                        receipt,
                        inbound_key,
                        grant,
                        resolution,
                        now,
                    )
                    .await
                }
                PermissionUpdate::Revoked { resource_id, epoch } => {
                    resources::save_revocation(transaction, resource_id, epoch, now).await
                }
            }
        })
    }
    fn commit(self: Box<Self>, now: i64) -> PortFuture<'static, Result<(), CoreError>> {
        Box::pin(async move {
            let Self {
                mut transaction,
                journal_guard,
                ..
            } = *self;
            sqlx::query(
                "UPDATE permission_runtime_binding SET last_observed_at=? WHERE singleton=1",
            )
            .bind(now)
            .execute(&mut *transaction)
            .await
            .map_err(|_| storage())?;
            let committed = transaction.commit().await.map_err(|_| storage());
            drop(journal_guard);
            committed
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
    let expected = definition.binding_digest(binding);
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
    row.map(|row| decode_grant(row, resource_id)).transpose()
}

fn decode_grant(row: sqlx::sqlite::SqliteRow, resource_id: &str) -> Result<Grant, CoreError> {
    let grant: Grant = decode(row.get("body"))?;
    if grant.resource.resource_id != resource_id
        || grant.grant_id != row.get::<String, _>("grant_id")
        || grant.source_receipt_id != row.get::<String, _>("source_receipt_id")
        || grant.starts_at != row.get::<i64, _>("starts_at")
        || grant.expires_at != row.get::<i64, _>("expires_at")
        || request_digest("ciel.permission.grant.v1", &grant) != row.get::<String, _>("body_digest")
    {
        return Err(storage());
    }
    Ok(grant)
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
