//! Test metadata and owner acknowledgements share the admitted SQLite journal.
use super::{storage, Journal};
use crate::{
    application::{
        ports::PortFuture,
        source_checks::{ConfirmationEffect, ReadCheckStore},
    },
    domain::{
        error::{CoreError, ErrorKind},
        source_checks::{ReadCheckOutcome, ReadCheckRecord, ReadCheckScope, ReadCheckTarget},
    },
};
use sqlx::Row;

/// Bound evidence store; private test bodies are never written here.
pub struct JournalReadChecks {
    journal: Journal,
    scope: String,
    owner: String,
    agent: String,
}
fn binding() -> CoreError {
    CoreError(ErrorKind::Conflict, "source_check_scope")
}
fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn validate(record: &ReadCheckRecord) -> Result<(), CoreError> {
    if uuid::Uuid::parse_str(&record.id).is_err()
        || !hash(&record.target.definition)
        || record.checked_at <= 0
        || record.target.physical_id.is_empty()
        || record.target.physical_id.len() > 200
        || record.target.physical_id.chars().any(char::is_control)
    {
        return Err(binding());
    }
    if record
        .confirmation_operation
        .as_ref()
        .is_some_and(|op| uuid::Uuid::parse_str(op).is_err())
        || (record.confirmation_operation.is_some()
            && !matches!(record.outcome, ReadCheckOutcome::Passed { .. }))
    {
        return Err(binding());
    }
    match &record.outcome {
        ReadCheckOutcome::Passed { fingerprint } if hash(fingerprint) => Ok(()),
        ReadCheckOutcome::Failed { code }
            if !code.is_empty()
                && code.len() <= 64
                && code
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') =>
        {
            Ok(())
        }
        _ => Err(binding()),
    }
}
fn decode(bytes: &str) -> Result<ReadCheckRecord, CoreError> {
    if bytes.len() > 8192 {
        return Err(binding());
    }
    let record = serde_json::from_str(bytes).map_err(|_| binding())?;
    validate(&record)?;
    Ok(record)
}
impl JournalReadChecks {
    async fn confirm_inner(
        &self,
        id: &str,
        operation: &str,
    ) -> Result<ConfirmationEffect, CoreError> {
        use ConfirmationEffect::*;
        let mut tx = self.journal.pool.begin().await.map_err(|_| storage())?;
        let row=sqlx::query("SELECT c.record,h.id AS current_id FROM source_read_checks c LEFT JOIN source_read_check_heads h ON h.scope=c.scope AND h.target_key=c.target_key WHERE c.scope=? AND c.id=? AND length(c.record)<=8192")
            .bind(&self.scope).bind(id).fetch_optional(&mut *tx).await.map_err(|_|storage())?;
        let Some(row) = row else {
            return Ok(Conflict);
        };
        let mut record = decode(&row.get::<String, _>("record"))?;
        if record.confirmation_operation.as_deref() == Some(operation) {
            return Ok(Applied);
        }
        if row.get::<Option<String>, _>("current_id").as_deref() != Some(id)
            || !record.confirmable(chrono::Utc::now().timestamp())
            || record.confirmation_operation.is_some()
        {
            return Ok(Conflict);
        }
        let intent=sqlx::query("SELECT o.state,e.preview FROM operations o JOIN operation_evidence e USING(operation_id) WHERE o.operation_id=?")
            .bind(operation).fetch_optional(&mut *tx).await.map_err(|_|storage())?;
        let Some(intent) = intent else {
            return Ok(Conflict);
        };
        let preview: crate::domain::operation::Preview =
            serde_json::from_str(&intent.get::<String, _>("preview")).map_err(|_| binding())?;
        let before = record.public();
        record.confirmation_operation = Some(operation.into());
        if intent.get::<String, _>("state") != "applying"
            || preview.actor != self.owner
            || preview.fields["agent_id"] != self.agent
            || preview.resource_kind != crate::domain::operation::ResourceKind::Registry
            || preview.action != "confirm_source_check"
            || preview.fields["selection"]["confirm_check"] != id
            || preview.before != before
            || preview.after != record.public()
            || preview.fields["read_check_scope"] != self.scope
            || preview.source_revision != crate::domain::source_checks::fingerprint(&before)
            || preview.expires_at <= chrono::Utc::now().timestamp()
        {
            return Ok(Conflict);
        }
        sqlx::query("UPDATE source_read_checks SET record=? WHERE id=? AND scope=?")
            .bind(serde_json::to_string(&record).map_err(|_| binding())?)
            .bind(id)
            .bind(&self.scope)
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
        // Later diagnostics may advance the test head but cannot silently erase
        // the owner's already-saved decision for this exact principal/target.
        sqlx::query("INSERT INTO source_read_check_confirmations VALUES(?,?,?) ON CONFLICT(scope,target_key) DO UPDATE SET id=excluded.id")
            .bind(&self.scope).bind(record.target.key()?).bind(id)
            .execute(&mut *tx).await.map_err(|_|storage())?;
        sqlx::query("INSERT INTO audit(operation_id,event,occurred_at) VALUES(?,'source_read_check_confirmed',?)")
            .bind(operation).bind(chrono::Utc::now().timestamp()).execute(&mut *tx).await.map_err(|_|storage())?;
        if tx.commit().await.is_err() {
            return Ok(Uncertain);
        }
        Ok(Applied)
    }
    /// Attach only after exact setup/source principal binding, before any test IO.
    /// # Errors
    /// Rejects another owner/agent/generation or unavailable/malformed state.
    pub async fn open(journal: Journal, scope: &ReadCheckScope) -> Result<Self, CoreError> {
        let mut tx = journal.pool.begin().await.map_err(|_| storage())?;
        let row = sqlx::query(
            "SELECT owner,agent,generation FROM setup_source_binding WHERE singleton=1",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| storage())?
        .ok_or_else(binding)?;
        if row.get::<String, _>("owner") != scope.owner
            || row.get::<String, _>("agent") != scope.agent
            || row.get::<String, _>("generation") != scope.generation
        {
            return Err(binding());
        }
        sqlx::query("CREATE TABLE IF NOT EXISTS source_read_checks(id TEXT PRIMARY KEY,scope TEXT NOT NULL,target_key TEXT NOT NULL,record TEXT NOT NULL)").execute(&mut *tx).await.map_err(|_|storage())?;
        sqlx::query("CREATE TABLE IF NOT EXISTS source_read_check_heads(scope TEXT NOT NULL,target_key TEXT NOT NULL,id TEXT NOT NULL REFERENCES source_read_checks(id),PRIMARY KEY(scope,target_key))").execute(&mut *tx).await.map_err(|_|storage())?;
        sqlx::query("CREATE TABLE IF NOT EXISTS source_read_check_confirmations(scope TEXT NOT NULL,target_key TEXT NOT NULL,id TEXT NOT NULL REFERENCES source_read_checks(id),PRIMARY KEY(scope,target_key))").execute(&mut *tx).await.map_err(|_|storage())?;
        tx.commit().await.map_err(|_| storage())?;
        Ok(Self {
            journal,
            scope: scope.key(),
            owner: scope.owner.clone(),
            agent: scope.agent.clone(),
        })
    }
}
impl ReadCheckStore for JournalReadChecks {
    fn scope_key(&self) -> &str {
        &self.scope
    }
    fn get<'a>(&'a self, id: &'a str) -> PortFuture<'a, Result<ReadCheckRecord, CoreError>> {
        Box::pin(async move {
            let bytes:Option<Option<String>>=sqlx::query_scalar("SELECT CASE WHEN length(record)<=8192 THEN record ELSE NULL END FROM source_read_checks WHERE scope=? AND id=?")
                .bind(&self.scope).bind(id).fetch_optional(&self.journal.pool).await.map_err(|_|storage())?;
            match bytes {
                Some(Some(bytes)) => decode(&bytes),
                Some(None) => Err(binding()),
                None => Err(CoreError(ErrorKind::NotFound, "source_check_not_found")),
            }
        })
    }
    fn confirm<'a>(
        &'a self,
        id: &'a str,
        operation: &'a str,
    ) -> PortFuture<'a, ConfirmationEffect> {
        Box::pin(async move {
            self.confirm_inner(id, operation)
                .await
                .unwrap_or(ConfirmationEffect::KnownFailure)
        })
    }
    fn confirmed<'a>(
        &'a self,
        id: &'a str,
        operation: &'a str,
        scope: &'a str,
    ) -> PortFuture<'a, Result<bool, CoreError>> {
        Box::pin(async move {
            if !hash(scope) {
                return Err(binding());
            }
            let bytes:Option<String>=sqlx::query_scalar("SELECT record FROM source_read_checks WHERE id=? AND scope=? AND length(record)<=8192")
                .bind(id).bind(scope).fetch_optional(&self.journal.pool).await.map_err(|_|storage())?;
            let Some(bytes) = bytes else {
                return Ok(false);
            };
            let record = decode(&bytes)?;
            Ok(record.confirmation_operation.as_deref() == Some(operation))
        })
    }
    fn record(
        &self,
        record: ReadCheckRecord,
    ) -> PortFuture<'_, Result<ReadCheckRecord, CoreError>> {
        Box::pin(async move {
            validate(&record)?;
            if record.confirmation_operation.is_some()
                || record.checked_at > chrono::Utc::now().timestamp()
            {
                return Err(binding());
            }
            let key = record.target.key()?;
            let bytes = serde_json::to_string(&record).map_err(|_| binding())?;
            if bytes.len() > 8192 {
                return Err(binding());
            }
            let mut tx = self.journal.pool.begin().await.map_err(|_| storage())?;
            sqlx::query("INSERT INTO source_read_checks VALUES(?,?,?,?)")
                .bind(&record.id)
                .bind(&self.scope)
                .bind(&key)
                .bind(bytes)
                .execute(&mut *tx)
                .await
                .map_err(|_| storage())?;
            sqlx::query("INSERT INTO source_read_check_heads VALUES(?,?,?) ON CONFLICT(scope,target_key) DO UPDATE SET id=excluded.id").bind(&self.scope).bind(&key).bind(&record.id).execute(&mut *tx).await.map_err(|_|storage())?;
            sqlx::query("INSERT INTO audit(operation_id,event,occurred_at) VALUES(NULL,?,?)")
                .bind(
                    if matches!(record.outcome, ReadCheckOutcome::Passed { .. }) {
                        "source_read_check_passed"
                    } else {
                        "source_read_check_failed"
                    },
                )
                .bind(record.checked_at)
                .execute(&mut *tx)
                .await
                .map_err(|_| storage())?;
            tx.commit().await.map_err(|_| storage())?;
            Ok(record)
        })
    }
    fn latest<'a>(
        &'a self,
        target: &'a ReadCheckTarget,
    ) -> PortFuture<'a, Result<Option<ReadCheckRecord>, CoreError>> {
        Box::pin(async move {
            let key = target.key()?;
            let bytes:Option<Option<String>>=sqlx::query_scalar("SELECT CASE WHEN length(c.record)<=8192 THEN c.record ELSE NULL END FROM source_read_checks c JOIN source_read_check_heads h ON h.id=c.id AND h.scope=c.scope AND h.target_key=c.target_key WHERE h.scope=? AND h.target_key=?")
                .bind(&self.scope).bind(&key).fetch_optional(&self.journal.pool).await.map_err(|_|storage())?;
            let bytes = match bytes {
                Some(Some(bytes)) => bytes,
                Some(None) => return Err(binding()),
                None => return Ok(None),
            };
            let record = decode(&bytes)?;
            if record.target.key()? != key {
                return Err(binding());
            }
            Ok(Some(record))
        })
    }
    fn acknowledged<'a>(
        &'a self,
        target: &'a ReadCheckTarget,
    ) -> PortFuture<'a, Result<Option<ReadCheckRecord>, CoreError>> {
        Box::pin(async move {
            let key = target.key()?;
            let bytes: Option<Option<String>> = sqlx::query_scalar("SELECT CASE WHEN length(c.record)<=8192 THEN c.record ELSE NULL END FROM source_read_checks c JOIN source_read_check_confirmations a ON a.id=c.id AND a.scope=c.scope AND a.target_key=c.target_key WHERE a.scope=? AND a.target_key=?")
                .bind(&self.scope).bind(&key).fetch_optional(&self.journal.pool).await.map_err(|_|storage())?;
            let bytes = match bytes {
                Some(Some(bytes)) => bytes,
                Some(None) => return Err(binding()),
                None => return Ok(None),
            };
            let record = decode(&bytes)?;
            if record.target.key()? != key || record.confirmation_operation.is_none() {
                return Err(binding());
            }
            Ok(Some(record))
        })
    }
}
