use super::*;
use crate::domain::{
    error::ErrorKind,
    permission::{
        jobs::{current_grant, Job, JobChange, JobCommand},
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
            return match transaction.next_job(now).await? {
                Some(id) => Ok(report(load_job(transaction, &id).await?, false)),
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
                    let grant = self
                        .job_grant(transaction, &job.resource_id, job.limits, now)
                        .await?;
                    rebind(transaction, &mut job, grant).await?;
                }
                if matches!(change, JobChange::Reserve { .. })
                    && transaction.next_job(now).await?.as_ref() != Some(&job_id)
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

async fn rebind(
    transaction: &mut dyn PermissionTransaction,
    job: &mut Job,
    mut grant: Grant,
) -> Result<(), CoreError> {
    let head = grant.grant_id.clone();
    let mut seen = std::collections::HashSet::new();
    loop {
        job.check_binding(&grant)?;
        if grant.grant_id == job.grant_id {
            job.grant_id = head;
            return Ok(());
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
