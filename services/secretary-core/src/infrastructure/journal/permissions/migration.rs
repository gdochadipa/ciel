use super::*;

const JOB_SCHEMA: &str = include_str!("v2.sql");

fn mismatch() -> CoreError {
    CoreError(ErrorKind::Conflict, "permission_schema_mismatch")
}

pub(super) async fn check_binding(
    tx: &mut Transaction<'_, Sqlite>,
    binding: &PermissionBinding,
    profile: JournalOpenProfile,
) -> Result<(), CoreError> {
    if current_profile(tx, binding).await? != profile {
        return Err(mismatch());
    }
    Ok(())
}

async fn current_profile(
    tx: &mut Transaction<'_, Sqlite>,
    binding: &PermissionBinding,
) -> Result<JournalOpenProfile, CoreError> {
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
        "SELECT version,schema_digest FROM agentic_schema_versions ORDER BY version LIMIT 3",
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| storage())?;
    let v1 = (1, digest(&json!(SCHEMA)));
    let v2 = (2, digest(&json!(JOB_SCHEMA)));
    let profile = match versions.as_slice() {
        [first] if *first == v1 => JournalOpenProfile::Permission,
        [first, second] if *first == v1 && *second == v2 => JournalOpenProfile::Job,
        _ => return Err(mismatch()),
    };
    // Never recreate a missing queue or accept a partial upgrade as consent-only.
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master WHERE type IN ('table','index')
         AND name GLOB 'agentic_job*' ORDER BY name LIMIT 6",
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| storage())?;
    let mut expected: Vec<_> = if profile == JournalOpenProfile::Job {
        statements(JOB_SCHEMA).collect()
    } else {
        Vec::new()
    };
    expected.sort_unstable();
    let mut actual = stored;
    actual.sort_unstable();
    if actual != expected {
        return Err(mismatch());
    }
    Ok(profile)
}

fn statements(schema: &str) -> impl Iterator<Item = &str> {
    schema.split(';').map(str::trim).filter(|s| !s.is_empty())
}

pub(super) async fn adopt(journal: &Journal, binding: &PermissionBinding) -> Result<(), CoreError> {
    let exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master
         WHERE type='table' AND name='permission_runtime_binding'",
    )
    .fetch_one(&journal.pool)
    .await
    .map_err(|_| storage())?;
    if exists != 0 {
        let mut tx = journal.pool.begin().await.map_err(|_| storage())?;
        let profile = current_profile(&mut tx, binding).await?;
        if profile == journal.profile {
            return Ok(());
        }
        if journal.profile != JournalOpenProfile::Job {
            return Err(mismatch());
        }
        tx.rollback().await.map_err(|_| storage())?;
        backup(journal, 2).await?;
    } else {
        let partial: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
             AND (name IN ('agentic_schema_versions','permission_grants') OR name GLOB 'agentic_job*')",
        )
        .fetch_one(&journal.pool)
        .await
        .map_err(|_| storage())?;
        if partial != 0 {
            return Err(mismatch());
        }
        verify_legacy(journal, binding).await?;
        backup(journal, 1).await?;
        super::super::evidence::initialize(&journal.pool).await?;
    }
    let mut tx = journal.pool.begin().await.map_err(|_| storage())?;
    let now = chrono::Utc::now().timestamp();
    if exists == 0 {
        install(&mut tx, 1, SCHEMA, now).await?;
        sqlx::query("INSERT INTO permission_runtime_binding VALUES(1,?,?,?,0)")
            .bind(&binding.owner)
            .bind(&binding.agent)
            .bind(&binding.deployment)
            .execute(&mut *tx)
            .await
            .map_err(|_| storage())?;
        audit(&mut tx, "permission-v1", "permission_schema_adopted", now).await?;
    }
    if journal.profile == JournalOpenProfile::Job {
        check_binding(&mut tx, binding, JournalOpenProfile::Permission).await?;
        install(&mut tx, 2, JOB_SCHEMA, now).await?;
        audit(&mut tx, "permission-v2", "job_schema_adopted", now).await?;
    }
    check_binding(&mut tx, binding, journal.profile).await?;
    if sqlx::query("PRAGMA foreign_key_check")
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| storage())?
        .is_some()
        || sqlx::query_scalar::<_, String>("PRAGMA integrity_check(1)")
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| storage())?
            != "ok"
    {
        return Err(storage());
    }
    tx.commit().await.map_err(|_| storage())
}

async fn install(
    tx: &mut Transaction<'_, Sqlite>,
    version: i64,
    schema: &str,
    now: i64,
) -> Result<(), CoreError> {
    for statement in statements(schema) {
        sqlx::query(statement)
            .execute(&mut **tx)
            .await
            .map_err(|_| storage())?;
    }
    sqlx::query("INSERT INTO agentic_schema_versions VALUES(?,?,?)")
        .bind(version)
        .bind(now)
        .bind(digest(&json!(schema)))
        .execute(&mut **tx)
        .await
        .map_err(|_| storage())?;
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
async fn backup(journal: &Journal, version: i64) -> Result<(), CoreError> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = journal.directory.join(format!(
        "permission-before-v{version}-{}.sqlite3",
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
