//! Public Core integration with synthetic host/provider ports; no live admission claim.
use super::*;
use crate::{
    application::{
        bus::CommandBus,
        commands::Command,
        ports::{RuntimeAuthority, WorkspacePort, WriteOutcome},
        read_budget::ReadTaskLedger,
        setup::RegistrySetup,
        source_checks::SourceReadChecks,
        source_writes::SourceWrites,
        task_authority::{DispatchConfirmation, TaskLedger, TaskMember},
        writes::Writes,
    },
    domain::{
        operation::Preview,
        registry::{Document, Registry, Spreadsheet, View},
    },
    infrastructure::{
        journal::{
            read_budget::JournalReadTasks, source_checks::JournalReadChecks,
            write_tasks::JournalWriteTasks,
        },
        setup_registry::SetupRegistry,
    },
};
use serde_json::{json, Value};
use std::{
    os::unix::fs::PermissionsExt,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};
#[derive(Clone, Default)]
struct Provider {
    body: Arc<Mutex<String>>,
    sends: Arc<AtomicUsize>,
}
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
        Box::pin(async { WriteOutcome::Rejected })
    }
    fn read_document<'a>(&'a self, d: &'a Document) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move {
            Ok(
                json!({"documentId":d.id,"title":"Disposable","revisionId":format!("r{}",self.sends.load(Ordering::SeqCst)),"tabs":[{"tabProperties":{"tabId":"t.0","title":"Main"},"documentTab":{"body":{"content":[{"paragraph":{"elements":[{"textRun":{"content":*self.body.lock().unwrap()}}]}}]}}}]}),
            )
        })
    }
    fn write_document<'a>(
        &'a self,
        _: &'a Document,
        p: &'a Preview,
    ) -> PortFuture<'a, WriteOutcome> {
        Box::pin(async move {
            self.sends.fetch_add(1, Ordering::SeqCst);
            *self.body.lock().unwrap() = p.after["text"].as_str().unwrap().into();
            WriteOutcome::Accepted
        })
    }
}
struct Host;
impl RuntimeAuthority for Host {
    fn check(&self) -> Result<(), &'static str> {
        Ok(())
    }
}
impl DispatchConfirmation for Host {
    fn confirm<'a>(
        &'a self,
        _: &'a TaskMember,
        _: &'a str,
    ) -> PortFuture<'a, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }
}
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
async fn setup(bus: &CommandBus, value: Value) -> Value {
    bus.execute(Command::Setup(serde_json::from_value(value).unwrap()))
        .await
        .unwrap()
}
async fn apply(bus: &CommandBus, p: Value) -> Value {
    let operation = p["operation_id"].clone();
    setup(bus,json!({"action":"decide","operation_id":operation,"preview_digest":p["preview_digest"],"decision":"approve"})).await;
    setup(bus, json!({"action":"apply","operation_id":operation})).await
}
async fn task(bus: &CommandBus, value: Value) -> Value {
    bus.execute(Command::TaskControl(serde_json::from_value(value).unwrap()))
        .await
        .unwrap()
}

#[tokio::test]
async fn managed_workspace_retains_read_usage_and_runs_only_confirmed_supported_task_effects() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let target = Arc::new(SetupRegistry::open(&path).unwrap());
    let journal = Journal::open_setup_bound(&path, "owner", "agent")
        .await
        .unwrap();
    let setup_only = RegistrySetup::new(
        "owner".into(),
        "agent".into(),
        id(),
        Arc::new(journal.clone()),
        target.clone(),
    )
    .unwrap();
    let bus = CommandBus::new_setup(setup_only);
    let registration=setup(&bus,json!({"action":"preview","operation_id":id(),"selection":{"resources":[{"kind":"document","alias":"notes","id":"fixture-doc","permission":"read_write"}]}})).await;
    apply(&bus, registration).await;
    let activation=setup(&bus,json!({"action":"preview_activation","operation_id":id(),"resources":[{"kind":"document","alias":"notes"}]})).await;
    let activation_id = activation["operation_id"].as_str().unwrap().to_owned();
    let readonly: Registry = serde_json::from_value(activation["after"].clone()).unwrap();
    apply(&bus, activation).await;
    drop(bus);
    drop(journal);
    let journal = Journal::open_workspace_from_setup(
        &path,
        "owner",
        "deployment-1",
        "agent",
        &activation_id,
        &readonly,
    )
    .await
    .unwrap();
    let tasks = JournalWriteTasks::open_managed(
        journal.clone(),
        "owner",
        "deployment-1",
        "agent",
        &"a".repeat(64),
    )
    .await
    .unwrap();
    let budget = Arc::new(
        JournalReadTasks::open(
            journal.clone(),
            "owner",
            "deployment-1",
            serde_json::from_str(include_str!(
                "../../../../../../config/read-budget-policy.example.json"
            ))
            .unwrap(),
        )
        .await
        .unwrap(),
    );
    budget.create(serde_json::from_value(json!({"calls":16,"rows":10,"document_characters":8192,"output_bytes":524288,"in_flight":1})).unwrap()).await.unwrap();
    let provider = Provider::default();
    *provider.body.lock().unwrap() = "Disposable\n".into();
    let scope = ReadCheckScope::new(
        "owner".into(),
        "agent".into(),
        "deployment-1".into(),
        "synthetic@example.invalid".into(),
    )
    .unwrap();
    let reads = SourceReadChecks::new(
        scope.clone(),
        Arc::new(readonly.clone()),
        Arc::new(provider.clone()),
        budget.clone(),
        Arc::new(
            JournalReadChecks::open(journal.clone(), &scope)
                .await
                .unwrap(),
        ),
        target.clone(),
    )
    .unwrap();
    let mut registry = readonly.clone();
    registry.documents[0].writable = true;
    let writes = Writes::with_task_ledger(tasks, true);
    let mut checks = SourceWrites::new(
        scope.clone(),
        registry.clone(),
        Arc::new(provider.clone()),
        Arc::new(
            JournalWriteChecks::open(journal.clone(), &scope)
                .await
                .unwrap(),
        ),
        target.clone(),
        Arc::new(Host),
    )
    .unwrap();
    checks.writer = writes.writer.clone();
    let manager = RegistrySetup::new(
        "owner".into(),
        "agent".into(),
        id(),
        Arc::new(journal.clone()),
        target.clone(),
    )
    .unwrap()
    .with_read_checks(reads)
    .unwrap()
    .with_write_checks(checks)
    .unwrap();
    let bus = CommandBus::new_read_only(readonly.clone(), "owner".into(), provider.clone())
        .unwrap()
        .with_managed_write_runtime(registry.clone(), Arc::new(provider.clone()), manager)
        .unwrap()
        .with_writes(writes);
    let check = setup(
        &bus,
        json!({"action":"check_access","resource":{"kind":"document","alias":"notes"}}),
    )
    .await;
    let p=setup(&bus,json!({"action":"preview_confirmation","operation_id":id(),"check_id":check["result"]["data"]["check_id"]})).await;
    apply(&bus, p).await;
    let conditional=setup(&bus,json!({"action":"preview_write_activation","operation_id":id(),"resource":{"kind":"document","alias":"notes"},"tab_id":"t.0"})).await;
    let conditional_id = conditional["operation_id"].clone();
    apply(&bus, conditional).await;
    let operation = id();
    let p=setup(&bus,json!({"action":"preview_write_probe","operation_id":operation,"activation_id":conditional_id,"change":{"kind":"document","operation_id":operation,"document":"notes","tab_id":"t.0","action":"replace_text","fields":{"find":"Disposable","replacement":"Verified"}}})).await;
    assert_eq!(apply(&bus, p).await["state"], "applied");
    let p = setup(
        &bus,
        json!({"action":"preview_write_confirmation","operation_id":id(),"probe_id":operation}),
    )
    .await;
    apply(&bus, p).await;
    let context = json!({"gateway_instance":"synthetic-gateway","agent_id":"agent","session_key":"owner-session","session_id":"owner-conversation"});
    let proposal=task(&bus,json!({"action":"propose","context":context,"scope":{"objective":"Replace verified marker","mapping_version":registry.version,"targets":[{"kind":"document","document":"notes","document_id":"fixture-doc","tab_id":"t.0"}],"max_operations":3}})).await;
    let task_id = proposal["task_id"].clone();
    let active=task(&bus,json!({"action":"decide","task_id":task_id,"context":context,"scope_digest":proposal["scope_digest"],"grant_revision":proposal["grant_revision"],"decision":"approve"})).await;
    let operation = id();
    let captured=task(&bus,json!({"action":"capture","task_id":task_id,"context":context,"change":{"kind":"document","operation_id":operation,"document":"notes","tab_id":"t.0","action":"replace_text","fields":{"find":"Verified","replacement":"Ordinary edit"}}})).await;
    assert_eq!(captured["state"], "previewed");
    let member=serde_json::from_value(json!({"task_id":task_id,"context":context,"grant_revision":active["grant_revision"],"operation_id":operation})).unwrap();
    let result = bus
        .execute(Command::TaskExecute {
            member,
            confirmation: Arc::new(Host),
        })
        .await
        .unwrap();
    assert_eq!(result["state"], "applied");
    assert_eq!(provider.sends.load(Ordering::SeqCst), 2);
    let charged = budget.status().await.unwrap();
    assert_eq!(charged["charged"]["calls"], 1);
    let menu = setup(&bus, json!({"action":"menu"})).await;
    assert_eq!(menu["menu"]["resources"][0]["write_activation"], "scoped");
    drop(bus);
    drop(budget);
    drop(journal);
    let journal = Journal::open_workspace_from_setup(
        &path,
        "owner",
        "deployment-1",
        "agent",
        &activation_id,
        &readonly,
    )
    .await
    .unwrap();
    let budget = JournalReadTasks::open(
        journal.clone(),
        "owner",
        "deployment-1",
        serde_json::from_str(include_str!(
            "../../../../../../config/read-budget-policy.example.json"
        ))
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(budget.status().await.unwrap()["charged"]["calls"], 1);
    let records = JournalWriteChecks::open(journal.clone(), &scope)
        .await
        .unwrap();
    let retained = records.records().await.unwrap();
    assert_eq!(retained.len(), 1);
    assert!(records.active(&retained[0].target).await.unwrap().is_some());
    let restarted = JournalWriteTasks::open_managed(
        journal.clone(),
        "owner",
        "deployment-1",
        "agent",
        &"a".repeat(64),
    )
    .await
    .unwrap();
    let context = serde_json::from_value(context).unwrap();
    let review = restarted
        .review(task_id.as_str().unwrap(), &context)
        .await
        .unwrap();
    assert_eq!(review["phase"], "suspended");
    assert_eq!(review["admitted_operations"], 1);
    let rotated = ReadCheckScope::new(
        "owner".into(),
        "agent".into(),
        "deployment-1".into(),
        "rotated@example.invalid".into(),
    )
    .unwrap();
    let rotated = JournalWriteChecks::open(journal.clone(), &rotated)
        .await
        .unwrap();
    assert!(rotated.active(&retained[0].target).await.unwrap().is_none());
    assert_eq!(budget.status().await.unwrap()["charged"]["calls"], 1);
    assert_eq!(provider.sends.load(Ordering::SeqCst), 2);
}
