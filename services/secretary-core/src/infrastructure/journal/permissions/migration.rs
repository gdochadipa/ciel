use super::*;

pub(super) async fn check_binding(
    tx: &mut Transaction<'_, Sqlite>,
    binding: &PermissionBinding,
) -> Result<(), CoreError> {
    let row = sqlx::query(
        "SELECT owner,agent,deployment FROM permission_runtime_binding WHERE singleton=1",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| storage())?;
    if (
        row.get::<&str, _>("owner"),
        row.get::<&str, _>("agent"),
        row.get::<&str, _>("deployment"),
    ) != (
        binding.owner.as_str(),
        binding.agent.as_str(),
        binding.deployment.as_str(),
    ) {
        return Err(CoreError(
            ErrorKind::Conflict,
            "permission_binding_mismatch",
        ));
    }
    let versions: Vec<(i64, String)> = sqlx::query_as(
        "SELECT version,schema_digest FROM agentic_schema_versions ORDER BY version LIMIT 2",
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| storage())?;
    if versions != vec![(1, digest(&json!(SCHEMA)))] {
        return Err(CoreError(ErrorKind::Conflict, "permission_schema_mismatch"));
    }
    Ok(())
}
pub(super) async fn adopt(journal: &Journal, binding: &PermissionBinding) -> Result<(), CoreError> {
    let exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)
                FROM sqlite_master
                WHERE type='table'
                AND name='permission_runtime_binding'",
    )
    .fetch_one(&journal.pool)
    .await
    .map_err(|_| storage())?;
    if exists != 0 {
        let mut tx = journal.pool.begin().await.map_err(|_| storage())?;
        check_binding(&mut tx, binding).await?;
        return Ok(());
    }
    let partial: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)
                FROM sqlite_master
                WHERE type='table'
                AND name IN ('agentic_schema_versions','permission_grants')",
    )
    .fetch_one(&journal.pool)
    .await
    .map_err(|_| storage())?;
    if partial != 0 {
        return Err(CoreError(ErrorKind::Conflict, "permission_schema_mismatch"));
    }
    verify_legacy(journal, binding).await?;
    backup(journal).await?;
    super::super::evidence::initialize(&journal.pool).await?;
    let mut tx = journal.pool.begin().await.map_err(|_| storage())?;
    for statement in SCHEMA.split(';').filter(|s| !s.trim().is_empty()) {
        sqlx::query(statement)
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
    }
    let now = chrono::Utc::now().timestamp();
    sqlx::query("INSERT INTO permission_runtime_binding VALUES(1,?,?,?,0)")
        .bind(&binding.owner)
        .bind(&binding.agent)
        .bind(&binding.deployment)
        .execute(&mut *tx)
        .await
        .map_err(|_| storage())?;
    sqlx::query("INSERT INTO agentic_schema_versions VALUES(1,?,?)")
        .bind(now)
        .bind(digest(&json!(SCHEMA)))
        .execute(&mut *tx)
        .await
        .map_err(|_| storage())?;
    audit(&mut tx, "permission-v1", "permission_schema_adopted", now).await?;
    let violations = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| storage())?;
    if !violations.is_empty() {
        return Err(storage());
    }
    tx.commit().await.map_err(|_| storage())?;
    Ok(())
}
async fn verify_legacy(journal: &Journal, binding: &PermissionBinding) -> Result<(), CoreError> {
    let mut agent_bound = false;
    let mut deployment_bound = false;
    for (table, agent, deployment) in [
        ("setup_binding", true, false),
        ("setup_source_binding", true, true),
        ("workspace_write_binding", true, true),
        ("write_task_binding", false, true),
        ("readonly_runtime_binding", false, true),
    ] {
        let exists: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?")
                .bind(table)
                .fetch_one(&journal.pool)
                .await
                .map_err(|_| storage())?;
        if exists == 0 {
            continue;
        }
        let rows = sqlx::query(&format!("SELECT * FROM {table} WHERE singleton=1"))
            .fetch_all(&journal.pool)
            .await
            .map_err(|_| storage())?;
        if rows.len() != 1 {
            return Err(storage());
        }
        let row = &rows[0];
        if row.get::<String, _>("owner") != binding.owner
            || (agent && row.get::<String, _>("agent") != binding.agent)
            || (deployment && row.get::<String, _>("generation") != binding.deployment)
        {
            return Err(CoreError(
                ErrorKind::Conflict,
                "permission_binding_mismatch",
            ));
        }
        agent_bound |= agent;
        deployment_bound |= deployment;
    }
    let operations: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM operations")
        .fetch_one(&journal.pool)
        .await
        .map_err(|_| storage())?;
    let evidence_schema: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='journal_evidence_schema'",
    )
    .fetch_one(&journal.pool)
    .await
    .map_err(|_| storage())?;
    if operations > 0 && (!agent_bound || !deployment_bound || evidence_schema == 0) {
        return Err(CoreError(
            ErrorKind::Conflict,
            "permission_adoption_unqualified",
        ));
    }
    if evidence_schema != 0 {
        let foreign: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM operations WHERE json_extract(identity,'$.actor') IS NOT ?",
        )
        .bind(&binding.owner)
        .fetch_one(&journal.pool)
        .await
        .map_err(|_| storage())?;
        if foreign != 0 {
            return Err(CoreError(
                ErrorKind::Conflict,
                "permission_binding_mismatch",
            ));
        }
    }
    let read_scopes: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='read_budget_scopes'",
    )
    .fetch_one(&journal.pool)
    .await
    .map_err(|_| storage())?;
    if read_scopes != 0 {
        let foreign: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM read_budget_scopes WHERE scope<>?")
                .bind(digest(&json!([binding.owner, binding.deployment])))
                .fetch_one(&journal.pool)
                .await
                .map_err(|_| storage())?;
        if foreign != 0 || !deployment_bound {
            return Err(CoreError(
                ErrorKind::Conflict,
                "permission_binding_mismatch",
            ));
        }
    }
    Ok(())
}
async fn backup(journal: &Journal) -> Result<(), CoreError> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = journal.directory.join(format!(
        "permission-before-v1-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|_| storage())?;
    sqlx::query("VACUUM INTO ?")
        .bind(path.to_str().ok_or_else(storage)?)
        .execute(&journal.pool)
        .await
        .map_err(|_| storage())?;
    file.sync_all().map_err(|_| storage())?;
    std::fs::File::open(&journal.directory)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| storage())?;
    Ok(())
}
