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
    async fn request_activation(&self) -> String {
        let op = id();
        let p=self.setup.execute(serde_json::from_value(json!({"action":"preview_activation","operation_id":op,"resources":[{"kind":"document","alias":"notes"}]})).unwrap()).await.unwrap();
        self.approve(&op, p["preview_digest"].as_str().unwrap())
            .await;
        self.apply(&op).await.unwrap();
        op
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
async fn setup_only_cannot_turn_a_saved_write_grant_into_probe_authority() {
    let f = Fixture::new(false).await;
    let command: SetupCommand = serde_json::from_value(json!({
        "action":"preview_write_activation","operation_id":id(),
        "resource":{"kind":"document","alias":"notes"},"tab_id":"t.0"
    }))
    .expect("write activation is a typed setup command");
    let error = f.setup.execute(command).await.unwrap_err();
    assert_eq!(error.1, "write_probe_not_admitted");
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 0);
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
async fn explicit_write_permission_is_previewed_and_persisted_without_activation() {
    let f = Fixture::new(false).await;
    let op = id();
    let input = json!({"resources":[{"kind":"document","alias":"notes","id":"fixture_doc","permission":"read_write"}]});
    let selection = serde_json::from_value(input).expect("owner permission is accepted");
    let p = f
        .setup
        .execute(SetupCommand::Preview {
            operation_id: op.clone(),
            selection,
        })
        .await
        .unwrap();
    assert_eq!(p["after"]["documents"][0]["writable"], true);
    assert_eq!(p["business_tools_enabled"], false);
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    assert_eq!(f.apply(&op).await.unwrap()["state"], "applied");
    assert!(f.target.snapshot().unwrap().registry.unwrap().documents[0].writable);
    let status = f
        .setup
        .execute(SetupCommand::Status { operation_id: None })
        .await
        .unwrap();
    assert_eq!(status["provider_access"], false);
    assert_eq!(status["menu"]["resources"][0]["permission"], "read_write");
    assert_eq!(status["menu"]["resources"][0]["read_test"], "not_checked");
    assert_eq!(status["menu"]["resources"][0]["write_test"], "not_checked");
    assert_eq!(status["menu"]["resources"][0]["activation"], "inactive");
}

#[tokio::test]
async fn saved_writable_doc_activates_only_its_exact_read_snapshot() {
    let f = Fixture::new(false).await;
    let registration = id();
    let p = f
        .setup
        .execute(SetupCommand::Preview {
            operation_id: registration.clone(),
            selection: serde_json::from_value(json!({"resources":[{
                "kind":"document","alias":"notes","id":"fixture_doc","permission":"read_write"
            }]}))
            .unwrap(),
        })
        .await
        .unwrap();
    f.approve(&registration, p["preview_digest"].as_str().unwrap())
        .await;
    f.apply(&registration).await.unwrap();
    let saved = f.target.snapshot().unwrap();
    let activation = id();
    let command = || {
        serde_json::from_value(json!({
            "action":"preview_activation","operation_id":activation,
            "resources":[{"kind":"document","alias":"notes"}]
        }))
        .unwrap()
    };
    let p = f.setup.execute(command()).await.unwrap();
    assert_eq!(
        p["saved_permissions"],
        json!([{
            "kind":"document","alias":"notes","view":null,"permission":"read_write"
        }])
    );
    assert_eq!(
        p["after"]["documents"],
        json!([{
            "alias":"notes","id":"fixture_doc","readable":true,"writable":false
        }])
    );
    f.approve(&activation, p["preview_digest"].as_str().unwrap())
        .await;
    assert_eq!(
        f.apply(&activation).await.unwrap()["activation_requested"],
        true
    );
    let replay = f.setup.execute(command()).await.unwrap();
    assert_eq!(replay["after"], p["after"]);
    assert_eq!(replay["preview_digest"], p["preview_digest"]);
    assert_eq!(replay["saved_permissions"], p["saved_permissions"]);
    assert_eq!(f.target.snapshot().unwrap().revision, saved.revision);
    assert!(f.target.snapshot().unwrap().registry.unwrap().documents[0].writable);
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 1);
    let registry = serde_json::from_value(p["after"].clone()).unwrap();
    let path = f.dir.path().to_owned();
    drop(f.setup);
    drop(f.journal);
    let journal = Journal::open_read_only_from_setup(
        &path,
        "owner",
        "deployment-1",
        "agent",
        &activation,
        &registry,
    )
    .await
    .unwrap();
    assert_eq!(
        journal.get(&registration).await.unwrap().state.as_str(),
        "applied"
    );
    assert_eq!(
        journal.get(&activation).await.unwrap().preview.after,
        p["after"]
    );
}

#[tokio::test]
async fn saved_writable_grid_activates_reads_and_retains_active_siblings() {
    let f = Fixture::new(false).await;
    for (view, permission) in [("keep", "read_only"), ("edit", "read_write")] {
        let op = id();
        let p = f
            .setup
            .execute(SetupCommand::Preview {
                operation_id: op.clone(),
                selection: serde_json::from_value(json!({"resources":[{
                    "kind":"spreadsheet","alias":"book","id":"sheet","view":view,
                    "sheet_id":0,"title":"Data","range":"A1:B3",
                    "permission":permission,"create_tabs":permission == "read_write"
                }]}))
                .unwrap(),
            })
            .await
            .unwrap();
        f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
        f.apply(&op).await.unwrap();
    }
    let saved = f.target.snapshot().unwrap();
    let first = id();
    let p = f
        .setup
        .execute(
            serde_json::from_value(json!({
                "action":"preview_activation","operation_id":first,
                "resources":[{"kind":"spreadsheet","alias":"book","view":"keep"}]
            }))
            .unwrap(),
        )
        .await
        .expect("tab creation must not prevent a read activation");
    let active = serde_json::from_value(p["after"].clone()).unwrap();
    let bus = CommandBus::new_read_only(
        active,
        "owner".into(),
        secretary_core::GoogleClient::static_token("http://127.0.0.1:1", "unused").unwrap(),
    )
    .unwrap()
    .with_setup_management(f.setup)
    .unwrap();
    let activation = id();
    let p = bus
        .execute(Command::Setup(
            serde_json::from_value(json!({
                "action":"preview_activation","operation_id":activation,
                "resources":[{"kind":"spreadsheet","alias":"book","view":"edit"}]
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    let sheet = &p["after"]["spreadsheets"][0];
    assert_eq!(sheet["id"], "sheet");
    assert_eq!(sheet["create_tabs"], false);
    let views = sheet["views"].as_array().unwrap();
    assert_eq!(views.len(), 2);
    for name in ["keep", "edit"] {
        let view = views.iter().find(|v| v["name"] == name).unwrap();
        assert_eq!(view["sheet_id"], 0);
        assert_eq!(view["title"], "Data");
        assert_eq!(view["range"], "A1:B3");
        assert_eq!(view["kind"], "grid");
        assert!(view.get("writable_range").is_none());
        assert!(view.get("write_schema").is_none());
    }
    assert_eq!(f.target.snapshot().unwrap().revision, saved.revision);
    let desired = f.target.snapshot().unwrap().registry.unwrap();
    assert!(desired.spreadsheets[0].create_tabs);
    assert_eq!(
        desired.spreadsheets[0].views[1].writable_range.as_deref(),
        Some("A1:B3")
    );
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn unsupported_activation_rejects_the_whole_request_and_keeps_active_reads() {
    let f = Fixture::new(false).await;
    let registration = id();
    let p = f
        .setup
        .execute(SetupCommand::Preview {
            operation_id: registration.clone(),
            selection: serde_json::from_value(json!({"resources":[{
                "kind":"spreadsheet","alias":"book","id":"sheet","view":"keep",
                "sheet_id":0,"title":"Keep","range":"A1:A1"
            }]}))
            .unwrap(),
        })
        .await
        .unwrap();
    f.approve(&registration, p["preview_digest"].as_str().unwrap())
        .await;
    f.apply(&registration).await.unwrap();
    let snapshot = f.target.snapshot().unwrap();
    let active = snapshot.registry.unwrap();
    let mut saved = active.clone();
    let legacy: Registry =
        serde_json::from_str(include_str!("../../../config/spreadsheets.example.json")).unwrap();
    saved.spreadsheets[0].views.push(
        legacy.spreadsheets[0]
            .views
            .iter()
            .find(|v| v.name == "tasks")
            .unwrap()
            .clone(),
    );
    assert_eq!(
        f.target.publish(&snapshot.revision, &saved),
        RegistrySetupWrite::Applied
    );
    let revision = f.target.snapshot().unwrap().revision;
    let sends = f.target.sends.load(Ordering::SeqCst);
    let bus = CommandBus::new_read_only(active, "owner".into(), SelectedViewSource)
        .unwrap()
        .with_setup_management(f.setup)
        .unwrap();
    let rejected = id();
    let error = bus
        .execute(Command::Setup(
            serde_json::from_value(json!({
                "action":"preview_activation","operation_id":rejected,
                "resources":[{"kind":"spreadsheet","alias":"book"}]
            }))
            .unwrap(),
        ))
        .await
        .unwrap_err();
    assert_eq!(error.1, "setup_activation_unsupported_view");
    assert!(f.journal.get(&rejected).await.is_err());
    let menu = bus
        .execute(Command::Setup(
            serde_json::from_value(json!({"action":"menu"})).unwrap(),
        ))
        .await
        .unwrap();
    let rows = menu["menu"]["resources"].as_array().unwrap();
    assert_eq!(
        rows.iter().find(|r| r["view"] == "tasks").unwrap()["read_activation_supported"],
        false
    );
    assert_eq!(
        rows.iter().find(|r| r["view"] == "keep").unwrap()["activation"],
        "read_only"
    );
    assert!(bus
        .execute(Command::Read(secretary_core::application::commands::Read {
            spreadsheet: "book".into(),
            view: "keep".into(),
            limit: Some(1),
            cursor: None,
        }))
        .await
        .is_ok());
    let supported = bus
        .execute(Command::Setup(
            serde_json::from_value(json!({
                "action":"preview_activation","operation_id":id(),
                "resources":[{"kind":"spreadsheet","alias":"book","view":"keep"}]
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(
        supported["after"]["spreadsheets"][0]["views"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(f.target.snapshot().unwrap().revision, revision);
    assert_eq!(f.target.sends.load(Ordering::SeqCst), sends);
}

#[tokio::test]
async fn legacy_activation_replay_preserves_its_original_write_grants_and_digest() {
    let f = Fixture::new(false).await;
    let registration = id();
    let p = f
        .setup
        .execute(SetupCommand::Preview {
            operation_id: registration.clone(),
            selection: serde_json::from_value(json!({"resources":[{
                "kind":"document","alias":"notes","id":"fixture_doc","permission":"read_write"
            }]}))
            .unwrap(),
        })
        .await
        .unwrap();
    f.approve(&registration, p["preview_digest"].as_str().unwrap())
        .await;
    f.apply(&registration).await.unwrap();
    let snapshot = f.target.snapshot().unwrap();
    let saved = snapshot.registry.unwrap();
    let operation_id = id();
    let resources = json!([{"kind":"document","alias":"notes"}]);
    // Seed an old-version intent through the real journal's public API. An
    // upgrade must replay its exact scope, not narrow and rehash old consent.
    let mut old = f.journal.get(&registration).await.unwrap().preview;
    old.operation_id = operation_id.clone();
    old.action = "request_source_activation".into();
    old.view = "activation".into();
    old.fields["selection"] = json!({"activation":resources});
    old.before = Value::Null;
    old.after = serde_json::to_value(&saved).unwrap();
    old.mapping_version = saved.version.clone();
    old.source_revision = snapshot.revision;
    let old = f.journal.create(old).await.unwrap();
    f.approve(&operation_id, &old.preview_digest).await;
    let command = |operation_id: &str| {
        serde_json::from_value(json!({
            "action":"preview_activation","operation_id":operation_id,"resources":resources
        }))
        .unwrap()
    };
    let replay = f.setup.execute(command(&operation_id)).await.unwrap();
    assert_eq!(replay["after"], old.after);
    assert_eq!(replay["preview_digest"], old.preview_digest);
    assert_eq!(replay["state"], "approved");
    let fresh = f.setup.execute(command(&id())).await.unwrap();
    assert_eq!(fresh["after"]["documents"][0]["writable"], false);
    assert_ne!(fresh["preview_digest"], old.preview_digest);
    assert_eq!(
        f.journal.get(&operation_id).await.unwrap().preview.after["documents"][0]["writable"],
        true
    );
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn admitted_readonly_transition_retains_setup_history_and_principal_binding() {
    let f = Fixture::new(false).await;
    let op = id();
    let p = f.preview(&op).await;
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    f.apply(&op).await.unwrap();
    let op = f.request_activation().await;
    let registry = f.target.snapshot().unwrap().registry.unwrap();
    let path = f.dir.path().to_owned();
    drop(f.setup);
    drop(f.journal);
    let journal =
        Journal::open_read_only_from_setup(&path, "owner", "deployment-1", "agent", &op, &registry)
            .await
            .unwrap();
    assert_eq!(journal.get(&op).await.unwrap().state.as_str(), "applied");
    drop(journal);
    assert!(
        Journal::open_read_only_bound(&path, "owner", "deployment-1")
            .await
            .is_err()
    );
    let wrong =
        Journal::open_read_only_from_setup(&path, "owner", "deployment-2", "agent", &op, &registry)
            .await;
    assert_eq!(wrong.err().unwrap().1, "setup_source_binding");
    let reopened =
        Journal::open_read_only_from_setup(&path, "owner", "deployment-1", "agent", &op, &registry)
            .await
            .unwrap();
    assert_eq!(reopened.get(&op).await.unwrap().state.as_str(), "applied");
}

#[tokio::test]
async fn admitted_readonly_bus_can_stage_resources_without_replacing_active_registry() {
    let f = Fixture::new(false).await;
    let op = id();
    let initial = f.preview(&op).await;
    f.approve(&op, initial["preview_digest"].as_str().unwrap())
        .await;
    f.apply(&op).await.unwrap();
    let active = f.target.snapshot().unwrap().registry.unwrap();
    let bus = CommandBus::new_read_only(
        active,
        "owner".into(),
        secretary_core::GoogleClient::static_token("http://127.0.0.1:1", "unused").unwrap(),
    )
    .unwrap()
    .with_setup_management(f.setup)
    .unwrap();
    let p = bus
        .execute(Command::Setup(SetupCommand::Preview {
            operation_id: id(),
            selection: serde_json::from_value(
                json!({"resources":[{"kind":"document","alias":"next","id":"new-doc"}]}),
            )
            .unwrap(),
        }))
        .await
        .unwrap();
    assert_eq!(p["state"], "previewed");
    let list = bus.execute(Command::DocsList).await.unwrap();
    assert_eq!(list["documents"][0]["document"], "notes");
    assert_eq!(list["documents"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn saved_permissions_are_reused_and_rebinding_cannot_inherit_them() {
    let f = Fixture::new(false).await;
    for (resource_id, permission, expected) in [
        ("first", Some("read_write"), true),
        ("first", None, true),
        ("second", None, false),
    ] {
        let op = id();
        let mut resource = json!({"kind":"document","alias":"notes","id":resource_id});
        if let Some(permission) = permission {
            resource["permission"] = json!(permission);
        }
        let p = f
            .setup
            .execute(SetupCommand::Preview {
                operation_id: op.clone(),
                selection: serde_json::from_value(json!({"resources":[resource]})).unwrap(),
            })
            .await
            .unwrap();
        if p["state"] == "unchanged" {
            assert_eq!(
                f.target.snapshot().unwrap().registry.unwrap().documents[0].writable,
                expected
            );
        } else {
            assert_eq!(p["after"]["documents"][0]["writable"], expected);
            f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
            f.apply(&op).await.unwrap();
        }
    }
}

#[tokio::test]
async fn spreadsheet_write_permission_defaults_to_registered_area_and_rejects_wider_area() {
    let f = Fixture::new(false).await;
    let resource = json!({"kind":"spreadsheet","alias":"book","id":"fixture-sheet","view":"overview","sheet_id":0,"title":"Data","range":"B2:D8","permission":"read_write"});
    let p = f
        .setup
        .execute(SetupCommand::Preview {
            operation_id: id(),
            selection: serde_json::from_value(json!({"resources":[resource]})).unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(
        p["after"]["spreadsheets"][0]["views"][0]["writable_range"],
        "B2:D8"
    );
    assert_eq!(p["after"]["spreadsheets"][0]["create_tabs"], false);
    let mut wider = resource.clone();
    wider["writable_range"] = json!("A1:E10");
    let error = f
        .setup
        .execute(SetupCommand::Preview {
            operation_id: id(),
            selection: serde_json::from_value(json!({"resources":[wider]})).unwrap(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.1, "setup_invalid_registry");
    assert!(f.target.snapshot().unwrap().registry.is_none());
}

#[tokio::test]
async fn approved_removal_blocks_google_dispatch_before_any_connection() {
    let f = Fixture::new(false).await;
    let op = id();
    let p = f.preview(&op).await;
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    f.apply(&op).await.unwrap();
    let active = f.target.snapshot().unwrap().registry.unwrap();
    let client = secretary_core::GoogleClient::static_token("http://127.0.0.1:1", "unused")
        .unwrap()
        .read_only()
        .with_registration_policy(f.target.clone())
        .unwrap();
    let removal = id();
    let p = f
        .setup
        .execute(SetupCommand::Preview {
            operation_id: removal.clone(),
            selection: serde_json::from_value(
                json!({"remove":[{"kind":"document","alias":"notes"}]}),
            )
            .unwrap(),
        })
        .await
        .unwrap();
    f.approve(&removal, p["preview_digest"].as_str().unwrap())
        .await;
    f.apply(&removal).await.unwrap();
    let error = client
        .read_document(&active.documents[0])
        .await
        .unwrap_err();
    assert_eq!(error.1, "source_permission_revoked");
}

#[tokio::test]
async fn transition_rejects_foreign_agent_changed_registry_and_ambiguous_setup() {
    for failure in ["agent", "registry", "uncertain"] {
        let f = Fixture::new(failure == "uncertain").await;
        let op = id();
        let p = f.preview(&op).await;
        f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
        f.apply(&op).await.unwrap();
        let op = if failure == "uncertain" {
            op
        } else {
            f.request_activation().await
        };
        let mut registry = f.target.snapshot().unwrap().registry.unwrap();
        if failure == "registry" {
            registry.documents[0].id = "different-target".into();
        }
        let path = f.dir.path().to_owned();
        drop(f.setup);
        drop(f.journal);
        let error = Journal::open_read_only_from_setup(
            &path,
            "owner",
            "deployment-1",
            if failure == "agent" { "other" } else { "agent" },
            &op,
            &registry,
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.1, "setup_source_binding");
        let original = Journal::open_setup_bound(&path, "owner", "agent")
            .await
            .unwrap();
        assert_eq!(
            original.get(&op).await.unwrap().state.as_str(),
            if failure == "uncertain" {
                "uncertain"
            } else {
                "applied"
            }
        );
    }
}

#[tokio::test]
async fn source_transition_restart_preserves_read_budget_usage() {
    use secretary_core::{
        application::read_budget::ReadTaskLedger, journal::read_budget::JournalReadTasks,
    };
    let f = Fixture::new(false).await;
    let op = id();
    let p = f.preview(&op).await;
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    f.apply(&op).await.unwrap();
    let op = f.request_activation().await;
    let registry = f.target.snapshot().unwrap().registry.unwrap();
    let path = f.dir.path().to_owned();
    drop(f.setup);
    drop(f.journal);
    let policy: secretary_core::domain::read_budget::ReadBudgetPolicy = serde_json::from_str(
        include_str!("../../../config/read-budget-policy.example.json"),
    )
    .unwrap();
    let journal =
        Journal::open_read_only_from_setup(&path, "owner", "deployment-1", "agent", &op, &registry)
            .await
            .unwrap();
    let ledger = JournalReadTasks::open(journal, "owner", "deployment-1", policy.clone())
        .await
        .unwrap();
    ledger.create(policy.ceiling.clone()).await.unwrap();
    let grant = ledger.reserve("docs_read").await.unwrap().grant.unwrap();
    ledger.claim(&grant.id, "docs_read").await.unwrap();
    drop(ledger);
    let journal =
        Journal::open_read_only_from_setup(&path, "owner", "deployment-1", "agent", &op, &registry)
            .await
            .unwrap();
    let ledger = JournalReadTasks::open(journal, "owner", "deployment-1", policy)
        .await
        .unwrap();
    let status = ledger.status().await.unwrap();
    assert_eq!(status["charged"]["calls"], 1);
    assert_eq!(status["in_flight"], 0);
    assert!(status["charged"]["output_bytes"].as_u64().unwrap() > 256);
}

#[tokio::test]
async fn reviewed_next_snapshot_advances_without_reset_or_silent_rollback() {
    let f = Fixture::new(false).await;
    let first = id();
    let p = f.preview(&first).await;
    f.approve(&first, p["preview_digest"].as_str().unwrap())
        .await;
    f.apply(&first).await.unwrap();
    let first = f.request_activation().await;
    let old = f.target.snapshot().unwrap().registry.unwrap();
    let path = f.dir.path().to_owned();
    drop(f.setup);
    drop(f.journal);
    let journal =
        Journal::open_read_only_from_setup(&path, "owner", "deployment-1", "agent", &first, &old)
            .await
            .unwrap();
    let setup = RegistrySetup::new(
        "owner".into(),
        "agent".into(),
        id(),
        Arc::new(journal.clone()),
        f.target.clone(),
    )
    .unwrap();
    let second = id();
    let p = setup
        .execute(SetupCommand::Preview {
            operation_id: second.clone(),
            selection: serde_json::from_value(
                json!({"resources":[{"kind":"document","alias":"next","id":"next-doc"}]}),
            )
            .unwrap(),
        })
        .await
        .unwrap();
    setup
        .execute(SetupCommand::Decide {
            operation_id: second.clone(),
            preview_digest: p["preview_digest"].as_str().unwrap().into(),
            decision: SetupDecision::Approve,
        })
        .await
        .unwrap();
    setup
        .execute(SetupCommand::Apply {
            operation_id: second.clone(),
        })
        .await
        .unwrap();
    let second_activation = id();
    let p=setup.execute(serde_json::from_value(json!({"action":"preview_activation","operation_id":second_activation,"resources":[{"kind":"document","alias":"notes"},{"kind":"document","alias":"next"}]})).unwrap()).await.unwrap();
    setup
        .execute(SetupCommand::Decide {
            operation_id: second_activation.clone(),
            preview_digest: p["preview_digest"].as_str().unwrap().into(),
            decision: SetupDecision::Approve,
        })
        .await
        .unwrap();
    setup
        .execute(SetupCommand::Apply {
            operation_id: second_activation.clone(),
        })
        .await
        .unwrap();
    let second = second_activation;
    let next = f.target.snapshot().unwrap().registry.unwrap();
    drop(setup);
    drop(journal);
    let journal =
        Journal::open_read_only_from_setup(&path, "owner", "deployment-1", "agent", &second, &next)
            .await
            .unwrap();
    assert_eq!(journal.get(&first).await.unwrap().state.as_str(), "applied");
    assert_eq!(
        journal.get(&second).await.unwrap().state.as_str(),
        "applied"
    );
    drop(journal);
    assert_eq!(
        Journal::open_read_only_from_setup(&path, "owner", "deployment-1", "agent", &first, &old)
            .await
            .err()
            .unwrap()
            .1,
        "setup_source_binding"
    );
}

#[tokio::test]
async fn activation_is_a_separate_owner_request_with_no_provider_or_registry_effect() {
    let f = Fixture::new(false).await;
    let op = id();
    let p = f.preview(&op).await;
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    f.apply(&op).await.unwrap();
    let before = f.target.snapshot().unwrap().revision;
    let activation = id();
    let command:SetupCommand=serde_json::from_value(json!({"action":"preview_activation","operation_id":activation,"resources":[{"kind":"document","alias":"notes"}]})).expect("separate activation command");
    let p = f.setup.execute(command).await.unwrap();
    assert_eq!(p["action"], "request_source_activation");
    assert_eq!(
        f.apply(&activation).await.unwrap_err().1,
        "setup_approval_required"
    );
    f.approve(&activation, p["preview_digest"].as_str().unwrap())
        .await;
    let applied = f.apply(&activation).await.unwrap();
    assert_eq!(applied["activation_requested"], true);
    assert_eq!(applied["business_tools_enabled"], false);
    assert_eq!(f.target.snapshot().unwrap().revision, before);
    assert_eq!(f.target.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn permission_menu_pages_many_views_and_rejects_a_stale_cursor() {
    let f = Fixture::new(false).await;
    for view in 0..7 {
        let resources:Vec<_>=(0..3).map(|sheet|json!({"kind":"spreadsheet","alias":format!("book{sheet}"),"id":format!("sheet{sheet}"),"view":format!("view{view}"),"sheet_id":view,"title":format!("Tab{view}"),"range":"A1:A1"})).collect();
        let op = id();
        let p = f
            .setup
            .execute(SetupCommand::Preview {
                operation_id: op.clone(),
                selection: serde_json::from_value(json!({"resources":resources})).unwrap(),
            })
            .await
            .unwrap();
        f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
        f.apply(&op).await.unwrap();
    }
    let first = f
        .setup
        .execute(serde_json::from_value(json!({"action":"menu"})).unwrap())
        .await
        .unwrap();
    assert_eq!(first["menu"]["resources"].as_array().unwrap().len(), 20);
    let cursor = first["next_cursor"].as_str().unwrap();
    let second = f
        .setup
        .execute(serde_json::from_value(json!({"action":"menu","cursor":cursor})).unwrap())
        .await
        .unwrap();
    assert_eq!(second["menu"]["resources"].as_array().unwrap().len(), 1);
    assert_eq!(second["next_cursor"], Value::Null);
    let op = id();
    let p = f.preview(&op).await;
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    f.apply(&op).await.unwrap();
    let error = f
        .setup
        .execute(serde_json::from_value(json!({"action":"menu","cursor":cursor})).unwrap())
        .await
        .unwrap_err();
    assert_eq!(error.1, "setup_stale_menu");
}

#[tokio::test]
async fn permission_menu_does_not_claim_activation_for_a_changed_read_schema() {
    let f = Fixture::new(false).await;
    let op = id();
    let p=f.setup.execute(SetupCommand::Preview {operation_id:op.clone(),selection:serde_json::from_value(json!({"resources":[{"kind":"spreadsheet","alias":"book","id":"sheet","view":"overview","sheet_id":0,"title":"Data","range":"A1:B2"}]})).unwrap()}).await.unwrap();
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    f.apply(&op).await.unwrap();
    let mut active = f.target.snapshot().unwrap().registry.unwrap();
    active.spreadsheets[0].views[0]
        .headers
        .insert("A1".into(), "Original schema".into());
    let bus = CommandBus::new_read_only(
        active,
        "owner".into(),
        secretary_core::GoogleClient::static_token("http://127.0.0.1:1", "unused").unwrap(),
    )
    .unwrap()
    .with_setup_management(f.setup)
    .unwrap();
    let menu = bus
        .execute(Command::Setup(
            serde_json::from_value(json!({"action":"menu"})).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(menu["menu"]["resources"][0]["activation"], "inactive");
}

struct SelectedViewSource;
impl secretary_core::application::ports::WorkspacePort for SelectedViewSource {
    fn read<'a>(
        &'a self,
        s: &'a secretary_core::domain::registry::Spreadsheet,
    ) -> secretary_core::application::ports::PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move {
            if s.views.iter().any(|v| v.name != "keep") {
                return Err(CoreError(
                    secretary_core::domain::error::ErrorKind::Forbidden,
                    "unselected_view_requested",
                ));
            }
            Ok(
                json!({"spreadsheetId":"sheet","sheets":[{"properties":{"sheetId":0,"title":"Keep"},"data":[{"startRow":0,"startColumn":0,"rowData":[{"values":[{"effectiveValue":{"stringValue":"available"}}]}]}]}]}),
            )
        })
    }
    fn write_values<'a>(
        &'a self,
        _: &'a secretary_core::domain::registry::Spreadsheet,
        _: &'a secretary_core::domain::registry::View,
        _: &'a secretary_core::domain::operation::Preview,
        _: Option<usize>,
    ) -> secretary_core::application::ports::PortFuture<
        'a,
        secretary_core::application::ports::WriteOutcome,
    > {
        Box::pin(async { secretary_core::application::ports::WriteOutcome::Rejected })
    }
}

#[tokio::test]
async fn removing_one_view_preserves_reads_of_an_unchanged_sibling() {
    let f = Fixture::new(false).await;
    let resources = vec![
        json!({"kind":"spreadsheet","alias":"book","id":"sheet","view":"keep","sheet_id":0,"title":"Keep","range":"A1:A1"}),
        json!({"kind":"spreadsheet","alias":"book","id":"sheet","view":"remove","sheet_id":1,"title":"Remove","range":"A1:A1"}),
    ];
    let op = id();
    let p = f
        .setup
        .execute(SetupCommand::Preview {
            operation_id: op.clone(),
            selection: serde_json::from_value(json!({"resources":resources})).unwrap(),
        })
        .await
        .unwrap();
    f.approve(&op, p["preview_digest"].as_str().unwrap()).await;
    f.apply(&op).await.unwrap();
    let active = f.target.snapshot().unwrap().registry.unwrap();
    let bus = CommandBus::new_read_only(active, "owner".into(), SelectedViewSource)
        .unwrap()
        .with_setup_management(f.setup)
        .unwrap();
    let removal = id();
    let p = bus
        .execute(Command::Setup(SetupCommand::Preview {
            operation_id: removal.clone(),
            selection: serde_json::from_value(
                json!({"remove":[{"kind":"view","spreadsheet":"book","view":"remove"}]}),
            )
            .unwrap(),
        }))
        .await
        .unwrap();
    bus.execute(Command::Setup(SetupCommand::Decide {
        operation_id: removal.clone(),
        preview_digest: p["preview_digest"].as_str().unwrap().into(),
        decision: SetupDecision::Approve,
    }))
    .await
    .unwrap();
    bus.execute(Command::Setup(SetupCommand::Apply {
        operation_id: removal,
    }))
    .await
    .unwrap();
    let result = bus
        .execute(Command::Read(
            serde_json::from_value(json!({"spreadsheet":"book","view":"keep","limit":1})).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(result["records"].as_array().unwrap().len(), 1);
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
