//! Metadata-only write checks retain the exact operation journal and principal.
use super::{storage, Journal};
use crate::{
    application::{
        ports::{OperationStore, PortFuture},
        source_writes::WriteCheckStore,
    },
    domain::{
        error::{CoreError, ErrorKind},
        operation::{OperationState, Outcome, Preview},
        source_checks::ReadCheckScope,
        source_writes::WriteProbe,
    },
};
use std::sync::Arc;

/// Scoped metadata store; opening this value never grants dispatch authority.
pub struct JournalWriteChecks {
    journal: Journal,
    scope: String,
}
impl JournalWriteChecks {
    /// Initialize write-test metadata without removing readonly bindings or budgets.
    /// # Errors
    /// Rejects missing/foreign setup identity and storage failure.
    pub async fn open(journal: Journal, scope: &ReadCheckScope) -> Result<Self, CoreError> {
        let mut tx = journal.pool.begin().await.map_err(|_| storage())?;
        let binding: Option<(String, String)> =
            sqlx::query_as("SELECT owner,agent FROM setup_binding WHERE singleton=1")
                .fetch_optional(&mut *tx)
                .await
                .map_err(|_| storage())?;
        if binding.as_ref() != Some(&(scope.owner.clone(), scope.agent.clone())) {
            return Err(CoreError(ErrorKind::Forbidden, "write_check_scope"));
        }
        sqlx::query("CREATE TABLE IF NOT EXISTS source_write_probes(operation_id TEXT PRIMARY KEY REFERENCES operations(operation_id),scope TEXT NOT NULL,target_key TEXT NOT NULL,physical_id TEXT NOT NULL,metadata TEXT NOT NULL)").execute(&mut *tx).await.map_err(|_|storage())?;
        sqlx::query("CREATE TABLE IF NOT EXISTS source_write_epochs(scope TEXT NOT NULL,target_key TEXT NOT NULL,target TEXT NOT NULL,epoch INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(scope,target_key))").execute(&mut *tx).await.map_err(|_|storage())?;
        sqlx::query("CREATE TABLE IF NOT EXISTS source_write_invalidations(operation_id TEXT NOT NULL,target_key TEXT NOT NULL,scope TEXT NOT NULL,PRIMARY KEY(operation_id,target_key,scope))").execute(&mut *tx).await.map_err(|_|storage())?;
        tx.commit().await.map_err(|_| storage())?;
        Ok(Self {
            journal,
            scope: scope.key(),
        })
    }
}
impl WriteCheckStore for JournalWriteChecks {
    fn scope_key(&self) -> &str {
        &self.scope
    }
    fn epoch<'a>(
        &'a self,
        target: &'a crate::domain::source_writes::WriteTarget,
    ) -> PortFuture<'a, Result<u64, CoreError>> {
        Box::pin(async move {
            sqlx::query(
                "INSERT OR IGNORE INTO source_write_epochs(scope,target_key,target) VALUES(?,?,?)",
            )
            .bind(&self.scope)
            .bind(target.key())
            .bind(serde_json::to_string(target).map_err(|_| storage())?)
            .execute(&self.journal.pool)
            .await
            .map_err(|_| storage())?;
            let epoch: i64 = sqlx::query_scalar(
                "SELECT epoch FROM source_write_epochs WHERE scope=? AND target_key=?",
            )
            .bind(&self.scope)
            .bind(target.key())
            .fetch_one(&self.journal.pool)
            .await
            .map_err(|_| storage())?;
            u64::try_from(epoch).map_err(|_| storage())
        })
    }
    fn invalidate<'a>(
        &'a self,
        operation: &'a str,
        registry: &'a crate::domain::registry::Registry,
    ) -> PortFuture<'a, Result<(), CoreError>> {
        Box::pin(async move {
            use sqlx::Row;
            let mut tx = self.journal.pool.begin().await.map_err(|_| storage())?;
            sqlx::query("UPDATE setup_binding SET owner=owner WHERE singleton=1")
                .execute(&mut *tx)
                .await
                .map_err(|_| storage())?;
            let targets =
                sqlx::query("SELECT scope,target_key,target FROM source_write_epochs LIMIT 1025")
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(|_| storage())?;
            if targets.len() > 1024 {
                return Err(storage());
            }
            for row in targets {
                let target: crate::domain::source_writes::WriteTarget =
                    serde_json::from_str(row.get("target")).map_err(|_| storage())?;
                let unchanged = crate::domain::source_writes::WriteTarget::from_registry(
                    registry,
                    &target.resource,
                    target.tab_id.as_deref(),
                )
                .is_ok_and(|t| t.key() == target.key());
                if unchanged {
                    continue;
                }
                let inserted =
                    sqlx::query("INSERT OR IGNORE INTO source_write_invalidations VALUES(?,?,?)")
                        .bind(operation)
                        .bind(row.get::<&str, _>("target_key"))
                        .bind(row.get::<&str, _>("scope"))
                        .execute(&mut *tx)
                        .await
                        .map_err(|_| storage())?;
                if inserted.rows_affected() == 1 {
                    sqlx::query("UPDATE source_write_epochs SET epoch=epoch+1 WHERE scope=? AND target_key=?").bind(row.get::<&str,_>("scope")).bind(row.get::<&str,_>("target_key")).execute(&mut *tx).await.map_err(|_|storage())?;
                }
            }
            tx.commit().await.map_err(|_| storage())?;
            Ok(())
        })
    }
    fn operations(&self) -> Arc<dyn OperationStore> {
        Arc::new(self.journal.clone())
    }
    fn register<'a>(
        &'a self,
        record: &'a WriteProbe,
        mut preview: Preview,
    ) -> PortFuture<'a, Result<Preview, CoreError>> {
        Box::pin(async move {
            let mut tx = self.journal.pool.begin().await.map_err(|_| storage())?;
            let activation=sqlx::query("SELECT o.*,e.preview FROM operations o JOIN operation_evidence e USING(operation_id) WHERE o.operation_id=?")
                .bind(&record.activation_id).fetch_optional(&mut *tx).await.map_err(|_|storage())?.ok_or(CoreError(ErrorKind::Forbidden,"write_activation_required"))?;
            let activation = super::evidence::retained(&activation)?;
            if activation.state != OperationState::Applied
                || activation.preview.action != "request_write_activation"
                || activation.preview.fields["write_scope"] != self.scope
                || activation.preview.fields["target"]
                    != serde_json::to_value(&record.target).map_err(|_| storage())?
            {
                return Err(CoreError(ErrorKind::Forbidden, "write_activation_required"));
            }
            let epoch: i64 = sqlx::query_scalar(
                "SELECT epoch FROM source_write_epochs WHERE scope=? AND target_key=?",
            )
            .bind(&self.scope)
            .bind(record.target.key())
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| storage())?;
            if record.epoch != epoch as u64
                || activation.preview.fields["write_epoch"] != record.epoch
            {
                return Err(CoreError(ErrorKind::Conflict, "write_grant_revoked"));
            }
            let unresolved:i64=sqlx::query_scalar("SELECT COUNT(*) FROM operations o WHERE o.state IN ('applying','uncertain','reconciliation') AND (json_extract(o.identity,'$.record_id')=? OR substr(json_extract(o.identity,'$.record_id'),1,length(?)+1)=?||':')")
                .bind(&record.target.physical_id).bind(&record.target.physical_id).bind(&record.target.physical_id).fetch_one(&mut *tx).await.map_err(|_|storage())?;
            let used: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM source_write_probes")
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| storage())?;
            if unresolved != 0 {
                return Err(CoreError(
                    ErrorKind::Conflict,
                    "write_probe_reconciliation_required",
                ));
            }
            if used >= 64 {
                return Err(CoreError(
                    ErrorKind::Forbidden,
                    "write_probe_budget_exhausted",
                ));
            }
            preview.preview_digest.clear();
            preview.preview_digest = crate::domain::operation::digest(
                &serde_json::to_value(&preview).map_err(|_| storage())?,
            );
            super::evidence::insert(&mut tx, &preview).await?;
            sqlx::query("INSERT INTO source_write_probes VALUES(?,?,?,?,?)")
                .bind(&record.operation_id)
                .bind(&self.scope)
                .bind(record.target.key())
                .bind(&record.target.physical_id)
                .bind(serde_json::to_string(record).map_err(|_| storage())?)
                .execute(&mut *tx)
                .await
                .map_err(|_| storage())?;
            sqlx::query("INSERT INTO audit(operation_id,event,occurred_at) VALUES(?,'write_probe_previewed',?)").bind(&record.operation_id).bind(chrono::Utc::now().timestamp()).execute(&mut *tx).await.map_err(|_|storage())?;
            tx.commit().await.map_err(|_| storage())?;
            Ok(preview)
        })
    }
    fn confirm<'a>(
        &'a self,
        probe: &'a str,
        operation: &'a str,
    ) -> PortFuture<'a, Result<Outcome, CoreError>> {
        Box::pin(async move {
            let mut tx = self.journal.pool.begin().await.map_err(|_| storage())?;
            // Lock before reading evidence, so simultaneous confirmations cannot overwrite consent.
            sqlx::query(
                "UPDATE source_write_probes SET scope=scope WHERE operation_id=? AND scope=?",
            )
            .bind(probe)
            .bind(&self.scope)
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
            let metadata: Option<String> = sqlx::query_scalar(
                "SELECT metadata FROM source_write_probes WHERE operation_id=? AND scope=?",
            )
            .bind(probe)
            .bind(&self.scope)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| storage())?;
            let Some(metadata) = metadata else {
                return Ok(Outcome::Conflict);
            };
            let mut record: WriteProbe = serde_json::from_str(&metadata).map_err(|_| storage())?;
            let epoch: i64 = sqlx::query_scalar(
                "SELECT epoch FROM source_write_epochs WHERE scope=? AND target_key=?",
            )
            .bind(&self.scope)
            .bind(record.target.key())
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| storage())?;
            if record.epoch != epoch as u64 {
                return Ok(Outcome::Conflict);
            }
            if record.confirmation_id.as_deref() == Some(operation) {
                return Ok(Outcome::Applied);
            }
            if record.confirmation_id.is_some() {
                return Ok(Outcome::Conflict);
            }
            let source=sqlx::query("SELECT o.*,e.preview FROM operations o JOIN operation_evidence e USING(operation_id) WHERE o.operation_id=?").bind(probe).fetch_one(&mut *tx).await.map_err(|_|storage())?;
            let source = super::evidence::retained(&source)?;
            let confirmation=sqlx::query("SELECT o.*,e.preview FROM operations o JOIN operation_evidence e USING(operation_id) WHERE o.operation_id=?").bind(operation).fetch_one(&mut *tx).await.map_err(|_|storage())?;
            let confirmation = super::evidence::retained(&confirmation)?;
            let p = &confirmation.preview;
            if source.state != OperationState::Applied
                || confirmation.state != OperationState::Applying
                || p.action != "confirm_write_check"
                || p.fields["write_scope"] != self.scope
                || p.fields["probe_id"] != probe
                || p.fields["activation_id"] != record.activation_id
                || p.fields["target"]
                    != serde_json::to_value(&record.target).map_err(|_| storage())?
                || p.source_revision != source.preview.preview_digest
                || p.actor != source.preview.actor
                || p.expires_at <= chrono::Utc::now().timestamp()
            {
                return Ok(Outcome::Conflict);
            }
            record.confirmation_id = Some(operation.into());
            sqlx::query(
                "UPDATE source_write_probes SET metadata=? WHERE operation_id=? AND scope=?",
            )
            .bind(serde_json::to_string(&record).map_err(|_| storage())?)
            .bind(probe)
            .bind(&self.scope)
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
            tx.commit().await.map_err(|_| storage())?;
            Ok(Outcome::Applied)
        })
    }
    fn record_status<'a>(
        &'a self,
        operation: &'a str,
        status: u16,
    ) -> PortFuture<'a, Result<(), CoreError>> {
        Box::pin(async move {
            if !(100..=599).contains(&status) {
                return Err(storage());
            }
            let updated=sqlx::query("UPDATE source_write_probes SET metadata=json_set(metadata,'$.provider_status',?) WHERE operation_id=? AND scope=? AND EXISTS(SELECT 1 FROM operations o WHERE o.operation_id=source_write_probes.operation_id AND o.state='applying')").bind(i64::from(status)).bind(operation).bind(&self.scope).execute(&self.journal.pool).await.map_err(|_|storage())?;
            if updated.rows_affected() != 1 {
                return Err(storage());
            }
            Ok(())
        })
    }
    fn unresolved<'a>(
        &'a self,
        target: &'a crate::domain::source_writes::WriteTarget,
        exclude: &'a str,
    ) -> PortFuture<'a, Result<bool, CoreError>> {
        Box::pin(async move {
            let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM operations WHERE operation_id<>? AND state IN ('applying','uncertain','reconciliation') AND (json_extract(identity,'$.record_id')=? OR substr(json_extract(identity,'$.record_id'),1,length(?)+1)=?||':')").bind(exclude).bind(&target.physical_id).bind(&target.physical_id).bind(&target.physical_id).fetch_one(&self.journal.pool).await.map_err(|_|storage())?;
            Ok(count != 0)
        })
    }
    fn ordinary_permitted<'a>(&'a self, p: &'a Preview) -> PortFuture<'a, Result<bool, CoreError>> {
        Box::pin(async move {
            let tables:i64=sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='write_task_dispatches'").fetch_one(&self.journal.pool).await.map_err(|_|storage())?;
            if tables == 0 {
                return Ok(false);
            }
            let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM write_task_dispatches d JOIN write_tasks t ON t.id=d.task_id WHERE d.operation_id=? AND d.preview_digest=? AND t.phase='active' AND t.revision=d.grant_revision")
                .bind(&p.operation_id).bind(&p.preview_digest).fetch_one(&self.journal.pool).await.map_err(|_|storage())?;
            Ok(count == 1)
        })
    }
    fn active<'a>(
        &'a self,
        target: &'a crate::domain::source_writes::WriteTarget,
    ) -> PortFuture<'a, Result<Option<WriteProbe>, CoreError>> {
        Box::pin(async move {
            let row:Option<String>=sqlx::query_scalar("SELECT p.metadata FROM source_write_probes p JOIN operations o USING(operation_id) JOIN operations c ON c.operation_id=json_extract(p.metadata,'$.confirmation_id') JOIN operations a ON a.operation_id=json_extract(p.metadata,'$.activation_id') JOIN source_write_epochs ep ON ep.scope=p.scope AND ep.target_key=p.target_key AND ep.epoch=json_extract(p.metadata,'$.epoch') WHERE p.scope=? AND p.target_key=? AND o.state='applied' AND c.state='applied' AND a.state='applied' ORDER BY c.updated_at DESC LIMIT 1")
                .bind(&self.scope).bind(target.key()).fetch_optional(&self.journal.pool).await.map_err(|_|storage())?;
            row.map(|s| serde_json::from_str(&s).map_err(|_| storage()))
                .transpose()
        })
    }
    fn records(&self) -> PortFuture<'_, Result<Vec<WriteProbe>, CoreError>> {
        Box::pin(async move {
            let rows:Vec<String>=sqlx::query_scalar("SELECT metadata FROM source_write_probes WHERE scope=? ORDER BY rowid DESC LIMIT 65").bind(&self.scope).fetch_all(&self.journal.pool).await.map_err(|_|storage())?;
            if rows.len() > 64 {
                return Err(storage());
            }
            rows.into_iter()
                .map(|s| serde_json::from_str(&s).map_err(|_| storage()))
                .collect()
        })
    }
    fn probe<'a>(&'a self, id: &'a str) -> PortFuture<'a, Result<WriteProbe, CoreError>> {
        Box::pin(async move {
            let record:Option<String>=sqlx::query_scalar("SELECT metadata FROM source_write_probes WHERE operation_id=? AND scope=? AND length(metadata)<=8192")
                .bind(id).bind(&self.scope).fetch_optional(&self.journal.pool).await.map_err(|_|storage())?;
            serde_json::from_str(
                &record.ok_or(CoreError(ErrorKind::NotFound, "write_probe_required"))?,
            )
            .map_err(|_| storage())
        })
    }
}

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod managed_runtime_tests;
