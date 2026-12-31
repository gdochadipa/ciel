//! Permission-bound accounting for one owner objective. No job receipt permits IO.
use super::{
    projection, request_digest, scope_digest, text, valid_id, ConsentStatus, CoreError, ErrorKind,
    Grant, PermissionAction, PermissionBinding, PermissionScope, PrivateRoute, Resource, TabScope,
};
use serde::{Deserialize, Serialize};

mod admission;
mod budget;
pub use admission::JobPolicy;
#[cfg(test)]
mod tests;
mod transitions;
pub use budget::JobBudget;

/// Trusted native ingress facts. The controller must authenticate these before submission.
#[derive(Clone, Debug, Serialize)]
pub struct OwnerOrigin {
    pub sender: String,
    pub route: PrivateRoute,
    pub message_id: String,
}

/// Commands for a trusted in-process coordinator only. No wire deserializer is provided.
#[derive(Clone, Debug, Serialize)]
pub enum JobCommand {
    /// Limits come from protected operator configuration and are immutable for this job.
    Queue {
        origin: OwnerOrigin,
        resource_id: String,
        scope: PermissionScope,
        objective: String,
        limits: JobBudget,
    },
    /// A request key identifies one transition, never a permission or an execution lease.
    Update {
        request_id: String,
        job_id: String,
        expected_revision: i64,
        change: JobChange,
    },
    /// Scheduling hint only. No lease is created by reading this value.
    Next,
    Inspect {
        job_id: String,
    },
}

/// Controller-reported progress, separate from the provider operation FSM.
#[derive(Clone, Debug, Serialize)]
pub enum JobChange {
    Reserve {
        action: PermissionAction,
        intent_digest: String,
        cost: JobBudget,
    },
    Checkpoint {
        reservation_id: String,
        actual: JobBudget,
        outcome: JobOutcome,
    },
    Cancel,
    Resume,
}

/// Historical state of a parent job, independent of current grant validity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Paused,
    Unknown,
    Cancelled,
    Completed,
}

/// A trusted coordinator can settle accounting but cannot approve an operation here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobOutcome {
    Continue,
    Complete,
    Unknown,
}

/// Charges are cumulative, including work that may have been interrupted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reservation {
    pub reservation_id: String,
    pub intent_digest: String,
    pub action: PermissionAction,
    pub cost: JobBudget,
}

/// Bounded operational cursor. Older revisions remain in the immutable receipt history.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub reservation: Reservation,
    pub actual: JobBudget,
    pub outcome: JobOutcome,
}

/// Durable queue head. Only trusted callers may inspect its bounded objective.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub job_id: String,
    pub resource_id: String,
    pub grant_id: String,
    pub binding_digest: String,
    pub epoch: i64,
    pub grant_scope_digest: String,
    pub scope: PermissionScope,
    pub objective: String,
    pub limits: JobBudget,
    pub used: JobBudget,
    pub revision: i64,
    pub state: JobState,
    pub pending: Option<Reservation>,
    pub checkpoint: Option<Checkpoint>,
    pub cancelled: bool,
}

fn invalid() -> CoreError {
    CoreError(ErrorKind::InvalidInput, "job_invalid_input")
}

fn forbidden() -> CoreError {
    CoreError(ErrorKind::Forbidden, "job_permission_required")
}

fn conflict() -> CoreError {
    CoreError(ErrorKind::Conflict, "job_state_conflict")
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl JobCommand {
    pub(crate) fn request_key(&self, binding: &PermissionBinding) -> Result<String, CoreError> {
        match self {
            Self::Queue {
                origin,
                resource_id,
                scope,
                objective,
                limits,
            } => {
                if origin.sender != binding.owner {
                    return Err(forbidden());
                }
                origin.route.validate()?;
                validate_scope(scope)?;
                if !text(&origin.message_id, 256)
                    || !valid_id(resource_id)
                    || !text(objective, 1024)
                    || !limits.valid_limits()
                {
                    return Err(invalid());
                }
                // Owner message identity survives session changes, retries and budget changes.
                Ok(request_digest("ciel.job.origin.v1", &(binding, origin)))
            }
            Self::Update {
                request_id,
                job_id,
                expected_revision,
                change,
            } => {
                if !valid_id(request_id) || !is_digest(job_id) || *expected_revision < 1 {
                    return Err(invalid());
                }
                change.validate()?;
                Ok(request_id.clone())
            }
            Self::Inspect { .. } | Self::Next => Err(invalid()),
        }
    }
}

pub(crate) fn current_grant(
    binding: &PermissionBinding,
    resource: &Resource,
    grant: Option<Grant>,
    now: i64,
) -> Result<Grant, CoreError> {
    let grant = grant.ok_or_else(forbidden)?;
    if resource.consent_status(Some(&grant), now) != ConsentStatus::Active
        || grant.resource.resource_id != resource.resource_id
        || resource.binding_digest != resource.definition.binding_digest(binding)
        || grant.scope_digest != scope_digest(binding, resource, &grant.scope)
    {
        return Err(forbidden());
    }
    grant.scope.validate()?;
    Ok(grant)
}

fn validate_scope(scope: &PermissionScope) -> Result<(), CoreError> {
    // A1 parsing alone permits arbitrary leading zeroes. Keep snapshots bounded
    // even for a full selection of 64 tabs in a single 32 KiB journal record.
    if let TabScope::Selected { tabs } = &scope.tabs {
        if tabs.len() > 64 || tabs.iter().any(|tab| tab.range.len() > 256) {
            return Err(invalid());
        }
    }
    scope.validate()
}

fn includes(grant: &PermissionScope, scope: &PermissionScope) -> bool {
    scope.actions.is_subset(&grant.actions)
        && match (&grant.tabs, &scope.tabs) {
            (TabScope::All, _) => true,
            (TabScope::Selected { .. }, TabScope::All) => false,
            (TabScope::Selected { tabs: allowed }, TabScope::Selected { tabs }) => {
                tabs.iter().all(|tab| {
                    allowed.iter().any(|bound| {
                        if bound.sheet_id != tab.sheet_id {
                            return false;
                        }
                        match (
                            projection::parse_range(&bound.range),
                            projection::parse_range(&tab.range),
                        ) {
                            (Some((r, c, end_r, end_c)), Some((a, b, end_a, end_b))) => {
                                r <= a && c <= b && end_a <= end_r && end_b <= end_c
                            }
                            _ => false,
                        }
                    })
                })
            }
        }
}
