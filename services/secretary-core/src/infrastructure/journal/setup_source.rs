//! Explicit, admitted adoption preserves the setup journal and its audit evidence.
use super::{evidence, storage, Journal};
use crate::domain::{
    error::{CoreError, ErrorKind},
    registry::Registry,
};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::path::Path;

fn conflict() -> CoreError {
    CoreError(ErrorKind::Conflict, "setup_source_binding")
}

impl Journal {
    /// Adopt an exact applied setup configuration after protected read admission.
    ///
    /// This is not an admission check. Only runtime composition with independently
    /// reviewed, protected inputs may call it. Both bindings and every operation
    /// remain; ordinary legacy/read-only open never implicitly adopts setup state.
    ///
    /// # Errors
    /// Rejects mismatched identity, unresolved setup, changed intent/generation,
    /// write grants, legacy state and storage failures before recovery.
    pub async fn open_read_only_from_setup(
        directory: &Path,
        owner: &str,
        generation: &str,
        agent: &str,
        operation_id: &str,
        registry: &Registry,
    ) -> Result<Self, CoreError> {
        Self::open_source_from_setup(
            directory,
            owner,
            generation,
            agent,
            operation_id,
            registry,
            false,
        )
        .await
    }
    /// A separate protected entry is required to retain previously admitted write metadata.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    pub(crate) async fn open_workspace_from_setup(
        directory: &Path,
        owner: &str,
        generation: &str,
        agent: &str,
        operation_id: &str,
        registry: &Registry,
    ) -> Result<Self, CoreError> {
        Self::open_source_from_setup(
            directory,
            owner,
            generation,
            agent,
            operation_id,
            registry,
            true,
        )
        .await
    }
    async fn open_source_from_setup(
        directory: &Path,
        owner: &str,
        generation: &str,
        agent: &str,
        operation_id: &str,
        registry: &Registry,
        workspace: bool,
    ) -> Result<Self, CoreError> {
        if [owner, agent]
            .iter()
            .any(|v| v.is_empty() || v.len() > 256 || v.chars().any(char::is_control))
            || !crate::domain::service_config::revision(generation)
            || uuid::Uuid::parse_str(operation_id).is_err()
            || registry.validate_read_only().is_err()
        {
            return Err(conflict());
        }
        let expected = serde_json::to_value(registry).map_err(|_| conflict())?;
        let registry_digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&expected).map_err(|_| conflict())?)
        );
        let journal = Self::open_inner(directory, false).await?;
        let mut tx = journal.pool.begin().await.map_err(|_| storage())?;
        let tables: Vec<String> =
            sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type='table'")
                .fetch_all(&mut *tx)
                .await
                .map_err(|_| storage())?;
        if !tables.iter().any(|name| name == "setup_binding")
            || !tables.iter().any(|name| name == "operation_evidence")
            || (!workspace
                && tables
                    .iter()
                    .any(|name| name == "write_task_binding" || name == "source_write_probes"))
        {
            return Err(conflict());
        }
        let binding = sqlx::query("SELECT owner,agent FROM setup_binding WHERE singleton=1")
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| storage())?
            .ok_or_else(conflict)?;
        if binding.get::<String, _>("owner") != owner || binding.get::<String, _>("agent") != agent
        {
            return Err(conflict());
        }
        let adopted = tables.iter().any(|name| name == "setup_source_binding");
        let invalid: i64 = if workspace
            && adopted
            && tables.iter().any(|n| n == "workspace_write_binding")
        {
            let prior: Option<(String, String, String)> = sqlx::query_as(
                "SELECT owner,agent,generation FROM workspace_write_binding WHERE singleton=1",
            )
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| storage())?;
            if prior != Some((owner.into(), agent.into(), generation.into())) {
                return Err(conflict());
            }
            sqlx::query_scalar("SELECT COUNT(*) FROM operations o LEFT JOIN operation_evidence e USING(operation_id) WHERE json_extract(o.identity,'$.actor') IS NOT ? OR (json_extract(o.identity,'$.resource_kind')='registry' AND (e.preview IS NULL OR json_extract(e.preview,'$.fields.agent_id') IS NOT ?)) OR (json_extract(o.identity,'$.resource_kind')<>'registry' AND NOT EXISTS(SELECT 1 FROM source_write_probes p WHERE p.operation_id=o.operation_id) AND NOT EXISTS(SELECT 1 FROM write_task_operations t WHERE t.operation_id=o.operation_id))")
                .bind(owner).bind(agent).fetch_one(&mut *tx).await.map_err(|_|storage())?
        } else {
            sqlx::query_scalar("SELECT COUNT(*) FROM operations o LEFT JOIN operation_evidence e USING(operation_id) WHERE e.preview IS NULL OR json_extract(e.preview,'$.resource_kind') IS NOT 'registry' OR json_extract(e.preview,'$.actor') IS NOT ? OR json_extract(e.preview,'$.fields.agent_id') IS NOT ? OR (?=0 AND o.state IN ('applying','uncertain','reconciliation'))")
                .bind(owner).bind(agent).bind(i64::from(adopted)).fetch_one(&mut *tx).await.map_err(|_| storage())?
        };
        if invalid != 0 {
            return Err(conflict());
        }
        let operation = sqlx::query("SELECT o.state,e.preview FROM operations o JOIN operation_evidence e USING(operation_id) WHERE o.operation_id=?")
            .bind(operation_id).fetch_optional(&mut *tx).await.map_err(|_| storage())?.ok_or_else(conflict)?;
        let preview: crate::domain::operation::Preview =
            serde_json::from_str(&operation.get::<String, _>("preview")).map_err(|_| conflict())?;
        if operation.get::<String, _>("state") != "applied"
            || preview.after != expected
            || preview.action != "request_source_activation"
        {
            return Err(conflict());
        }
        // Never interpret old read-task tables as a fresh source scope.
        if !adopted
            && tables.iter().any(|name| {
                matches!(
                    name.as_str(),
                    "read_tasks"
                        | "readonly_runtime_binding"
                        | "read_budget_scopes"
                        | "read_reservations"
                )
            })
        {
            return Err(conflict());
        }
        sqlx::query("CREATE TABLE IF NOT EXISTS setup_source_binding(singleton INTEGER PRIMARY KEY CHECK(singleton=1),owner TEXT NOT NULL,agent TEXT NOT NULL,generation TEXT NOT NULL,operation_id TEXT NOT NULL,registry_digest TEXT NOT NULL)")
            .execute(&mut *tx).await.map_err(|_| storage())?;
        sqlx::query("CREATE TABLE IF NOT EXISTS setup_source_adoptions(operation_id TEXT PRIMARY KEY,registry_digest TEXT NOT NULL,adopted_at INTEGER NOT NULL)")
            .execute(&mut *tx).await.map_err(|_| storage())?;
        let mut advancing = false;
        if adopted {
            let row = sqlx::query("SELECT owner,agent,generation,operation_id,registry_digest FROM setup_source_binding WHERE singleton=1")
                .fetch_optional(&mut *tx).await.map_err(|_| storage())?.ok_or_else(conflict)?;
            if row.get::<String, _>("owner") != owner
                || row.get::<String, _>("agent") != agent
                || row.get::<String, _>("generation") != generation
            {
                return Err(conflict());
            }
            let previous = row.get::<String, _>("operation_id");
            let previous_digest = row.get::<String, _>("registry_digest");
            let recorded: Option<String> = sqlx::query_scalar(
                "SELECT registry_digest FROM setup_source_adoptions WHERE operation_id=?",
            )
            .bind(&previous)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| storage())?;
            if recorded.as_deref() != Some(previous_digest.as_str()) {
                return Err(conflict());
            }
            advancing = previous != operation_id;
            if advancing {
                let reused: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM setup_source_adoptions WHERE operation_id=?",
                )
                .bind(operation_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| storage())?;
                let unresolved:i64=sqlx::query_scalar("SELECT COUNT(*) FROM operations WHERE state IN ('applying','uncertain','reconciliation')")
                    .fetch_one(&mut *tx).await.map_err(|_|storage())?;
                if reused != 0 || unresolved != 0 {
                    return Err(conflict());
                }
                // A fresh protected qualification/promotion selected this exact
                // after-image. Keep the generation and all task accounting.
                sqlx::query("UPDATE setup_source_binding SET operation_id=?,registry_digest=? WHERE singleton=1")
                    .bind(operation_id).bind(&registry_digest).execute(&mut *tx).await.map_err(|_|storage())?;
            } else if previous_digest != registry_digest {
                return Err(conflict());
            }
        } else {
            sqlx::query("INSERT INTO setup_source_binding VALUES(1,?,?,?,?,?)")
                .bind(owner)
                .bind(agent)
                .bind(generation)
                .bind(operation_id)
                .bind(&registry_digest)
                .execute(&mut *tx)
                .await
                .map_err(|_| storage())?;
        }
        sqlx::query("CREATE TABLE IF NOT EXISTS readonly_runtime_binding(singleton INTEGER PRIMARY KEY CHECK(singleton=1),owner TEXT NOT NULL,generation TEXT NOT NULL)")
            .execute(&mut *tx).await.map_err(|_| storage())?;
        if let Some(row) =
            sqlx::query("SELECT owner,generation FROM readonly_runtime_binding WHERE singleton=1")
                .fetch_optional(&mut *tx)
                .await
                .map_err(|_| storage())?
        {
            if row.get::<String, _>("owner") != owner
                || row.get::<String, _>("generation") != generation
            {
                return Err(conflict());
            }
        } else {
            sqlx::query("INSERT INTO readonly_runtime_binding VALUES(1,?,?)")
                .bind(owner)
                .bind(generation)
                .execute(&mut *tx)
                .await
                .map_err(|_| storage())?;
        }
        if !adopted || advancing {
            sqlx::query("INSERT INTO setup_source_adoptions VALUES(?,?,?)")
                .bind(operation_id)
                .bind(&registry_digest)
                .bind(chrono::Utc::now().timestamp())
                .execute(&mut *tx)
                .await
                .map_err(|_| storage())?;
            sqlx::query("INSERT INTO audit(operation_id,event,occurred_at) VALUES(?,'setup_source_adopted',?)")
                .bind(operation_id).bind(chrono::Utc::now().timestamp()).execute(&mut *tx).await.map_err(|_| storage())?;
        }
        tx.commit().await.map_err(|_| storage())?;
        evidence::initialize(&journal.pool).await?;
        journal.recover().await?;
        Ok(journal)
    }
}
