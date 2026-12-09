//! Commands are awaited in process; a completed command does not imply an applied
//! write. Callers must inspect the returned operation state.

use super::{
    commands::{Command, Search},
    ports::WorkspacePort,
    writes::Writes,
};
use crate::domain::{
    error::{CoreError, ErrorKind},
    projection,
    registry::Registry,
};
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExecutionPolicy {
    Legacy,
    ReadOnly,
    ManagedWrites,
    Setup,
}

/// In-process command dispatch; no broker, queue, or transport dependency.
#[derive(Clone)]
pub struct CommandBus {
    pub(crate) registry: Arc<Registry>,
    pub(crate) source: Arc<dyn WorkspacePort>,
    pub(crate) owner: Arc<str>,
    pub(crate) writes: Option<Arc<Writes>>,
    policy: ExecutionPolicy,
    authority: Option<Arc<dyn super::ports::RuntimeAuthority>>,
    setup: Option<Arc<super::setup::RegistrySetup>>,
}
impl CommandBus {
    pub fn new(
        registry: Registry,
        owner: String,
        sheets: impl WorkspacePort + 'static,
    ) -> Result<Self, String> {
        registry.validate()?;
        if owner.is_empty() {
            return Err("owner must be configured".into());
        }
        Ok(Self {
            registry: Arc::new(registry),
            source: Arc::new(sheets),
            owner: owner.into(),
            writes: None,
            policy: ExecutionPolicy::Legacy,
            authority: None,
            setup: None,
        })
    }
    /// Compose the same bus with no provider client and only configuration commands.
    pub fn new_setup(setup: super::setup::RegistrySetup) -> Self {
        Self {
            registry: Arc::new(Registry {
                version: "setup-only".into(),
                spreadsheets: vec![],
                documents: vec![],
            }),
            owner: setup.owner().into(),
            source: Arc::new(NoWorkspace),
            writes: None,
            policy: ExecutionPolicy::Setup,
            authority: None,
            setup: Some(Arc::new(setup)),
        }
    }
    /// Explicit read-only construction is independent of coordinator enablement.
    pub fn new_read_only(
        registry: Registry,
        owner: String,
        source: impl WorkspacePort + 'static,
    ) -> Result<Self, String> {
        registry.validate_read_only()?;
        let mut bus = Self::new(registry, owner, source)?;
        bus.policy = ExecutionPolicy::ReadOnly;
        Ok(bus)
    }
    /// Attach authenticated setup management while retaining the admitted registry.
    ///
    /// Runtime composition must separately mount the setup protocol and retain
    /// protected authority. This never reloads a candidate as active source policy.
    ///
    /// # Errors
    /// Rejects legacy/setup buses, foreign owners and duplicate management.
    pub fn with_setup_management(
        mut self,
        mut setup: super::setup::RegistrySetup,
    ) -> Result<Self, String> {
        if !self.is_read_only()
            || self.setup.is_some()
            || setup.owner() != self.owner.as_ref()
            || setup.write_checks.is_some()
        {
            return Err("setup management requires the same admitted read-only owner".into());
        }
        setup.active_registry = Some(self.registry.clone());
        if let Some(checks) = &setup.read_checks {
            self.source = Arc::new(super::source_gate::ConfirmedSource {
                source: self.source.clone(),
                checks: checks.clone(),
            });
        }
        self.setup = Some(Arc::new(setup));
        Ok(self)
    }
    /// Compose the separately admitted workspace profile with independent write gates.
    /// This foundation is not host admission; protected startup supplies its authority.
    /// # Errors
    /// Denies changed read scope, missing checks, foreign owner or duplicate management.
    pub fn with_managed_write_runtime(
        mut self,
        registry: Registry,
        source: Arc<dyn WorkspacePort>,
        setup: super::setup::RegistrySetup,
    ) -> Result<Self, String> {
        if !self.is_read_only() || self.setup.is_some() || setup.owner() != self.owner.as_ref() {
            return Err("managed write binding".into());
        }
        registry.validate()?;
        let checks = setup
            .write_checks
            .clone()
            .ok_or("managed write checks required")?;
        let mut readonly = registry.clone();
        for doc in &mut readonly.documents {
            doc.writable = false;
        }
        for sheet in &mut readonly.spreadsheets {
            sheet.create_tabs = false;
            for view in &mut sheet.views {
                view.writable_range = None;
                view.write_schema = None;
            }
        }
        readonly.validate_read_only()?;
        if serde_json::to_value(&readonly).map_err(|_| "managed write registry")?
            != serde_json::to_value(self.registry.as_ref()).map_err(|_| "managed read registry")?
        {
            return Err("managed write read-scope mismatch".into());
        }
        let read = if let Some(read_checks) = &setup.read_checks {
            Arc::new(super::source_gate::ConfirmedSource {
                source: source.clone(),
                checks: read_checks.clone(),
            }) as Arc<dyn WorkspacePort>
        } else {
            return Err("managed read checks required".into());
        };
        self.source = Arc::new(super::source_write_gate::ManagedWriteSource {
            source,
            reads: read,
            checks,
        });
        // Keep confirmed read access separate from the independently gated effects.
        self.registry = Arc::new(registry);
        self.policy = ExecutionPolicy::ManagedWrites;
        let mut setup = setup;
        setup.active_registry = Some(Arc::new(readonly));
        self.setup = Some(Arc::new(setup));
        Ok(self)
    }
    pub(crate) fn is_read_only(&self) -> bool {
        self.policy == ExecutionPolicy::ReadOnly
    }
    pub(super) fn read_selection<'a>(
        &self,
        source: &'a crate::domain::registry::Spreadsheet,
        names: &[&str],
    ) -> Result<std::borrow::Cow<'a, crate::domain::registry::Spreadsheet>, CoreError> {
        if names.is_empty()
            || names.len() > 10
            || !names
                .iter()
                .all(|name| source.views.iter().any(|v| v.name == *name))
        {
            return Err(CoreError::invalid());
        }
        if self.setup.is_none() {
            return Ok(std::borrow::Cow::Borrowed(source));
        }
        // Managed reads select the requested admitted views. A revoked sibling
        // must neither be fetched nor block an unchanged view's source read.
        let mut selected = source.clone();
        selected.views.retain(|v| names.contains(&v.name.as_str()));
        Ok(std::borrow::Cow::Owned(selected))
    }
    /// Attach command-boundary authority checks only to the read-only profile.
    ///
    /// # Examples
    /// ```no_run
    /// # use secretary_core::application::{bus::CommandBus, ports::RuntimeAuthority};
    /// # fn attach(bus: CommandBus, guard: impl RuntimeAuthority + 'static) -> Result<(), String> {
    /// let bus = bus.with_runtime_authority(guard)?;
    /// # Ok(()) }
    /// ```
    /// # Errors
    /// Returns an error if the legacy policy or a second guard is supplied.
    pub fn with_runtime_authority(
        mut self,
        authority: impl super::ports::RuntimeAuthority + 'static,
    ) -> Result<Self, String> {
        if !self.is_read_only() || self.authority.is_some() {
            return Err("runtime authority requires an unguarded read-only bus".into());
        }
        self.authority = Some(Arc::new(authority));
        Ok(self)
    }
    pub fn with_writes(mut self, writes: Writes) -> Self {
        self.writes = Some(Arc::new(writes));
        self
    }
    pub(super) fn check_managed_capture(
        &self,
        change: &crate::domain::write_task::TaskCapture,
    ) -> Result<(), CoreError> {
        if self.policy != ExecutionPolicy::ManagedWrites {
            return Ok(());
        }
        let supported = match change {
            crate::domain::write_task::TaskCapture::Grid(c) => c.action == "update",
            crate::domain::write_task::TaskCapture::Document(c) => c.action == "replace_text",
            _ => false,
        };
        if !supported {
            return Err(CoreError(ErrorKind::Forbidden, "write_action_unsupported"));
        }
        Ok(())
    }
    pub(crate) fn task_writes(&self) -> Result<&Writes, CoreError> {
        if self.is_read_only() {
            return Err(CoreError(ErrorKind::Forbidden, "readonly_profile"));
        }
        let writes = self
            .writes
            .as_deref()
            .filter(|writes| writes.enabled && writes.tasks.is_some())
            .ok_or(CoreError(ErrorKind::Unavailable, "write_tasks_unavailable"))?;
        if writes
            .tasks
            .as_ref()
            .is_none_or(|ledger| ledger.owner() != self.owner.as_ref())
        {
            return Err(CoreError(ErrorKind::Unavailable, "write_task_binding"));
        }
        Ok(writes)
    }
    /// Dispatch within the current runtime authority and withhold results if it changes.
    ///
    /// # Errors
    /// Returns runtime-admission, validation or handler errors. A post-dispatch
    /// authority failure does not prove that a provider effect was never sent.
    pub async fn execute(&self, command: Command) -> Result<Value, CoreError> {
        self.check_authority()?;
        let result = self.dispatch(command).await;
        // Authority may change while awaiting I/O. Withholding a stale result is
        // deliberate; callers must consult the journal before attempting recovery.
        self.check_authority()?;
        result
    }

    pub(crate) fn check_authority(&self) -> Result<(), CoreError> {
        self.authority.as_ref().map_or(Ok(()), |guard| {
            guard
                .check()
                .map_err(|code| CoreError(ErrorKind::Unavailable, code))
        })
    }

    async fn dispatch(&self, command: Command) -> Result<Value, CoreError> {
        if self.policy == ExecutionPolicy::Setup {
            return match (command, self.setup.as_ref()) {
                (Command::Setup(command), Some(setup)) => setup.execute(command).await,
                _ => Err(CoreError(ErrorKind::Forbidden, "setup_profile")),
            };
        }
        match command {
            Command::Setup(command) => match self.setup.as_ref() {
                Some(setup) => setup.execute(command).await,
                None => Err(CoreError(ErrorKind::Forbidden, "setup_profile_required")),
            },
            Command::Cleanup(command) => {
                if self.is_read_only() {
                    return Err(CoreError(ErrorKind::Forbidden, "readonly_profile"));
                }
                let writes = self
                    .writes
                    .as_ref()
                    .ok_or(CoreError(ErrorKind::Unavailable, "cleanup_unavailable"))?;
                let ledger = writes
                    .tasks
                    .as_ref()
                    .filter(|ledger| ledger.owner() == self.owner.as_ref())
                    .ok_or(CoreError(ErrorKind::Unavailable, "cleanup_unavailable"))?;
                let _writer = writes.writer.lock().await;
                return ledger.cleanup(&command).await;
            }
            Command::TaskControl(command) => {
                return super::task_authority::control(self, command).await
            }
            Command::TaskExecute {
                member,
                confirmation,
            } => {
                return self
                    .task_writes()?
                    .execute_task(self, &member, confirmation.as_ref())
                    .await
            }
            other => return self.dispatch_standard(other).await,
        }
    }
    async fn dispatch_standard(&self, command: Command) -> Result<Value, CoreError> {
        // Approval credentials and an attached coordinator cannot elevate this policy.
        // Reconciliation is observation-only and keeps its separate operator authority.
        if self.is_read_only()
            && !matches!(
                &command,
                Command::DocsList
                    | Command::DocsDescribe(_)
                    | Command::DocsRead(_)
                    | Command::DocsSummary(_)
                    | Command::DocsSummaryMany(_)
                    | Command::DocsSearch(_)
                    | Command::List
                    | Command::Describe(_)
                    | Command::Read(_)
                    | Command::SheetSummary(_)
                    | Command::Search(_)
                    | Command::Reconcile { .. }
            )
        {
            return Err(CoreError(ErrorKind::Forbidden, "readonly_profile"));
        }
        let writes_enabled = self.writes.as_ref().is_some_and(|writes| writes.enabled);
        match command {
            Command::Setup(_)
            | Command::Cleanup(_)
            | Command::TaskControl(_)
            | Command::TaskExecute { .. } => {
                unreachable!("task commands routed above")
            }

            Command::DocsList => {
                let documents = self
                    .registry
                    .documents
                    .iter()
                    .filter(|document| document.readable)
                    .map(|document| {
                        json!({
                            "document": document.alias,
                            "id": document.id,
                            "readable": true,
                            "writable": document.writable && writes_enabled,
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(json!({
                    "documents": documents,
                    "mapping_version": self.registry.version,
                }))
            }
            Command::DocsDescribe(p) => super::documents::describe(self, &p.document).await,
            Command::DocsRead(p) => super::documents::read(self, p).await,
            Command::DocsSummary(p) => super::documents::summary_context(self, p).await,
            Command::DocsSummaryMany(p) => super::documents::summary_selected(self, p).await,
            Command::DocsSearch(p) => super::documents::search(self, p).await,
            Command::List => {
                let spreadsheets = self
                    .registry
                    .spreadsheets
                    .iter()
                    .filter(|spreadsheet| spreadsheet.readable)
                    .map(|spreadsheet| {
                        json!({
                            "spreadsheet": spreadsheet.alias,
                            "id": spreadsheet.id,
                            "readable": true,
                            "create_tabs": spreadsheet.create_tabs && writes_enabled,
                            "writable": writes_enabled && spreadsheet.views.iter()
                                .any(|view| view.structured() || view.writable_range.is_some()),
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(json!({
                    "spreadsheets": spreadsheets,
                    "mapping_version": self.registry.version,
                }))
            }
            Command::Describe(request) => {
                let spreadsheet = self.registry.lookup(&request.spreadsheet)?;
                Ok(json!({
                    "spreadsheet": spreadsheet.alias,
                    "id": spreadsheet.id,
                    "mapping_version": self.registry.version,
                    "views": spreadsheet.views,
                    "create_tabs": spreadsheet.create_tabs && writes_enabled,
                    "writable": writes_enabled && spreadsheet.views.iter()
                        .any(|view| view.structured() || view.writable_range.is_some()),
                }))
            }
            Command::Read(p) => read(self, &p.spreadsheet, &p.view, None, p.limit, p.cursor).await,
            Command::SheetSummary(p) => super::sheets_summary::summary(self, p).await,
            Command::Search(Search::Many(p)) => super::sheets_search::search(self, p).await,
            Command::Search(Search::One(p)) => {
                if p.query.is_empty() || p.query.len() > 256 {
                    return Err(CoreError::invalid());
                }
                read(
                    self,
                    &p.spreadsheet,
                    &p.view,
                    Some(p.query),
                    p.limit,
                    p.cursor,
                )
                .await
            }
            Command::Report(p) => {
                let s = self.registry.lookup(&p.spreadsheet)?;
                let book = self.source.read(s).await?;
                projection::validate(s, &book)?;
                projection::report(s, &book, &self.registry.version)
            }
            Command::Mutation(command) => self.writes()?.handle(self, command).await,
            Command::Approve {
                operation_id,
                approval,
            } => self.writes()?.approve(&operation_id, approval).await,
            Command::Reconcile { operation_id } => {
                self.writes()?.reconcile(self, &operation_id).await
            }
        }
    }
    fn writes(&self) -> Result<&Writes, CoreError> {
        self.writes
            .as_deref()
            .ok_or(CoreError(ErrorKind::Forbidden, "writes_disabled"))
    }
}
struct NoWorkspace;
impl WorkspacePort for NoWorkspace {
    fn read<'a>(
        &'a self,
        _: &'a crate::domain::registry::Spreadsheet,
    ) -> super::ports::PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async { Err(CoreError(ErrorKind::Forbidden, "setup_profile")) })
    }
    fn write_values<'a>(
        &'a self,
        _: &'a crate::domain::registry::Spreadsheet,
        _: &'a crate::domain::registry::View,
        _: &'a crate::domain::operation::Preview,
        _: Option<usize>,
    ) -> super::ports::PortFuture<'a, super::ports::WriteOutcome> {
        Box::pin(async { super::ports::WriteOutcome::Rejected })
    }
}
async fn read(
    state: &CommandBus,
    spreadsheet: &str,
    view: &str,
    query: Option<String>,
    limit: Option<usize>,
    cursor: Option<String>,
) -> Result<Value, CoreError> {
    let limit = limit.unwrap_or(50);
    if limit == 0 || limit > 100 {
        return Err(CoreError::invalid());
    }
    let s = state.registry.lookup(spreadsheet)?;
    let v = s
        .views
        .iter()
        .find(|v| v.name == view)
        .ok_or_else(CoreError::invalid)?;
    let selected = state.read_selection(s, &[&v.name])?;
    let workbook = state.source.read(&selected).await?;
    projection::validate(&selected, &workbook)?;
    let fingerprint = projection::fingerprint(&workbook);
    // Cursor binds the source revision and full query, preventing pagination over changed data.
    let binding = projection::read_binding(
        &s.id,
        view,
        query.as_deref(),
        &state.registry.version,
        &fingerprint,
    );
    let offset = if let Some(c) = cursor {
        let (b, n) = c.split_once(':').ok_or_else(CoreError::invalid)?;
        if b != binding {
            return Err(CoreError(ErrorKind::Conflict, "stale_cursor"));
        }
        n.parse::<usize>().map_err(|_| CoreError::invalid())?
    } else {
        0
    };
    let mut records = projection::project(s, v, &workbook, &state.registry.version)?;
    if let Some(q) = query {
        let q = q.to_lowercase();
        records.retain(|r| literal_match(&r["fields"], &q));
    }
    if offset > records.len() {
        return Err(CoreError::invalid());
    }
    let end = offset.saturating_add(limit).min(records.len());
    Ok(
        json!({"records":records[offset..end],"next_cursor":if end<records.len(){Some(format!("{binding}:{end}"))}else{None},"source_revision":fingerprint,"mapping_version":state.registry.version,"retrieved_at":chrono::Utc::now().to_rfc3339()}),
    )
}

pub(super) fn literal_match(value: &Value, query: &str) -> bool {
    match value {
        Value::String(s) => s.to_lowercase().contains(query),
        Value::Number(n) => n.to_string().contains(query),
        Value::Bool(b) => b.to_string().contains(query),
        Value::Array(a) => a.iter().any(|v| literal_match(v, query)),
        Value::Object(o) => o.values().any(|v| literal_match(v, query)),
        _ => false,
    }
}
