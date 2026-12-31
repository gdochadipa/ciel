//! The mutable FIFO head points to one immutable revision. Recovery and replay
//! use those same revisions, so neither can manufacture a new budget.
use super::*;
use sqlx::sqlite::SqliteRow;

fn snapshot(row: &SqliteRow) -> Result<Job, CoreError> {
    let job: Job = decode(row.try_get("body").map_err(|_| storage())?)?;
    job.validate().map_err(|_| storage())?;
    let request_id: Option<&str> = row.try_get("request_id").map_err(|_| storage())?;
    let digest: Option<&str> = row.try_get("request_digest").map_err(|_| storage())?;
    if row.try_get::<&str, _>("job_id").map_err(|_| storage())? != job.job_id
        || row.try_get::<i64, _>("revision").map_err(|_| storage())? != job.revision
        || row
            .try_get::<&str, _>("body_digest")
            .map_err(|_| storage())?
            != request_digest("ciel.job.checkpoint.v1", &(request_id, digest, &job))
    {
        return Err(storage());
    }
    Ok(job)
}

pub(super) async fn load(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
) -> Result<Option<Job>, CoreError> {
    let row = sqlx::query(
        "SELECT h.job_id,h.revision,h.resource_id,h.grant_id,h.state,
                c.request_id,c.request_digest,c.body,c.body_digest,c.revision AS latest
         FROM agentic_jobs h LEFT JOIN agentic_job_checkpoints c ON h.job_id=c.job_id
         WHERE h.job_id=? ORDER BY c.revision DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| storage())?;
    row.map(|row| {
        let job = snapshot(&row)?;
        if row.try_get::<i64, _>("latest").map_err(|_| storage())? != job.revision
            || row
                .try_get::<&str, _>("resource_id")
                .map_err(|_| storage())?
                != job.resource_id
            || row.try_get::<&str, _>("grant_id").map_err(|_| storage())? != job.grant_id
            || row.try_get::<&str, _>("state").map_err(|_| storage())? != json!(job.state)
        {
            return Err(storage());
        }
        Ok(job)
    })
    .transpose()
}

pub(super) async fn replay(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    digest: &str,
) -> Result<Option<Job>, CoreError> {
    let row = sqlx::query("SELECT * FROM agentic_job_checkpoints WHERE request_id=?")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| storage())?;
    row.map(|row| {
        let job = snapshot(&row)?;
        if row
            .try_get::<&str, _>("request_digest")
            .map_err(|_| storage())?
            != digest
        {
            return Err(CoreError(ErrorKind::Conflict, "job_state_conflict"));
        }
        Ok(job)
    })
    .transpose()
}

async fn checked_running(tx: &mut Transaction<'_, Sqlite>) -> Result<Option<String>, CoreError> {
    // Never filter on mutable state or resource before validating the projection:
    // a damaged paused head could otherwise hide a pending send. The composite
    // checkpoint key gives one latest-revision lookup per job, independent of history.
    let inconsistent = sqlx::query(
        "SELECT 1 FROM agentic_jobs j
         LEFT JOIN agentic_job_checkpoints c ON c.job_id=j.job_id AND c.revision=(
             SELECT MAX(revision) FROM agentic_job_checkpoints WHERE job_id=j.job_id
         )
         WHERE c.revision IS NOT j.revision
            OR json_extract(c.body,'$.revision') IS NOT j.revision
            OR json_extract(c.body,'$.job_id') IS NOT j.job_id
            OR json_extract(c.body,'$.state') IS NOT j.state
            OR json_extract(c.body,'$.resource_id') IS NOT j.resource_id
            OR json_extract(c.body,'$.grant_id') IS NOT j.grant_id
         LIMIT 1",
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| storage())?;
    if inconsistent.is_some() {
        return Err(storage());
    }
    sqlx::query_scalar("SELECT job_id FROM agentic_jobs WHERE state='running'")
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| storage())
}

pub(super) async fn next(
    tx: &mut Transaction<'_, Sqlite>,
    now: i64,
) -> Result<Option<String>, CoreError> {
    if let Some(id) = checked_running(tx).await? {
        return Ok(Some(id));
    }
    // Skip stale queue entries without treating this scheduling hint as authority.
    // The application revalidates the chosen grant, job and scope before reservation.
    sqlx::query_scalar(
        "WITH RECURSIVE lineage(resource_id,grant_id,body) AS (
            SELECT h.resource_id,g.grant_id,g.body FROM permission_heads h
            JOIN permission_grants g ON g.grant_id=h.grant_id AND g.resource_id=h.resource_id
            UNION
            SELECT p.resource_id,p.grant_id,p.body FROM lineage l
            JOIN permission_grants p ON p.grant_id=json_extract(l.body,'$.renewed_from')
                AND p.resource_id=l.resource_id
                AND json_extract(p.body,'$.scope_digest')=json_extract(l.body,'$.scope_digest')
                AND json_extract(p.body,'$.resource.epoch')=json_extract(l.body,'$.resource.epoch')
         )
         SELECT j.job_id FROM agentic_jobs j
         JOIN permission_resources r ON r.resource_id=j.resource_id
         JOIN permission_heads h ON h.resource_id=r.resource_id
         JOIN permission_grants g ON g.grant_id=h.grant_id AND g.resource_id=r.resource_id
         JOIN lineage l ON l.grant_id=j.grant_id AND l.resource_id=j.resource_id
         WHERE j.state='queued' AND g.starts_at<=? AND ?<g.expires_at
           AND json_extract(g.body,'$.resource.epoch')=r.epoch
           AND NOT EXISTS (SELECT 1 FROM agentic_jobs f
                           WHERE f.resource_id=j.resource_id AND f.state='unknown')
         ORDER BY j.queue_ordinal LIMIT 1",
    )
    .bind(now)
    .bind(now)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| storage())
}

pub(super) async fn save(
    tx: &mut Transaction<'_, Sqlite>,
    job: &Job,
    request: Option<(&str, &str)>,
    now: i64,
) -> Result<(), CoreError> {
    job.validate()?;
    let state = json!(job.state);
    let state = state.as_str().ok_or_else(storage)?;
    if job.revision == 1 {
        sqlx::query("INSERT INTO agentic_jobs(job_id,resource_id,grant_id,revision,state) VALUES(?,?,?,1,?)")
            .bind(&job.job_id)
            .bind(&job.resource_id)
            .bind(&job.grant_id)
            .bind(state)
            .execute(&mut **tx)
            .await
            .map_err(|_| storage())?;
    } else {
        let result = sqlx::query(
            "UPDATE agentic_jobs SET revision=?,grant_id=?,state=?
             WHERE job_id=? AND resource_id=? AND revision=?",
        )
        .bind(job.revision)
        .bind(&job.grant_id)
        .bind(state)
        .bind(&job.job_id)
        .bind(&job.resource_id)
        .bind(job.revision - 1)
        .execute(&mut **tx)
        .await
        .map_err(|_| storage())?;
        if result.rows_affected() != 1 {
            return Err(storage());
        }
    }
    let (request_id, digest) = request.unzip();
    sqlx::query(
        "INSERT INTO agentic_job_checkpoints
         (job_id,revision,request_id,request_digest,body_digest,body,recorded_at)
         VALUES(?,?,?,?,?,?,?)",
    )
    .bind(&job.job_id)
    .bind(job.revision)
    .bind(request_id)
    .bind(digest)
    .bind(request_digest(
        "ciel.job.checkpoint.v1",
        &(request_id, digest, job),
    ))
    .bind(encode(job)?)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(|_| storage())?;
    let event = if request.is_none() {
        "job_recovered"
    } else {
        "job_checkpoint"
    };
    audit(tx, &job.job_id, event, now).await
}

pub(super) async fn recover(
    journal: &Journal,
    binding: &PermissionBinding,
) -> Result<(), CoreError> {
    let mut tx = journal.pool.begin().await.map_err(|_| storage())?;
    migration::check_binding(&mut tx, binding, journal.profile).await?;
    if let Some(id) = checked_running(&mut tx).await? {
        let mut job = load(&mut tx, &id).await?.ok_or_else(storage)?;
        job.recover()?;
        // A crash cannot prove the reserved work did not run. No external dispatch
        // occurs here and no new request key can overwrite the original receipt.
        save(&mut tx, &job, None, chrono::Utc::now().timestamp()).await?;
    }
    tx.commit().await.map_err(|_| storage())
}
