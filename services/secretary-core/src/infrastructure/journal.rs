//! Durable immutable operation journal. SQLite is authoritative for intent and approval, never sheet cells.
use crate::domain::error::ErrorKind;
pub use crate::domain::operation::Preview;
use crate::domain::{
    error::CoreError,
    operation::{digest, Operation, OperationEvent, OperationState, Outcome},
};
use serde_json::{json, Value};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    Row, SqlitePool,
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
mod evidence;
mod permissions;
pub use permissions::JournalPermissions;
pub mod read_budget;
mod setup;
mod setup_source;
pub mod source_checks;
pub mod source_writes;
pub mod write_tasks;
#[derive(Clone, Copy, PartialEq, Eq)]
enum JournalOpenProfile {
    Existing,
    Permission,
    Job,
}

struct JournalLock {
    file: std::fs::File,
}
impl Drop for JournalLock {
    fn drop(&mut self) {
        // A spawned child can temporarily inherit the open file description.
        // Explicitly release ownership when the final application guard drops,
        // rather than waiting for every inherited descriptor to close at exec.
        let _ = self.file.unlock();
    }
}
#[derive(Clone)]
pub struct Journal {
    profile: JournalOpenProfile,
    pool: SqlitePool,
    directory: PathBuf,
    _lock: std::sync::Arc<JournalLock>,
    budget_claimed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    write_tasks_claimed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
fn storage() -> CoreError {
    CoreError(ErrorKind::Unavailable, "journal_unavailable")
}
fn conflict() -> CoreError {
    CoreError(ErrorKind::Conflict, "operation_conflict")
}
impl Journal {
    pub async fn open(directory: &Path) -> Result<Self, CoreError> {
        Self::open_inner(directory, true).await
    }

    /// Initialize read-only operational state only after exact owner/generation binding.
    ///
    /// Unbound legacy state is rejected before operation recovery. This API is
    /// intended for an already admitted protected runtime, not offline checking.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example() -> Result<(), secretary_core::CoreError> {
    /// let journal = secretary_core::journal::Journal::open_read_only_bound(
    ///     std::path::Path::new("/var/lib/ciel"), "owner", "deployment-v1").await?;
    /// # Ok(()) }
    /// ```
    /// # Errors
    /// Returns sanitized storage or binding errors; never adopts legacy operations.
    pub async fn open_read_only_bound(
        directory: &Path,
        owner: &str,
        generation: &str,
    ) -> Result<Self, CoreError> {
        if owner.is_empty()
            || owner.len() > 256
            || owner.chars().any(char::is_control)
            || !crate::domain::service_config::revision(generation)
        {
            return Err(storage());
        }
        let journal = Self::open_inner(directory, false).await?;
        let mut tx = journal.pool.begin().await.map_err(|_| storage())?;
        let write_binding: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('write_task_binding','setup_binding')",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| storage())?;
        if write_binding != 0 {
            return Err(CoreError(
                ErrorKind::Conflict,
                "readonly_legacy_state_unbound",
            ));
        }
        sqlx::query("CREATE TABLE IF NOT EXISTS readonly_runtime_binding(singleton INTEGER PRIMARY KEY CHECK(singleton=1),owner TEXT NOT NULL,generation TEXT NOT NULL)").execute(&mut *tx).await.map_err(|_|storage())?;
        let binding =
            sqlx::query("SELECT owner,generation FROM readonly_runtime_binding WHERE singleton=1")
                .fetch_optional(&mut *tx)
                .await
                .map_err(|_| storage())?;
        if let Some(binding) = binding {
            if binding.get::<String, _>("owner") != owner
                || binding.get::<String, _>("generation") != generation
            {
                return Err(CoreError(ErrorKind::Conflict, "readonly_state_binding"));
            }
        } else {
            let operations: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM operations")
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| storage())?;
            let audits: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit")
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| storage())?;
            let tasks: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='read_tasks'",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| storage())?;
            if operations != 0 || audits != 0 || tasks != 0 {
                return Err(CoreError(
                    ErrorKind::Conflict,
                    "readonly_legacy_state_unbound",
                ));
            }
            sqlx::query(
                "INSERT INTO readonly_runtime_binding(singleton,owner,generation) VALUES(1,?,?)",
            )
            .bind(owner)
            .bind(generation)
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
        }
        tx.commit().await.map_err(|_| storage())?;
        evidence::initialize(&journal.pool).await?;
        journal.recover().await?;
        Ok(journal)
    }

    async fn open_inner(directory: &Path, recover: bool) -> Result<Self, CoreError> {
        Self::open_profile(directory, recover, JournalOpenProfile::Existing).await
    }

    async fn open_profile(
        directory: &Path,
        recover: bool,
        profile: JournalOpenProfile,
    ) -> Result<Self, CoreError> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        if let Ok(meta) = std::fs::symlink_metadata(directory) {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(storage());
            }
        } else {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(directory)
                .map_err(|_| storage())?;
        }
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| storage())?;
        let lockpath = directory.join("secretary.lock");
        if let Ok(meta) = std::fs::symlink_metadata(&lockpath) {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(storage());
            }
        }
        use std::os::unix::fs::OpenOptionsExt;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(lockpath)
            .map_err(|_| storage())?;
        lock.try_lock().map_err(|_| storage())?;
        let lock = std::sync::Arc::new(JournalLock { file: lock });
        let db = directory.join("secretary.sqlite3");
        if let Ok(meta) = std::fs::symlink_metadata(&db) {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(storage());
            }
        } else {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&db)
                .map_err(|_| storage())?;
        }
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o600))
            .map_err(|_| storage())?;
        let options = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(false)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Full)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .map_err(|_| storage())?;
        let permission_bound: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('permission_runtime_binding','agentic_schema_versions','permission_grants','agentic_jobs','agentic_job_checkpoints')",
        ).fetch_one(&pool).await.map_err(|_| storage())?;
        if permission_bound != 0 && matches!(profile, JournalOpenProfile::Existing) {
            return Err(CoreError(
                ErrorKind::Forbidden,
                "permission_profile_required",
            ));
        }
        if recover {
            let bound: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='setup_binding'",
            )
            .fetch_one(&pool)
            .await
            .map_err(|_| storage())?;
            if bound != 0 {
                return Err(CoreError(
                    ErrorKind::Forbidden,
                    "setup_state_requires_setup_profile",
                ));
            }
        }
        sqlx::query("CREATE TABLE IF NOT EXISTS operations(operation_id TEXT PRIMARY KEY, request_digest TEXT NOT NULL, preview TEXT NOT NULL, state TEXT NOT NULL, updated_at INTEGER NOT NULL)").execute(&pool).await.map_err(|_|storage())?;
        sqlx::query("CREATE TABLE IF NOT EXISTS audit(sequence INTEGER PRIMARY KEY AUTOINCREMENT, operation_id TEXT, event TEXT NOT NULL, occurred_at INTEGER NOT NULL)").execute(&pool).await.map_err(|_|storage())?;
        if recover {
            evidence::initialize(&pool).await?;
        }
        let journal = Self {
            profile,
            pool,
            directory: directory.to_owned(),
            _lock: lock,
            budget_claimed: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            write_tasks_claimed: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        if recover {
            journal.recover().await?;
        }
        Ok(journal)
    }

    async fn recover(&self) -> Result<(), CoreError> {
        // A process may have stopped after sending a request. Never resend that intent.
        sqlx::query("UPDATE operations SET state=?,updated_at=? WHERE state=?")
            .bind(
                OperationState::Applying
                    .transition(OperationEvent::Recover)?
                    .as_str(),
            )
            .bind(chrono::Utc::now().timestamp())
            .bind(OperationState::Applying.as_str())
            .execute(&self.pool)
            .await
            .map_err(|_| storage())?;
        self.audit(None, "startup_recovery").await
    }
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub async fn audit(&self, id: Option<&str>, event: &str) -> Result<(), CoreError> {
        sqlx::query("INSERT INTO audit(operation_id,event,occurred_at) VALUES(?,?,?)")
            .bind(id)
            .bind(event)
            .bind(chrono::Utc::now().timestamp())
            .execute(&self.pool)
            .await
            .map_err(|_| storage())?;
        Ok(())
    }
    pub async fn find(&self, id: &str) -> Result<Option<Operation>, CoreError> {
        let row = sqlx::query("SELECT o.*,e.preview FROM operations o LEFT JOIN operation_evidence e USING(operation_id) WHERE o.operation_id=?")
            .bind(id).fetch_optional(&self.pool).await.map_err(|_| storage())?;
        row.as_ref().map(evidence::retained).transpose()
    }
    pub async fn get(&self, id: &str) -> Result<Operation, CoreError> {
        self.find(id)
            .await?
            .ok_or(CoreError(ErrorKind::NotFound, "operation_not_found"))
    }
    pub async fn create(&self, mut p: Preview) -> Result<Preview, CoreError> {
        self.deny_permission_legacy().await?;
        let mut tx = self.pool.begin().await.map_err(|_| storage())?;
        if let Some(row) =
            sqlx::query("SELECT o.*,e.preview FROM operations o LEFT JOIN operation_evidence e USING(operation_id) WHERE o.operation_id=?")
                .bind(&p.operation_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|_| storage())?
        {
            if row.get::<&str, _>("request_digest") != p.request_digest() {
                return Err(conflict());
            }
            return Ok(evidence::retained(&row)?.preview);
        }
        p.preview_digest.clear();
        p.preview_digest = digest(&serde_json::to_value(&p).map_err(|_| storage())?);
        evidence::insert(&mut tx, &p).await?;
        sqlx::query("INSERT INTO audit(operation_id,event,occurred_at) VALUES(?,'previewed',?)")
            .bind(&p.operation_id)
            .bind(chrono::Utc::now().timestamp())
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
        tx.commit().await.map_err(|_| storage())?;
        Ok(p)
    }
    async fn transition(&self, id: &str, event: OperationEvent) -> Result<Operation, CoreError> {
        if !matches!(event, OperationEvent::Finish(_)) {
            self.deny_permission_legacy().await?;
        }
        let mut tx = self.pool.begin().await.map_err(|_| storage())?;
        // An optimistic entry-point check may precede concurrent task admission.
        // Membership must be checked in the same transaction as the transition.
        if !matches!(event, OperationEvent::Finish(_))
            && write_tasks::linked_in(&mut tx, id).await?
        {
            return Err(CoreError(ErrorKind::Forbidden, "task_authority_required"));
        }
        let row = sqlx::query("SELECT o.*,e.preview FROM operations o LEFT JOIN operation_evidence e USING(operation_id) WHERE o.operation_id=?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| storage())?
            .ok_or(CoreError(ErrorKind::NotFound, "operation_not_found"))?;
        let current = evidence::retained(&row)?.state;
        let state = current.transition(event)?;
        if matches!(event, OperationEvent::Finish(_)) {
            write_tasks::suspend_on_outcome(&mut tx, id, state).await?;
        }
        let now = chrono::Utc::now().timestamp();
        sqlx::query("UPDATE operations SET state=?,updated_at=? WHERE operation_id=?")
            .bind(state.as_str())
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
        sqlx::query("INSERT INTO audit(operation_id,event,occurred_at) VALUES(?,?,?)")
            .bind(id)
            .bind(state.as_str())
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
        tx.commit().await.map_err(|_| storage())?;
        self.get(id).await
    }
    pub async fn approve(
        &self,
        id: &str,
        preview_digest: &str,
        decision: &str,
    ) -> Result<Operation, CoreError> {
        if write_tasks::linked(self, id).await? {
            return Err(CoreError(ErrorKind::Forbidden, "task_authority_required"));
        }
        let operation = self.get(id).await?;
        let event = match operation.approval_event(
            preview_digest,
            decision,
            chrono::Utc::now().timestamp(),
        ) {
            Ok(event) => event,
            Err(error) => {
                if error.1 == "operation_conflict" {
                    self.audit(Some(id), "approval_digest_mismatch").await?;
                }
                return Err(error);
            }
        };
        if matches!(event, OperationEvent::Expire) {
            self.transition(id, event).await?;
            return Err(CoreError(ErrorKind::Conflict, "approval_expired"));
        }
        self.transition(id, event).await
    }
    pub async fn begin_apply(&self, id: &str) -> Result<Operation, CoreError> {
        if write_tasks::linked(self, id).await? {
            return Err(CoreError(ErrorKind::Forbidden, "task_authority_required"));
        }
        let operation = self.get(id).await?;
        let event = operation.apply_event(chrono::Utc::now().timestamp());
        if matches!(event, OperationEvent::Expire) {
            self.transition(id, event).await?;
            return Err(CoreError(ErrorKind::Conflict, "approval_expired"));
        }
        self.transition(id, event).await
    }
    pub async fn finish(&self, id: &str, outcome: Outcome) -> Result<Operation, CoreError> {
        self.transition(id, OperationEvent::Finish(outcome)).await
    }
    pub async fn history(
        &self,
        operation: Option<&str>,
        limit: usize,
        cursor: usize,
    ) -> Result<Value, CoreError> {
        if limit == 0 || limit > 100 || cursor > 1_000_000 {
            return Err(CoreError::invalid());
        }
        if let Some(id) = operation {
            let row = sqlx::query("SELECT o.*,e.preview FROM operations o LEFT JOIN operation_evidence e USING(operation_id) WHERE o.operation_id=?")
                .bind(id).fetch_optional(&self.pool).await.map_err(|_| storage())?
                .ok_or(CoreError(ErrorKind::NotFound, "operation_not_found"))?;
            let operation = evidence::public(&row)?;
            let audit=sqlx::query("SELECT sequence,event,occurred_at FROM audit WHERE operation_id=? ORDER BY sequence DESC LIMIT ? OFFSET ?").bind(id).bind((limit+1)as i64).bind(cursor as i64).fetch_all(&self.pool).await.map_err(|_|storage())?;
            let more = audit.len() > limit;
            let entries:Vec<_>=audit.into_iter().take(limit).map(|r|json!({"sequence":r.get::<i64,_>("sequence"),"event":r.get::<String,_>("event"),"occurred_at":r.get::<i64,_>("occurred_at")})).collect();
            return Ok(
                json!({"operation":operation,"events":entries,"next_cursor":if more{Some((cursor+limit).to_string())}else{None}}),
            );
        }
        let rows=sqlx::query("SELECT o.*,e.preview FROM operations o LEFT JOIN operation_evidence e USING(operation_id) ORDER BY o.updated_at DESC,o.operation_id LIMIT ? OFFSET ?").bind((limit+1)as i64).bind(cursor as i64).fetch_all(&self.pool).await.map_err(|_|storage())?;
        let more = rows.len() > limit;
        let records: Vec<_> = rows
            .iter()
            .take(limit)
            .map(evidence::public)
            .collect::<Result<_, _>>()?;
        Ok(
            json!({"operations":records,"next_cursor":if more{Some((cursor+limit).to_string())}else{None}}),
        )
    }
}

impl crate::application::ports::OperationStore for Journal {
    fn unresolved_configuration(
        &self,
    ) -> crate::application::ports::PortFuture<'_, Result<bool, CoreError>> {
        Box::pin(async {
            let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM operations WHERE state IN ('applying','uncertain','reconciliation')")
                .fetch_one(&self.pool).await.map_err(|_| storage())?;
            Ok(count != 0)
        })
    }
    fn audit<'a>(
        &'a self,
        id: Option<&'a str>,
        event: &'a str,
    ) -> crate::application::ports::PortFuture<'a, Result<(), CoreError>> {
        Box::pin(self.audit(id, event))
    }
    fn find<'a>(
        &'a self,
        id: &'a str,
    ) -> crate::application::ports::PortFuture<'a, Result<Option<Operation>, CoreError>> {
        Box::pin(self.find(id))
    }
    fn get<'a>(
        &'a self,
        id: &'a str,
    ) -> crate::application::ports::PortFuture<'a, Result<Operation, CoreError>> {
        Box::pin(self.get(id))
    }
    fn create(
        &self,
        p: Preview,
    ) -> crate::application::ports::PortFuture<'_, Result<Preview, CoreError>> {
        Box::pin(self.create(p))
    }
    fn approve<'a>(
        &'a self,
        id: &'a str,
        digest: &'a str,
        decision: &'a str,
    ) -> crate::application::ports::PortFuture<'a, Result<Operation, CoreError>> {
        Box::pin(self.approve(id, digest, decision))
    }
    fn begin_apply<'a>(
        &'a self,
        id: &'a str,
    ) -> crate::application::ports::PortFuture<'a, Result<Operation, CoreError>> {
        Box::pin(self.begin_apply(id))
    }
    fn finish<'a>(
        &'a self,
        id: &'a str,
        outcome: Outcome,
    ) -> crate::application::ports::PortFuture<'a, Result<Operation, CoreError>> {
        Box::pin(self.finish(id, outcome))
    }
    fn history<'a>(
        &'a self,
        id: Option<&'a str>,
        limit: usize,
        cursor: usize,
    ) -> crate::application::ports::PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(self.history(id, limit, cursor))
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::Journal;

    #[tokio::test]
    async fn dropped_journal_releases_ownership_despite_an_inherited_descriptor() {
        let directory =
            std::env::temp_dir().join(format!("secretary-inherited-lock-{}", uuid::Uuid::new_v4()));
        let journal = Journal::open(&directory).await.unwrap();
        // dup and fork retain the same open file description. A child descriptor
        // must not prolong journal ownership after the last application handle dies.
        let inherited = journal._lock.file.try_clone().unwrap();
        drop(journal);
        let reopened = Journal::open(&directory).await;
        drop(inherited);
        assert!(
            reopened.is_ok(),
            "last Journal drop must release ownership before child exec/exit"
        );
        drop(reopened);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn a_live_journal_clone_retains_exclusive_ownership() {
        let directory =
            std::env::temp_dir().join(format!("secretary-cloned-lock-{}", uuid::Uuid::new_v4()));
        let journal = Journal::open(&directory).await.unwrap();
        let active = journal.clone();
        drop(journal);
        assert!(Journal::open(&directory).await.is_err());
        drop(active);
        let reopened = Journal::open(&directory).await.unwrap();
        drop(reopened);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
