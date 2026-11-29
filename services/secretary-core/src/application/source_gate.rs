//! Ordinary managed reads require the saved acknowledgement; probes use raw access.
use super::{
    ports::{PortFuture, WorkspacePort, WriteOutcome},
    source_checks::SourceReadChecks,
};
use crate::domain::{
    error::CoreError,
    operation::Preview,
    registry::{Document, Spreadsheet, View},
    source_activation::ActivationResource,
};
use serde_json::Value;
use std::sync::Arc;

pub(super) struct ConfirmedSource {
    pub source: Arc<dyn WorkspacePort>,
    pub checks: Arc<SourceReadChecks>,
}
impl ConfirmedSource {
    async fn sheet(&self, source: &Spreadsheet) -> Result<(), CoreError> {
        for view in &source.views {
            self.checks
                .require_confirmation(&ActivationResource::Spreadsheet {
                    alias: source.alias.clone(),
                    view: Some(view.name.clone()),
                })
                .await?;
        }
        Ok(())
    }
}
impl WorkspacePort for ConfirmedSource {
    fn read<'a>(&'a self, source: &'a Spreadsheet) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move {
            self.sheet(source).await?;
            let result = self.source.read(source).await;
            self.sheet(source).await?;
            result
        })
    }
    fn read_document<'a>(
        &'a self,
        source: &'a Document,
    ) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move {
            let target = ActivationResource::Document {
                alias: source.alias.clone(),
            };
            self.checks.require_confirmation(&target).await?;
            let result = self.source.read_document(source).await;
            self.checks.require_confirmation(&target).await?;
            result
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
