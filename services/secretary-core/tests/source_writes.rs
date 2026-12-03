//! Managed write readiness is observed through public Core commands and the journal.
use secretary_core::{
    application::{
        ports::{PortFuture, RegistrySetupPort, RuntimeAuthority, WorkspacePort, WriteOutcome},
        setup::{RegistrySetup, SetupCommand},
        source_writes::SourceWrites,
    },
    domain::{
        operation::Preview,
        registry::{Registry, Spreadsheet, View},
        source_checks::ReadCheckScope,
    },
    infrastructure::{
        journal::{source_writes::JournalWriteChecks, Journal},
        setup_registry::SetupRegistry,
    },
    CoreError,
};
use serde_json::{json, Value};
use std::{os::unix::fs::PermissionsExt, sync::Arc};
struct Host;
impl RuntimeAuthority for Host {
    fn check(&self) -> Result<(), &'static str> {
        Ok(())
    }
}
struct Provider;
impl WorkspacePort for Provider {
    fn read<'a>(&'a self, _: &'a Spreadsheet) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async { Err(CoreError::upstream()) })
    }
    fn write_values<'a>(
        &'a self,
        _: &'a Spreadsheet,
        _: &'a View,
        _: &'a Preview,
        _: Option<usize>,
    ) -> PortFuture<'a, WriteOutcome> {
        Box::pin(async { panic!("activation must not call Google") })
    }
}
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[tokio::test]
async fn conditional_write_consent_is_not_successful_test_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let journal = Journal::open_setup_bound(&path, "owner", "agent")
        .await
        .unwrap();
    let saved = Arc::new(SetupRegistry::open(&path).unwrap());
    let registry:Registry=serde_json::from_value(json!({"version":"v1","spreadsheets":[],"documents":[{"alias":"notes","id":"fixture-doc","readable":true,"writable":true}]})).unwrap();
    let revision = saved.snapshot().unwrap().revision;
    assert_eq!(
        saved.publish(&revision, &registry),
        secretary_core::application::ports::RegistrySetupWrite::Applied
    );
    let scope = ReadCheckScope::new(
        "owner".into(),
        "agent".into(),
        "deployment-1".into(),
        "synthetic@example.invalid".into(),
    )
    .unwrap();
    let checks = JournalWriteChecks::open(journal.clone(), &scope)
        .await
        .unwrap();
    let access = SourceWrites::new(
        scope,
        registry,
        Arc::new(Provider),
        Arc::new(checks),
        saved.clone(),
        Arc::new(Host),
    )
    .unwrap();
    let setup = RegistrySetup::new(
        "owner".into(),
        "agent".into(),
        id(),
        Arc::new(journal.clone()),
        saved,
    )
    .unwrap()
    .with_write_checks(access)
    .unwrap();
    let operation = id();
    let preview=setup.execute(serde_json::from_value(json!({"action":"preview_write_activation","operation_id":operation,"resource":{"kind":"document","alias":"notes"},"tab_id":"t.0"})).unwrap()).await.unwrap();
    assert_eq!(preview["after"]["activate_after_success"], true);
    assert_eq!(preview["write_test"], "not_checked");
    setup.execute(serde_json::from_value(json!({"action":"decide","operation_id":operation,"preview_digest":preview["preview_digest"],"decision":"approve"})).unwrap()).await.unwrap();
    let applied = setup
        .execute(SetupCommand::Apply {
            operation_id: operation.clone(),
        })
        .await
        .unwrap();
    assert_eq!(applied["state"], "applied");
    assert_eq!(applied["write_activation"], "awaiting_test");
    assert_eq!(
        journal.get(&operation).await.unwrap().preview.action,
        "request_write_activation"
    );
    // The result acknowledgement cannot substitute for an actual probe operation.
    let error=setup.execute(serde_json::from_value(json!({"action":"preview_write_confirmation","operation_id":id(),"probe_id":operation})).unwrap()).await.unwrap_err();
    assert_eq!(error.1, "write_probe_required");
}

#[derive(Clone)]
struct DocProvider {
    text: Arc<std::sync::Mutex<String>>,
    sends: Arc<std::sync::atomic::AtomicUsize>,
    uncertain: Arc<std::sync::atomic::AtomicBool>,
    http_status: Arc<std::sync::atomic::AtomicU16>,
}
impl Default for DocProvider {
    fn default() -> Self {
        Self {
            text: Arc::new(std::sync::Mutex::new("Ciel disposable marker\n".into())),
            sends: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            uncertain: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            http_status: Arc::new(std::sync::atomic::AtomicU16::new(200)),
        }
    }
}
impl WorkspacePort for DocProvider {
    fn read<'a>(&'a self, _: &'a Spreadsheet) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async { Err(CoreError::upstream()) })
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
    fn read_document<'a>(
        &'a self,
        d: &'a secretary_core::domain::registry::Document,
    ) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move {
            Ok(
                json!({"documentId":d.id,"title":"Disposable","revisionId":format!("r{}",self.sends.load(std::sync::atomic::Ordering::SeqCst)),"tabs":[{"tabProperties":{"tabId":"t.0","title":"Main"},"documentTab":{"body":{"content":[{"paragraph":{"elements":[{"textRun":{"content":*self.text.lock().unwrap()}}]}}]}}}]}),
            )
        })
    }
    fn write_document<'a>(
        &'a self,
        _: &'a secretary_core::domain::registry::Document,
        p: &'a Preview,
    ) -> PortFuture<'a, WriteOutcome> {
        Box::pin(async move {
            self.sends.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *self.text.lock().unwrap() = p.after["text"].as_str().unwrap().to_owned();
            if self.uncertain.load(std::sync::atomic::Ordering::SeqCst) {
                WriteOutcome::Uncertain
            } else {
                WriteOutcome::Accepted
            }
        })
    }
}
async fn decide_apply(setup: &RegistrySetup, p: Value) -> Value {
    let op = p["operation_id"].as_str().unwrap();
    setup.execute(serde_json::from_value(json!({"action":"decide","operation_id":op,"preview_digest":p["preview_digest"],"decision":"approve"})).unwrap()).await.unwrap();
    setup
        .execute(SetupCommand::Apply {
            operation_id: op.into(),
        })
        .await
        .unwrap()
}
struct WriteFixture {
    _dir: tempfile::TempDir,
    setup: RegistrySetup,
    journal: Journal,
    saved: Arc<SetupRegistry>,
    provider: DocProvider,
}
impl WriteFixture {
    async fn new(provider: DocProvider) -> Self {
        Self::with_source(provider.clone(), Arc::new(provider)).await
    }
    async fn with_source(provider: DocProvider, source: Arc<dyn WorkspacePort>) -> Self {
        Self::with_registry(provider,source,serde_json::from_value(json!({"version":"v1","spreadsheets":[],"documents":[{"alias":"notes","id":"fixture-doc","readable":true,"writable":true}]})).unwrap()).await
    }
    async fn with_registry(
        provider: DocProvider,
        source: Arc<dyn WorkspacePort>,
        registry: Registry,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let journal = Journal::open_setup_bound(&path, "owner", "agent")
            .await
            .unwrap();
        let saved = Arc::new(SetupRegistry::open(&path).unwrap());
        let revision = saved.snapshot().unwrap().revision;
        saved.publish(&revision, &registry);
        let scope = ReadCheckScope::new(
            "owner".into(),
            "agent".into(),
            "deployment-1".into(),
            "synthetic@example.invalid".into(),
        )
        .unwrap();
        let checks = JournalWriteChecks::open(journal.clone(), &scope)
            .await
            .unwrap();
        let access = SourceWrites::new(
            scope,
            registry,
            source,
            Arc::new(checks),
            saved.clone(),
            Arc::new(Host),
        )
        .unwrap();
        let setup = RegistrySetup::new(
            "owner".into(),
            "agent".into(),
            id(),
            Arc::new(journal.clone()),
            saved.clone(),
        )
        .unwrap()
        .with_write_checks(access)
        .unwrap();
        Self {
            _dir: dir,
            setup,
            journal,
            saved,
            provider,
        }
    }
    async fn activate(&self) -> String {
        let activation = id();
        let p=self.setup.execute(serde_json::from_value(json!({"action":"preview_write_activation","operation_id":activation,"resource":{"kind":"document","alias":"notes"},"tab_id":"t.0"})).unwrap()).await.unwrap();
        decide_apply(&self.setup, p).await;
        activation
    }
    async fn probe(&self, activation: &str, operation: &str) -> Result<Value, CoreError> {
        self.setup.execute(serde_json::from_value(json!({"action":"preview_write_probe","operation_id":operation,"activation_id":activation,"change":{"kind":"document","operation_id":operation,"document":"notes","tab_id":"t.0","action":"replace_text","fields":{"find":"Ciel disposable marker","replacement":"Ciel verified marker"}}})).unwrap()).await
    }
}
#[tokio::test]
async fn exact_observed_disposable_write_needs_its_own_acknowledgement_before_activation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let journal = Journal::open_setup_bound(&path, "owner", "agent")
        .await
        .unwrap();
    let saved = Arc::new(SetupRegistry::open(&path).unwrap());
    let registry:Registry=serde_json::from_value(json!({"version":"v1","spreadsheets":[],"documents":[{"alias":"notes","id":"fixture-doc","readable":true,"writable":true}]})).unwrap();
    let revision = saved.snapshot().unwrap().revision;
    saved.publish(&revision, &registry);
    let scope = ReadCheckScope::new(
        "owner".into(),
        "agent".into(),
        "deployment-1".into(),
        "synthetic@example.invalid".into(),
    )
    .unwrap();
    let checks = JournalWriteChecks::open(journal.clone(), &scope)
        .await
        .unwrap();
    let provider = DocProvider::default();
    let access = SourceWrites::new(
        scope,
        registry,
        Arc::new(provider.clone()),
        Arc::new(checks),
        saved.clone(),
        Arc::new(Host),
    )
    .unwrap();
    let setup = RegistrySetup::new(
        "owner".into(),
        "agent".into(),
        id(),
        Arc::new(journal.clone()),
        saved,
    )
    .unwrap()
    .with_write_checks(access)
    .unwrap();
    let activation = id();
    let p=setup.execute(serde_json::from_value(json!({"action":"preview_write_activation","operation_id":activation,"resource":{"kind":"document","alias":"notes"},"tab_id":"t.0"})).unwrap()).await.unwrap();
    decide_apply(&setup, p).await;
    let probe = id();
    let p=setup.execute(serde_json::from_value(json!({"action":"preview_write_probe","operation_id":probe,"activation_id":activation,"change":{"kind":"document","operation_id":probe,"document":"notes","tab_id":"t.0","action":"replace_text","fields":{"find":"Ciel disposable marker","replacement":"Ciel verified marker"}}})).unwrap()).await.unwrap();
    assert_eq!(provider.sends.load(std::sync::atomic::Ordering::SeqCst), 0);
    let result = decide_apply(&setup, p).await;
    assert_eq!(result["state"], "applied");
    assert_eq!(result["write_activation"], "awaiting_confirmation");
    assert_eq!(provider.sends.load(std::sync::atomic::Ordering::SeqCst), 1);
    let confirmation = id();
    let p=setup.execute(serde_json::from_value(json!({"action":"preview_write_confirmation","operation_id":confirmation,"probe_id":probe})).unwrap()).await.unwrap();
    assert_eq!(p["after"]["write_activation"], "active");
    assert_eq!(decide_apply(&setup, p).await["write_activation"], "active");
    assert_eq!(provider.sends.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(*provider.text.lock().unwrap(), "Ciel verified marker\n");
    assert_eq!(
        setup
            .execute(SetupCommand::Apply {
                operation_id: probe
            })
            .await
            .unwrap()["state"],
        "applied"
    );
    assert_eq!(provider.sends.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn lost_write_response_cannot_be_confirmed_or_replaced_and_reconciles_without_resend() {
    let provider = DocProvider::default();
    provider
        .uncertain
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let f = WriteFixture::new(provider).await;
    let activation = f.activate().await;
    let operation = id();
    let p = f.probe(&activation, &operation).await.unwrap();
    let result = decide_apply(&f.setup, p).await;
    assert_eq!(result["state"], "uncertain");
    assert_eq!(result["write_activation"], "reconciliation");
    let error=f.setup.execute(serde_json::from_value(json!({"action":"preview_write_confirmation","operation_id":id(),"probe_id":operation})).unwrap()).await.unwrap_err();
    assert_eq!(error.1, "write_probe_not_confirmable");
    assert_eq!(
        f.setup
            .execute(SetupCommand::Apply {
                operation_id: operation.clone()
            })
            .await
            .unwrap_err()
            .1,
        "operation_conflict"
    );
    let observed = f
        .setup
        .execute(SetupCommand::Status {
            operation_id: Some(operation),
        })
        .await
        .unwrap();
    assert_eq!(observed["state"], "applied");
    assert_eq!(observed["write_activation"], "awaiting_confirmation");
    assert_eq!(
        f.provider.sends.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
}

#[tokio::test]
async fn revoked_permission_fences_an_already_approved_probe() {
    let f = WriteFixture::new(DocProvider::default()).await;
    let activation = f.activate().await;
    let operation = id();
    let p = f.probe(&activation, &operation).await.unwrap();
    f.setup.execute(serde_json::from_value(json!({"action":"decide","operation_id":operation,"preview_digest":p["preview_digest"],"decision":"approve"})).unwrap()).await.unwrap();
    let snapshot = f.saved.snapshot().unwrap();
    let mut registry = snapshot.registry.unwrap();
    registry.documents[0].writable = false;
    f.saved.publish(&snapshot.revision, &registry);
    assert_eq!(
        f.setup
            .execute(SetupCommand::Apply {
                operation_id: operation.clone()
            })
            .await
            .unwrap_err()
            .1,
        "source_permission_revoked"
    );
    assert_eq!(
        f.provider.sends.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(
        f.journal.get(&operation).await.unwrap().state,
        secretary_core::domain::operation::OperationState::Approved
    );
}

#[test]
fn readiness_matrix_never_turns_failed_or_unobserved_writes_into_active_access() {
    use secretary_core::domain::{
        operation::OperationState as S, source_writes::WriteReadiness as R,
    };
    for state in [
        S::Previewed,
        S::Approved,
        S::Rejected,
        S::Expired,
        S::Applying,
        S::Applied,
        S::KnownFailure,
        S::Uncertain,
        S::Conflict,
        S::Reconciliation,
    ] {
        for confirmed in [false, true] {
            let readiness = R::from_operation(state, confirmed);
            assert_eq!(
                readiness == R::Active,
                state == S::Applied && confirmed,
                "{state:?}/{confirmed}"
            );
            if matches!(state, S::Applying | S::Uncertain | S::Reconciliation) {
                assert_eq!(readiness, R::Reconciliation);
            }
        }
    }
}

#[tokio::test]
async fn readonly_bus_cannot_gain_write_authority_through_setup_management() {
    let f = WriteFixture::new(DocProvider::default()).await;
    let mut registry = f.saved.snapshot().unwrap().registry.unwrap();
    registry.documents[0].writable = false;
    let bus =
        secretary_core::CommandBus::new_read_only(registry, "owner".into(), f.provider.clone())
            .unwrap();
    assert!(
        bus.with_setup_management(f.setup).is_err(),
        "strict readonly composition must reject a write coordinator"
    );
}

#[tokio::test]
async fn permission_regrant_never_revives_an_older_approved_probe() {
    let f = WriteFixture::new(DocProvider::default()).await;
    let activation = f.activate().await;
    let operation = id();
    let p = f.probe(&activation, &operation).await.unwrap();
    f.setup.execute(serde_json::from_value(json!({"action":"decide","operation_id":operation,"preview_digest":p["preview_digest"],"decision":"approve"})).unwrap()).await.unwrap();
    for permission in ["read_only", "read_write"] {
        let p=f.setup.execute(serde_json::from_value(json!({"action":"preview","operation_id":id(),"selection":{"resources":[{"kind":"document","alias":"notes","id":"fixture-doc","permission":permission}]}})).unwrap()).await.unwrap();
        assert_eq!(decide_apply(&f.setup, p).await["state"], "applied");
    }
    assert_eq!(
        f.setup
            .execute(SetupCommand::Apply {
                operation_id: operation
            })
            .await
            .unwrap_err()
            .1,
        "write_grant_revoked"
    );
    assert_eq!(
        f.provider.sends.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(
        f.probe(&activation, &id()).await.unwrap_err().1,
        "write_grant_revoked"
    );
}

async fn google_http_fixture(status: u16) -> (WriteFixture, tokio::task::JoinHandle<()>) {
    use axum::{extract::State, http::StatusCode, routing::get, Json};
    async fn read(State((p, _)): State<(DocProvider, u16)>) -> Json<Value> {
        Json(
            p.read_document(&secretary_core::domain::registry::Document {
                alias: "notes".into(),
                id: "fixture-doc".into(),
                readable: true,
                writable: true,
            })
            .await
            .unwrap(),
        )
    }
    async fn write(
        State((p, _)): State<(DocProvider, u16)>,
        Json(request): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        let status = p.http_status.load(std::sync::atomic::Ordering::SeqCst);
        p.sends.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if status == 200 || status == 500 {
            let edit = &request["requests"][0]["replaceAllText"];
            let mut text = p.text.lock().unwrap();
            *text = text.replacen(
                edit["containsText"]["text"].as_str().unwrap(),
                edit["replaceText"].as_str().unwrap(),
                1,
            );
        }
        (
            StatusCode::from_u16(status).unwrap(),
            Json(if status == 200 {
                json!({"replies":[{}]})
            } else {
                json!({"error":{"message":"SYNTHETIC_PRIVATE_PROVIDER_BODY"}})
            }),
        )
    }
    let provider = DocProvider::default();
    provider
        .http_status
        .store(status, std::sync::atomic::Ordering::SeqCst);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = axum::Router::new()
        .route("/documents/fixture-doc", get(read))
        .route(
            "/documents/fixture-doc:batchUpdate",
            axum::routing::post(write),
        )
        .with_state((provider.clone(), status));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = secretary_core::GoogleClient::static_token(&base, "synthetic").unwrap();
    (
        WriteFixture::with_source(provider, Arc::new(client)).await,
        server,
    )
}
#[tokio::test]
async fn real_google_adapter_classifies_http_status_separately_from_observed_effects() {
    for (status, expected) in [(200, "applied"), (403, "known_failure"), (500, "uncertain")] {
        let (f, server) = google_http_fixture(status).await;
        let activation = f.activate().await;
        let operation = id();
        let p = f.probe(&activation, &operation).await.unwrap();
        let result = decide_apply(&f.setup, p).await;
        assert_eq!(result["state"], expected);
        assert_eq!(result["write_probe"]["provider_status"], status);
        assert!(!result
            .to_string()
            .contains("SYNTHETIC_PRIVATE_PROVIDER_BODY"));
        if status == 403 {
            let error=f.setup.execute(serde_json::from_value(json!({"action":"preview_write_confirmation","operation_id":id(),"probe_id":operation})).unwrap()).await.unwrap_err();
            assert_eq!(error.1, "write_probe_not_confirmable");
            assert_eq!(*f.provider.text.lock().unwrap(), "Ciel disposable marker\n");
        } else {
            let observed = f
                .setup
                .execute(SetupCommand::Status {
                    operation_id: Some(operation),
                })
                .await
                .unwrap();
            assert_eq!(observed["state"], "applied");
            assert_eq!(observed["write_activation"], "awaiting_confirmation");
        }
        assert_eq!(
            f.provider.sends.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        server.abort();
    }
}

#[derive(Default)]
struct GridProvider(std::sync::Mutex<Value>, std::sync::atomic::AtomicUsize);
impl WorkspacePort for GridProvider {
    fn read<'a>(&'a self, s: &'a Spreadsheet) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move {
            let value = self.0.lock().unwrap().clone();
            Ok(
                json!({"spreadsheetId":s.id,"sheets":[{"properties":{"sheetId":0,"title":"Data"},"merges":[],"data":[{"startRow":0,"startColumn":0,"rowData":[{"values":[]},{"values":[{"userEnteredValue":value,"effectiveValue":value}]}]}]}]}),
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
    fn write_grid<'a>(
        &'a self,
        _: &'a Spreadsheet,
        p: &'a Preview,
    ) -> PortFuture<'a, WriteOutcome> {
        Box::pin(async move {
            self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *self.0.lock().unwrap() = p.after[0][0].clone();
            WriteOutcome::Accepted
        })
    }
}
#[tokio::test]
async fn empty_cell_probe_with_gid_zero_observes_one_literal_effect_and_confirms_once() {
    let provider = Arc::new(GridProvider::default());
    let registry=serde_json::from_value(json!({"version":"v1","documents":[],"spreadsheets":[{"alias":"budget","id":"fixture-sheet","readable":true,"create_tabs":false,"views":[{"name":"grid","sheet_id":0,"title":"Data","kind":"grid","range":"A1:A2","writable_range":"A2:A2","headers":{},"merges":[],"formulas":{}}]}]})).unwrap();
    let f = WriteFixture::with_registry(DocProvider::default(), provider.clone(), registry).await;
    let activation = id();
    let p=f.setup.execute(serde_json::from_value(json!({"action":"preview_write_activation","operation_id":activation,"resource":{"kind":"spreadsheet","alias":"budget","view":"grid"}})).unwrap()).await.unwrap();
    decide_apply(&f.setup, p).await;
    let probe = id();
    let p=f.setup.execute(serde_json::from_value(json!({"action":"preview_write_probe","operation_id":probe,"activation_id":activation,"change":{"kind":"grid","operation_id":probe,"spreadsheet":"budget","view":"grid","action":"update","fields":{"range":"A2:A2","values":[["Ciel test"]]}}})).unwrap()).await.unwrap();
    assert_eq!(decide_apply(&f.setup, p).await["state"], "applied");
    let p = f
        .setup
        .execute(
            serde_json::from_value(
                json!({"action":"preview_write_confirmation","operation_id":id(),"probe_id":probe}),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        decide_apply(&f.setup, p).await["write_activation"],
        "active"
    );
    let repeated = f
        .setup
        .execute(
            serde_json::from_value(
                json!({"action":"preview_write_confirmation","operation_id":id(),"probe_id":probe}),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(repeated["state"], "unchanged");
    assert_eq!(provider.1.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        *provider.0.lock().unwrap(),
        json!({"stringValue":"Ciel test"})
    );
    let menu = f
        .setup
        .execute(SetupCommand::Menu { cursor: None })
        .await
        .unwrap();
    assert_eq!(menu["menu"]["resources"][0]["write_activation"], "active");
}

#[tokio::test]
async fn permission_menu_does_not_advertise_grid_updates_for_pending_structured_views() {
    let f = WriteFixture::new(DocProvider::default()).await;
    let snapshot = f.saved.snapshot().unwrap();
    let mut registry = snapshot.registry.unwrap();
    let legacy: Registry =
        serde_json::from_str(include_str!("../../../config/spreadsheets.example.json")).unwrap();
    registry.spreadsheets.push(legacy.spreadsheets[0].clone());
    f.saved.publish(&snapshot.revision, &registry);
    let menu = f
        .setup
        .execute(SetupCommand::Menu { cursor: None })
        .await
        .unwrap();
    let structured: Vec<_> = menu["menu"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["read_activation_supported"] == false)
        .collect();
    assert!(!structured.is_empty());
    for row in structured {
        assert_eq!(row["supported_write_actions"], json!([]));
        assert_eq!(row["write_activation"], "unsupported");
    }
}

#[tokio::test]
async fn later_provider_rejection_is_visible_separately_from_retained_owner_authority() {
    let (f, server) = google_http_fixture(200).await;
    let activation = f.activate().await;
    let operation = id();
    let p = f.probe(&activation, &operation).await.unwrap();
    decide_apply(&f.setup, p).await;
    let p=f.setup.execute(serde_json::from_value(json!({"action":"preview_write_confirmation","operation_id":id(),"probe_id":operation})).unwrap()).await.unwrap();
    decide_apply(&f.setup, p).await;
    f.provider
        .http_status
        .store(403, std::sync::atomic::Ordering::SeqCst);
    let operation = id();
    let p=f.setup.execute(serde_json::from_value(json!({"action":"preview_write_probe","operation_id":operation,"activation_id":activation,"change":{"kind":"document","operation_id":operation,"document":"notes","tab_id":"t.0","action":"replace_text","fields":{"find":"Ciel verified marker","replacement":"New disposable marker"}}})).unwrap()).await.unwrap();
    assert_eq!(decide_apply(&f.setup, p).await["state"], "known_failure");
    let menu = f
        .setup
        .execute(SetupCommand::Menu { cursor: None })
        .await
        .unwrap();
    let row = &menu["menu"]["resources"][0];
    assert_eq!(row["write_activation"], "scoped");
    assert_eq!(row["write_test"], "known_failure");
    assert_eq!(row["write_scopes"][0]["provider_status"], 403);
    assert_eq!(
        f.provider.sends.load(std::sync::atomic::Ordering::SeqCst),
        2
    );
    assert_eq!(*f.provider.text.lock().unwrap(), "Ciel verified marker\n");
    server.abort();
}

#[tokio::test]
async fn clearing_an_empty_cell_cannot_manufacture_successful_write_test_evidence() {
    let provider = Arc::new(GridProvider::default());
    let registry=serde_json::from_value(json!({"version":"v1","documents":[],"spreadsheets":[{"alias":"budget","id":"fixture-sheet","readable":true,"create_tabs":false,"views":[{"name":"grid","sheet_id":0,"title":"Data","kind":"grid","range":"A1:A2","writable_range":"A2:A2","headers":{},"merges":[],"formulas":{}}]}]})).unwrap();
    let f = WriteFixture::with_registry(DocProvider::default(), provider.clone(), registry).await;
    let activation = id();
    let p=f.setup.execute(serde_json::from_value(json!({"action":"preview_write_activation","operation_id":activation,"resource":{"kind":"spreadsheet","alias":"budget","view":"grid"}})).unwrap()).await.unwrap();
    decide_apply(&f.setup, p).await;
    for value in [Value::Null, json!("")] {
        let operation = id();
        let result=f.setup.execute(serde_json::from_value(json!({"action":"preview_write_probe","operation_id":operation,"activation_id":activation,"change":{"kind":"grid","operation_id":operation,"spreadsheet":"budget","view":"grid","action":"update","fields":{"range":"A2:A2","values":[[value]]}}})).unwrap()).await;
        assert_eq!(result.unwrap_err().1, "write_probe_marker_required");
        assert!(f.journal.find(&operation).await.unwrap().is_none());
    }
    assert_eq!(provider.1.load(std::sync::atomic::Ordering::SeqCst), 0);
}
