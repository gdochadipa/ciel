//! Exercise cross-request boundaries using the same consent fixture as v1.
use super::*;
use secretary_core::domain::permission::{
    jobs::{JobBudget, JobChange, JobCommand, JobPolicy, OwnerOrigin},
    PermissionAction, PermissionScope, SelectedTab, TabScope,
};

fn policy() -> JobPolicy {
    JobPolicy {
        physical_id: "sheet".into(),
        principal: "service".into(),
        scope: PermissionScope {
            tabs: TabScope::All,
            actions: [PermissionAction::Read, PermissionAction::LiteralWrite].into(),
        },
        max_open_jobs: std::num::NonZeroU16::new(2).unwrap(),
        expires_at: timestamp("2026-06-01T00:00:00Z"),
        ceiling: JobBudget {
            read_calls: 4,
            write_attempts: 2,
            rows: 20,
            bytes: 4096,
            changed_cells: 8,
            recovery_calls: 2,
            active_ms: 4000,
        },
    }
}

async fn authorized() -> Fixture {
    with_policy(Some(policy())).await
}

async fn with_policy(policy: Option<JobPolicy>) -> Fixture {
    let fixture = Fixture::new("2026-03-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("scope", false, false).await;
    fixture.delivered(&proposal, "summary", "sent").await;
    let receipt = execute(
        &fixture.bus,
        Fixture::reply("decision", Some("summary"), "allow"),
    )
    .await;
    assert_eq!(receipt["outcome"], "accepted");
    reopen(fixture, policy).await
}

async fn reopen(mut fixture: Fixture, policy: Option<JobPolicy>) -> Fixture {
    drop(fixture.bus);
    let journal = Journal::open_job_bound(fixture.directory.path(), &binding())
        .await
        .unwrap();
    let clock = fixture.clock.clone();
    let authority = PermissionAuthority::new(journal.permission_ledger(binding()).unwrap(), "UTC")
        .unwrap()
        .with_clock(move || clock.load(Ordering::SeqCst));
    fixture.bus = CommandBus::new_permissions(match policy {
        Some(policy) => authority.with_job_policy(policy),
        None => authority,
    });
    fixture
}

fn queue(fixture: &Fixture, message: &str, action: PermissionAction) -> JobCommand {
    JobCommand::Queue {
        origin: OwnerOrigin {
            sender: "owner".into(),
            route: serde_json::from_value(Fixture::route()).unwrap(),
            message_id: message.into(),
        },
        resource_id: fixture.resource["resource_id"].as_str().unwrap().into(),
        scope: PermissionScope {
            tabs: TabScope::All,
            actions: [PermissionAction::Read, action].into(),
        },
        objective: "Review the monthly totals".into(),
        limits: JobBudget {
            read_calls: 4,
            write_attempts: 2,
            rows: 20,
            bytes: 4096,
            changed_cells: 8,
            recovery_calls: 2,
            active_ms: 4000,
        },
    }
}

fn update(job: &Value, request: &str, change: JobChange) -> JobCommand {
    JobCommand::Update {
        request_id: request.into(),
        job_id: job["job_id"].as_str().unwrap().into(),
        expected_revision: job["revision"].as_i64().unwrap(),
        change,
    }
}

fn reserve(job: &Value, request: &str) -> JobCommand {
    update(
        job,
        request,
        JobChange::Reserve {
            action: PermissionAction::Read,
            intent_digest: "a".repeat(64),
            cost: JobBudget {
                read_calls: 1,
                rows: 1,
                bytes: 64,
                active_ms: 20,
                ..Default::default()
            },
        },
    )
}

async fn job(f: &Fixture, command: JobCommand) -> Result<Value, &'static str> {
    let result = f
        .bus
        .execute(Command::Permission(PermissionCommand::Job(command)))
        .await
        .map_err(|error| error.1)?;
    assert_eq!(result["execution_ready"], false);
    Ok(result["job"].clone())
}

#[tokio::test]
async fn one_owner_message_cannot_create_two_jobs_or_widen_a_grant() {
    let f = authorized().await;
    let (a, b) = tokio::join!(
        job(&f, queue(&f, "same", PermissionAction::Read)),
        job(&f, queue(&f, "same", PermissionAction::LiteralWrite))
    );
    assert_ne!(a.is_ok(), b.is_ok());
    assert_eq!(a.err().or(b.err()), Some("job_state_conflict"));
    assert_eq!(
        job(&f, queue(&f, "other", PermissionAction::DeleteTab))
            .await
            .unwrap_err(),
        "job_permission_required"
    );
}

#[tokio::test]
async fn one_reservation_wins_and_request_identity_cannot_move_to_another_job() {
    let f = authorized().await;
    let first = job(&f, queue(&f, "first", PermissionAction::Read))
        .await
        .unwrap();
    let second = job(&f, queue(&f, "second", PermissionAction::Read))
        .await
        .unwrap();
    assert!(job(&f, reserve(&second, "jump")).await.is_err());
    let (left, right) = tokio::join!(
        job(&f, reserve(&first, "left")),
        job(&f, reserve(&first, "right"))
    );
    assert_ne!(left.is_ok(), right.is_ok());
    let winner = if left.is_ok() { "left" } else { "right" };
    assert!(job(&f, update(&second, winner, JobChange::Cancel))
        .await
        .is_err());
    assert!(job(&f, reserve(&second, "parallel")).await.is_err());
    let current = job(
        &f,
        JobCommand::Inspect {
            job_id: second["job_id"].as_str().unwrap().into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(current, second);
}

#[tokio::test]
async fn scheduler_discovers_the_fifo_head_and_never_promotes_a_revoked_grant() {
    let f = authorized().await;
    assert_eq!(job(&f, JobCommand::Next).await.unwrap(), Value::Null);
    let first = job(&f, queue(&f, "first", PermissionAction::Read))
        .await
        .unwrap();
    let second = job(&f, queue(&f, "second", PermissionAction::Read))
        .await
        .unwrap();
    assert_eq!(job(&f, JobCommand::Next).await.unwrap(), first);
    job(&f, update(&first, "cancel", JobChange::Cancel))
        .await
        .unwrap();
    assert_eq!(job(&f, JobCommand::Next).await.unwrap(), second);
    execute(
        &f.bus,
        json!({"action":"revoke","resource_id":f.resource["resource_id"]}),
    )
    .await;
    assert_eq!(job(&f, JobCommand::Next).await.unwrap(), Value::Null);
    assert_eq!(
        job(&f, reserve(&second, "stale")).await.unwrap_err(),
        "job_permission_required"
    );
}

#[tokio::test]
async fn expired_consent_cannot_launch_even_when_the_queued_receipt_replays() {
    let f = authorized().await;
    let request = queue(&f, "expired", PermissionAction::Read);
    let first = job(&f, request.clone()).await.unwrap();
    let expiration = f.status().await["grant"]["expires_at"].as_i64().unwrap();
    f.clock.store(expiration, Ordering::SeqCst);
    assert_eq!(job(&f, request).await.unwrap(), first);
    assert_eq!(job(&f, JobCommand::Next).await.unwrap(), Value::Null);
    assert_eq!(
        job(&f, reserve(&first, "late")).await.unwrap_err(),
        "job_permission_required"
    );
}

#[tokio::test]
async fn operator_policy_must_cover_the_file_principal_grant_and_budget() {
    for candidate in [
        None,
        Some(JobPolicy {
            physical_id: "different".into(),
            ..policy()
        }),
        Some(JobPolicy {
            principal: "different".into(),
            ..policy()
        }),
        Some(JobPolicy {
            expires_at: policy().expires_at - 1,
            ..policy()
        }),
        Some(JobPolicy {
            ceiling: JobBudget {
                rows: 19,
                ..policy().ceiling
            },
            ..policy()
        }),
        Some(JobPolicy {
            scope: PermissionScope {
                tabs: TabScope::All,
                actions: [PermissionAction::Read].into(),
            },
            ..policy()
        }),
    ] {
        let f = with_policy(candidate).await;
        assert_eq!(
            job(&f, queue(&f, "origin", PermissionAction::Read))
                .await
                .unwrap_err(),
            "job_policy_required"
        );
        assert!(job(&f, JobCommand::Next).await.unwrap().is_null());
    }
}

#[tokio::test]
async fn full_queue_allows_replay_and_frees_capacity_only_after_terminal_state() {
    let f = authorized().await;
    let first = job(&f, queue(&f, "first", PermissionAction::Read))
        .await
        .unwrap();
    job(&f, queue(&f, "second", PermissionAction::Read))
        .await
        .unwrap();
    let third = queue(&f, "third", PermissionAction::Read);
    assert_eq!(job(&f, third.clone()).await.unwrap_err(), "job_queue_full");
    assert_eq!(
        job(&f, queue(&f, "first", PermissionAction::Read))
            .await
            .unwrap(),
        first
    );
    let running = job(&f, reserve(&first, "reserved")).await.unwrap();
    let cancelled = job(&f, update(&running, "cancel", JobChange::Cancel))
        .await
        .unwrap();
    assert_eq!(job(&f, third.clone()).await.unwrap_err(), "job_queue_full");
    job(
        &f,
        update(
            &cancelled,
            "observation",
            JobChange::Checkpoint {
                reservation_id: "reserved".into(),
                actual: JobBudget::default(),
                outcome: secretary_core::domain::permission::jobs::JobOutcome::Complete,
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(job(&f, third).await.unwrap()["state"], "queued");
}

#[tokio::test]
async fn selected_tabs_replay_in_either_order() {
    let f = authorized().await;
    let selected = |ids: [u32; 2]| {
        let mut command = queue(&f, "tabs", PermissionAction::Read);
        if let JobCommand::Queue { scope, .. } = &mut command {
            scope.tabs = TabScope::Selected {
                tabs: ids
                    .into_iter()
                    .map(|sheet_id| SelectedTab {
                        sheet_id,
                        range: "A1:B2".into(),
                    })
                    .collect(),
            };
        }
        command
    };
    let first = job(&f, selected([1, 2])).await.unwrap();
    assert_eq!(job(&f, selected([2, 1])).await.unwrap(), first);
}

#[tokio::test]
async fn narrowed_operator_ceiling_does_not_starve_later_eligible_work() {
    let mut initial = policy();
    initial.max_open_jobs = std::num::NonZeroU16::new(33).unwrap();
    let f = with_policy(Some(initial)).await;
    let large = job(&f, queue(&f, "large", PermissionAction::Read))
        .await
        .unwrap();
    // Fill a full candidate page with jobs above the new ceiling.
    for i in 1..32 {
        job(&f, queue(&f, &format!("large-{i}"), PermissionAction::Read))
            .await
            .unwrap();
    }
    let mut small_request = queue(&f, "small", PermissionAction::Read);
    if let JobCommand::Queue { limits, .. } = &mut small_request {
        limits.read_calls = 1;
    }
    let small = job(&f, small_request).await.unwrap();
    let f = reopen(f, None).await;
    assert_eq!(job(&f, JobCommand::Next).await.unwrap(), Value::Null);
    let mut reduced = policy();
    reduced.ceiling.read_calls = 1;
    let f = reopen(f, Some(reduced)).await;
    assert_eq!(job(&f, JobCommand::Next).await.unwrap(), small);
    assert_eq!(
        job(&f, reserve(&large, "denied")).await.unwrap_err(),
        "job_policy_required"
    );
    let running = job(&f, reserve(&small, "allowed")).await.unwrap();
    assert_eq!(job(&f, JobCommand::Next).await.unwrap(), running);
    assert_eq!(
        job(&f, update(&large, "stop-large", JobChange::Cancel))
            .await
            .unwrap()["state"],
        "cancelled"
    );
}
