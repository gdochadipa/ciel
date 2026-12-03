//! Conditional write activation and exact probes share the durable operation FSM.
use super::ports::{
    OperationStore, PortFuture, RegistrySetupPort, RuntimeAuthority, WorkspacePort, WriteOutcome,
};
use crate::domain::{
    error::{CoreError, ErrorKind},
    operation::{Operation, OperationState, Outcome, Preview, ResourceKind},
    registry::Registry,
    source_activation::ActivationResource,
    source_checks::ReadCheckScope,
    source_writes::{WriteProbe, WriteReadiness, WriteTarget},
    write_task::TaskCapture,
};
use serde_json::{json, Value};
use std::sync::Arc;

/// Paired metadata in the same journal, not an independent execution state machine.
pub trait WriteCheckStore: Send + Sync {
    /// Context bound to this evidence store.
    fn scope_key(&self) -> &str;
    /// Initialize or observe a monotonic permission epoch without resetting it.
    fn epoch<'a>(&'a self, target: &'a WriteTarget) -> PortFuture<'a, Result<u64, CoreError>>;
    /// Fence changed grants after a registry publication, idempotently per operation.
    fn invalidate<'a>(
        &'a self,
        operation: &'a str,
        registry: &'a Registry,
    ) -> PortFuture<'a, Result<(), CoreError>>;
    /// Exact operation store paired with probe metadata.
    fn operations(&self) -> Arc<dyn OperationStore>;
    /// Atomically persist probe intent and metadata after checking activation consent.
    fn register<'a>(
        &'a self,
        record: &'a WriteProbe,
        preview: Preview,
    ) -> PortFuture<'a, Result<Preview, CoreError>>;
    /// Publish acknowledgement only for an applied source operation and exact consent.
    fn confirm<'a>(
        &'a self,
        probe: &'a str,
        operation: &'a str,
    ) -> PortFuture<'a, Result<Outcome, CoreError>>;
    /// Persist optional provider status independently of the source outcome.
    fn record_status<'a>(
        &'a self,
        operation: &'a str,
        status: u16,
    ) -> PortFuture<'a, Result<(), CoreError>>;
    /// Observe unresolved effects on this physical file, excluding the current intent.
    fn unresolved<'a>(
        &'a self,
        target: &'a WriteTarget,
        exclude: &'a str,
    ) -> PortFuture<'a, Result<bool, CoreError>>;
    /// Recheck the accepted native task dispatch after OAuth preparation.
    fn ordinary_permitted<'a>(
        &'a self,
        preview: &'a Preview,
    ) -> PortFuture<'a, Result<bool, CoreError>>;
    /// Return only a source-applied probe whose exact acknowledgement also applied.
    fn active<'a>(
        &'a self,
        target: &'a WriteTarget,
    ) -> PortFuture<'a, Result<Option<WriteProbe>, CoreError>>;
    /// List at most the bounded deployment probe budget, newest first.
    fn records(&self) -> PortFuture<'_, Result<Vec<WriteProbe>, CoreError>>;
    /// Load probe metadata only; arbitrary operation IDs cannot become evidence.
    fn probe<'a>(&'a self, id: &'a str) -> PortFuture<'a, Result<WriteProbe, CoreError>>;
}

struct EffectFence {
    scope: ReadCheckScope,
    registry: Arc<Registry>,
    store: Arc<dyn WriteCheckStore>,
    saved: Arc<dyn RegistrySetupPort>,
    authority: Arc<dyn RuntimeAuthority>,
}
impl super::ports::WriteEffectFence for EffectFence {
    fn permit<'a>(&'a self, p: &'a Preview) -> PortFuture<'a, Result<(), CoreError>> {
        Box::pin(async move {
            let resource = match (p.resource_kind, p.action.as_str()) {
                (ResourceKind::SheetsGrid, "update") => ActivationResource::Spreadsheet {
                    alias: p.spreadsheet.clone(),
                    view: Some(p.view.clone()),
                },
                (ResourceKind::GoogleDocs, "replace_text") => ActivationResource::Document {
                    alias: p.spreadsheet.clone(),
                },
                _ => return Err(CoreError(ErrorKind::Forbidden, "write_action_unsupported")),
            };
            let tab = (p.resource_kind == ResourceKind::GoogleDocs).then_some(p.view.as_str());
            let target = resolve_target(
                &self.registry,
                self.saved.as_ref(),
                self.authority.as_ref(),
                &resource,
                tab,
            )?;
            let op = self.store.operations().get(&p.operation_id).await?;
            if op.state != OperationState::Applying
                || op.preview.preview_digest != p.preview_digest
                || op.preview.actor != self.scope.owner
                || serde_json::to_value(&op.preview).map_err(|_| CoreError::invalid())?
                    != serde_json::to_value(p).map_err(|_| CoreError::invalid())?
            {
                return Err(CoreError(ErrorKind::Forbidden, "write_dispatch_required"));
            }
            if self.store.unresolved(&target, &p.operation_id).await? {
                return Err(CoreError(
                    ErrorKind::Conflict,
                    "write_probe_reconciliation_required",
                ));
            }
            match self.store.probe(&p.operation_id).await {
                Ok(probe)
                    if probe.target.key() == target.key()
                        && self.store.epoch(&target).await? == probe.epoch => {}
                Ok(_) => return Err(CoreError(ErrorKind::Forbidden, "write_check_scope")),
                Err(e) if e.0 == ErrorKind::NotFound => {
                    if self.store.active(&target).await?.is_none()
                        || !self.store.ordinary_permitted(p).await?
                    {
                        return Err(CoreError(
                            ErrorKind::Forbidden,
                            "write_confirmation_required",
                        ));
                    }
                }
                Err(e) => return Err(e),
            }
            resolve_target(
                &self.registry,
                self.saved.as_ref(),
                self.authority.as_ref(),
                &resource,
                tab,
            )?;
            Ok(())
        })
    }
}
fn resolve_target(
    registry: &Registry,
    saved: &dyn RegistrySetupPort,
    authority: &dyn RuntimeAuthority,
    resource: &ActivationResource,
    tab: Option<&str>,
) -> Result<WriteTarget, CoreError> {
    authority
        .check()
        .map_err(|e| CoreError(ErrorKind::Unavailable, e))?;
    let target = WriteTarget::from_registry(registry, resource, tab)?;
    let current = saved
        .snapshot()?
        .registry
        .ok_or(CoreError(ErrorKind::Forbidden, "source_permission_revoked"))?;
    let desired = WriteTarget::from_registry(&current, resource, tab)
        .map_err(|_| CoreError(ErrorKind::Forbidden, "source_permission_revoked"))?;
    if desired.key() != target.key() {
        return Err(CoreError(ErrorKind::Forbidden, "source_permission_revoked"));
    }
    Ok(target)
}

/// Composition foundation; the production caller must supply protected authority.
pub struct SourceWrites {
    pub(super) scope: ReadCheckScope,
    registry: Arc<Registry>,
    source: Arc<dyn WorkspacePort>,
    store: Arc<dyn WriteCheckStore>,
    saved: Arc<dyn RegistrySetupPort>,
    authority: Arc<dyn RuntimeAuthority>,
    pub(crate) writer: Arc<tokio::sync::Mutex<()>>,
}
impl SourceWrites {
    /// Bind one immutable write snapshot to its actual source, store and host guard.
    /// Data supplied here is not proof of production admission.
    /// # Errors
    /// Rejects invalid registry, missing grants and mismatched evidence scope.
    pub fn new(
        scope: ReadCheckScope,
        registry: Registry,
        source: Arc<dyn WorkspacePort>,
        store: Arc<dyn WriteCheckStore>,
        saved: Arc<dyn RegistrySetupPort>,
        authority: Arc<dyn RuntimeAuthority>,
    ) -> Result<Self, CoreError> {
        registry.validate().map_err(|_| CoreError::invalid())?;
        if scope.key() != store.scope_key() {
            return Err(CoreError(ErrorKind::Forbidden, "write_check_scope"));
        }
        Ok(Self {
            scope,
            registry: Arc::new(registry),
            source,
            store,
            saved,
            authority,
            writer: Arc::new(tokio::sync::Mutex::new(())),
        })
    }
    pub(super) fn current_target(
        &self,
        resource: &ActivationResource,
        tab: Option<&str>,
    ) -> Result<WriteTarget, CoreError> {
        self.target(resource, tab)
    }
    fn target(
        &self,
        resource: &ActivationResource,
        tab: Option<&str>,
    ) -> Result<WriteTarget, CoreError> {
        resolve_target(
            &self.registry,
            self.saved.as_ref(),
            self.authority.as_ref(),
            resource,
            tab,
        )
    }
    /// A source-free final-send guard sharing the same immutable context and journal.
    pub fn effect_fence(&self) -> Arc<dyn super::ports::WriteEffectFence> {
        Arc::new(EffectFence {
            scope: self.scope.clone(),
            registry: self.registry.clone(),
            store: self.store.clone(),
            saved: self.saved.clone(),
            authority: self.authority.clone(),
        })
    }
    /// Replace the bootstrap client only during trusted composition, before serving.
    pub fn with_effect_source(mut self, source: Arc<dyn WorkspacePort>) -> Self {
        self.source = source;
        self
    }
    pub(super) async fn activation_preview(
        &self,
        id: &str,
        resource: &ActivationResource,
        tab: Option<&str>,
        generation: &str,
    ) -> Result<Value, CoreError> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err(CoreError::invalid());
        }
        let target = self.target(resource, tab)?;
        let epoch = self.store.epoch(&target).await?;
        let fields = json!({"agent_id":self.scope.agent,"generation":generation,"write_scope":self.scope.key(),"target":target,"write_epoch":epoch});
        let store = self.store.operations();
        if let Some(old) = store.find(id).await? {
            if old.preview.action != "request_write_activation" || old.preview.fields != fields {
                return Err(CoreError(ErrorKind::Conflict, "operation_conflict"));
            }
            return Ok(Self::public(&old));
        }
        let preview = store
            .create(Preview {
                resource_kind: ResourceKind::Registry,
                operation_id: id.into(),
                actor: self.scope.owner.clone(),
                spreadsheet: "ciel-registry".into(),
                view: "conditional-write-activation".into(),
                action: "request_write_activation".into(),
                record_id: String::new(),
                fields,
                before: Value::Null,
                after: json!({"target":target,"activate_after_success":true}),
                mapping_version: self.registry.version.clone(),
                source_revision: target.key(),
                expires_at: chrono::Utc::now().timestamp() + 900,
                preview_digest: String::new(),
            })
            .await?;
        Ok(Self::public(&Operation {
            preview,
            state: OperationState::Previewed,
        }))
    }
    pub(super) async fn confirmation_preview(
        &self,
        id: &str,
        probe: &str,
        generation: &str,
    ) -> Result<Value, CoreError> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err(CoreError::invalid());
        }
        let record = self.store.probe(probe).await?;
        self.require_target(&record.target)?;
        if self.store.epoch(&record.target).await? != record.epoch {
            return Err(CoreError(ErrorKind::Conflict, "write_grant_revoked"));
        }
        let store = self.store.operations();
        let result = store.get(probe).await?;
        if let Some(confirmation) = &record.confirmation_id {
            if store.get(confirmation).await?.state == OperationState::Applied {
                return Ok(
                    json!({"state":"unchanged","write_activation":"active","probe_id":probe,"confirmation_id":confirmation}),
                );
            }
            return Err(CoreError(
                ErrorKind::Conflict,
                "write_confirmation_reconciliation_required",
            ));
        }
        if result.state != OperationState::Applied {
            return Err(CoreError(
                ErrorKind::Conflict,
                "write_probe_not_confirmable",
            ));
        }
        let fields = json!({"agent_id":self.scope.agent,"generation":generation,"write_scope":self.scope.key(),"probe_id":probe,"activation_id":record.activation_id,"target":record.target});
        if let Some(old) = store.find(id).await? {
            if old.preview.action != "confirm_write_check" || old.preview.fields != fields {
                return Err(CoreError(ErrorKind::Conflict, "operation_conflict"));
            }
            return Ok(Self::public(&old));
        }
        let before = json!({"probe_id":probe,"target":record.target,"write_activation":"awaiting_confirmation"});
        let mut after = before.clone();
        after["write_activation"] = json!("active");
        let preview = store
            .create(Preview {
                resource_kind: ResourceKind::Registry,
                operation_id: id.into(),
                actor: self.scope.owner.clone(),
                spreadsheet: "ciel-registry".into(),
                view: "write-check".into(),
                action: "confirm_write_check".into(),
                record_id: String::new(),
                fields,
                before,
                after,
                mapping_version: self.registry.version.clone(),
                source_revision: result.preview.preview_digest,
                expires_at: chrono::Utc::now().timestamp() + 900,
                preview_digest: String::new(),
            })
            .await?;
        Ok(Self::public(&Operation {
            preview,
            state: OperationState::Previewed,
        }))
    }
    fn require_target(&self, target: &WriteTarget) -> Result<(), CoreError> {
        if self
            .target(&target.resource, target.tab_id.as_deref())?
            .key()
            != target.key()
        {
            return Err(CoreError(ErrorKind::Conflict, "write_check_scope"));
        }
        Ok(())
    }
    pub(super) async fn invalidate(&self, id: &str, registry: &Registry) -> Result<(), CoreError> {
        self.store.invalidate(id, registry).await
    }
    pub(super) async fn require_active(&self, target: &WriteTarget) -> Result<(), CoreError> {
        self.require_target(target)?;
        if self.store.active(target).await?.is_none() {
            return Err(CoreError(
                ErrorKind::Forbidden,
                "write_confirmation_required",
            ));
        }
        Ok(())
    }
    pub(super) async fn annotate(&self, menu: &mut Value) -> Result<(), CoreError> {
        let records = self.store.records().await?;
        for row in menu["resources"]
            .as_array_mut()
            .ok_or(CoreError::invalid())?
        {
            row["write_activation"] = json!("inactive");
            row["supported_write_actions"] = json!([]);
            row["write_scopes"] = json!([]);
            if row["permission"] != "read_write" {
                continue;
            }
            let Some(alias) = row["alias"].as_str() else {
                continue;
            };
            let alias = alias.to_owned();
            let supported = if row["kind"] == "document" {
                self.registry
                    .document(&alias)
                    .is_ok_and(|d| d.writable && row["id"] == d.id)
            } else {
                self.target(
                    &ActivationResource::Spreadsheet {
                        alias: alias.clone(),
                        view: row["view"].as_str().map(str::to_owned),
                    },
                    None,
                )
                .is_ok()
            };
            if !supported {
                row["write_activation"] = json!(if row["read_activation_supported"] == false {
                    "unsupported"
                } else {
                    "not_admitted"
                });
                row["write_guidance"]=json!("Protected editing supports admitted literal grid views and simple Docs replacement. Structured actions require separate future support.");
                continue;
            }
            let mut scopes = Vec::new();
            let mut seen = std::collections::BTreeSet::new();
            for record in &records {
                let selected = match &record.target.resource {
                    ActivationResource::Document { alias: a } => {
                        row["kind"] == "document" && a == &alias
                    }
                    ActivationResource::Spreadsheet { alias: a, view } => {
                        row["kind"] == "spreadsheet" && a == &alias && row["view"] == json!(view)
                    }
                };
                if !selected || !seen.insert(record.target.key()) {
                    continue;
                }
                let valid = self.require_target(&record.target).is_ok()
                    && self.store.epoch(&record.target).await? == record.epoch;
                let operation = self.store.operations().get(&record.operation_id).await?;
                let active = valid && self.store.active(&record.target).await?.is_some();
                scopes.push(json!({"target":record.target,"probe_id":record.operation_id,
                    "state":if !valid{json!("revoked")}else if active{json!("active")}else{json!(WriteReadiness::from_operation(operation.state,false))},
                    "write_test":if operation.state==OperationState::Applied{"passed"}else{operation.state.as_str()},"provider_status":record.provider_status}));
            }
            row["supported_write_actions"] = if row["kind"] == "document" {
                json!(["replace_text"])
            } else {
                json!(["update"])
            };
            if scopes.iter().any(|s| s["state"] == "active") {
                row["write_activation"] = json!(if row["kind"] == "document" {
                    "scoped"
                } else {
                    "active"
                });
                // Current Ciel authority and the latest connectivity test are
                // independent: a later failure must remain visible, never green.
                if let Some(scope) = scopes.first() {
                    row["write_test"] = scope["write_test"].clone();
                }
            } else if let Some(scope) = scopes.first() {
                row["write_activation"] = scope["state"].clone();
            }
            row["write_scopes"] = json!(scopes);
        }
        Ok(())
    }
    pub(super) async fn reconcile_confirmation(
        &self,
        operation: &Operation,
    ) -> Result<Value, CoreError> {
        let id = operation.preview.fields["probe_id"]
            .as_str()
            .ok_or(CoreError::invalid())?;
        let record = self.store.probe(id).await?;
        let outcome = if record.confirmation_id.as_deref() == Some(&operation.preview.operation_id)
        {
            Outcome::Applied
        } else {
            Outcome::Reconciliation
        };
        let result = self
            .store
            .operations()
            .finish(&operation.preview.operation_id, outcome)
            .await?;
        self.public_current(&result).await
    }
    pub(super) async fn probe_record(&self, id: &str) -> Result<WriteProbe, CoreError> {
        self.store.probe(id).await
    }
    pub(super) async fn probe_preview(
        &self,
        id: &str,
        activation: &str,
        change: TaskCapture,
        generation: &str,
    ) -> Result<Value, CoreError> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err(CoreError::invalid());
        }
        let store = self.store.operations();
        let consent = store.get(activation).await?;
        if consent.state != OperationState::Applied
            || consent.preview.action != "request_write_activation"
            || consent.preview.actor != self.scope.owner
            || consent.preview.fields["write_scope"] != self.scope.key()
        {
            return Err(CoreError(ErrorKind::Forbidden, "write_activation_required"));
        }
        let target: WriteTarget = serde_json::from_value(consent.preview.fields["target"].clone())
            .map_err(|_| CoreError::invalid())?;
        self.require_target(&target)?;
        let epoch = self.store.epoch(&target).await?;
        if consent.preview.fields["write_epoch"] != epoch {
            return Err(CoreError(ErrorKind::Conflict, "write_grant_revoked"));
        }
        let old = store.find(id).await?;
        if let Some(old) = old {
            let linked = self.store.probe(id).await?;
            let matches = match &change {
                TaskCapture::Grid(c) => {
                    crate::domain::write_model::matches_request(&old.preview, c, &self.scope.owner)
                }
                TaskCapture::Document(c) => {
                    crate::domain::documents::matches(&old.preview, c, &self.scope.owner)
                }
                _ => false,
            };
            if !matches || linked.activation_id != activation || linked.target.key() != target.key()
            {
                return Err(CoreError(ErrorKind::Conflict, "operation_conflict"));
            }
            return self.probe_public(&old).await;
        }
        if self.store.unresolved(&target, id).await? {
            return Err(CoreError(
                ErrorKind::Conflict,
                "write_probe_reconciliation_required",
            ));
        }
        let preview = match change {
            TaskCapture::Document(c)
                if c.operation_id == id
                    && c.action == "replace_text"
                    && target.tab_id.as_deref() == Some(&c.tab_id) =>
            {
                let doc = self.registry.document(&c.document)?;
                let selected = WriteTarget::from_registry(
                    &self.registry,
                    &ActivationResource::Document {
                        alias: c.document.clone(),
                    },
                    Some(&c.tab_id),
                )?;
                if selected.key() != target.key() {
                    return Err(CoreError(ErrorKind::Forbidden, "write_check_scope"));
                }
                let data = self.source.read_document(doc).await?;
                let snapshot = crate::domain::documents::snapshot(doc, &data)?;
                crate::domain::documents::prepare(
                    &c,
                    doc,
                    &snapshot,
                    &self.scope.owner,
                    &self.registry.version,
                    chrono::Utc::now().timestamp() + 900,
                )?
            }
            TaskCapture::Grid(c) if c.operation_id == id => {
                let selected = WriteTarget::from_registry(
                    &self.registry,
                    &ActivationResource::Spreadsheet {
                        alias: c.spreadsheet.clone(),
                        view: Some(c.view.clone()),
                    },
                    None,
                )?;
                if selected.key() != target.key() {
                    return Err(CoreError(ErrorKind::Forbidden, "write_check_scope"));
                }
                let mut sheet = self.registry.lookup(&c.spreadsheet)?.clone();
                sheet.views.retain(|v| v.name == c.view);
                let view = sheet.views.first().ok_or(CoreError::invalid())?;
                let (range, after) = crate::domain::grids::target(view, &c)?;
                // An empty/clear no-op cannot demonstrate an observed write effect.
                if after == json!([[null]]) || after == json!([[{"stringValue":""}]]) {
                    return Err(CoreError(
                        ErrorKind::InvalidInput,
                        "write_probe_marker_required",
                    ));
                }
                crate::domain::grids::registered_targets(&sheet, view, range)?;
                let data = self.source.read(&sheet).await?;
                crate::domain::projection::validate(&sheet, &data)?;
                let before = crate::domain::grids::snapshot(view, &data, range)?;
                if before != json!([[null]]) && before != json!([[{"stringValue":""}]]) {
                    return Err(CoreError(
                        ErrorKind::Forbidden,
                        "write_probe_empty_cell_required",
                    ));
                }
                Preview {
                    resource_kind: ResourceKind::SheetsGrid,
                    operation_id: id.into(),
                    actor: self.scope.owner.clone(),
                    spreadsheet: c.spreadsheet,
                    view: c.view,
                    action: c.action,
                    record_id: format!("{}:{}", sheet.id, view.sheet_id),
                    fields: c.fields,
                    before,
                    after,
                    mapping_version: self.registry.version.clone(),
                    source_revision: crate::domain::projection::fingerprint(&data),
                    expires_at: chrono::Utc::now().timestamp() + 900,
                    preview_digest: String::new(),
                }
            }
            _ => return Err(CoreError(ErrorKind::Forbidden, "write_action_unsupported")),
        };
        self.require_target(&target)?;
        let record = WriteProbe {
            target,
            activation_id: activation.into(),
            operation_id: id.into(),
            generation: generation.into(),
            epoch,
            provider_status: None,
            confirmation_id: None,
        };
        let preview = self.store.register(&record, preview).await?;
        self.probe_public(&Operation {
            preview,
            state: OperationState::Previewed,
        })
        .await
    }
    pub(super) async fn public_current(&self, operation: &Operation) -> Result<Value, CoreError> {
        let mut value = Self::public(operation);
        if operation.preview.action == "confirm_write_check"
            && operation.state == OperationState::Applied
        {
            let target: WriteTarget =
                serde_json::from_value(operation.preview.fields["target"].clone())
                    .map_err(|_| CoreError::invalid())?;
            let active =
                self.require_target(&target).is_ok() && self.store.active(&target).await?.is_some();
            value["write_activation"] = json!(if active { "active" } else { "inactive" });
        }
        Ok(value)
    }
    pub(super) async fn probe_public(&self, operation: &Operation) -> Result<Value, CoreError> {
        let record = self.store.probe(&operation.preview.operation_id).await?;
        let mut value = operation.preview.public(operation.state.as_str());
        value["write_probe"] = json!(record);
        let current = self.require_target(&record.target).is_ok()
            && self.store.epoch(&record.target).await? == record.epoch;
        let active = current && self.store.active(&record.target).await?.is_some();
        value["write_activation"] = if current {
            json!(WriteReadiness::from_operation(operation.state, active))
        } else {
            json!("inactive")
        };
        value["write_test"] = json!(if operation.state == OperationState::Applied {
            "passed"
        } else {
            operation.state.as_str()
        });
        Ok(value)
    }
    pub(super) async fn apply_confirmation(
        &self,
        operation: &Operation,
    ) -> Result<Value, CoreError> {
        let target: WriteTarget =
            serde_json::from_value(operation.preview.fields["target"].clone())
                .map_err(|_| CoreError::invalid())?;
        self.require_target(&target)?;
        let probe = operation.preview.fields["probe_id"]
            .as_str()
            .ok_or(CoreError::invalid())?;
        let store = self.store.operations();
        store.begin_apply(&operation.preview.operation_id).await?;
        let outcome = self
            .store
            .confirm(probe, &operation.preview.operation_id)
            .await?;
        let result = store
            .finish(&operation.preview.operation_id, outcome)
            .await?;
        self.public_current(&result).await
    }
    pub(super) async fn apply_probe(&self, operation: &Operation) -> Result<Value, CoreError> {
        let record = self.store.probe(&operation.preview.operation_id).await?;
        if operation.state == OperationState::Applied {
            return self.probe_public(operation).await;
        }
        self.require_target(&record.target)?;
        if self.store.epoch(&record.target).await? != record.epoch {
            return Err(CoreError(ErrorKind::Conflict, "write_grant_revoked"));
        }
        let store = self.store.operations();
        let operation = store.begin_apply(&operation.preview.operation_id).await?;
        let outcome = self.dispatch_probe(&record, &operation.preview).await;
        if let Some(status) = self
            .source
            .take_write_status(&operation.preview.operation_id)
        {
            self.store
                .record_status(&operation.preview.operation_id, status)
                .await?;
        }
        let result = store
            .finish(&operation.preview.operation_id, outcome)
            .await?;
        self.probe_public(&result).await
    }
    async fn dispatch_probe(&self, record: &WriteProbe, p: &Preview) -> Outcome {
        if self.require_target(&record.target).is_err()
            || p.mapping_version != self.registry.version
        {
            return Outcome::Conflict;
        }
        let effect = match record.target.family {
            crate::domain::source_writes::WriteFamily::DocsReplace => {
                let doc = match self.registry.document(&p.spreadsheet) {
                    Ok(d) => d,
                    Err(_) => return Outcome::Conflict,
                };
                let data = match self
                    .source
                    .read_document(doc)
                    .await
                    .and_then(|v| crate::domain::documents::snapshot(doc, &v))
                {
                    Ok(v) => v,
                    Err(_) => return Outcome::KnownFailure,
                };
                if data.revision != p.source_revision
                    || !data
                        .tabs
                        .iter()
                        .any(|t| t.id == p.view && json!(t.text) == p.before["text"] && t.editable)
                {
                    return Outcome::Conflict;
                }
                if super::ports::WriteEffectFence::permit(self.effect_fence().as_ref(), p)
                    .await
                    .is_err()
                {
                    return Outcome::KnownFailure;
                }
                self.source.write_document(doc, p).await
            }
            crate::domain::source_writes::WriteFamily::GridUpdate => {
                let mut sheet = match self.registry.lookup(&p.spreadsheet) {
                    Ok(s) => s.clone(),
                    Err(_) => return Outcome::Conflict,
                };
                sheet.views.retain(|v| v.name == p.view);
                let Some(view) = sheet.views.first() else {
                    return Outcome::Conflict;
                };
                let data = match self.source.read(&sheet).await {
                    Ok(v) => v,
                    Err(_) => return Outcome::KnownFailure,
                };
                let Some(range) = p.fields["range"].as_str() else {
                    return Outcome::Conflict;
                };
                if crate::domain::projection::validate(&sheet, &data).is_err()
                    || crate::domain::projection::fingerprint(&data) != p.source_revision
                    || !matches!(crate::domain::grids::snapshot(view,&data,range),Ok(v) if v==p.before)
                {
                    return Outcome::Conflict;
                }
                if super::ports::WriteEffectFence::permit(self.effect_fence().as_ref(), p)
                    .await
                    .is_err()
                {
                    return Outcome::KnownFailure;
                }
                self.source.write_grid(&sheet, p).await
            }
        };
        match effect {
            WriteOutcome::Rejected => Outcome::KnownFailure,
            WriteOutcome::Uncertain => Outcome::Uncertain,
            WriteOutcome::Accepted => self.observe_probe(record, p).await,
        }
    }
    async fn observe_probe(&self, record: &WriteProbe, p: &Preview) -> Outcome {
        if self.require_target(&record.target).is_err() {
            return Outcome::Reconciliation;
        }
        let observed = match record.target.family {
            crate::domain::source_writes::WriteFamily::DocsReplace => {
                let Ok(doc) = self.registry.document(&p.spreadsheet) else {
                    return Outcome::Conflict;
                };
                let Ok(data) = self
                    .source
                    .read_document(doc)
                    .await
                    .and_then(|v| crate::domain::documents::snapshot(doc, &v))
                else {
                    return Outcome::Reconciliation;
                };
                match data.tabs.iter().find(|t| t.id == p.view) {
                    Some(tab) => json!({"text":tab.text}),
                    None => return Outcome::Conflict,
                }
            }
            crate::domain::source_writes::WriteFamily::GridUpdate => {
                let Ok(mut sheet) = self.registry.lookup(&p.spreadsheet).cloned() else {
                    return Outcome::Conflict;
                };
                sheet.views.retain(|v| v.name == p.view);
                let Some(view) = sheet.views.first() else {
                    return Outcome::Conflict;
                };
                let Ok(data) = self.source.read(&sheet).await else {
                    return Outcome::Reconciliation;
                };
                if data["spreadsheetId"] != sheet.id {
                    return Outcome::Conflict;
                }
                let Some(range) = p.fields["range"].as_str() else {
                    return Outcome::Conflict;
                };
                match crate::domain::grids::snapshot(view, &data, range) {
                    Ok(v) => v,
                    Err(_) => return Outcome::Reconciliation,
                }
            }
        };
        if self.require_target(&record.target).is_err() {
            return Outcome::Reconciliation;
        }
        if observed == p.after {
            Outcome::Applied
        } else if observed == p.before {
            Outcome::Reconciliation
        } else {
            Outcome::Conflict
        }
    }
    pub(super) async fn reconcile_probe(&self, operation: &Operation) -> Result<Value, CoreError> {
        let record = self.store.probe(&operation.preview.operation_id).await?;
        let outcome = self.observe_probe(&record, &operation.preview).await;
        let result = self
            .store
            .operations()
            .finish(&operation.preview.operation_id, outcome)
            .await?;
        self.probe_public(&result).await
    }
    pub(super) async fn apply_activation(&self, operation: &Operation) -> Result<Value, CoreError> {
        let target: WriteTarget =
            serde_json::from_value(operation.preview.fields["target"].clone())
                .map_err(|_| CoreError::invalid())?;
        let current = self.target(&target.resource, target.tab_id.as_deref())?;
        if current.key() != target.key()
            || operation.preview.fields["write_scope"] != self.scope.key()
            || operation.preview.fields["write_epoch"] != self.store.epoch(&target).await?
        {
            return Err(CoreError(ErrorKind::Conflict, "write_check_scope"));
        }
        let store = self.store.operations();
        store.begin_apply(&operation.preview.operation_id).await?;
        let result = store
            .finish(
                &operation.preview.operation_id,
                crate::domain::operation::Outcome::Applied,
            )
            .await?;
        Ok(Self::public(&result))
    }
    pub(super) fn public(operation: &Operation) -> Value {
        let mut value = operation.preview.public(operation.state.as_str());
        value["write_test"] = json!(if operation.preview.action == "confirm_write_check" {
            "passed"
        } else {
            "not_checked"
        });
        value["write_activation"] = json!(if operation.preview.action == "confirm_write_check"
            && operation.state == OperationState::Applied
        {
            "active"
        } else {
            "awaiting_test"
        });
        value
    }
}
