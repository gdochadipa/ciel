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
        state: &CommandBus,
        command: MutationCommand,
    ) -> Result<Value, CoreError> {
        let result = self.dispatch(state, command).await;
        if let Err(e) = &result {
            self.journal.audit(None, e.1).await?;
        }
        result
    }
    async fn dispatch(
        &self,
        state: &CommandBus,
        command: MutationCommand,
    ) -> Result<Value, CoreError> {
        if let MutationCommand::History(p) = &command {
            let cursor = p
                .cursor
                .as_ref()
                .map(|c| c.parse::<usize>().map_err(|_| CoreError::invalid()))
                .transpose()?
                .unwrap_or(0);
            return self
                .journal
                .history(p.operation_id.as_deref(), p.limit.unwrap_or(50), cursor)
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
            MutationCommand::TabPreview(c) => self.tab_preview(state, c).await,
            MutationCommand::TabCreate(c) => self.tab_create(state, &c.operation_id).await,
            MutationCommand::DocsPreview(c) => self.docs_preview(state, c).await,
            MutationCommand::DocsApply(p) => self.docs_apply(state, &p.operation_id).await,
            MutationCommand::Preview(change) => self.preview_sheet(state, change).await,
            MutationCommand::Append(commit) => {
                self.commit_sheet(state, &commit.operation_id, "append")
                    .await
            }
            MutationCommand::Update(commit) => {
                self.commit_sheet(state, &commit.operation_id, "update")
                    .await
            }
            MutationCommand::History(_) => unreachable!("history handled before write gate"),
        }
    }
    // The caller holds the shared writer while these helpers run. Acquiring it
    // again here would deadlock instead of coordinating another mutation.
    async fn preview_sheet(
        &self,
        state: &CommandBus,
        change: write_model::Change,
    ) -> Result<Value, CoreError> {
        if !write_model::valid_id(&change.operation_id) {
            return Err(CoreError::invalid());
        }
        if let Some(old) = self.journal.find(&change.operation_id).await? {
            if !write_model::matches_request(&old.preview, &change, &state.owner) {
                return Err(CoreError(ErrorKind::Conflict, "operation_conflict"));
            }
            return Ok(old.preview.public(old.state.as_str()));
        }
        let spreadsheet = state.registry.lookup(&change.spreadsheet)?;
        let view = spreadsheet
            .views
            .iter()
            .find(|view| view.name == change.view)
            .ok_or_else(CoreError::invalid)?;
        if view.kind == crate::domain::registry::Kind::Grid {
            return self.grid_preview(state, change).await;
        }
        write_model::validate_fields(view, &change.fields, change.action == "append")?;
        let book = state.source.read(spreadsheet).await?;
        projection::validate(spreadsheet, &book)?;
        let generated_id = uuid::Uuid::new_v4().to_string();
        let context = write_model::PreparationContext {
            new_record_id: &generated_id,
            expires_at: chrono::Utc::now().timestamp() + 300,
        };
        let preview = write_model::prepare(
            &change,
            &state.owner,
            spreadsheet,
            view,
            &book,
            &state.registry.version,
            &context,
        )?;
        let preview = self.journal.create(preview).await?;
        Ok(preview.public("previewed"))
    }

    async fn commit_sheet(
        &self,
        state: &CommandBus,
        id: &str,
        action: &str,
    ) -> Result<Value, CoreError> {
        if !write_model::valid_id(id) {
            return Err(CoreError::invalid());
        }
        let old = self.journal.get(id).await?;
        if !matches!(
            old.preview.resource_kind,
            ResourceKind::Sheets | ResourceKind::SheetsGrid
        ) || old.preview.actor.as_str() != state.owner.as_ref()
            || old.preview.action != action
        {
            return Err(CoreError(ErrorKind::Conflict, "operation_action_mismatch"));
        }
        if old.state == OperationState::Applied {
            return Ok(old.preview.public("applied"));
        }
        // Commit applying before any provider effect. A crash from here requires
        // observation, even if the request never reached the provider.
        let operation = self.journal.begin_apply(id).await?;
        let outcome = if operation.preview.resource_kind == ResourceKind::SheetsGrid {
            self.apply_grid(state, &operation.preview).await
        } else {
            self.apply_structured(state, &operation.preview).await
        };
        let finished = self.journal.finish(id, outcome).await?;
        Ok(finished.preview.public(finished.state.as_str()))
    }

    async fn apply_structured(&self, state: &CommandBus, preview: &Preview) -> Outcome {
        if preview.mapping_version != state.registry.version {
            return Outcome::Conflict;
        }
        let spreadsheet = match state.registry.lookup(&preview.spreadsheet) {
            Ok(spreadsheet) => spreadsheet,
            Err(_) => return Outcome::Conflict,
        };
        let view = match spreadsheet.views.iter().find(|view| {
            view.name == preview.view && view.structured() && view.write_schema.is_some()
        }) {
            Some(view) => view,
            None => return Outcome::Conflict,
        };
        let book = match state.source.read(spreadsheet).await {
            Ok(b) => b,
            Err(_) => return Outcome::KnownFailure,
        };
        if projection::validate(spreadsheet, &book).is_err()
            || projection::fingerprint(&book) != preview.source_revision
        {
            return Outcome::Conflict;
        }
        let rows = match write_model::rows(spreadsheet, view, &book) {
            Ok(rows) => rows,
            Err(_) => return Outcome::Conflict,
        };
        // Preflight detects duplicate identities and retains the exact approved target after reordering.
        let row = if preview.action == "update" {
            match rows.iter().find(|r| r.record_id == preview.record_id) {
                Some(r) if r.fields == preview.before => Some(r.row),
                _ => return Outcome::Conflict,
            }
        } else {
            if rows.iter().any(|r| {
                r.record_id == preview.record_id
                    || r.operation_id == preview.operation_id
                    || r.row >= 1001
            }) {
                return Outcome::Conflict;
            }
            None
        };
        match state
            .source
            .write_values(spreadsheet, view, preview, row)
            .await
        {
            WriteOutcome::Rejected => Outcome::KnownFailure,
            WriteOutcome::Uncertain => Outcome::Uncertain,
            WriteOutcome::Accepted => self.observe_structured(state, preview).await,
        }
    }
    async fn observe_structured(&self, state: &CommandBus, preview: &Preview) -> Outcome {
        let spreadsheet = match state.registry.lookup(&preview.spreadsheet) {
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
        let book = match state.source.read(spreadsheet).await {
            Ok(b) => b,
            Err(_) => return Outcome::Reconciliation,
        };
        if projection::validate(spreadsheet, &book).is_err() {
            return Outcome::Reconciliation;
        }
        let rows = match write_model::rows(spreadsheet, view, &book) {
            Ok(r) => r,
            Err(_) => return Outcome::Reconciliation,
        };
        let found = rows.iter().find(|r| r.operation_id == preview.operation_id);
        match found {
            Some(r) if r.record_id == preview.record_id && r.fields == preview.after => {
                Outcome::Applied
            }
            Some(_) => Outcome::Conflict,
            None => Outcome::Reconciliation,
        }
    }
    pub async fn approve(&self, id: &str, p: Approval) -> Result<Value, CoreError> {
        if !self.enabled {
            self.journal.audit(Some(id), "writes_disabled").await?;
            return Err(CoreError(ErrorKind::Forbidden, "writes_disabled"));
        }
        if self.tasks.is_some() {
            self.journal.audit(None, "task_dispatch_required").await?;
            return Err(CoreError(ErrorKind::Forbidden, "task_dispatch_required"));
        }
        let result = async {
            if !matches!(p.decision.as_str(), "approve" | "reject") || !write_model::valid_id(id) {
                return Err(CoreError::invalid());
            }
            let _guard = self.writer.lock().await;
            if self.journal.get(id).await?.preview.resource_kind == ResourceKind::Registry {
                return Err(CoreError(ErrorKind::Forbidden, "setup_profile_required"));
            }
            let op = self
                .journal
                .approve(id, &p.preview_digest, &p.decision)
                .await?;
            Ok(op.preview.public(op.state.as_str()))
        }
        .await;
        if let Err(e) = &result {
            self.journal.audit(Some(id), e.1).await?
        }
        result
    }
    pub async fn reconcile(&self, state: &CommandBus, id: &str) -> Result<Value, CoreError> {
        let _guard = self.writer.lock().await;
        let op = self.journal.get(id).await?;
        if op.preview.resource_kind == ResourceKind::Registry {
            return Err(CoreError(ErrorKind::Forbidden, "setup_profile_required"));
        }
        if op.state == OperationState::Applied {
            return Ok(op.preview.public(op.state.as_str()));
        }
        if !matches!(
            op.state,
            OperationState::Uncertain | OperationState::Reconciliation | OperationState::Applying
        ) {
            return Err(CoreError(ErrorKind::Conflict, "operation_not_reconcilable"));
        }
        // Reconciliation only observes retained intent; it never re-enters apply.
        let outcome = if op.preview.resource_kind == ResourceKind::GoogleDocs {
            self.observe_document(state, &op.preview).await
        } else if op.preview.resource_kind == ResourceKind::SheetsTab {
            self.observe_tab(state, &op.preview).await
        } else if op.preview.resource_kind == ResourceKind::SheetsGrid {
            self.observe_grid(state, &op.preview).await
        } else {
            self.observe_structured(state, &op.preview).await
        };
        let op = self.journal.finish(id, outcome).await?;
        Ok(op.preview.public(op.state.as_str()))
    }
}
