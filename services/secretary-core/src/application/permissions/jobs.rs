use super::*;
use crate::domain::{
    error::ErrorKind,
    permission::{
        jobs::{current_grant, Job, JobChange, JobCommand, JobState},
        request_digest, Grant,
    },
    write_model::valid_id,
};
use serde_json::json;

async fn load_job(transaction: &mut dyn PermissionTransaction, id: &str) -> Result<Job, CoreError> {
    if !valid_id(id) {
        return Err(CoreError(ErrorKind::InvalidInput, "job_invalid_input"));
    }
    let job = transaction
        .job(id)
        .await?
        .ok_or(CoreError(ErrorKind::NotFound, "job_not_found"))?;
    job.validate()?;
    Ok(job)
}

fn report(job: Job, replayed: bool) -> Value {
    json!({"job":job,"replayed":replayed,"execution_ready":false})
}

impl PermissionAuthority {
    async fn job_grant(
        &self,
        transaction: &mut dyn PermissionTransaction,
        resource_id: &str,
        limits: crate::domain::permission::jobs::JobBudget,
        now: i64,
    ) -> Result<Grant, CoreError> {
        let resource = transaction.resource(resource_id).await?;
        let head = transaction.head(resource_id).await?;
        let grant = current_grant(self.binding(), &resource, head, now)?;
        self.policy()?.check(&grant, limits, now)?;
        Ok(grant)
    }

    fn policy(&self) -> Result<&JobPolicy, CoreError> {
        self.job_policy
            .as_ref()
            .ok_or(CoreError(ErrorKind::Forbidden, "job_policy_required"))
    }

    async fn eligible_head(
        &self,
        transaction: &mut dyn PermissionTransaction,
        job: &Job,
        now: i64,
    ) -> Result<String, CoreError> {
        let grant = self
            .job_grant(transaction, &job.resource_id, job.limits, now)
            .await?;
        checked_head(transaction, job, grant).await
    }

    async fn next_job(
        &self,
        transaction: &mut dyn PermissionTransaction,
        now: i64,
    ) -> Result<Option<Job>, CoreError> {
        let file = self
            .job_policy
            .as_ref()
            .map(|policy| policy.physical_id.as_str());
        let mut after = None;
        loop {
            let page = transaction.job_candidates(file, after).await?;
            let Some((last, _)) = page.last() else {
                return Ok(None);
            };
            after = Some(*last);
            for (_, id) in page {
                let job = load_job(transaction, &id).await?;
                if job.state == JobState::Running {
                    return Ok(Some(job));
                }
                // A narrowed ceiling can make an older job ineligible after restart.
                // Skip only permission denials. Storage and integrity errors must propagate.
                match self.eligible_head(transaction, &job, now).await {
                    Ok(_) => return Ok(Some(job)),
                    Err(CoreError(
                        ErrorKind::Forbidden,
                        "job_permission_required" | "job_policy_required",
                    )) => continue,
                    Err(error) => return Err(error),
                }
            }
        }
    }

    pub(super) async fn job(
        &self,
        transaction: &mut dyn PermissionTransaction,
        mut command: JobCommand,
        now: i64,
    ) -> Result<Value, CoreError> {
        if let JobCommand::Inspect { job_id } = &command {
            return Ok(report(load_job(transaction, job_id).await?, false));
        }
        if let JobCommand::Next = command {
            return match self.next_job(transaction, now).await? {
                Some(job) => Ok(report(job, false)),
                None => Ok(json!({"job":null,"replayed":false,"execution_ready":false})),
            };
        }
        let key = command.request_key(self.binding())?;
        if let JobCommand::Queue { scope, .. } = &mut command {
            scope.canonicalize();
        }
        let digest = request_digest("ciel.job.request.v1", &command);
        if let Some(receipt) = transaction.job_receipt(&key, &digest).await? {
            receipt.validate()?;
            return Ok(report(receipt, true));
        }

        let job = match command {
            JobCommand::Queue {
                resource_id,
                scope,
                objective,
                limits,
                ..
            } => {
                let grant = self
                    .job_grant(transaction, &resource_id, limits, now)
                    .await?;
                if transaction.open_jobs().await? >= i64::from(self.policy()?.max_open_jobs.get()) {
                    return Err(CoreError(ErrorKind::Conflict, "job_queue_full"));
                }
                Job::queue(key.clone(), grant, scope, objective, limits)?
            }
            JobCommand::Update {
                job_id,
                expected_revision,
                change,
                ..
            } => {
                let mut job = load_job(transaction, &job_id).await?;
                if expected_revision != job.revision {
                    return Err(CoreError(ErrorKind::Conflict, "job_state_conflict"));
                }
                // Cancellation and accounting remain possible even after authority expires.
                if matches!(change, JobChange::Reserve { .. } | JobChange::Resume) {
                    job.grant_id = self.eligible_head(transaction, &job, now).await?;
                }
                if matches!(change, JobChange::Reserve { .. })
                    && self
                        .next_job(transaction, now)
                        .await?
                        .is_none_or(|next| next.job_id != job_id)
                {
                    return Err(CoreError(ErrorKind::Conflict, "job_not_next"));
                }
                job.update(&key, change)?;
                job
            }
            JobCommand::Inspect { .. } | JobCommand::Next => {
                unreachable!("inspection does not mutate the journal")
            }
        };
        transaction
            .persist(
                PermissionUpdate::Job {
                    job: &job,
                    request_id: &key,
                    request_digest: &digest,
                },
                now,
            )
            .await?;
        Ok(report(job, false))
    }
}

async fn checked_head(
    transaction: &mut dyn PermissionTransaction,
    job: &Job,
    mut grant: Grant,
) -> Result<String, CoreError> {
    let head = grant.grant_id.clone();
    let mut seen = std::collections::HashSet::new();
    loop {
        job.check_binding(&grant)?;
        if grant.grant_id == job.grant_id {
            return Ok(head);
        }
        let denied = CoreError(ErrorKind::Forbidden, "job_permission_required");
        if !seen.insert(grant.grant_id) {
            return Err(denied);
        }
        let previous = grant.renewed_from.ok_or(denied)?;
        grant = transaction
            .historical_grant(&job.resource_id, &previous)
            .await?;
    }
}
