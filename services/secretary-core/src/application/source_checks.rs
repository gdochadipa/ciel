//! Diagnostic reads share admitted source access and the existing read-task budget.
use super::{
    ports::{PortFuture, RegistrySetupPort, WorkspacePort},
    read_budget::{self, ReadTaskLedger},
};
use crate::domain::{
    documents,
    error::{CoreError, ErrorKind},
    projection,
    registry::Registry,
    source_activation::ActivationResource,
    source_checks::{
        fingerprint, ReadCheckOutcome, ReadCheckRecord, ReadCheckScope, ReadCheckTarget,
    },
};
use serde_json::{json, Value};
use std::sync::Arc;

/// Receipt persistence in the admitted operation journal, never a second database.
pub trait ReadCheckStore: Send + Sync {
    /// Configured opaque evidence context.
    fn scope_key(&self) -> &str;
    /// Inspect one retained receipt in this exact scope.
    fn get<'a>(&'a self, id: &'a str) -> PortFuture<'a, Result<ReadCheckRecord, CoreError>>;
    /// Commit only the matching applying owner acknowledgement, without source IO.
    fn confirm<'a>(&'a self, id: &'a str, operation: &'a str)
        -> PortFuture<'a, ConfirmationEffect>;
    /// Observe historical acknowledgement in its immutable operation-bound scope.
    fn confirmed<'a>(
        &'a self,
        id: &'a str,
        operation: &'a str,
        scope: &'a str,
    ) -> PortFuture<'a, Result<bool, CoreError>>;
    /// Persist observed test metadata and advance only its exact target's head.
    fn record(&self, record: ReadCheckRecord)
        -> PortFuture<'_, Result<ReadCheckRecord, CoreError>>;
    /// Inspect the current test for an exact registered definition.
    fn latest<'a>(
        &'a self,
        target: &'a ReadCheckTarget,
    ) -> PortFuture<'a, Result<Option<ReadCheckRecord>, CoreError>>;
    /// Inspect the retained owner acknowledgement, independently of later diagnostics.
    fn acknowledged<'a>(
        &'a self,
        target: &'a ReadCheckTarget,
    ) -> PortFuture<'a, Result<Option<ReadCheckRecord>, CoreError>>;
}

/// Local acknowledgement publication; ambiguous completion is inspection-only.
#[derive(Clone, Copy)]
pub enum ConfirmationEffect {
    /// Exact acknowledgement is durably present.
    Applied,
    /// Receipt/target/decision changed; no effect was made.
    Conflict,
    /// Storage failed before a commit could occur.
    KnownFailure,
    /// Commit may have succeeded; inspect the receipt rather than resend.
    Uncertain,
}

/// Connection checks cannot choose credentials, reset budgets or activate access.
pub struct SourceReadChecks {
    pub(super) scope: ReadCheckScope,
    registry: Arc<Registry>,
    source: Arc<dyn WorkspacePort>,
    budget: Arc<dyn ReadTaskLedger>,
    store: Arc<dyn ReadCheckStore>,
    saved: Arc<dyn RegistrySetupPort>,
}
impl SourceReadChecks {
    pub(super) async fn confirmation_record(&self, id: &str) -> Result<ReadCheckRecord, CoreError> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err(CoreError::invalid());
        }
        let record = self.store.get(id).await?;
        let target = self.target(&record.target.resource)?;
        let current = self.store.latest(&target).await?;
        if target.key()? != record.target.key()? || current.as_ref().is_none_or(|r| r.id != id) {
            return Err(CoreError(ErrorKind::Conflict, "source_check_stale"));
        }
        if !record.confirmable(chrono::Utc::now().timestamp())
            && record.confirmation_operation.is_none()
        {
            return Err(CoreError(
                ErrorKind::Conflict,
                "source_check_not_confirmable",
            ));
        }
        if !matches!(record.outcome, ReadCheckOutcome::Passed { .. }) {
            return Err(CoreError(
                ErrorKind::Conflict,
                "source_check_not_confirmable",
            ));
        }
        if let Some(acknowledged) = self.store.acknowledged(&target).await? {
            return Ok(acknowledged);
        }
        Ok(record)
    }
    pub(super) async fn confirm(
        &self,
        id: &str,
        operation: &str,
        revision: &str,
    ) -> ConfirmationEffect {
        let record = match self.confirmation_record(id).await {
            Ok(record) => record,
            Err(e)
                if matches!(
                    e.0,
                    ErrorKind::Conflict | ErrorKind::Forbidden | ErrorKind::NotFound
                ) =>
            {
                return ConfirmationEffect::Conflict
            }
            Err(_) => return ConfirmationEffect::KnownFailure,
        };
        if fingerprint(&record.public()) != revision {
            return ConfirmationEffect::Conflict;
        }
        self.store.confirm(id, operation).await
    }
    pub(super) async fn observe_confirmation(
        &self,
        id: &str,
        operation: &str,
        scope: &str,
    ) -> Result<ConfirmationEffect, CoreError> {
        Ok(if self.store.confirmed(id, operation, scope).await? {
            ConfirmationEffect::Applied
        } else {
            ConfirmationEffect::Conflict
        })
    }
    /// Pair protected source context with the existing shared ledger and store.
    /// # Errors
    /// Rejects write-active registries or a mismatched evidence store.
    pub fn new(
        scope: ReadCheckScope,
        registry: Arc<Registry>,
        source: Arc<dyn WorkspacePort>,
        budget: Arc<dyn ReadTaskLedger>,
        store: Arc<dyn ReadCheckStore>,
        saved: Arc<dyn RegistrySetupPort>,
    ) -> Result<Self, CoreError> {
        registry
            .validate_read_only()
            .map_err(|_| CoreError::invalid())?;
        if scope.key() != store.scope_key() {
            return Err(CoreError(ErrorKind::Forbidden, "source_check_scope"));
        }
        Ok(Self {
            scope,
            registry,
            source,
            budget,
            store,
            saved,
        })
    }
    fn target(&self, resource: &ActivationResource) -> Result<ReadCheckTarget, CoreError> {
        let saved = self
            .saved
            .snapshot()?
            .registry
            .ok_or(CoreError(ErrorKind::Forbidden, "source_permission_revoked"))?;
        let target = ReadCheckTarget::from_registry(&self.registry, resource)?;
        let desired = ReadCheckTarget::from_registry(&saved, &target.resource)
            .map_err(|_| CoreError(ErrorKind::Forbidden, "source_permission_revoked"))?;
        if desired.key()? != target.key()? {
            return Err(CoreError(ErrorKind::Forbidden, "source_permission_revoked"));
        }
        Ok(target)
    }
    pub(super) async fn require_confirmation(
        &self,
        resource: &ActivationResource,
    ) -> Result<(), CoreError> {
        let target = self.target(resource)?;
        if self.store.acknowledged(&target).await?.is_none() {
            return Err(CoreError(
                ErrorKind::Forbidden,
                "source_confirmation_required",
            ));
        }
        Ok(())
    }
    async fn observe(&self, target: &ReadCheckTarget) -> Result<String, CoreError> {
        match &target.resource {
            ActivationResource::Document { alias } => {
                let doc = self.registry.document(alias)?;
                Ok(documents::snapshot(doc, &self.source.read_document(doc).await?)?.fingerprint)
            }
            ActivationResource::Spreadsheet { alias, view } => {
                let mut source = self.registry.lookup(alias)?.clone();
                source.views.retain(|v| Some(&v.name) == view.as_ref());
                if source.views.is_empty() {
                    return Err(CoreError::invalid());
                }
                let book = self.source.read(&source).await?;
                projection::validate(&source, &book)?;
                Ok(projection::fingerprint(&book))
            }
        }
    }
    async fn run(&self, resource: &ActivationResource) -> Result<Value, CoreError> {
        let target = self.target(resource)?;
        let observed = self.observe(&target).await;
        if self.target(&target.resource)?.key()? != target.key()? {
            return Err(CoreError(
                ErrorKind::Conflict,
                "source_check_target_changed",
            ));
        }
        let diagnostic = observed.as_ref().err().map(CoreError::public_error);
        let outcome = match observed {
            Ok(fingerprint) => ReadCheckOutcome::Passed { fingerprint },
            Err(e) => ReadCheckOutcome::Failed { code: e.1.into() },
        };
        let record = self
            .store
            .record(ReadCheckRecord {
                id: uuid::Uuid::new_v4().to_string(),
                target,
                checked_at: chrono::Utc::now().timestamp(),
                outcome,
                confirmation_operation: None,
            })
            .await?;
        let mut value = record.public();
        if let Some(acknowledged) = self.store.acknowledged(&record.target).await? {
            value["owner_confirmation"] = json!("confirmed");
            value["confirmation_operation_id"] = json!(acknowledged.confirmation_operation);
            value["confirmed_check_id"] = json!(acknowledged.id);
        }
        if let Some(error) = diagnostic {
            value["error"] = error;
        }
        Ok(value)
    }
    /// Test one admitted target, charging ordinary read-task quota.
    /// # Errors
    /// Denies scope, quota/storage failure or invalid selection.
    pub async fn check(&self, resource: &ActivationResource) -> Result<Value, CoreError> {
        let tool = match resource {
            ActivationResource::Document { .. } => "docs_describe",
            ActivationResource::Spreadsheet { .. } => "sheets_read",
        };
        let admission = self.budget.reserve(tool).await?;
        let Some(grant) = admission.grant else {
            return Ok(
                json!({"budget_stop":true,"result":{"ok":false,"error":{"code":admission.code,"retryable":false}},"model_text":admission.model_text}),
            );
        };
        let grant = self.budget.claim(&grant.id, tool).await?;
        read_budget::settle(self.budget.as_ref(), &grant, tool, self.run(resource).await).await
    }
    pub(super) async fn annotate(&self, menu: &mut Value) -> Result<(), CoreError> {
        let rows = menu["resources"]
            .as_array_mut()
            .ok_or(CoreError::invalid())?;
        for row in rows {
            if row["activation"] != "read_only" {
                continue;
            }
            let alias = row["alias"]
                .as_str()
                .ok_or(CoreError::invalid())?
                .to_owned();
            let resource = match row["kind"].as_str() {
                Some("document") => ActivationResource::Document { alias },
                Some("spreadsheet") => ActivationResource::Spreadsheet {
                    alias,
                    view: Some(row["view"].as_str().ok_or(CoreError::invalid())?.into()),
                },
                _ => return Err(CoreError::invalid()),
            };
            let target = self.target(&resource)?;
            let acknowledged = self.store.acknowledged(&target).await?;
            row["activation"] = json!(if acknowledged.is_some() {
                "read_only"
            } else {
                "awaiting_confirmation"
            });
            row["owner_confirmation"] = json!("pending");
            row["read_test"] = json!("not_checked");
            if let Some(record) = self.store.latest(&target).await? {
                let result = record.public();
                for key in [
                    "check_id",
                    "checked_at",
                    "read_test",
                    "owner_confirmation",
                    "confirmation_operation_id",
                    "error_code",
                ] {
                    row[key] = result[key].clone();
                }
            }
            if let Some(acknowledged) = acknowledged {
                row["owner_confirmation"] = json!("confirmed");
                row["confirmation_operation_id"] = json!(acknowledged.confirmation_operation);
                row["confirmed_check_id"] = json!(acknowledged.id);
            }
        }
        Ok(())
    }
}
