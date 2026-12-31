use super::*;
use crate::domain::permission::{PermissionCommand, SelectedTab};

fn selection(sheet_id: u32, range: &str) -> PermissionScope {
    PermissionScope {
        tabs: TabScope::Selected {
            tabs: vec![SelectedTab {
                sheet_id,
                range: range.into(),
            }],
        },
        actions: [PermissionAction::Read].into(),
    }
}

fn job() -> Job {
    Job {
        job_id: "a".repeat(64),
        grant_id: "grant".into(),
        resource_id: "resource".into(),
        epoch: 0,
        binding_digest: "b".repeat(64),
        grant_scope_digest: "c".repeat(64),
        scope: selection(1, "A1:C4"),
        objective: "inspect registered tab".into(),
        limits: JobBudget {
            read_calls: 2,
            write_attempts: 1,
            rows: 10,
            bytes: 1000,
            changed_cells: 5,
            recovery_calls: 1,
            active_ms: 1000,
        },
        used: JobBudget::default(),
        revision: 1,
        state: JobState::Queued,
        pending: None,
        checkpoint: None,
        cancelled: false,
    }
}

fn reserve() -> JobChange {
    JobChange::Reserve {
        action: PermissionAction::Read,
        intent_digest: "d".repeat(64),
        cost: JobBudget {
            read_calls: 1,
            active_ms: 50,
            ..Default::default()
        },
    }
}

fn checkpoint(id: &str, ms: u64, outcome: JobOutcome) -> JobChange {
    JobChange::Checkpoint {
        reservation_id: id.into(),
        actual: JobBudget {
            read_calls: 1,
            active_ms: ms,
            ..Default::default()
        },
        outcome,
    }
}

#[test]
fn trusted_commands_stay_off_the_consent_wire() {
    assert!(serde_json::to_value(PermissionCommand::Job(JobCommand::Next)).is_err());
    assert!(serde_json::from_str::<PermissionCommand>(r#"{"action":"job","Next":null}"#).is_err());
}

#[test]
fn scope_is_bound_to_physical_tab_range_and_actions() {
    let grant = selection(1, "B2:D5");
    assert!(includes(&grant, &selection(1, "B2:C5")));
    assert!(!includes(&grant, &selection(2, "B2:C5")));
    assert!(!includes(&grant, &selection(1, "B1:C5")));
    assert!(!includes(&grant, &selection(1, "B2:E5")));
    let mut wider = selection(1, "C3:C3");
    wider.actions.insert(PermissionAction::Clear);
    assert!(!includes(&grant, &wider));
    let padded = format!("A{}1:B2", "0".repeat(256));
    assert!(validate_scope(&selection(1, &padded)).is_err());
}

#[test]
fn exhausted_read_only_job_pauses_and_cannot_refill() {
    let mut job = job();
    for id in ["first", "second"] {
        job.update(id, reserve()).unwrap();
        job.update("checkpoint", checkpoint(id, 20, JobOutcome::Continue))
            .unwrap();
    }
    assert_eq!(job.used.read_calls, 2);
    assert_eq!(job.used.active_ms, 100);
    assert_eq!(job.state, JobState::Paused);
    assert!(job.update("resume", JobChange::Resume).is_err());
}

#[test]
fn recovery_and_late_settlement_account_only_for_new_overrun() {
    let mut job = job();
    job.update("first", reserve()).unwrap();
    job.recover().unwrap();
    assert_eq!(job.state, JobState::Unknown);
    assert!(job.update("second", reserve()).is_err());
    job.update("lost", checkpoint("first", 70, JobOutcome::Unknown))
        .unwrap();
    assert_eq!(job.used.active_ms, 70);
    assert!(job
        .update("stale", checkpoint("first", 60, JobOutcome::Complete))
        .is_err());
    job.update("observed", checkpoint("first", 80, JobOutcome::Continue))
        .unwrap();
    assert_eq!(job.used.active_ms, 80);
    assert_eq!(job.used.read_calls, 1);
    assert_eq!(job.state, JobState::Paused);
    assert!(job.update("resume", JobChange::Resume).is_err());
    assert!(job.pending.is_none());
}

#[test]
fn cancellation_does_not_erase_unresolved_work_or_late_cost() {
    let mut job = job();
    job.update("attempt", reserve()).unwrap();
    job.update("stop", JobChange::Cancel).unwrap();
    assert_eq!(job.state, JobState::Unknown);
    assert!(job.cancelled);
    assert!(job.update("resume", JobChange::Resume).is_err());
    job.update(
        "observed",
        checkpoint("attempt", u64::MAX, JobOutcome::Complete),
    )
    .unwrap();
    assert_eq!(job.used.active_ms, u64::MAX);
    assert_eq!(job.state, JobState::Cancelled);
}

#[test]
fn write_requires_independent_recovery_capacity() {
    let mut cost = JobBudget {
        write_attempts: 1,
        active_ms: 5,
        ..Default::default()
    };
    assert!(!cost.valid_reservation(PermissionAction::Append));
    cost.recovery_calls = 1;
    assert!(cost.valid_reservation(PermissionAction::Append));
    assert!(!cost.valid_reservation(PermissionAction::Read));
}
