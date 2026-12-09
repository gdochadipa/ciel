//! Mutation coordination behind the command bus. Domain rules decide legal
//! transitions; the journal commits them; provider ports perform and observe effects.

use crate::{
    application::{
        bus::CommandBus,
        commands::{Approval, MutationCommand},
        ports::{OperationStore, WriteOutcome},
    },
    domain::{
        error::{CoreError, ErrorKind},
        operation::{OperationState, Outcome, Preview, ResourceKind},
        projection, write_model,
    },
};
use serde_json::Value;
use std::sync::Arc;
/// Shared mutation coordinator. Bus clones retain this instance and its writer lock.
pub struct Writes {
    pub journal: Arc<dyn OperationStore>,
    pub enabled: bool,
    pub(crate) writer: Arc<tokio::sync::Mutex<()>>,
    pub(super) tasks: Option<Arc<dyn super::task_authority::TaskLedger>>,
}
impl Writes {
    pub fn new(journal: impl OperationStore + 'static, enabled: bool) -> Self {
        Self {
            journal: Arc::new(journal),
            enabled,
            writer: Arc::new(tokio::sync::Mutex::new(())),
            tasks: None,
        }
    }
    /// Compose scoped authority with its exact paired journal. No production gate is enabled.
    /// ```no_run
    /// # fn attach(ledger: impl secretary_core::application::task_authority::TaskLedger + 'static) {
    /// let writes = secretary_core::writes::Writes::with_task_ledger(ledger, false);
    /// # }
    /// ```
    pub fn with_task_ledger(
        ledger: impl super::task_authority::TaskLedger + 'static,
        enabled: bool,
    ) -> Self {
        let journal = ledger.operations();
        Self {
            journal,
            enabled,
            writer: Arc::new(tokio::sync::Mutex::new(())),
            tasks: Some(Arc::new(ledger)),
        }
    }
    pub(crate) fn task_owner(&self) -> Option<&str> {
        self.tasks.as_ref().map(|ledger| ledger.owner())
    }
    pub async fn handle(
        &self,
        bus: &CommandBus,
        command: MutationCommand,
    ) -> Result<Value, CoreError> {
        let result = self.dispatch(bus, command).await;
        if let Err(error) = &result {
            self.journal.audit(None, error.1).await?;
        }
        result
    }
    async fn dispatch(
        &self,
        bus: &CommandBus,
        command: MutationCommand,
    ) -> Result<Value, CoreError> {
        if let MutationCommand::History(request) = &command {
            let cursor = request
                .cursor
                .as_ref()
                .map(|cursor| cursor.parse::<usize>().map_err(|_| CoreError::invalid()))
                .transpose()?
                .unwrap_or(0);
            return self
                .journal
                .history(
                    request.operation_id.as_deref(),
                    request.limit.unwrap_or(50),
                    cursor,
                )
                .await;
        }
        // Scoped composition has one execution authority. Legacy mutation routes
        // must not bypass task membership or unresolved-source fences with a new ID.
        if self.tasks.is_some() {
            return Err(CoreError(ErrorKind::Forbidden, "task_dispatch_required"));
        }
        if !self.enabled {
            return Err(CoreError(ErrorKind::Forbidden, "writes_disabled"));
        }
        // Keep preflight and observation under the same writer so replays cannot
        // race dispatch.
        let _guard = self.writer.lock().await;
        match command {
            MutationCommand::TabPreview(change) => self.tab_preview(bus, change).await,
            MutationCommand::TabCreate(commit) => self.tab_create(bus, &commit.operation_id).await,
            MutationCommand::DocsPreview(change) => self.docs_preview(bus, change).await,
            MutationCommand::DocsApply(commit) => self.docs_apply(bus, &commit.operation_id).await,
            MutationCommand::Preview(change) => self.preview_sheet(bus, change).await,
            MutationCommand::Append(commit) => {
                self.commit_sheet(bus, &commit.operation_id, "append").await
            }
            MutationCommand::Update(commit) => {
                self.commit_sheet(bus, &commit.operation_id, "update").await
            }
            MutationCommand::History(_) => unreachable!("history handled before write gate"),
        }
    }
    // The caller holds the shared writer while these helpers run. Acquiring it
    // again here would deadlock instead of coordinating another mutation.
    async fn preview_sheet(
        &self,
        bus: &CommandBus,
        change: write_model::Change,
    ) -> Result<Value, CoreError> {
        if !write_model::valid_id(&change.operation_id) {
            return Err(CoreError::invalid());
        }
        if let Some(existing_operation) = self.journal.find(&change.operation_id).await? {
            if !write_model::matches_request(&existing_operation.preview, &change, &bus.owner) {
                return Err(CoreError(ErrorKind::Conflict, "operation_conflict"));
            }
            return Ok(existing_operation
                .preview
                .public(existing_operation.state.as_str()));
        }
        let spreadsheet = bus.registry.lookup(&change.spreadsheet)?;
        let view = spreadsheet
            .views
            .iter()
            .find(|view| view.name == change.view)
            .ok_or_else(CoreError::invalid)?;
        if view.kind == crate::domain::registry::Kind::Grid {
            return self.grid_preview(bus, change).await;
        }
        write_model::validate_fields(view, &change.fields, change.action == "append")?;
        let workbook = bus.source.read(spreadsheet).await?;
        projection::validate(spreadsheet, &workbook)?;
        let generated_id = uuid::Uuid::new_v4().to_string();
        let context = write_model::PreparationContext {
            new_record_id: &generated_id,
            expires_at: chrono::Utc::now().timestamp() + 300,
        };
        let preview = write_model::prepare(
            &change,
            &bus.owner,
            spreadsheet,
            view,
            &workbook,
            &bus.registry.version,
            &context,
        )?;
        let preview = self.journal.create(preview).await?;
        Ok(preview.public("previewed"))
    }

    async fn commit_sheet(
        &self,
        bus: &CommandBus,
        operation_id: &str,
        action: &str,
    ) -> Result<Value, CoreError> {
        if !write_model::valid_id(operation_id) {
            return Err(CoreError::invalid());
        }
        let existing_operation = self.journal.get(operation_id).await?;
        if !matches!(
            existing_operation.preview.resource_kind,
            ResourceKind::Sheets | ResourceKind::SheetsGrid
        ) || existing_operation.preview.actor.as_str() != bus.owner.as_ref()
            || existing_operation.preview.action != action
        {
            return Err(CoreError(ErrorKind::Conflict, "operation_action_mismatch"));
        }
        if existing_operation.state == OperationState::Applied {
            return Ok(existing_operation.preview.public("applied"));
        }
        // Commit applying before any provider effect. A crash from here requires
        // observation, even if the request never reached the provider.
        let operation = self.journal.begin_apply(operation_id).await?;
        let outcome = if operation.preview.resource_kind == ResourceKind::SheetsGrid {
            self.apply_grid(bus, &operation.preview).await
        } else {
            self.apply_structured(bus, &operation.preview).await
        };
        let finished = self.journal.finish(operation_id, outcome).await?;
        Ok(finished.preview.public(finished.state.as_str()))
    }

    async fn apply_structured(&self, bus: &CommandBus, preview: &Preview) -> Outcome {
        if preview.mapping_version != bus.registry.version {
            return Outcome::Conflict;
        }
        let spreadsheet = match bus.registry.lookup(&preview.spreadsheet) {
            Ok(spreadsheet) => spreadsheet,
            Err(_) => return Outcome::Conflict,
        };
        let view = match spreadsheet.views.iter().find(|view| {
            view.name == preview.view && view.structured() && view.write_schema.is_some()
        }) {
            Some(view) => view,
            None => return Outcome::Conflict,
        };
        let workbook = match bus.source.read(spreadsheet).await {
            Ok(workbook) => workbook,
            Err(_) => return Outcome::KnownFailure,
        };
        if projection::validate(spreadsheet, &workbook).is_err()
            || projection::fingerprint(&workbook) != preview.source_revision
        {
            return Outcome::Conflict;
        }
        let rows = match write_model::rows(spreadsheet, view, &workbook) {
            Ok(rows) => rows,
            Err(_) => return Outcome::Conflict,
        };
        // Preflight detects duplicate identities and retains the exact approved target after reordering.
        let row = if preview.action == "update" {
            match rows.iter().find(|row| row.record_id == preview.record_id) {
                Some(row) if row.fields == preview.before => Some(row.row),
                _ => return Outcome::Conflict,
            }
        } else {
            if rows.iter().any(|row| {
                row.record_id == preview.record_id
                    || row.operation_id == preview.operation_id
                    || row.row >= 1001
            }) {
                return Outcome::Conflict;
            }
            None
        };
        match bus
            .source
            .write_values(spreadsheet, view, preview, row)
            .await
        {
            WriteOutcome::Rejected => Outcome::KnownFailure,
            WriteOutcome::Uncertain => Outcome::Uncertain,
            WriteOutcome::Accepted => self.observe_structured(bus, preview).await,
        }
    }
    async fn observe_structured(&self, bus: &CommandBus, preview: &Preview) -> Outcome {
        let spreadsheet = match bus.registry.lookup(&preview.spreadsheet) {
            Ok(spreadsheet) => spreadsheet,
            Err(_) => return Outcome::Reconciliation,
        };
        let view = match spreadsheet
            .views
            .iter()
            .find(|view| view.name == preview.view && view.structured())
        {
            Some(view) => view,
            None => return Outcome::Reconciliation,
        };
        let workbook = match bus.source.read(spreadsheet).await {
            Ok(workbook) => workbook,
            Err(_) => return Outcome::Reconciliation,
        };
        if projection::validate(spreadsheet, &workbook).is_err() {
            return Outcome::Reconciliation;
        }
        let rows = match write_model::rows(spreadsheet, view, &workbook) {
            Ok(rows) => rows,
            Err(_) => return Outcome::Reconciliation,
        };
        let found = rows
            .iter()
            .find(|row| row.operation_id == preview.operation_id);
        match found {
            Some(row) if row.record_id == preview.record_id && row.fields == preview.after => {
                Outcome::Applied
            }
            Some(_) => Outcome::Conflict,
            None => Outcome::Reconciliation,
        }
    }
    pub async fn approve(
        &self,
        operation_id: &str,
        approval: Approval,
    ) -> Result<Value, CoreError> {
        if !self.enabled {
            self.journal
                .audit(Some(operation_id), "writes_disabled")
                .await?;
            return Err(CoreError(ErrorKind::Forbidden, "writes_disabled"));
        }
        if self.tasks.is_some() {
            self.journal.audit(None, "task_dispatch_required").await?;
            return Err(CoreError(ErrorKind::Forbidden, "task_dispatch_required"));
        }
        let result = async {
            if !matches!(approval.decision.as_str(), "approve" | "reject")
                || !write_model::valid_id(operation_id)
            {
                return Err(CoreError::invalid());
            }
            let _guard = self.writer.lock().await;
            if self.journal.get(operation_id).await?.preview.resource_kind == ResourceKind::Registry
            {
                return Err(CoreError(ErrorKind::Forbidden, "setup_profile_required"));
            }
            let operation = self
                .journal
                .approve(operation_id, &approval.preview_digest, &approval.decision)
                .await?;
            Ok(operation.preview.public(operation.state.as_str()))
        }
        .await;
        if let Err(error) = &result {
            self.journal.audit(Some(operation_id), error.1).await?
        }
        result
    }
    pub async fn reconcile(
        &self,
        bus: &CommandBus,
        operation_id: &str,
    ) -> Result<Value, CoreError> {
        let _guard = self.writer.lock().await;
        let operation = self.journal.get(operation_id).await?;
        if operation.preview.resource_kind == ResourceKind::Registry {
            return Err(CoreError(ErrorKind::Forbidden, "setup_profile_required"));
        }
        if operation.state == OperationState::Applied {
            return Ok(operation.preview.public(operation.state.as_str()));
        }
        if !matches!(
            operation.state,
            OperationState::Uncertain | OperationState::Reconciliation | OperationState::Applying
        ) {
            return Err(CoreError(ErrorKind::Conflict, "operation_not_reconcilable"));
        }
        // Reconciliation only observes retained intent; it never re-enters apply.
        let outcome = if operation.preview.resource_kind == ResourceKind::GoogleDocs {
            self.observe_document(bus, &operation.preview).await
        } else if operation.preview.resource_kind == ResourceKind::SheetsTab {
            self.observe_tab(bus, &operation.preview).await
        } else if operation.preview.resource_kind == ResourceKind::SheetsGrid {
            self.observe_grid(bus, &operation.preview).await
        } else {
            self.observe_structured(bus, &operation.preview).await
        };
        let operation = self.journal.finish(operation_id, outcome).await?;
        Ok(operation.preview.public(operation.state.as_str()))
    }
}
