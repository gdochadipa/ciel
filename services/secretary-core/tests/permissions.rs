//! Permission lifecycle through the public command bus and the real SQLite journal.
use secretary_core::{
    application::{bus::CommandBus, commands::Command, permissions::PermissionAuthority},
    domain::permission::{PermissionBinding, PermissionCommand},
    journal::Journal,
};
use serde_json::{json, Value};
use sha2::Digest;

fn binding() -> PermissionBinding {
    PermissionBinding {
        owner: "owner".into(),
        agent: "agent".into(),
        deployment: "deployment".into(),
    }
}

async fn execute(bus: &CommandBus, value: Value) -> Value {
    let command: PermissionCommand = serde_json::from_value(value).unwrap();
    bus.execute(Command::Permission(command)).await.unwrap()
}

#[tokio::test]
async fn one_delivered_decision_creates_one_calendar_grant_and_replays_across_restart() {
    let directory = tempfile::tempdir().unwrap();
    let journal = Journal::open_permission_bound(directory.path(), &binding())
        .await
        .unwrap();
    let authority = PermissionAuthority::new(
        journal.permission_ledger(binding()).unwrap(),
        "Asia/Makassar",
    )
    .unwrap();
    drop(journal);
    let bus = CommandBus::new_permissions(authority);
    let resource = execute(
        &bus,
        json!({"action":"register", "resource": {
            "physical_id":"synthetic-sheet", "principal":"synthetic-principal",
            "alias":"money", "display_name":"Personal finance"
        }}),
    )
    .await;
    let route = json!({"host":"host", "channel":"test", "account":"account", "conversation":"private", "private":true});
    let proposal = execute(&bus, json!({"action":"propose", "request_id":"request-one", "resource_id":resource["resource_id"],
        "route":route, "scope":{"tabs":{"kind":"all"},"actions":["read","literal_write"]}
    })).await;
    execute(&bus,json!({"action":"delivery", "delivery_id":"delivery-one", "proposal_id":proposal["proposal_id"],
        "route":route,"scope_digest":proposal["scope_digest"],"proposal_digest":proposal["proposal_digest"],"state":"sent","message_id":"summary-one"
    })).await;
    let reply = json!({"action":"decide", "route":route,"sender":"owner","message_id":"reply-one",
        "reply_to":"summary-one","text":" SETUJU "});
    let receipt = execute(&bus, reply.clone()).await;
    assert_eq!(receipt["outcome"], "accepted");
    let permission = execute(
        &bus,
        json!({"action":"inspect","resource_id":resource["resource_id"]}),
    )
    .await;
    assert_eq!(permission["status"], "active");
    assert_eq!(permission["grant"]["calendar_months"], 3);
    assert_eq!(execute(&bus, reply.clone()).await, receipt);
    drop(bus);
    let journal = Journal::open_permission_bound(directory.path(), &binding())
        .await
        .unwrap();
    let bus = CommandBus::new_permissions(
        PermissionAuthority::new(
            journal.permission_ledger(binding()).unwrap(),
            "Asia/Makassar",
        )
        .unwrap(),
    );
    drop(journal);
    assert_eq!(execute(&bus, reply).await, receipt);
    let restored = execute(
        &bus,
        json!({"action":"inspect","resource_id":resource["resource_id"]}),
    )
    .await;
    assert_eq!(restored["grant"], permission["grant"]);
    drop(bus);
    assert_eq!(
        Journal::open(directory.path()).await.err().unwrap().1,
        "permission_profile_required"
    );
}

use std::sync::{
    atomic::{AtomicI64, Ordering},
    Arc,
};
fn timestamp(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp()
}
struct Fixture {
    directory: tempfile::TempDir,
    bus: CommandBus,
    clock: Arc<AtomicI64>,
    resource: Value,
}
impl Fixture {
    async fn new(at: &str, zone: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let journal = Journal::open_permission_bound(directory.path(), &binding())
            .await
            .unwrap();
        let clock = Arc::new(AtomicI64::new(timestamp(at)));
        let source = clock.clone();
        let authority =
            PermissionAuthority::new(journal.permission_ledger(binding()).unwrap(), zone)
                .unwrap()
                .with_clock(move || source.load(Ordering::SeqCst));
        drop(journal);
        let bus = CommandBus::new_permissions(authority);
        let resource=execute(&bus,json!({"action":"register","resource":{"physical_id":"sheet","principal":"service","alias":"money","display_name":"Money"}})).await;
        Self {
            directory,
            bus,
            clock,
            resource,
        }
    }
    fn route() -> Value {
        json!({"host":"host","channel":"test","account":"account","conversation":"private","private":true})
    }
    async fn propose(&self, id: &str, renew: bool, replace: bool) -> Value {
        execute(&self.bus,json!({"action":"propose","request_id":id,"resource_id":self.resource["resource_id"],"route":Self::route(),"scope":{"tabs":{"kind":"all"},"actions":["read","literal_write"]},"renew":renew,"replace_pending":replace})).await
    }
    async fn delivered(&self, proposal: &Value, message: &str, state: &str) {
        execute(&self.bus,json!({"action":"delivery","delivery_id":format!("delivery-{message}"),"proposal_id":proposal["proposal_id"],"route":Self::route(),"scope_digest":proposal["scope_digest"],"proposal_digest":proposal["proposal_digest"],"state":state,"message_id":if state=="sent"{Some(message)}else{None}})).await;
    }
    fn reply(message: &str, reply_to: Option<&str>, text: &str) -> Value {
        json!({"action":"decide","route":Self::route(),"sender":"owner","message_id":message,"reply_to":reply_to,"text":text})
    }
    async fn status(&self) -> Value {
        execute(
            &self.bus,
            json!({"action":"inspect","resource_id":self.resource["resource_id"]}),
        )
        .await
    }
}
async fn rejected(bus: &CommandBus, request: Value, code: &str) {
    let command: PermissionCommand = serde_json::from_value(request).unwrap();
    assert_eq!(
        bus.execute(Command::Permission(command))
            .await
            .unwrap_err()
            .1,
        code
    );
}

#[tokio::test]
async fn proposal_expiry_and_grant_expiry_are_distinct_exact_boundaries() {
    let fixture = Fixture::new("2024-08-31T10:00:00Z", "UTC").await;
    let proposal = fixture.propose("one", false, false).await;
    assert_eq!(
        proposal["expires_at"].as_i64().unwrap(),
        timestamp("2024-08-31T10:15:00Z")
    );
    fixture.delivered(&proposal, "summary", "sent").await;
    fixture
        .clock
        .store(timestamp("2024-08-31T10:15:00Z"), Ordering::SeqCst);
    let expired = execute(
        &fixture.bus,
        Fixture::reply("expired", Some("summary"), "setuju"),
    )
    .await;
    assert_eq!(expired["outcome"], "expired");
    assert!(expired["grant_id"].is_null());
    assert_eq!(fixture.status().await["status"], "not_granted");
    let proposal = fixture.propose("two", false, false).await;
    fixture.delivered(&proposal, "summary-two", "sent").await;
    fixture
        .clock
        .store(timestamp("2024-08-31T10:29:59Z"), Ordering::SeqCst);
    assert_eq!(fixture.propose("two", false, false).await, proposal);
    let approval = Fixture::reply("accepted", Some("summary-two"), "approve");
    let receipt = execute(&fixture.bus, approval.clone()).await;
    assert_eq!(receipt["outcome"], "accepted");
    fixture
        .clock
        .store(timestamp("2024-08-31T10:30:00Z"), Ordering::SeqCst);
    assert_eq!(execute(&fixture.bus, approval).await, receipt);
    let granted = fixture.status().await;
    let expiry = granted["grant"]["expires_at"].as_i64().unwrap();
    fixture.clock.store(expiry - 1, Ordering::SeqCst);
    assert_eq!(fixture.status().await["status"], "active");
    fixture.clock.store(expiry, Ordering::SeqCst);
    assert_eq!(fixture.status().await["status"], "expired");
    assert_eq!(fixture.status().await["grant"], granted["grant"]);
}

#[tokio::test]
async fn calendar_grants_clamp_month_ends_and_resolve_dst_without_ninety_day_arithmetic() {
    for (start, zone, expected) in [
        ("2023-08-31T10:05:07Z", "UTC", "2023-11-30T10:05:07Z"),
        ("2023-11-30T10:05:07Z", "UTC", "2024-02-29T10:05:07Z"),
        ("2024-12-31T10:05:07Z", "UTC", "2025-03-31T10:05:07Z"),
        (
            "2023-12-31T01:30:17Z",
            "Europe/Paris",
            "2024-03-31T01:00:00Z",
        ),
        (
            "2024-08-03T05:30:00Z",
            "America/New_York",
            "2024-11-03T05:30:00Z",
        ),
        (
            "2024-01-15T17:00:00Z",
            "America/New_York",
            "2024-04-15T16:00:00Z",
        ),
    ] {
        let fixture = Fixture::new(start, zone).await;
        let proposed = fixture.propose("calendar", false, false).await;
        fixture
            .delivered(&proposed, "calendar-summary", "sent")
            .await;
        execute(
            &fixture.bus,
            Fixture::reply("calendar-reply", None, "setuju"),
        )
        .await;
        let status = fixture.status().await;
        assert_eq!(
            status["grant"]["starts_at"],
            timestamp(start),
            "{zone}/{start}"
        );
        assert_eq!(
            status["grant"]["expires_at"],
            timestamp(expected),
            "{zone}/{start}"
        );
    }
}

#[tokio::test]
async fn replacements_old_deliveries_and_unknown_sends_cannot_approve_the_newest_proposal() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let first = fixture.propose("first", false, false).await;
    fixture.delivered(&first, "old", "sent").await;
    let mut request = first["request"].clone();
    request["action"] = json!("propose");
    request["request_id"] = json!("blocked");
    rejected(&fixture.bus, request, "permission_proposal_pending").await;
    let second = fixture.propose("second", false, true).await;
    fixture.delivered(&second, "unknown", "unknown").await;
    let stale = execute(
        &fixture.bus,
        Fixture::reply("old-reply", Some("old"), "setuju"),
    )
    .await;
    assert_eq!(stale["outcome"], "stale");
    let unknown = execute(
        &fixture.bus,
        Fixture::reply("unknown-reply", None, "setuju"),
    )
    .await;
    assert_eq!(unknown["outcome"], "ambiguous");
    fixture.delivered(&second, "new", "sent").await;
    let unquoted = execute(&fixture.bus, Fixture::reply("unquoted", None, "setuju")).await;
    assert_eq!(unquoted["outcome"], "ambiguous");
    assert_eq!(fixture.status().await["status"], "not_granted");
    let accepted = execute(
        &fixture.bus,
        Fixture::reply("right-reply", Some("new"), "setuju"),
    )
    .await;
    assert_eq!(accepted["outcome"], "accepted");
    let mut changed = Fixture::reply("right-reply", Some("new"), "tidak");
    rejected(&fixture.bus, changed.clone(), "operation_conflict").await;
    changed["message_id"] = json!("late-message");
    assert_eq!(execute(&fixture.bus, changed).await["outcome"], "stale");
}

#[tokio::test]
async fn foreign_group_account_and_non_decision_text_never_create_a_grant() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("one", false, false).await;
    fixture.delivered(&proposal, "summary", "sent").await;
    let mut foreign = Fixture::reply("message", Some("summary"), "setuju");
    foreign["sender"] = json!("someone-else");
    rejected(&fixture.bus, foreign, "permission_owner_required").await;
    let mut group = Fixture::reply("message", Some("summary"), "setuju");
    group["route"]["private"] = json!(false);
    rejected(&fixture.bus, group, "permission_private_route_required").await;
    let mut account = Fixture::reply("message", Some("summary"), "setuju");
    account["route"]["account"] = json!("another");
    rejected(&fixture.bus, account, "permission_proposal_not_found").await;
    for text in [
        "tidak setuju",
        "> setuju",
        "setuju nanti",
        "/approve fake allow-always",
        "",
    ] {
        rejected(
            &fixture.bus,
            Fixture::reply("message", Some("summary"), text),
            "permission_decision_unrecognized",
        )
        .await;
    }
    assert_eq!(fixture.status().await["status"], "not_granted");
    assert_eq!(
        execute(
            &fixture.bus,
            Fixture::reply("message", Some("summary"), "tidak")
        )
        .await["outcome"],
        "denied"
    );
}

#[tokio::test]
async fn renewal_is_immutable_and_revoke_or_principal_change_cannot_revive_the_old_grant() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("first", false, false).await;
    fixture.delivered(&proposal, "first", "sent").await;
    execute(&fixture.bus, Fixture::reply("first-reply", None, "setuju")).await;
    let first = fixture.status().await["grant"].clone();
    fixture
        .clock
        .store(timestamp("2024-02-01T00:00:00Z"), Ordering::SeqCst);
    let renewal = fixture.propose("renew", true, false).await;
    fixture.delivered(&renewal, "renew", "sent").await;
    execute(
        &fixture.bus,
        Fixture::reply("renew-reply", Some("renew"), "setuju"),
    )
    .await;
    let second = fixture.status().await["grant"].clone();
    assert_ne!(first["grant_id"], second["grant_id"]);
    assert_eq!(second["renewed_from"], first["grant_id"]);
    assert_eq!(second["expires_at"], timestamp("2024-05-01T00:00:00Z"));
    execute(
        &fixture.bus,
        json!({"action":"revoke","resource_id":fixture.resource["resource_id"]}),
    )
    .await;
    assert_eq!(fixture.status().await["status"], "revoked");
    assert_eq!(
        execute(&fixture.bus, Fixture::reply("first-reply", None, "setuju")).await["outcome"],
        "accepted"
    );
    assert_eq!(fixture.status().await["status"], "revoked");
    rejected(&fixture.bus,json!({"action":"propose","request_id":"bad-renew","resource_id":fixture.resource["resource_id"],"route":Fixture::route(),"scope":{"tabs":{"kind":"all"},"actions":["read","literal_write"]},"renew":true}),"permission_renewal_scope_mismatch").await;
    let rebound=execute(&fixture.bus,json!({"action":"register","resource":{"physical_id":"sheet","principal":"replacement-principal","alias":"money","display_name":"Renamed"}})).await;
    assert_eq!(rebound["resource_id"], fixture.resource["resource_id"]);
    assert_eq!(fixture.status().await["status"], "revoked");
}

#[tokio::test]
async fn concurrent_duplicate_replies_share_one_receipt_and_clock_regression_fails_closed() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("one", false, false).await;
    fixture.delivered(&proposal, "summary", "sent").await;
    let message = Fixture::reply("same-message", None, "setuju");
    let (first, second) = tokio::join!(
        execute(&fixture.bus, message.clone()),
        execute(&fixture.bus, message)
    );
    assert_eq!(first, second);
    assert_eq!(first["outcome"], "accepted");
    let grant = fixture.status().await["grant"].clone();
    fixture
        .clock
        .store(timestamp("2023-12-31T23:59:59Z"), Ordering::SeqCst);
    rejected(
        &fixture.bus,
        json!({"action":"inspect","resource_id":fixture.resource["resource_id"]}),
        "permission_clock_regressed",
    )
    .await;
    fixture
        .clock
        .store(timestamp("2024-01-01T00:00:00Z"), Ordering::SeqCst);
    assert_eq!(fixture.status().await["grant"], grant);
    assert_eq!(
        fixture.bus.execute(Command::List).await.unwrap_err().1,
        "permission_profile"
    );
}

#[tokio::test]
async fn restart_with_another_configured_timezone_keeps_the_original_grant_dates() {
    let fixture = Fixture::new("2024-08-31T10:00:00Z", "Asia/Makassar").await;
    let proposal = fixture.propose("one", false, false).await;
    fixture.delivered(&proposal, "summary", "sent").await;
    execute(&fixture.bus, Fixture::reply("message", None, "setuju")).await;
    let original = fixture.status().await["grant"].clone();
    let Fixture {
        directory,
        bus,
        clock,
        resource,
    } = fixture;
    drop(bus);
    let journal = Journal::open_permission_bound(directory.path(), &binding())
        .await
        .unwrap();
    let source = clock.clone();
    let authority = PermissionAuthority::new(journal.permission_ledger(binding()).unwrap(), "UTC")
        .unwrap()
        .with_clock(move || source.load(Ordering::SeqCst));
    drop(journal);
    let bus = CommandBus::new_permissions(authority);
    let status = execute(
        &bus,
        json!({"action":"inspect","resource_id":resource["resource_id"]}),
    )
    .await;
    assert_eq!(status["grant"], original);
    let mut illegal = json!({"action":"propose","request_id":"fake-time","resource_id":resource["resource_id"],"route":Fixture::route(),"scope":{"tabs":{"kind":"all"},"actions":["read"]}});
    illegal["timezone"] = json!("America/New_York");
    assert!(serde_json::from_value::<PermissionCommand>(illegal).is_err());
}

#[tokio::test]
async fn changing_alias_or_mapping_does_not_move_a_grant_to_a_new_physical_file() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("one", false, false).await;
    fixture.delivered(&proposal, "summary", "sent").await;
    execute(&fixture.bus, Fixture::reply("message", None, "setuju")).await;
    let original = fixture.status().await["grant"].clone();
    let renamed=execute(&fixture.bus,json!({"action":"register","resource":{"physical_id":"sheet","principal":"service","alias":"old-money","display_name":"New title"}})).await;
    assert_eq!(renamed["resource_id"], fixture.resource["resource_id"]);
    assert_eq!(fixture.status().await["grant"], original);
    let different=execute(&fixture.bus,json!({"action":"register","resource":{"physical_id":"different-sheet","principal":"service","alias":"money","display_name":"Money"}})).await;
    assert_ne!(different["resource_id"], fixture.resource["resource_id"]);
    let status = execute(
        &fixture.bus,
        json!({"action":"inspect","resource_id":different["resource_id"]}),
    )
    .await;
    assert_eq!(status["status"], "not_granted");
    assert!(status["grant"].is_null());
}

#[tokio::test]
async fn an_audit_write_failure_rolls_back_grant_head_receipt_and_proposal_together() {
    use sqlx::{Connection, Executor};
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("one", false, false).await;
    fixture.delivered(&proposal, "summary", "sent").await;
    let mut connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new()
            .filename(fixture.directory.path().join("secretary.sqlite3")),
    )
    .await
    .unwrap();
    connection.execute("CREATE TRIGGER reject_permission_audit BEFORE INSERT ON audit WHEN NEW.event='permission_decision_recorded' BEGIN SELECT RAISE(ABORT,'synthetic'); END").await.unwrap();
    let reply = Fixture::reply("message", None, "setuju");
    rejected(&fixture.bus, reply.clone(), "journal_unavailable").await;
    assert_eq!(fixture.status().await["status"], "not_granted");
    connection
        .execute("DROP TRIGGER reject_permission_audit")
        .await
        .unwrap();
    let receipt = execute(&fixture.bus, reply).await;
    assert_eq!(receipt["outcome"], "accepted");
    assert_eq!(
        fixture.status().await["grant"]["source_receipt_id"],
        receipt["receipt_id"]
    );
}

#[tokio::test]
async fn adopted_journal_preserves_applied_probe_and_read_usage_and_denies_legacy_execution() {
    use secretary_core::{
        domain::operation::{OperationState, Outcome},
        journal::Preview,
    };
    use sqlx::{Connection, Executor, Row};
    let directory = tempfile::tempdir().unwrap();
    let journal = Journal::open(directory.path()).await.unwrap();
    let preview:Preview=serde_json::from_value(json!({"resource_kind":"sheets_grid","operation_id":"existing-write-test","actor":"owner","spreadsheet":"registered","view":"transactions","action":"update","record_id":"physical-0","fields":{"range":"G1000:G1000","values":[["SYNTHETIC_EXISTING_MARKER"]]},"before":[[null]],"after":[[{"stringValue":"SYNTHETIC_EXISTING_MARKER"}]],"mapping_version":"old-map","source_revision":"old-revision","expires_at":chrono::Utc::now().timestamp()+300,"preview_digest":""})).unwrap();
    let preview = journal.create(preview).await.unwrap();
    journal
        .approve(&preview.operation_id, &preview.preview_digest, "approve")
        .await
        .unwrap();
    journal.begin_apply(&preview.operation_id).await.unwrap();
    journal
        .finish(&preview.operation_id, Outcome::Applied)
        .await
        .unwrap();
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(directory.path().join("secretary.sqlite3"));
    let mut connection = sqlx::SqliteConnection::connect_with(&options)
        .await
        .unwrap();
    for statement in [
        "CREATE TABLE setup_binding(singleton INTEGER PRIMARY KEY,owner TEXT,agent TEXT)",
        "INSERT INTO setup_binding VALUES(1,'owner','agent')",
        "CREATE TABLE readonly_runtime_binding(singleton INTEGER PRIMARY KEY,owner TEXT,generation TEXT)",
        "INSERT INTO readonly_runtime_binding VALUES(1,'owner','deployment')",
        "CREATE TABLE read_budget_scopes(scope TEXT PRIMARY KEY,policy TEXT NOT NULL)",
        "CREATE TABLE read_tasks(id TEXT PRIMARY KEY,scope TEXT NOT NULL,active INTEGER NOT NULL,limits TEXT NOT NULL,calls INTEGER NOT NULL,rows INTEGER NOT NULL,characters INTEGER NOT NULL,bytes INTEGER NOT NULL,notice INTEGER NOT NULL)",
    ] {connection.execute(statement).await.unwrap();}
    let scope = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&json!(["owner", "deployment"])).unwrap())
    );
    sqlx::query("INSERT INTO read_budget_scopes VALUES(?,'existing-policy-hash')")
        .bind(&scope)
        .execute(&mut connection)
        .await
        .unwrap();
    sqlx::query("INSERT INTO read_tasks VALUES('existing-read-task',?,1,'{}',7,19,23,1024,1)")
        .bind(scope)
        .execute(&mut connection)
        .await
        .unwrap();
    drop(connection);
    drop(journal);
    let journal = Journal::open_permission_bound(directory.path(), &binding())
        .await
        .unwrap();
    let restored = journal.get(&preview.operation_id).await.unwrap();
    assert_eq!(restored.state, OperationState::Applied);
    assert_eq!(
        serde_json::to_value(restored.preview).unwrap(),
        serde_json::to_value(&preview).unwrap()
    );
    assert_eq!(
        journal.create(preview.clone()).await.unwrap_err().1,
        "permission_profile_required"
    );
    assert_eq!(
        journal
            .begin_apply(&preview.operation_id)
            .await
            .unwrap_err()
            .1,
        "permission_profile_required"
    );
    let mut connection = sqlx::SqliteConnection::connect_with(&options)
        .await
        .unwrap();
    let row = sqlx::query(
        "SELECT calls,rows,characters,bytes,notice FROM read_tasks WHERE id='existing-read-task'",
    )
    .fetch_one(&mut connection)
    .await
    .unwrap();
    assert_eq!(
        (
            row.get::<i64, _>(0),
            row.get::<i64, _>(1),
            row.get::<i64, _>(2),
            row.get::<i64, _>(3),
            row.get::<i64, _>(4)
        ),
        (7, 19, 23, 1024, 1)
    );
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert_eq!(integrity, "ok");
    let backups: Vec<_> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("permission-before-v1-")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        backups[0].metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    drop(connection);
    drop(journal);
    let mut foreign = binding();
    foreign.agent = "different-agent".into();
    assert_eq!(
        Journal::open_permission_bound(directory.path(), &foreign)
            .await
            .err()
            .unwrap()
            .1,
        "permission_binding_mismatch"
    );
    assert_eq!(
        Journal::open_read_only_bound(directory.path(), "owner", "deployment")
            .await
            .err()
            .unwrap()
            .1,
        "permission_profile_required"
    );
}

#[tokio::test]
async fn stored_grant_and_delivery_corruption_fail_closed_and_partial_marker_cannot_downgrade() {
    use sqlx::{Connection, Executor};
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("one", false, false).await;
    fixture.delivered(&proposal, "summary", "sent").await;
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(fixture.directory.path().join("secretary.sqlite3"));
    let mut connection = sqlx::SqliteConnection::connect_with(&options)
        .await
        .unwrap();
    connection
        .execute(
            "UPDATE permission_deliveries SET body=json_set(body,'$.proposal_digest','corrupt')",
        )
        .await
        .unwrap();
    rejected(
        &fixture.bus,
        Fixture::reply("message", Some("summary"), "setuju"),
        "journal_unavailable",
    )
    .await;
    sqlx::query("UPDATE permission_deliveries SET body=json_set(body,'$.proposal_digest',?)")
        .bind(proposal["proposal_digest"].as_str().unwrap())
        .execute(&mut connection)
        .await
        .unwrap();
    execute(
        &fixture.bus,
        Fixture::reply("message", Some("summary"), "setuju"),
    )
    .await;
    connection
        .execute("UPDATE permission_grants SET body=json_set(body,'$.expires_at',9999999999)")
        .await
        .unwrap();
    rejected(
        &fixture.bus,
        json!({"action":"inspect","resource_id":fixture.resource["resource_id"]}),
        "journal_unavailable",
    )
    .await;
    connection
        .execute("DROP TABLE permission_runtime_binding")
        .await
        .unwrap();
    let Fixture { directory, bus, .. } = fixture;
    drop(connection);
    drop(bus);
    assert_eq!(
        Journal::open(directory.path()).await.err().unwrap().1,
        "permission_profile_required"
    );
    assert_eq!(
        Journal::open_permission_bound(directory.path(), &binding())
            .await
            .err()
            .unwrap()
            .1,
        "permission_schema_mismatch"
    );
}

#[tokio::test]
async fn metadata_corruption_and_mismatched_display_digest_never_create_consent() {
    use sqlx::Connection;
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("one", false, false).await;
    let mut delivery = json!({"action":"delivery","delivery_id":"bad-card","proposal_id":proposal["proposal_id"],"scope_digest":proposal["scope_digest"],"proposal_digest":"wrong","route":Fixture::route(),"state":"sent","message_id":"summary"});
    rejected(
        &fixture.bus,
        delivery.clone(),
        "permission_delivery_mismatch",
    )
    .await;
    delivery["proposal_digest"] = proposal["proposal_digest"].clone();
    execute(&fixture.bus, delivery).await;
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(fixture.directory.path().join("secretary.sqlite3"));
    let mut connection = sqlx::SqliteConnection::connect_with(&options)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE permission_resources SET definition=json_set(definition,'$.principal','different')",
    )
    .execute(&mut connection)
    .await
    .unwrap();
    rejected(
        &fixture.bus,
        Fixture::reply("message", Some("summary"), "setuju"),
        "journal_unavailable",
    )
    .await;
}

#[tokio::test]
async fn failed_schema_adoption_rolls_back_all_permission_tables_before_a_legacy_restart() {
    use sqlx::{Connection, Executor};
    let directory = tempfile::tempdir().unwrap();
    let journal = Journal::open(directory.path()).await.unwrap();
    drop(journal);
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(directory.path().join("secretary.sqlite3"));
    let mut connection = sqlx::SqliteConnection::connect_with(&options)
        .await
        .unwrap();
    connection.execute("CREATE TRIGGER fail_adoption BEFORE INSERT ON audit WHEN NEW.event='permission_schema_adopted' BEGIN SELECT RAISE(ABORT,'synthetic'); END").await.unwrap();
    assert_eq!(
        Journal::open_permission_bound(directory.path(), &binding())
            .await
            .err()
            .unwrap()
            .1,
        "journal_unavailable"
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name LIKE 'permission_%'",
    )
    .fetch_one(&mut connection)
    .await
    .unwrap();
    assert_eq!(count, 0);
    let journal = Journal::open(directory.path()).await.unwrap();
    drop(journal);
    connection
        .execute("DROP TRIGGER fail_adoption")
        .await
        .unwrap();
    drop(connection);
    let journal = Journal::open_permission_bound(directory.path(), &binding())
        .await
        .unwrap();
    assert_eq!(
        journal.history(None, 10, 0).await.unwrap()["operations"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[tokio::test]
async fn selected_tab_order_is_canonical_and_gid_zero_and_scope_bounds_are_preserved() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let mut request = json!({"action":"propose","request_id":"one","resource_id":fixture.resource["resource_id"],"route":Fixture::route(),"scope":{"tabs":{"kind":"selected","tabs":[{"sheet_id":7,"range":"A1:B10"},{"sheet_id":0,"range":"A1:G1100"}]},"actions":["read","literal_write"]}});
    let first = execute(&fixture.bus, request.clone()).await;
    request["scope"]["tabs"]["tabs"]
        .as_array_mut()
        .unwrap()
        .reverse();
    assert_eq!(execute(&fixture.bus, request.clone()).await, first);
    assert_eq!(first["request"]["scope"]["tabs"]["tabs"][0]["sheet_id"], 0);
    request["request_id"] = json!("invalid");
    request["scope"]["tabs"]["tabs"][1]["sheet_id"] = json!(0);
    rejected(&fixture.bus, request.clone(), "permission_invalid_input").await;
    request["scope"]["tabs"]["tabs"] = json!([]);
    rejected(&fixture.bus, request, "permission_invalid_input").await;
}

#[tokio::test]
async fn reply_queued_behind_a_writer_uses_decision_time_after_the_lock_not_arrival_time() {
    use sqlx::{Connection, Executor};
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("one", false, false).await;
    fixture.delivered(&proposal, "summary", "sent").await;
    let expiry = proposal["expires_at"].as_i64().unwrap();
    let mut connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new()
            .filename(fixture.directory.path().join("secretary.sqlite3")),
    )
    .await
    .unwrap();
    connection.execute("BEGIN IMMEDIATE").await.unwrap();
    fixture.clock.store(expiry - 1, Ordering::SeqCst);
    let bus = fixture.bus.clone();
    let mut reply =
        tokio::spawn(async move { execute(&bus, Fixture::reply("queued", None, "setuju")).await });
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(30), &mut reply)
            .await
            .is_err()
    );
    fixture.clock.store(expiry, Ordering::SeqCst);
    connection.execute("COMMIT").await.unwrap();
    let result = tokio::time::timeout(std::time::Duration::from_secs(2), reply)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result["outcome"], "expired");
    assert!(result["grant_id"].is_null());
    assert_eq!(fixture.status().await["status"], "not_granted");
}

#[tokio::test]
async fn unknown_schema_versions_and_legacy_task_attachment_are_refused() {
    use secretary_core::journal::write_tasks::JournalWriteTasks;
    use sqlx::Connection;
    let directory = tempfile::tempdir().unwrap();
    let journal = Journal::open_permission_bound(directory.path(), &binding())
        .await
        .unwrap();
    assert_eq!(
        JournalWriteTasks::open(journal.clone(), "owner", "deployment")
            .await
            .err()
            .unwrap()
            .1,
        "permission_profile_required"
    );
    let mut connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new()
            .filename(directory.path().join("secretary.sqlite3")),
    )
    .await
    .unwrap();
    sqlx::query("INSERT INTO agentic_schema_versions VALUES(2,1,'future')")
        .execute(&mut connection)
        .await
        .unwrap();
    drop(connection);
    drop(journal);
    assert_eq!(
        Journal::open_permission_bound(directory.path(), &binding())
            .await
            .err()
            .unwrap()
            .1,
        "permission_schema_mismatch"
    );
}

#[tokio::test]
async fn scope_limits_and_delivery_limit_reject_excess_without_corrupting_the_pending_proposal() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let selected = |tabs: Value, actions: Value| {
        json!({
            "action": "propose", "request_id": "bounded", "resource_id": fixture.resource["resource_id"],
            "route": Fixture::route(), "scope": {"tabs": {"kind": "selected", "tabs": tabs}, "actions": actions}
        })
    };
    for request in [
        selected(json!([{"sheet_id": 0, "range": "A1:B2"}]), json!([])),
        selected(
            json!([{"sheet_id": 0, "range": "A1:B2"}]),
            json!(["read", "create_tab"]),
        ),
        selected(
            json!([{"sheet_id": 2147483648_u32, "range": "A1:B2"}]),
            json!(["read"]),
        ),
        selected(
            json!([{"sheet_id": 0, "range": "not-a-range"}]),
            json!(["read"]),
        ),
        selected(
            json!((0..65)
                .map(|sheet_id| json!({"sheet_id": sheet_id, "range": "A1:B2"}))
                .collect::<Vec<_>>()),
            json!(["read"]),
        ),
    ] {
        rejected(&fixture.bus, request, "permission_invalid_input").await;
    }
    let proposal = execute(
        &fixture.bus,
        selected(
            json!((0..64)
                .map(|sheet_id| json!({"sheet_id": sheet_id, "range": "A1:B2"}))
                .collect::<Vec<_>>()),
            json!(["read"]),
        ),
    )
    .await;
    let delivery = |index: usize| {
        json!({
            "action": "delivery", "delivery_id": format!("delivery-{index}"), "proposal_id": proposal["proposal_id"],
            "route": Fixture::route(), "scope_digest": proposal["scope_digest"], "proposal_digest": proposal["proposal_digest"],
            "state": "sent", "message_id": format!("summary-{index}")
        })
    };
    for index in 0..16 {
        execute(&fixture.bus, delivery(index)).await;
    }
    let replay = execute(&fixture.bus, delivery(0)).await;
    assert_eq!(replay["message_id"], "summary-0");
    rejected(&fixture.bus, delivery(16), "permission_delivery_limit").await;
    let receipt = execute(
        &fixture.bus,
        Fixture::reply("owner-reply", Some("summary-15"), "setuju"),
    )
    .await;
    assert_eq!(receipt["outcome"], "accepted");
    assert_eq!(fixture.status().await["status"], "active");
}

#[tokio::test]
async fn a_changed_head_in_another_conversation_makes_the_old_proposal_stale() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let first = fixture.propose("first", false, false).await;
    fixture.delivered(&first, "first-summary", "sent").await;
    let mut other = first["request"].clone();
    other["action"] = json!("propose");
    other["request_id"] = json!("other");
    other["route"]["conversation"] = json!("other-private");
    let second = execute(&fixture.bus, other).await;
    execute(&fixture.bus, json!({
        "action": "delivery", "delivery_id": "other-delivery", "proposal_id": second["proposal_id"],
        "route": second["request"]["route"], "scope_digest": second["scope_digest"], "proposal_digest": second["proposal_digest"],
        "state": "sent", "message_id": "other-summary"
    })).await;
    let mut reply = Fixture::reply("other-reply", Some("other-summary"), "setuju");
    reply["route"] = second["request"]["route"].clone();
    let receipt = execute(&fixture.bus, reply).await;
    assert_eq!(receipt["outcome"], "accepted");
    let current = fixture.status().await["grant"].clone();
    let stale = execute(
        &fixture.bus,
        Fixture::reply("late-first", Some("first-summary"), "setuju"),
    )
    .await;
    assert_eq!(stale["outcome"], "stale");
    assert!(stale["grant_id"].is_null());
    assert_eq!(fixture.status().await["grant"], current);
}

#[tokio::test]
async fn a_late_unquoted_reply_to_a_resolved_summary_cannot_approve_a_later_proposal() {
    for decision in ["setuju", "tidak"] {
        let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
        let first = fixture.propose("first", false, false).await;
        fixture.delivered(&first, "first-summary", "sent").await;
        execute(&fixture.bus, Fixture::reply("first-reply", None, decision)).await;
        let before = fixture.status().await["grant"].clone();
        let second = fixture.propose("second", false, false).await;
        fixture.delivered(&second, "second-summary", "sent").await;
        let late = execute(
            &fixture.bus,
            Fixture::reply("delayed-unquoted", None, "setuju"),
        )
        .await;
        assert_eq!(late["outcome"], "ambiguous");
        assert!(late["grant_id"].is_null());
        assert_eq!(fixture.status().await["grant"], before);
        let current = execute(
            &fixture.bus,
            Fixture::reply("current-reply", Some("second-summary"), "setuju"),
        )
        .await;
        assert_eq!(current["outcome"], "accepted");
    }
}

#[tokio::test]
async fn indonesian_and_english_decision_labels_share_outcomes_without_changing_replay_identity() {
    for (label, outcome) in [
        ("setuju", "accepted"),
        ("allow", "accepted"),
        ("approve", "accepted"),
        ("yes", "accepted"),
        ("tidak", "denied"),
        ("deny", "denied"),
        ("reject", "denied"),
        ("no", "denied"),
    ] {
        let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
        let proposal = fixture.propose("localized", false, false).await;
        fixture.delivered(&proposal, "summary", "sent").await;
        let reply = Fixture::reply(
            "decision",
            Some("summary"),
            &format!("  {}\n", label.to_uppercase()),
        );
        let receipt = execute(&fixture.bus, reply.clone()).await;
        assert_eq!(receipt["outcome"], outcome, "{label}");
        assert_eq!(
            receipt["decision"],
            if outcome == "accepted" {
                "allow"
            } else {
                "deny"
            }
        );
        assert_eq!(execute(&fixture.bus, reply.clone()).await, receipt);
        let mut changed = reply;
        changed["text"] = json!(label);
        rejected(&fixture.bus, changed, "operation_conflict").await;
        let permission = fixture.status().await;
        assert_eq!(
            permission["status"],
            if outcome == "accepted" {
                "active"
            } else {
                "not_granted"
            }
        );
    }
}

#[tokio::test]
async fn localized_decisions_still_need_exact_text_owner_delivery_and_current_correlation() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let first = fixture.propose("first", false, false).await;
    fixture.delivered(&first, "old-summary", "sent").await;
    for text in [
        "do not allow",
        "not approved",
        "> allow",
        "allow please",
        "yes, but",
        "deny or allow",
        "denny",
        "allow\u{200b}",
        "ａｌｌｏｗ",
    ] {
        rejected(
            &fixture.bus,
            Fixture::reply("not-a-decision", Some("old-summary"), text),
            "permission_decision_unrecognized",
        )
        .await;
    }
    let second = fixture.propose("second", false, true).await;
    fixture
        .delivered(&second, "unobserved-summary", "unknown")
        .await;
    assert_eq!(
        execute(
            &fixture.bus,
            Fixture::reply("unknown-delivery", None, "yes")
        )
        .await["outcome"],
        "ambiguous"
    );
    fixture.delivered(&second, "new-summary", "sent").await;
    let mut foreign = Fixture::reply("foreign", Some("new-summary"), "approve");
    foreign["sender"] = json!("another-owner");
    rejected(&fixture.bus, foreign, "permission_owner_required").await;
    assert_eq!(
        execute(
            &fixture.bus,
            Fixture::reply("old-card", Some("old-summary"), "allow")
        )
        .await["outcome"],
        "stale"
    );
    assert_eq!(
        execute(&fixture.bus, Fixture::reply("unquoted", None, "allow")).await["outcome"],
        "ambiguous"
    );
    assert_eq!(fixture.status().await["status"], "not_granted");
    assert_eq!(
        execute(
            &fixture.bus,
            Fixture::reply("current", Some("new-summary"), "approve")
        )
        .await["outcome"],
        "accepted"
    );
}

#[tokio::test]
async fn failed_principal_rebinding_rolls_back_revocation_head_and_pending_proposal() {
    use sqlx::{Connection, Executor};
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let first = fixture.propose("first", false, false).await;
    fixture.delivered(&first, "first-summary", "sent").await;
    execute(
        &fixture.bus,
        Fixture::reply("first-reply", Some("first-summary"), "allow"),
    )
    .await;
    let original = fixture.status().await;
    let pending = fixture.propose("renewal", true, false).await;
    fixture.delivered(&pending, "renewal-summary", "sent").await;
    let mut connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new()
            .filename(fixture.directory.path().join("secretary.sqlite3")),
    )
    .await
    .unwrap();
    connection.execute("CREATE TRIGGER fail_registration BEFORE INSERT ON audit WHEN NEW.event='permission_resource_registered' BEGIN SELECT RAISE(ABORT,'synthetic'); END").await.unwrap();
    let registration = json!({"action":"register","resource":{"physical_id":"sheet","principal":"changed-service","alias":"money","display_name":"Money"}});
    rejected(&fixture.bus, registration, "journal_unavailable").await;
    assert_eq!(fixture.status().await, original);
    connection
        .execute("DROP TRIGGER fail_registration")
        .await
        .unwrap();
    let renewed = execute(
        &fixture.bus,
        Fixture::reply("renewal-reply", Some("renewal-summary"), "allow"),
    )
    .await;
    assert_eq!(renewed["outcome"], "accepted");
    assert_eq!(
        fixture.status().await["grant"]["renewed_from"],
        original["grant"]["grant_id"]
    );
}

#[tokio::test]
async fn concurrent_principal_rebinding_and_owner_reply_never_leave_old_principal_authority_active()
{
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("first", false, false).await;
    fixture.delivered(&proposal, "summary", "sent").await;
    let registration = json!({"action":"register","resource":{"physical_id":"sheet","principal":"changed-service","alias":"money","display_name":"Money"}});
    let (rebound, receipt) = tokio::join!(
        execute(&fixture.bus, registration),
        execute(
            &fixture.bus,
            Fixture::reply("concurrent-reply", Some("summary"), "allow")
        )
    );
    assert_eq!(rebound["resource_id"], fixture.resource["resource_id"]);
    assert_eq!(rebound["epoch"], 1);
    assert!(matches!(
        receipt["outcome"].as_str(),
        Some("accepted" | "stale")
    ));
    let current = fixture.status().await;
    assert_eq!(current["status"], "revoked");
    assert_eq!(
        current["resource"]["definition"]["principal"],
        "changed-service"
    );
    assert!(current["grant"].is_null());
}

#[tokio::test]
async fn an_abandoned_permission_transaction_retains_journal_ownership_and_rolls_back() {
    use secretary_core::application::permissions::{PermissionLedger, PermissionUpdate};
    let directory = tempfile::tempdir().unwrap();
    let journal = Journal::open_permission_bound(directory.path(), &binding())
        .await
        .unwrap();
    let ledger = journal.permission_ledger(binding()).unwrap();
    let bus = CommandBus::new_permissions(
        PermissionAuthority::new(journal.permission_ledger(binding()).unwrap(), "UTC").unwrap(),
    );
    let resource = execute(
        &bus,
        json!({"action":"register","resource":{
            "physical_id":"sheet","principal":"service","alias":"money","display_name":"Money"
        }}),
    )
    .await;
    let mut transaction = ledger.begin().await.unwrap();
    let now = transaction.last_observed_at();
    drop(bus);
    drop(journal);
    drop(ledger);
    assert_eq!(
        Journal::open(directory.path()).await.err().unwrap().1,
        "journal_unavailable"
    );
    transaction
        .persist(
            PermissionUpdate::Revoked {
                resource_id: resource["resource_id"].as_str().unwrap(),
                epoch: 1,
            },
            now,
        )
        .await
        .unwrap();
    drop(transaction);
    let journal = Journal::open_permission_bound(directory.path(), &binding())
        .await
        .unwrap();
    let bus = CommandBus::new_permissions(
        PermissionAuthority::new(journal.permission_ledger(binding()).unwrap(), "UTC").unwrap(),
    );
    let restored = execute(
        &bus,
        json!({"action":"inspect","resource_id":resource["resource_id"]}),
    )
    .await;
    assert_eq!(restored["resource"], resource);
    assert_eq!(restored["status"], "not_granted");
    assert!(restored["grant"].is_null());
}

#[tokio::test]
async fn proposal_inspection_preserves_delivery_evidence_and_never_renews_or_decides() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("inspectable", false, false).await;
    let status = json!({"action":"inspect_proposal","proposal_id":proposal["proposal_id"]});
    let before = execute(&fixture.bus, status.clone()).await;
    assert_eq!(before["proposal"], proposal);
    assert_eq!(before["state"], "pending");
    assert_eq!(before["deliveries"], json!([]));
    fixture.delivered(&proposal, "prepared", "unknown").await;
    fixture.delivered(&proposal, "summary", "sent").await;
    let delivered = execute(&fixture.bus, status.clone()).await;
    assert_eq!(delivered["proposal"], proposal);
    assert_eq!(delivered["deliveries"].as_array().unwrap().len(), 2);
    assert_eq!(fixture.status().await["status"], "not_granted");
    execute(
        &fixture.bus,
        Fixture::reply("owner-reply", Some("summary"), "allow"),
    )
    .await;
    let accepted = execute(&fixture.bus, status).await;
    assert_eq!(accepted["state"], "accepted");
    assert_eq!(accepted["proposal"], proposal);
    assert_eq!(accepted["deliveries"], delivered["deliveries"]);
}

#[tokio::test]
async fn only_one_delivery_preparation_is_claimed_and_it_is_not_sent_evidence() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposal = fixture.propose("prepared-once", false, false).await;
    let prepare = json!({"action":"prepare_delivery","proposal_id":proposal["proposal_id"]});
    let (one, two) = tokio::join!(
        execute(&fixture.bus, prepare.clone()),
        execute(&fixture.bus, prepare.clone())
    );
    let mut claims = vec![
        one["claimed"].as_bool().unwrap(),
        two["claimed"].as_bool().unwrap(),
    ];
    claims.sort();
    assert_eq!(claims, vec![false, true]);
    let status = execute(
        &fixture.bus,
        json!({"action":"inspect_proposal","proposal_id":proposal["proposal_id"]}),
    )
    .await;
    assert_eq!(status["deliveries"].as_array().unwrap().len(), 1);
    assert_eq!(status["deliveries"][0]["state"], "unknown");
    assert!(status["deliveries"][0]["message_id"].is_null());
    let no_send = execute(&fixture.bus, Fixture::reply("unobserved", None, "allow")).await;
    assert_eq!(no_send["outcome"], "ambiguous");
    assert_eq!(fixture.status().await["status"], "not_granted");
    let Fixture {
        directory,
        bus,
        clock,
        ..
    } = fixture;
    drop(bus);
    let journal = Journal::open_permission_bound(directory.path(), &binding())
        .await
        .unwrap();
    let authority = PermissionAuthority::new(journal.permission_ledger(binding()).unwrap(), "UTC")
        .unwrap()
        .with_clock(move || clock.load(Ordering::SeqCst));
    let bus = CommandBus::new_permissions(authority);
    assert_eq!(execute(&bus, prepare).await, json!({"claimed":false}));
}

#[tokio::test]
async fn expired_delivery_preparation_does_not_claim_or_send() {
    let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
    let proposed = fixture.propose("expires", false, false).await;
    fixture
        .clock
        .store(proposed["expires_at"].as_i64().unwrap(), Ordering::SeqCst);
    rejected(
        &fixture.bus,
        json!({"action":"prepare_delivery","proposal_id":proposed["proposal_id"]}),
        "permission_proposal_expired",
    )
    .await;
    let status = execute(
        &fixture.bus,
        json!({"action":"inspect_proposal","proposal_id":proposed["proposal_id"]}),
    )
    .await;
    assert_eq!(status["deliveries"], json!([]));
    assert_eq!(fixture.status().await["status"], "not_granted");
}

#[tokio::test]
async fn stored_delivery_columns_and_body_must_agree_before_permission_processing() {
    use sqlx::{Connection, Executor};
    let cases = [
        ("UPDATE permission_deliveries SET state='unknown'", false),
        ("UPDATE permission_deliveries SET delivery_id='different-id'", true),
        ("UPDATE permission_deliveries SET conversation_key='different-route'", true),
        ("UPDATE permission_deliveries SET message_id='different-summary'", true),
        ("UPDATE permission_deliveries SET delivery_id='',body=json_set(body,'$.delivery_id','')", true),
    ];
    for (corrupt, check_reply) in cases {
        let fixture = Fixture::new("2024-01-01T00:00:00Z", "UTC").await;
        let proposed = fixture.propose("delivery-integrity", false, false).await;
        fixture.delivered(&proposed, "summary", "sent").await;
        let mut connection = sqlx::SqliteConnection::connect_with(
            &sqlx::sqlite::SqliteConnectOptions::new()
                .filename(fixture.directory.path().join("secretary.sqlite3")),
        )
        .await
        .unwrap();
        let (original_route, original_body): (String, String) = sqlx::query_as(
            "SELECT conversation_key,body FROM permission_deliveries WHERE delivery_id='delivery-summary'",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        connection.execute(corrupt).await.unwrap();
        for action in ["inspect_proposal", "prepare_delivery"] {
            rejected(
                &fixture.bus,
                json!({"action":action,"proposal_id":proposed["proposal_id"]}),
                "journal_unavailable",
            )
            .await;
        }
        if check_reply {
            rejected(
                &fixture.bus,
                Fixture::reply("owner-reply", None, "allow"),
                "journal_unavailable",
            )
            .await;
        }
        assert_eq!(fixture.status().await["status"], "not_granted");
        sqlx::query("UPDATE permission_deliveries SET delivery_id='delivery-summary',conversation_key=?,message_id='summary',state='sent',body=?")
            .bind(original_route)
            .bind(original_body)
            .execute(&mut connection)
            .await
            .unwrap();
        let accepted = execute(&fixture.bus, Fixture::reply("owner-reply", None, "allow")).await;
        assert_eq!(accepted["outcome"], "accepted");
    }
}

#[path = "permissions/job_isolation.rs"]
mod job_isolation;
