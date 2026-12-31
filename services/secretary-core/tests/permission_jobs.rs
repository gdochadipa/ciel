//! Public bus, real SQLite and synthetic grants. No provider dispatch.
use secretary_core::{
    application::{bus::CommandBus, commands::Command, permissions::PermissionAuthority},
    domain::permission::{
        jobs::{JobBudget, JobChange, JobCommand, JobOutcome, JobPolicy, OwnerOrigin},
        PermissionAction, PermissionBinding, PermissionCommand,
    },
    journal::Journal,
};
use serde_json::{json, Value};
use sqlx::{Connection, Executor, SqliteConnection};
use tempfile::TempDir;

fn binding() -> PermissionBinding {
    PermissionBinding {
        owner: "owner".into(),
        agent: "agent".into(),
        deployment: "deployment".into(),
    }
}

async fn bus(directory: &TempDir, jobs: bool) -> CommandBus {
    let journal = if jobs {
        Journal::open_job_bound(directory.path(), &binding())
            .await
            .unwrap()
    } else {
        Journal::open_permission_bound(directory.path(), &binding())
            .await
            .unwrap()
    };
    CommandBus::new_permissions(
        PermissionAuthority::new(journal.permission_ledger(binding()).unwrap(), "UTC")
            .unwrap()
            .with_job_policy(JobPolicy {
                physical_id: "synthetic".into(),
                principal: "principal".into(),
                scope: serde_json::from_value(
                    json!({"tabs":{"kind":"all"},"actions":["read","literal_write"]}),
                )
                .unwrap(),
                ceiling: JobBudget {
                    read_calls: 3,
                    write_attempts: 1,
                    rows: 2,
                    bytes: 100,
                    changed_cells: 1,
                    recovery_calls: 1,
                    active_ms: 500,
                },
                max_open_jobs: std::num::NonZeroU16::new(4).unwrap(),
                expires_at: chrono::Utc::now().timestamp() + 366 * 86400,
            }),
    )
}

async fn connect(directory: &TempDir) -> SqliteConnection {
    SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new()
            .filename(directory.path().join("secretary.sqlite3")),
    )
    .await
    .unwrap()
}

async fn consent(bus: &CommandBus, input: Value) -> Value {
    let command: PermissionCommand = serde_json::from_value(input).unwrap();
    bus.execute(Command::Permission(command)).await.unwrap()
}

fn route() -> Value {
    json!({"host":"fixture","channel":"test","account":"account","conversation":"owner","private":true})
}

async fn grant(bus: &CommandBus, renew: bool) -> String {
    let resource = consent(bus, json!({"action":"register","resource":{
        "physical_id":"synthetic","principal":"principal","alias":"test","display_name":"Synthetic"
    }})).await;
    let id = resource["resource_id"].as_str().unwrap();
    let request = if renew {
        uuid::Uuid::new_v4().to_string()
    } else {
        "first".into()
    };
    let proposal = consent(bus,json!({"action":"propose","request_id":request,"resource_id":id,
        "route":route(),"scope":{"tabs":{"kind":"all"},"actions":["read","literal_write"]},"renew":renew
    })).await;
    consent(bus,json!({"action":"delivery","delivery_id":request,"proposal_id":proposal["proposal_id"],
        "route":route(),"scope_digest":proposal["scope_digest"],"proposal_digest":proposal["proposal_digest"],
        "state":"sent","message_id":format!("summary-{request}")
    })).await;
    let receipt = consent(
        bus,
        json!({"action":"decide","route":route(),"sender":"owner","message_id":request,
            "reply_to":format!("summary-{request}"),"text":"setuju"
        }),
    )
    .await;
    assert_eq!(receipt["outcome"], "accepted");
    id.to_owned()
}

fn queue(resource_id: &str, message: &str) -> JobCommand {
    JobCommand::Queue {
        origin: OwnerOrigin {
            route: serde_json::from_value(route()).unwrap(),
            sender: "owner".into(),
            message_id: message.into(),
        },
        resource_id: resource_id.into(),
        scope: serde_json::from_value(
            json!({"tabs":{"kind":"all"},"actions":["read","literal_write"]}),
        )
        .unwrap(),
        objective: "Update the synthetic report".into(),
        limits: JobBudget {
            read_calls: 3,
            write_attempts: 1,
            rows: 2,
            bytes: 100,
            changed_cells: 1,
            recovery_calls: 1,
            active_ms: 500,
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

fn inspect(job: &Value) -> JobCommand {
    JobCommand::Inspect {
        job_id: job["job_id"].as_str().unwrap().into(),
    }
}

fn reserve(job: &Value, request: &str) -> JobCommand {
    update(
        job,
        request,
        JobChange::Reserve {
            action: PermissionAction::LiteralWrite,
            intent_digest: "a".repeat(64),
            cost: JobBudget {
                write_attempts: 1,
                recovery_calls: 1,
                active_ms: 10,
                ..Default::default()
            },
        },
    )
}

async fn run(bus: &CommandBus, command: JobCommand) -> Result<Value, &'static str> {
    let report = bus
        .execute(Command::Permission(PermissionCommand::Job(command)))
        .await
        .map_err(|e| e.1)?;
    assert_eq!(report["execution_ready"], false);
    Ok(report)
}

async fn job(bus: &CommandBus, command: JobCommand) -> Value {
    run(bus, command).await.unwrap()["job"].clone()
}

#[tokio::test]
async fn v1_upgrade_requires_explicit_profile_and_rolls_back_interrupted_adoption() {
    let dir = tempfile::tempdir().unwrap();
    let old = bus(&dir, false).await;
    let resource = grant(&old, false).await;
    let status = json!({"action":"inspect","resource_id":resource});
    let prior = consent(&old, status.clone()).await;
    assert_eq!(
        run(&old, queue(&resource, "entry")).await.unwrap_err(),
        "permission_job_profile_required"
    );
    drop(old);

    let mut db = connect(&dir).await;
    db.execute(
        "CREATE TRIGGER fail_jobs BEFORE INSERT ON audit WHEN NEW.event='job_schema_adopted'
                BEGIN SELECT RAISE(ABORT,'synthetic'); END",
    )
    .await
    .unwrap();
    assert!(Journal::open_job_bound(dir.path(), &binding())
        .await
        .is_err());
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM sqlite_master WHERE name GLOB 'agentic_job*'")
            .fetch_one(&mut db)
            .await
            .unwrap();
    assert_eq!(count, 0);
    db.execute("DROP TRIGGER fail_jobs").await.unwrap();
    drop(db);
    let old = bus(&dir, false).await;
    assert_eq!(consent(&old, status.clone()).await, prior);
    drop(old);

    let current = bus(&dir, true).await;
    assert_eq!(consent(&current, status).await, prior);
    assert_eq!(
        job(&current, queue(&resource, "entry")).await["grant_id"],
        prior["grant"]["grant_id"]
    );
    drop(current);
    assert_eq!(
        Journal::open_permission_bound(dir.path(), &binding())
            .await
            .err()
            .unwrap()
            .1,
        "permission_schema_mismatch"
    );
    assert_eq!(
        Journal::open(dir.path()).await.err().unwrap().1,
        "permission_profile_required"
    );
    let backups: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("permission-before-v2-")
        })
        .collect();
    assert_eq!(backups.len(), 2);
    use std::os::unix::fs::PermissionsExt;
    assert!(backups
        .iter()
        .all(|file| file.metadata().unwrap().permissions().mode() & 0o777 == 0o600));
}

#[tokio::test]
async fn interrupted_reservation_stays_charged_until_observed_even_after_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let first = bus(&dir, true).await;
    let resource = grant(&first, false).await;
    let queued = job(&first, queue(&resource, "one")).await;
    let second = job(&first, queue(&resource, "two")).await;
    assert_eq!(
        run(&first, reserve(&second, "later")).await.unwrap_err(),
        "job_not_next"
    );
    let reservation = reserve(&queued, "attempt");
    let running = job(&first, reservation.clone()).await;
    assert_eq!(running["state"], "running");
    assert_eq!(running["used"]["write_attempts"], 1);
    drop(first);

    let reopened = bus(&dir, true).await;
    let unknown = job(&reopened, inspect(&queued)).await;
    assert_eq!(unknown["state"], "unknown");
    assert_eq!(unknown["used"], running["used"]);
    assert_eq!(unknown["pending"], running["pending"]);
    assert_eq!(unknown["revision"], 3);
    let replay = run(&reopened, reservation).await.unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["job"], running);
    assert_eq!(job(&reopened, inspect(&queued)).await, unknown);
    let cancelled = job(&reopened, update(&unknown, "cancel", JobChange::Cancel)).await;
    assert_eq!(cancelled["state"], "unknown");
    assert_eq!(cancelled["cancelled"], true);
    drop(reopened);

    let final_bus = bus(&dir, true).await;
    assert_eq!(job(&final_bus, inspect(&queued)).await, cancelled);
    assert_eq!(
        run(&final_bus, reserve(&second, "later"))
            .await
            .unwrap_err(),
        "job_not_next"
    );
    let settled = job(
        &final_bus,
        update(
            &cancelled,
            "observation",
            JobChange::Checkpoint {
                reservation_id: "attempt".into(),
                actual: JobBudget::default(),
                outcome: JobOutcome::Complete,
            },
        ),
    )
    .await;
    assert_eq!(settled["state"], "cancelled");
    assert_eq!(settled["used"], running["used"]);
    assert_eq!(
        job(&final_bus, reserve(&second, "later")).await["state"],
        "running"
    );
}

#[tokio::test]
async fn renewal_and_restart_never_refill_write_attempts() {
    let dir = tempfile::tempdir().unwrap();
    let first = bus(&dir, true).await;
    let resource = grant(&first, false).await;
    let queued = job(&first, queue(&resource, "one")).await;
    let running = job(&first, reserve(&queued, "attempt")).await;
    let checkpoint = update(
        &running,
        "observed",
        JobChange::Checkpoint {
            reservation_id: "attempt".into(),
            actual: JobBudget::default(),
            outcome: JobOutcome::Continue,
        },
    );
    let continued = job(&first, checkpoint.clone()).await;
    assert_eq!(continued["state"], "queued");
    assert_eq!(grant(&first, true).await, resource);
    assert_eq!(grant(&first, true).await, resource);
    drop(first);
    let reopened = bus(&dir, true).await;
    let paused = job(&reopened, reserve(&continued, "another")).await;
    assert_eq!(paused["state"], "paused");
    assert_ne!(paused["grant_id"], queued["grant_id"]);
    assert_eq!(paused["used"], running["used"]);
    assert!(paused["pending"].is_null());
    assert_eq!(job(&reopened, checkpoint).await, continued);
    assert_eq!(job(&reopened, inspect(&queued)).await, paused);
    consent(&reopened, json!({"action":"revoke","resource_id":resource})).await;
    assert_eq!(
        run(&reopened, update(&paused, "resume", JobChange::Resume))
            .await
            .unwrap_err(),
        "job_permission_required"
    );
    assert_eq!(
        job(&reopened, update(&paused, "stop", JobChange::Cancel)).await["state"],
        "cancelled"
    );
}

#[tokio::test]
async fn checkpoint_failure_rolls_back_head_charge_and_receipt_and_corruption_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let current = bus(&dir, true).await;
    let resource = grant(&current, false).await;
    let queued = job(&current, queue(&resource, "one")).await;
    let mut db = connect(&dir).await;
    db.execute(
        "CREATE TRIGGER fail_checkpoint BEFORE INSERT ON audit WHEN NEW.event='job_checkpoint'
                BEGIN SELECT RAISE(ABORT,'synthetic'); END",
    )
    .await
    .unwrap();
    let attempt = reserve(&queued, "attempt");
    assert_eq!(
        run(&current, attempt.clone()).await.unwrap_err(),
        "journal_unavailable"
    );
    db.execute("DROP TRIGGER fail_checkpoint").await.unwrap();
    assert_eq!(job(&current, inspect(&queued)).await, queued);
    let committed = run(&current, attempt.clone()).await.unwrap();
    assert_eq!(committed["replayed"], false);
    assert_eq!(committed["job"]["used"]["write_attempts"], 1);
    db.execute("UPDATE agentic_job_checkpoints SET body=json_set(body,'$.objective','changed') WHERE revision=2").await.unwrap();
    assert_eq!(
        run(&current, inspect(&queued)).await.unwrap_err(),
        "journal_unavailable"
    );
    assert_eq!(
        run(&current, attempt).await.unwrap_err(),
        "journal_unavailable"
    );
    drop(current);
    assert_eq!(
        Journal::open_job_bound(dir.path(), &binding())
            .await
            .err()
            .unwrap()
            .1,
        "journal_unavailable"
    );
}

#[tokio::test]
async fn partial_or_unknown_job_schema_cannot_reopen_or_downgrade() {
    for corruption in [
        "DELETE FROM agentic_schema_versions WHERE version=2",
        "UPDATE agentic_schema_versions SET schema_digest='unexpected' WHERE version=1",
        "INSERT INTO agentic_schema_versions VALUES(3,1,'future')",
        "DROP INDEX agentic_jobs_one_running",
        "DROP TABLE agentic_job_checkpoints",
    ] {
        let dir = tempfile::tempdir().unwrap();
        drop(bus(&dir, true).await);
        connect(&dir).await.execute(corruption).await.unwrap();
        assert_eq!(
            Journal::open_job_bound(dir.path(), &binding())
                .await
                .err()
                .unwrap()
                .1,
            "permission_schema_mismatch"
        );
        assert!(Journal::open_permission_bound(dir.path(), &binding())
            .await
            .is_err());
        assert!(Journal::open(dir.path()).await.is_err());
    }
}

#[tokio::test]
async fn corrupt_head_cannot_hide_running_or_unknown_work_from_another_job_or_recovery() {
    for (before, corruption) in [
        ("running", "state='paused'"),
        ("unknown", "state='paused'"),
        ("unknown", "resource_id='other'"),
        ("unknown", "state='queued',revision=1"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let current = bus(&dir, true).await;
        let resource = grant(&current, false).await;
        let queued = job(&current, queue(&resource, "one")).await;
        let second = job(&current, queue(&resource, "two")).await;
        let running = job(&current, reserve(&queued, "attempt")).await;
        if before == "unknown" {
            let pending = job(&current, update(&running, "cancel", JobChange::Cancel)).await;
            assert_eq!(pending["state"], "unknown");
        }
        let mut db = connect(&dir).await;
        // Simulate damaged on-disk indexes without altering the checkpoint history.
        db.execute("PRAGMA foreign_keys=OFF").await.unwrap();
        let result = sqlx::query(&format!(
            "UPDATE agentic_jobs SET {corruption} WHERE state=?"
        ))
        .bind(before)
        .execute(&mut db)
        .await
        .unwrap();
        assert_eq!(result.rows_affected(), 1);
        drop(db);
        assert_eq!(
            run(&current, reserve(&second, "later")).await.unwrap_err(),
            "journal_unavailable"
        );
        assert_eq!(
            run(&current, JobCommand::Next).await.unwrap_err(),
            "journal_unavailable"
        );
        assert_eq!(job(&current, inspect(&second)).await, second);
        drop(current);
        assert_eq!(
            Journal::open_job_bound(dir.path(), &binding())
                .await
                .err()
                .unwrap()
                .1,
            "journal_unavailable"
        );
    }
}
