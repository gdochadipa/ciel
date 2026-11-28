//! Bind setup state before recovery; never adopt another runtime's authority.
use super::{evidence, storage, Journal};
use crate::domain::error::{CoreError, ErrorKind};
use sqlx::Row;
use std::path::Path;

impl Journal {
    /// Open the shared journal for configuration-only owner/agent operations.
    ///
    /// # Errors
    /// Rejects foreign, legacy, task-bound or source-serving state before recovery.
    pub async fn open_setup_bound(
        directory: &Path,
        owner: &str,
        agent: &str,
    ) -> Result<Self, CoreError> {
        if [owner, agent]
            .iter()
            .any(|v| v.is_empty() || v.len() > 256 || v.chars().any(char::is_control))
        {
            return Err(CoreError::invalid());
        }
        let journal = Self::open_inner(directory, false).await?;
        let mut tx = journal.pool.begin().await.map_err(|_| storage())?;
        let foreign: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('readonly_runtime_binding','read_tasks','write_task_binding')")
            .fetch_one(&mut *tx).await.map_err(|_| storage())?;
        if foreign != 0 {
            return Err(binding());
        }
        sqlx::query("CREATE TABLE IF NOT EXISTS setup_binding(singleton INTEGER PRIMARY KEY CHECK(singleton=1),owner TEXT NOT NULL,agent TEXT NOT NULL)")
            .execute(&mut *tx).await.map_err(|_| storage())?;
        if let Some(row) = sqlx::query("SELECT owner,agent FROM setup_binding WHERE singleton=1")
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| storage())?
        {
            if row.get::<String, _>("owner") != owner || row.get::<String, _>("agent") != agent {
                return Err(binding());
            }
        } else {
            let used: i64 = sqlx::query_scalar(
                "SELECT (SELECT COUNT(*) FROM operations)+(SELECT COUNT(*) FROM audit)",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| storage())?;
            if used != 0 {
                return Err(binding());
            }
            sqlx::query("INSERT INTO setup_binding VALUES(1,?,?)")
                .bind(owner)
                .bind(agent)
                .execute(&mut *tx)
                .await
                .map_err(|_| storage())?;
        }
        tx.commit().await.map_err(|_| storage())?;
        evidence::initialize(&journal.pool).await?;
        // Validate every retained operation's principal before recovery changes state.
        let foreign: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM operations o LEFT JOIN operation_evidence e USING(operation_id) WHERE e.preview IS NULL OR json_extract(e.preview,'$.resource_kind') IS NOT 'registry' OR json_extract(e.preview,'$.actor') IS NOT ? OR json_extract(e.preview,'$.fields.agent_id') IS NOT ?")
            .bind(owner).bind(agent).fetch_one(&journal.pool).await.map_err(|_| storage())?;
        if foreign != 0 {
            return Err(binding());
        }
        journal.recover().await?;
        Ok(journal)
    }
}
fn binding() -> CoreError {
    CoreError(ErrorKind::Conflict, "setup_state_binding")
}
