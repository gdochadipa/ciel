//! Configuration effects use the real journal and private fixed-target publisher.
use secretary_core::{
    application::{
        bus::CommandBus,
        commands::Command,
        ports::{RegistrySetupPort, RegistrySetupSnapshot, RegistrySetupWrite},
        setup::{RegistrySetup, SetupCommand, SetupDecision},
    },
    domain::registry::Registry,
    infrastructure::{journal::Journal, setup_registry::SetupRegistry},
    CoreError,
};
use serde_json::{json, Value};
use std::{
    os::unix::fs::{symlink, PermissionsExt},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

struct Target {
    real: SetupRegistry,
    sends: AtomicUsize,
    uncertain: bool,
}
impl RegistrySetupPort for Target {
    fn snapshot(&self) -> Result<RegistrySetupSnapshot, CoreError> {
        self.real.snapshot()
    }
    fn observe(&self) -> Result<RegistrySetupSnapshot, CoreError> {
        self.real.observe()
    }
    fn publish(&self, revision: &str, registry: &Registry) -> RegistrySetupWrite {
        self.sends.fetch_add(1, Ordering::SeqCst);
        let outcome = self.real.publish(revision, registry);
        if self.uncertain && outcome == RegistrySetupWrite::Applied {
            RegistrySetupWrite::Uncertain
        } else {
            outcome
        }
    }
}
struct Fixture {
    dir: tempfile::TempDir,
    setup: RegistrySetup,
    journal: Journal,
    target: Arc<Target>,
}
impl Fixture {
    async fn new(uncertain: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let target = Arc::new(Target {
            real: SetupRegistry::open(&path).unwrap(),
            sends: AtomicUsize::new(0),
            uncertain,
        });
        let journal = Journal::open_setup_bound(&path, "owner", "agent")
            .await
            .unwrap();
        let setup = RegistrySetup::new(
            "owner".into(),
            "agent".into(),
            id(),
            Arc::new(journal.clone()),
            target.clone(),
        )
        .unwrap();
        Self {
            dir,
            setup,
            journal,
            target,
        }
    }
    async fn preview(&self, op: &str) -> Value {
        self.setup
            .execute(SetupCommand::Preview {
                operation_id: op.into(),
                selection: serde_json::from_value(
                    json!({"resources":[{"kind":"document","alias":"notes","id":"fixture_doc"}]}),
                )
                .unwrap(),
            })
            .await
            .unwrap()
    }
    async fn approve(&self, op: &str, digest: &str) {
        let result = self
            .setup
            .execute(SetupCommand::Decide {
                operation_id: op.into(),
                preview_digest: digest.into(),
                decision: SetupDecision::Approve,
            })
            .await
            .unwrap();
        assert_eq!(result["state"], "approved");
    }
    async fn apply(&self, op: &str) -> Result<Value, CoreError> {
        self.setup
            .execute(SetupCommand::Apply {
                operation_id: op.into(),
            })
            .await
    }
    async fn trigger(&self, state: &str) {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(self.dir.path().join("secretary.sqlite3")),
            )
            .await
            .unwrap();
        sqlx::query(&format!("CREATE TRIGGER fail_setup BEFORE UPDATE ON operations WHEN NEW.state='{state}' BEGIN SELECT RAISE(ABORT,'fixture'); END")).execute(&pool).await.unwrap();
        pool.close().await;
    }
}
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[tokio::test]
async fn owner_preview_approval_and_replay_publish_once() {
    let f = Fixture::new(false).await;
    let op = id();
    let p = f.preview(&op).await;
    assert_eq!(p["state"], "previewed");
    assert_eq!(p["before"], Value::Null);
    assert_eq!(p["after"]["documents"][0]["writable"], false);
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 0);
    assert_eq!(f.apply(&op).await.unwrap_err().1, "setup_approval_required");
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    assert_eq!(f.apply(&op).await.unwrap()["state"], "applied");
    assert_eq!(f.apply(&op).await.unwrap()["state"], "applied");
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.target.snapshot().unwrap().registry.unwrap().documents[0].id,
        "fixture_doc"
    );
    assert_eq!(f.preview(&op).await, f.apply(&op).await.unwrap());
}

#[tokio::test]
async fn rejection_digest_and_changed_request_cannot_grant_authority() {
    let f = Fixture::new(false).await;
    let op = id();
    let p = f.preview(&op).await;
    let wrong = f
        .setup
        .execute(SetupCommand::Decide {
            operation_id: op.clone(),
            preview_digest: "wrong".into(),
            decision: SetupDecision::Approve,
        })
        .await
        .unwrap_err();
    assert_eq!(wrong.1, "operation_conflict");
    let changed = f
        .setup
        .execute(SetupCommand::Preview {
            operation_id: op.clone(),
            selection: serde_json::from_value(
                json!({"resources":[{"kind":"document","alias":"other","id":"other"}]}),
            )
            .unwrap(),
        })
        .await
        .unwrap_err();
    assert_eq!(changed.1, "operation_conflict");
    let denied = f
        .setup
        .execute(SetupCommand::Decide {
            operation_id: op.clone(),
            preview_digest: p["preview_digest"].as_str().unwrap().into(),
            decision: SetupDecision::Reject,
        })
        .await
        .unwrap();
    assert_eq!(denied["state"], "rejected");
    assert_eq!(f.apply(&op).await.unwrap_err().1, "setup_approval_required");
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn changed_before_image_conflicts_without_overwriting() {
    let f = Fixture::new(false).await;
    let op = id();
    let p = f.preview(&op).await;
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    let bytes = br#"{"version":"operator-change","spreadsheets":[],"documents":[]}"#;
    std::fs::write(f.dir.path().join("registry.json"), bytes).unwrap();
    std::fs::set_permissions(
        f.dir.path().join("registry.json"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert_eq!(f.apply(&op).await.unwrap()["state"], "conflict");
    assert_eq!(
        std::fs::read(f.dir.path().join("registry.json")).unwrap(),
        bytes
    );
}

#[tokio::test]
async fn uncertain_outcome_requires_observation_and_never_resends() {
    let f = Fixture::new(true).await;
    let op = id();
    let p = f.preview(&op).await;
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    assert_eq!(f.apply(&op).await.unwrap()["state"], "uncertain");
    assert_eq!(f.apply(&op).await.unwrap_err().1, "setup_approval_required");
    let next = f
        .setup
        .execute(SetupCommand::Preview {
            operation_id: id(),
            selection: serde_json::from_value(
                json!({"resources":[{"kind":"document","alias":"next","id":"next"}]}),
            )
            .unwrap(),
        })
        .await
        .unwrap_err();
    assert_eq!(next.1, "setup_reconciliation_required");
    let result = f
        .setup
        .execute(SetupCommand::Status {
            operation_id: Some(op.clone()),
        })
        .await
        .unwrap();
    assert_eq!(result["state"], "applied");
    assert_eq!(f.apply(&op).await.unwrap()["state"], "applied");
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn journal_failure_before_dispatch_sends_nothing() {
    let f = Fixture::new(false).await;
    let op = id();
    let p = f.preview(&op).await;
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    f.trigger("applying").await;
    assert_eq!(f.apply(&op).await.unwrap_err().1, "journal_unavailable");
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 0);
    assert!(!f.dir.path().join("registry.json").exists());
}

#[tokio::test]
async fn lost_completion_is_unknown_and_old_generation_cannot_dispatch() {
    let f = Fixture::new(false).await;
    let op = id();
    let p = f.preview(&op).await;
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    f.trigger("applied").await;
    assert_eq!(f.apply(&op).await.unwrap_err().1, "setup_outcome_unknown");
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 1);
    assert_eq!(f.journal.get(&op).await.unwrap().state.as_str(), "applying");
    let restarted = RegistrySetup::new(
        "owner".into(),
        "agent".into(),
        id(),
        Arc::new(f.journal.clone()),
        f.target.clone(),
    )
    .unwrap();
    assert_eq!(
        restarted
            .execute(SetupCommand::Apply { operation_id: op })
            .await
            .unwrap_err()
            .1,
        "setup_new_preview_required"
    );
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn setup_bus_rejects_business_commands_and_binding_rejects_other_agent() {
    let f = Fixture::new(false).await;
    let path = f.dir.path().canonicalize().unwrap();
    let bus = CommandBus::new_setup(f.setup);
    assert_eq!(
        bus.execute(Command::List).await.unwrap_err().1,
        "setup_profile"
    );
    assert_eq!(
        bus.execute(Command::Setup(SetupCommand::Status { operation_id: None }))
            .await
            .unwrap()["provider_access"],
        false
    );
    drop(bus);
    drop(f.journal);
    assert_eq!(
        Journal::open_setup_bound(&path, "owner", "other")
            .await
            .err()
            .unwrap()
            .1,
        "setup_state_binding"
    );
    assert_eq!(
        Journal::open(&path).await.err().unwrap().1,
        "setup_state_requires_setup_profile"
    );
}

#[test]
fn fixed_publisher_rejects_links_modes_and_duplicate_keys() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let target = SetupRegistry::open(&path).unwrap();
    let file = path.join("registry.json");
    symlink("/etc/passwd", &file).unwrap();
    assert_eq!(
        target.snapshot().err().unwrap().1,
        "setup_registry_unavailable"
    );
    std::fs::remove_file(&file).unwrap();
    std::fs::write(
        &file,
        br#"{"version":"v1","version":"v2","spreadsheets":[],"documents":[]}"#,
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        target.snapshot().err().unwrap().1,
        "setup_registry_unavailable"
    );
    std::fs::write(
        &file,
        br#"{"version":"v1","spreadsheets":[],"documents":[]}"#,
    )
    .unwrap();
    std::fs::hard_link(&file, path.join("alias")).unwrap();
    assert!(target.snapshot().is_err());
    std::fs::remove_file(path.join("alias")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(target.snapshot().is_err());
}

#[tokio::test]
async fn private_http_protocol_drives_the_real_journal_without_source_routes() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use secretary_core::{infrastructure::setup_protocol::SetupProtocol, presentation::setup_http};
    use std::os::unix::fs::MetadataExt;
    use tower::ServiceExt;
    let f = Fixture::new(false).await;
    let key = "1".repeat(64);
    let generation = id();
    let protocol =
        SetupProtocol::new(&key, generation.clone(), "owner".into(), "agent".into()).unwrap();
    let app = setup_http::router(CommandBus::new_setup(f.setup), protocol);
    let challenge = app
        .clone()
        .oneshot(
            Request::get("/v1/setup/challenge")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let hello: Value =
        serde_json::from_slice(&to_bytes(challenge.into_body(), 32768).await.unwrap()).unwrap();
    assert_eq!(hello["generation"], generation);
    assert_eq!(
        hello["proof"],
        hmac(
            &key,
            &[
                b"ciel.setup.server.v1\0",
                generation.as_bytes(),
                b"\0owner\0agent"
            ]
        )
    );
    let unauthorized = app
        .clone()
        .oneshot(Request::post("/v1/setup").body(Body::from("{}")).unwrap())
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    for path in [
        "/v1/sheets/list",
        "/v1/write-tasks/native",
        "/v1/operations/anything/approval",
    ] {
        let response = app
            .clone()
            .oneshot(Request::post(path).body(Body::from("{}")).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    let op = id();
    let preview=http_command(&app,&key,&generation,json!({"action":"preview","operation_id":op,"selection":{"resources":[{"kind":"document","alias":"notes","id":"fixture_doc"}]}})).await;
    assert_eq!(preview["data"]["state"], "previewed");
    let unapproved = http_command(
        &app,
        &key,
        &generation,
        json!({"action":"apply","operation_id":op}),
    )
    .await;
    assert_eq!(unapproved["error"]["code"], "setup_approval_required");
    assert!(!f.dir.path().join("registry.json").exists());
    let approved=http_command(&app,&key,&generation,json!({"action":"decide","operation_id":op,"preview_digest":preview["data"]["preview_digest"],"decision":"approve"})).await;
    assert_eq!(approved["data"]["state"], "approved");
    let applied = http_command(
        &app,
        &key,
        &generation,
        json!({"action":"apply","operation_id":op}),
    )
    .await;
    assert_eq!(applied["data"]["state"], "applied");
    let inode = std::fs::metadata(f.dir.path().join("registry.json"))
        .unwrap()
        .ino();
    let replay = http_command(
        &app,
        &key,
        &generation,
        json!({"action":"apply","operation_id":op}),
    )
    .await;
    assert_eq!(replay, applied);
    assert_eq!(
        std::fs::metadata(f.dir.path().join("registry.json"))
            .unwrap()
            .ino(),
        inode
    );
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 1);
}
fn hmac(key: &str, parts: &[&[u8]]) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key.as_bytes());
    let mut context = ring::hmac::Context::with_key(&key);
    for part in parts {
        context.update(part);
    }
    context
        .sign()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
async fn http_command(app: &axum::Router, key: &str, generation: &str, command: Value) -> Value {
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;
    let nonce = id();
    let bytes = serde_json::to_vec(
        &json!({"generation":generation,"nonce":nonce,"agent_id":"agent","command":command}),
    )
    .unwrap();
    let proof = hmac(key, &[b"ciel.setup.request.v1\0", &bytes]);
    let response = app
        .clone()
        .oneshot(
            Request::post("/v1/setup")
                .header("x-ciel-setup-proof", proof)
                .body(Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status().as_u16().to_string();
    let proof = response.headers()["x-ciel-setup-proof"]
        .to_str()
        .unwrap()
        .to_string();
    let bytes = to_bytes(response.into_body(), 32768).await.unwrap();
    assert_eq!(
        proof,
        hmac(
            key,
            &[
                b"ciel.setup.response.v1\0",
                nonce.as_bytes(),
                b"\0",
                status.as_bytes(),
                b"\0",
                &bytes
            ]
        )
    );
    serde_json::from_slice(&bytes).unwrap()
}
