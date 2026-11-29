//! Public setup commands use the admitted journal, real budget and provider boundary.
use secretary_core::{
    application::{
        ports::{PortFuture, RegistrySetupPort, WorkspacePort, WriteOutcome},
        read_budget::ReadTaskLedger,
        setup::{RegistrySetup, SetupCommand, SetupDecision},
        source_checks::{ReadCheckStore, SourceReadChecks},
    },
    domain::{
        operation::Preview,
        registry::{Document, Registry, Spreadsheet, View},
        source_checks::ReadCheckScope,
    },
    infrastructure::{
        journal::{read_budget::JournalReadTasks, source_checks::JournalReadChecks, Journal},
        setup_registry::SetupRegistry,
    },
    CoreError,
};
use serde_json::{json, Value};
use std::{
    os::unix::fs::PermissionsExt,
    sync::{
        atomic::{AtomicU16, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

#[derive(Clone, Default)]
struct Provider {
    reads: Arc<AtomicUsize>,
    status: Arc<AtomicU16>,
    views: Arc<Mutex<Vec<Vec<String>>>>,
}
impl WorkspacePort for Provider {
    fn read<'a>(&'a self, source: &'a Spreadsheet) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move {
            self.reads.fetch_add(1, Ordering::SeqCst);
            self.views
                .lock()
                .unwrap()
                .push(source.views.iter().map(|v| v.name.clone()).collect());
            Ok(
                json!({"spreadsheetId":source.id,"sheets":source.views.iter().map(|v|json!({"properties":{"sheetId":v.sheet_id,"title":v.title},"data":[{"startRow":0,"startColumn":0,"rowData":[{"values":[{"effectiveValue":{"stringValue":"synthetic"}}]}]}]})).collect::<Vec<_>>()}),
            )
        })
    }
    fn read_document<'a>(&'a self, _: &'a Document) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move {
            self.reads.fetch_add(1, Ordering::SeqCst);
            let status = self.status.load(Ordering::SeqCst);
            if status != 0 {
                return Err(CoreError::google_status(status));
            }
            Ok(
                json!({"documentId":"fixture-doc","title":"Synthetic","revisionId":"r1","tabs":[{"tabProperties":{"tabId":"t.0","title":"Main"},"documentTab":{"body":{"content":[{"paragraph":{"elements":[{"textRun":{"content":"fixture\n"}}]}}]}}}]}),
            )
        })
    }
    fn write_values<'a>(
        &'a self,
        _: &'a Spreadsheet,
        _: &'a View,
        _: &'a Preview,
        _: Option<usize>,
    ) -> PortFuture<'a, WriteOutcome> {
        Box::pin(async { WriteOutcome::Rejected })
    }
}
struct Fixture {
    _dir: tempfile::TempDir,
    bus: secretary_core::application::bus::CommandBus,
    budget: Arc<JournalReadTasks>,
    provider: Provider,
    journal: Journal,
    store: Arc<JournalReadChecks>,
    target: Arc<SetupRegistry>,
    registry: Registry,
    activation: String,
}
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
async fn apply(setup: &RegistrySetup, p: Value) -> Value {
    let op = p["operation_id"].as_str().unwrap();
    setup
        .execute(SetupCommand::Decide {
            operation_id: op.into(),
            preview_digest: p["preview_digest"].as_str().unwrap().into(),
            decision: SetupDecision::Approve,
        })
        .await
        .unwrap();
    setup
        .execute(SetupCommand::Apply {
            operation_id: op.into(),
        })
        .await
        .unwrap()
}
impl Fixture {
    async fn new() -> Self {
        Self::selected(false).await
    }
    async fn selected(sheets: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let target = Arc::new(SetupRegistry::open(&path).unwrap());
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
        let mut resources = vec![json!({"kind":"document","alias":"notes","id":"fixture-doc"})];
        if sheets {
            for (name, sheet_id) in [("one", 0), ("two", 1)] {
                resources.push(json!({"kind":"spreadsheet","alias":"budget","id":"fixture-sheet","view":name,"sheet_id":sheet_id,"title":name,"range":"A1:A2"}));
            }
        }
        let p=setup.execute(serde_json::from_value(json!({"action":"preview","operation_id":id(),"selection":{"resources":resources}})).unwrap()).await.unwrap();
        apply(&setup, p).await;
        let mut resources = vec![json!({"kind":"document","alias":"notes"})];
        if sheets {
            resources.push(json!({"kind":"spreadsheet","alias":"budget"}));
        }
        let p=setup.execute(serde_json::from_value(json!({"action":"preview_activation","operation_id":id(),"resources":resources})).unwrap()).await.unwrap();
        let activation = p["operation_id"].as_str().unwrap().to_owned();
        apply(&setup, p).await;
        let registry = target.snapshot().unwrap().registry.unwrap();
        drop(setup);
        drop(journal);
        Self::admitted(
            dir,
            registry,
            activation,
            Provider::default(),
            "synthetic@example.invalid",
            true,
        )
        .await
    }
    async fn admitted(
        dir: tempfile::TempDir,
        registry: Registry,
        activation: String,
        provider: Provider,
        principal: &str,
        initial: bool,
    ) -> Self {
        let path = dir.path().canonicalize().unwrap();
        let target = Arc::new(SetupRegistry::open(&path).unwrap());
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
        let policy = serde_json::from_str(include_str!(
            "../../../config/read-budget-policy.example.json"
        ))
        .unwrap();
        let budget = Arc::new(
            JournalReadTasks::open(journal.clone(), "owner", "deployment-1", policy)
                .await
                .unwrap(),
        );
        if initial {
            budget.create(serde_json::from_value(json!({"calls":4,"rows":10,"document_characters":4096,"output_bytes":262144,"in_flight":1})).unwrap()).await.unwrap();
        }
        let scope = ReadCheckScope::new(
            "owner".into(),
            "agent".into(),
            "deployment-1".into(),
            principal.into(),
        )
        .unwrap();
        let store = Arc::new(
            JournalReadChecks::open(journal.clone(), &scope)
                .await
                .unwrap(),
        );
        let checks = SourceReadChecks::new(
            scope,
            Arc::new(registry.clone()),
            Arc::new(provider.clone()),
            budget.clone(),
            store.clone(),
            target.clone(),
        )
        .unwrap();
        let setup = RegistrySetup::new(
            "owner".into(),
            "agent".into(),
            id(),
            Arc::new(journal.clone()),
            target.clone(),
        )
        .unwrap()
        .with_read_checks(checks)
        .unwrap();
        let bus = secretary_core::application::bus::CommandBus::new_read_only(
            registry.clone(),
            "owner".into(),
            provider.clone(),
        )
        .unwrap()
        .with_setup_management(setup)
        .unwrap();
        // The public management dispatcher is exercised below; no host is qualified.
        Self {
            _dir: dir,
            bus,
            budget,
            provider,
            journal,
            store,
            target,
            registry,
            activation,
        }
    }
    async fn restart(self, principal: &str) -> Self {
        let Self {
            _dir: dir,
            bus,
            budget,
            provider,
            journal,
            store,
            target,
            registry,
            activation,
        } = self;
        drop(bus);
        drop(budget);
        drop(store);
        drop(target);
        drop(journal);
        Self::admitted(dir, registry, activation, provider, principal, false).await
    }
    async fn call(&self, command: Value) -> Value {
        self.bus
            .execute(secretary_core::application::commands::Command::Setup(
                serde_json::from_value(command).unwrap(),
            ))
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn real_read_check_spends_budget_and_waits_for_owner_confirmation() {
    let f = Fixture::new().await;
    let wire = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    assert_eq!(wire["result"]["data"]["read_test"], "passed");
    assert_eq!(wire["result"]["data"]["write_test"], "not_checked");
    assert_eq!(wire["result"]["data"]["owner_confirmation"], "pending");
    assert_eq!(
        serde_json::from_str::<Value>(wire["model_text"].as_str().unwrap()).unwrap(),
        wire["result"]
    );
    assert_eq!(f.provider.reads.load(Ordering::SeqCst), 1);
    assert_eq!(f.budget.status().await.unwrap()["charged"]["calls"], 1);
    let menu = f.call(json!({"action":"menu"})).await;
    assert_eq!(menu["menu"]["resources"][0]["read_test"], "passed");
    assert_eq!(
        menu["menu"]["resources"][0]["owner_confirmation"],
        "pending"
    );
}

#[tokio::test]
async fn owner_acknowledgement_requires_exact_approval_and_does_not_repeat_the_read() {
    let f = Fixture::new().await;
    let wire = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    let check = wire["result"]["data"]["check_id"].as_str().unwrap();
    let operation = id();
    let preview = f
        .call(json!({"action":"preview_confirmation","operation_id":operation,"check_id":check}))
        .await;
    assert_eq!(preview["action"], "confirm_source_check");
    let denied = f
        .bus
        .execute(secretary_core::application::commands::Command::Setup(
            SetupCommand::Apply {
                operation_id: operation.clone(),
            },
        ))
        .await
        .unwrap_err();
    assert_eq!(denied.1, "setup_approval_required");
    f.call(json!({"action":"decide","operation_id":operation,"preview_digest":preview["preview_digest"],"decision":"approve"})).await;
    assert_eq!(
        f.call(json!({"action":"apply","operation_id":operation}))
            .await["state"],
        "applied"
    );
    let menu = f.call(json!({"action":"menu"})).await;
    assert_eq!(
        menu["menu"]["resources"][0]["owner_confirmation"],
        "confirmed"
    );
    assert_eq!(
        menu["menu"]["resources"][0]["confirmation_operation_id"],
        operation
    );
    assert_eq!(f.provider.reads.load(Ordering::SeqCst), 1);
    assert_eq!(f.budget.status().await.unwrap()["charged"]["calls"], 1);
}

#[tokio::test]
async fn diagnostic_checks_cannot_bypass_an_exhausted_read_task() {
    let f = Fixture::new().await;
    for _ in 0..4 {
        let wire = f
            .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
            .await;
        assert_eq!(wire["result"]["data"]["read_test"], "passed");
    }
    let stop = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    assert_eq!(stop["budget_stop"], true);
    assert!(!stop["model_text"].as_str().unwrap().is_empty());
    let repeated = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    assert_eq!(repeated["model_text"], "");
    assert_eq!(f.provider.reads.load(Ordering::SeqCst), 4);
    assert_eq!(f.budget.status().await.unwrap()["charged"]["calls"], 4);
}

#[tokio::test]
async fn google_denial_is_recorded_and_cannot_be_confirmed_as_a_success() {
    let f = Fixture::new().await;
    f.provider.status.store(403, Ordering::SeqCst);
    let wire = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    assert_eq!(wire["result"]["data"]["read_test"], "failed");
    assert_eq!(
        wire["result"]["data"]["error"]["diagnostic"]["http_status"],
        403
    );
    let check = wire["result"]["data"]["check_id"].as_str().unwrap();
    let error = f
        .bus
        .execute(secretary_core::application::commands::Command::Setup(
            serde_json::from_value(
                json!({"action":"preview_confirmation","operation_id":id(),"check_id":check}),
            )
            .unwrap(),
        ))
        .await
        .unwrap_err();
    assert_eq!(error.1, "source_check_not_confirmable");
    let menu = f.call(json!({"action":"menu"})).await;
    assert_eq!(menu["menu"]["resources"][0]["read_test"], "failed");
    assert_eq!(
        menu["menu"]["resources"][0]["owner_confirmation"],
        "unavailable"
    );
}

#[tokio::test]
async fn a_new_test_invalidates_an_older_pending_confirmation() {
    let f = Fixture::new().await;
    let first = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    let op = id();
    let check = first["result"]["data"]["check_id"].as_str().unwrap();
    let p = f
        .call(json!({"action":"preview_confirmation","operation_id":op,"check_id":check}))
        .await;
    f.call(json!({"action":"decide","operation_id":op,"preview_digest":p["preview_digest"],"decision":"approve"})).await;
    let newer = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    assert_eq!(
        f.call(json!({"action":"apply","operation_id":op})).await["state"],
        "conflict"
    );
    let menu = f.call(json!({"action":"menu"})).await;
    assert_eq!(
        menu["menu"]["resources"][0]["check_id"],
        newer["result"]["data"]["check_id"]
    );
    assert_eq!(
        menu["menu"]["resources"][0]["owner_confirmation"],
        "pending"
    );
}

#[tokio::test]
async fn ordinary_reads_wait_for_owner_confirmation_but_rechecks_do_not_reset_it() {
    use secretary_core::application::commands::{Command, DocumentRequest};
    let f = Fixture::new().await;
    let read = || {
        Command::DocsDescribe(DocumentRequest {
            document: "notes".into(),
        })
    };
    let error = f.bus.execute(read()).await.unwrap_err();
    assert_eq!(error.1, "source_confirmation_required");
    assert_eq!(f.provider.reads.load(Ordering::SeqCst), 0);
    let wire = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    let check = wire["result"]["data"]["check_id"].as_str().unwrap();
    assert_eq!(
        f.bus.execute(read()).await.unwrap_err().1,
        "source_confirmation_required"
    );
    let op = id();
    let p = f
        .call(json!({"action":"preview_confirmation","operation_id":op,"check_id":check}))
        .await;
    f.call(json!({"action":"decide","operation_id":op,"preview_digest":p["preview_digest"],"decision":"approve"})).await;
    f.call(json!({"action":"apply","operation_id":op})).await;
    assert!(f.bus.execute(read()).await.is_ok());
    let newer = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    assert_eq!(newer["result"]["data"]["owner_confirmation"], "confirmed");
    let menu = f.call(json!({"action":"menu"})).await;
    assert_eq!(
        menu["menu"]["resources"][0]["owner_confirmation"],
        "confirmed"
    );
    assert_eq!(menu["menu"]["resources"][0]["activation"], "read_only");
    assert!(f.bus.execute(read()).await.is_ok());
    let redundant = f.call(json!({"action":"preview_confirmation","operation_id":id(),"check_id":newer["result"]["data"]["check_id"]})).await;
    assert_eq!(redundant["state"], "unchanged");
    assert_eq!(f.provider.reads.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn restart_recovers_acknowledgement_from_metadata_without_another_provider_read() {
    let f = Fixture::new().await;
    let wire = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    let check = wire["result"]["data"]["check_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let op = id();
    let p = f
        .call(json!({"action":"preview_confirmation","operation_id":op,"check_id":check}))
        .await;
    f.call(json!({"action":"decide","operation_id":op,"preview_digest":p["preview_digest"],"decision":"approve"})).await;
    f.journal.begin_apply(&op).await.unwrap();
    assert!(matches!(
        f.store.confirm(&check, &op).await,
        secretary_core::application::source_checks::ConfirmationEffect::Applied
    ));
    // Simulate losing journal completion after the acknowledgement commit.
    let f = f.restart("synthetic@example.invalid").await;
    assert_eq!(
        f.journal.get(&op).await.unwrap().state.as_str(),
        "reconciliation"
    );
    assert_eq!(
        f.call(json!({"action":"status","operation_id":op})).await["state"],
        "applied"
    );
    let menu = f.call(json!({"action":"menu"})).await;
    assert_eq!(
        menu["menu"]["resources"][0]["owner_confirmation"],
        "confirmed"
    );
    assert_eq!(f.budget.status().await.unwrap()["charged"]["calls"], 1);
    assert_eq!(f.provider.reads.load(Ordering::SeqCst), 1);
    // A different principal cannot reuse the old source evidence or its consent.
    let f = f.restart("rotated@example.invalid").await;
    assert_eq!(
        f.call(json!({"action":"status","operation_id":op})).await["state"],
        "applied"
    );
    assert_eq!(
        f.call(json!({"action":"menu"})).await["menu"]["resources"][0]["owner_confirmation"],
        "pending"
    );
    use secretary_core::application::commands::{Command, DocumentRequest};
    assert_eq!(
        f.bus
            .execute(Command::DocsDescribe(DocumentRequest {
                document: "notes".into()
            }))
            .await
            .unwrap_err()
            .1,
        "source_confirmation_required"
    );
    assert_eq!(f.budget.status().await.unwrap()["charged"]["calls"], 1);
    assert_eq!(f.provider.reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn revoked_target_fences_a_previously_approved_confirmation_and_read() {
    let f = Fixture::new().await;
    let wire = f
        .call(json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}))
        .await;
    let check = wire["result"]["data"]["check_id"].as_str().unwrap();
    let op = id();
    let p = f
        .call(json!({"action":"preview_confirmation","operation_id":op,"check_id":check}))
        .await;
    let wrong = f.bus.execute(secretary_core::application::commands::Command::Setup(serde_json::from_value(json!({"action":"decide","operation_id":op,"preview_digest":"0".repeat(64),"decision":"approve"})).unwrap())).await.unwrap_err();
    assert_eq!(wrong.1, "operation_conflict");
    f.call(json!({"action":"decide","operation_id":op,"preview_digest":p["preview_digest"],"decision":"approve"})).await;
    let snapshot = f.target.snapshot().unwrap();
    let mut changed = snapshot.registry.unwrap();
    changed.documents[0].id = "replacement".into();
    assert_eq!(
        f.target.publish(&snapshot.revision, &changed),
        secretary_core::application::ports::RegistrySetupWrite::Applied
    );
    assert_eq!(
        f.call(json!({"action":"apply","operation_id":op})).await["state"],
        "conflict"
    );
    assert_eq!(f.provider.reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn spreadsheet_confirmation_is_independent_per_view_and_reuses_saved_write_choice() {
    use secretary_core::application::commands::{Command, Read};
    let f = Fixture::selected(true).await;
    let wire=f.call(json!({"action":"check_access","resource":{"kind":"spreadsheet","alias":"budget","view":"one"}})).await;
    assert_eq!(wire["result"]["data"]["read_test"], "passed");
    assert_eq!(wire["result"]["data"]["target"]["resource"]["view"], "one");
    assert_eq!(*f.provider.views.lock().unwrap(), vec![vec!["one"]]);
    let op = id();
    let p=f.call(json!({"action":"preview_confirmation","operation_id":op,"check_id":wire["result"]["data"]["check_id"]})).await;
    f.call(json!({"action":"decide","operation_id":op,"preview_digest":p["preview_digest"],"decision":"approve"})).await;
    f.call(json!({"action":"apply","operation_id":op})).await;
    let read = |view: &str| {
        Command::Read(Read {
            spreadsheet: "budget".into(),
            view: view.into(),
            limit: Some(1),
            cursor: None,
        })
    };
    assert!(f.bus.execute(read("one")).await.is_ok());
    assert_eq!(
        f.bus.execute(read("two")).await.unwrap_err().1,
        "source_confirmation_required"
    );
    assert_eq!(
        *f.provider.views.lock().unwrap(),
        vec![vec!["one"], vec!["one"]]
    );
    // A saved write grant does not change read identity, prove a write test or
    // require another permission decision for the already-confirmed read view.
    let snapshot = f.target.snapshot().unwrap();
    let mut desired = snapshot.registry.unwrap();
    desired.spreadsheets[0].views[0].writable_range = Some("A2:A2".into());
    assert_eq!(
        f.target.publish(&snapshot.revision, &desired),
        secretary_core::application::ports::RegistrySetupWrite::Applied
    );
    let menu = f.call(json!({"action":"menu"})).await;
    let one = menu["menu"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["view"] == "one")
        .unwrap();
    assert_eq!(one["permission"], "read_write");
    assert_eq!(one["owner_confirmation"], "confirmed");
    assert_eq!(one["write_test"], "not_checked");
    assert_eq!(one["activation"], "read_only");
    assert!(f.bus.execute(read("one")).await.is_ok());
}
