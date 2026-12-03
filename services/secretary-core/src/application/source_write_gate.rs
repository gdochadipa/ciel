//! Ordinary effects require observed, owner-confirmed evidence for their exact family.
use super::{
    ports::{PortFuture, WorkspacePort, WriteOutcome},
    source_writes::SourceWrites,
};
use crate::domain::{
    error::CoreError,
    operation::Preview,
    registry::{Document, Spreadsheet, View},
    source_activation::ActivationResource,
};
use serde_json::Value;
use std::sync::Arc;

pub(super) struct ManagedWriteSource {
    pub source: Arc<dyn WorkspacePort>,
    pub reads: Arc<dyn WorkspacePort>,
    pub checks: Arc<SourceWrites>,
}
impl WorkspacePort for ManagedWriteSource {
    fn read<'a>(&'a self, s: &'a Spreadsheet) -> PortFuture<'a, Result<Value, CoreError>> {
        self.reads.read(s)
    }
    fn read_document<'a>(&'a self, d: &'a Document) -> PortFuture<'a, Result<Value, CoreError>> {
        self.reads.read_document(d)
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
        s: &'a Spreadsheet,
        p: &'a Preview,
    ) -> PortFuture<'a, WriteOutcome> {
        Box::pin(async move {
            if p.action != "update" {
                return WriteOutcome::Rejected;
            }
            let resource = ActivationResource::Spreadsheet {
                alias: s.alias.clone(),
                view: Some(p.view.clone()),
            };
            let Ok(target) = self.checks.current_target(&resource, None) else {
                return WriteOutcome::Rejected;
            };
            if self.checks.require_active(&target).await.is_err()
                || super::ports::WriteEffectFence::permit(self.checks.effect_fence().as_ref(), p)
                    .await
                    .is_err()
            {
                return WriteOutcome::Rejected;
            }
            let effect = self.source.write_grid(s, p).await;
            if self.checks.require_active(&target).await.is_err() {
                return WriteOutcome::Uncertain;
            }
            effect
        })
    }
    fn write_document<'a>(
        &'a self,
        d: &'a Document,
        p: &'a Preview,
    ) -> PortFuture<'a, WriteOutcome> {
        Box::pin(async move {
            if p.action != "replace_text" {
                return WriteOutcome::Rejected;
            }
            let resource = ActivationResource::Document {
                alias: d.alias.clone(),
            };
            let Ok(target) = self.checks.current_target(&resource, Some(&p.view)) else {
                return WriteOutcome::Rejected;
            };
            if self.checks.require_active(&target).await.is_err()
                || super::ports::WriteEffectFence::permit(self.checks.effect_fence().as_ref(), p)
                    .await
                    .is_err()
            {
                return WriteOutcome::Rejected;
            }
            let effect = self.source.write_document(d, p).await;
            if self.checks.require_active(&target).await.is_err() {
                return WriteOutcome::Uncertain;
            }
            effect
        })
    }
}
