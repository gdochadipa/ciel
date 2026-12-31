use crate::domain::{
    error::CoreError,
    operation::{Operation, Outcome, Preview},
    registry::{Document, Registry, Spreadsheet, View},
};
use serde_json::Value;
use std::{future::Future, pin::Pin};

pub type PortFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Observe the current runtime authority before dispatch and result delivery.
///
/// # Examples
/// ```
/// use secretary_core::application::ports::RuntimeAuthority;
/// fn check(authority: &dyn RuntimeAuthority) -> Result<(), &'static str> { authority.check() }
/// ```
pub trait RuntimeAuthority: Send + Sync {
    /// Deny stale/unsafe authority without provider IO or configuration reload.
    ///
    /// # Errors
    /// Returns a sanitized static denial code.
    fn check(&self) -> Result<(), &'static str>;

    /// Retained first denial for operator diagnostics, without checking or granting authority.
    ///
    /// ```
    /// use secretary_core::application::ports::RuntimeAuthority;
    /// fn cause(guard: &dyn RuntimeAuthority) -> Option<&'static str> { guard.first_denial() }
    /// ```
    fn first_denial(&self) -> Option<&'static str> {
        None
    }
}

impl<T: RuntimeAuthority + ?Sized> RuntimeAuthority for std::sync::Arc<T> {
    fn check(&self) -> Result<(), &'static str> {
        self.as_ref().check()
    }

    fn first_denial(&self) -> Option<&'static str> {
        self.as_ref().first_denial()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WriteOutcome {
    Accepted,
    Rejected,
    Uncertain,
}

/// Final effect check after OAuth preparation, immediately before provider dispatch.
/// This port supplies no authority by itself; production composition pins its guard.
pub trait WriteEffectFence: Send + Sync {
    /// Validate the exact applying intent and current permission/task authority.
    /// # Errors
    /// Refusal guarantees this adapter has not sent the mutation.
    fn permit<'a>(&'a self, preview: &'a Preview) -> PortFuture<'a, Result<(), CoreError>>;
}

/// Source access: implementations own protocol, authentication and bounded IO.
pub trait WorkspacePort: Send + Sync {
    /// Consume optional bounded HTTP status metadata; never evidence of source success.
    fn take_write_status(&self, _operation: &str) -> Option<u16> {
        None
    }

    fn write_grid<'a>(
        &'a self,
        _s: &'a Spreadsheet,
        _p: &'a Preview,
    ) -> PortFuture<'a, WriteOutcome> {
        Box::pin(async { WriteOutcome::Rejected })
    }

    fn tab_catalog<'a>(&'a self, _s: &'a Spreadsheet) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async { Err(CoreError::upstream()) })
    }
    fn tab_headers<'a>(
        &'a self,
        _s: &'a Spreadsheet,
        _p: &'a Preview,
    ) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async { Err(CoreError::upstream()) })
    }
    fn create_tab<'a>(
        &'a self,
        _s: &'a Spreadsheet,
        _p: &'a Preview,
    ) -> PortFuture<'a, WriteOutcome> {
        Box::pin(async { WriteOutcome::Rejected })
    }

    fn read<'a>(&'a self, sheet: &'a Spreadsheet) -> PortFuture<'a, Result<Value, CoreError>>;
    fn write_values<'a>(
        &'a self,
        sheet: &'a Spreadsheet,
        view: &'a View,
        preview: &'a Preview,
        row: Option<usize>,
    ) -> PortFuture<'a, WriteOutcome>;
    fn read_document<'a>(
        &'a self,
        _document: &'a Document,
    ) -> PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async {
            Err(CoreError(
                crate::domain::error::ErrorKind::Unavailable,
                "documents_unavailable",
            ))
        })
    }
    fn write_document<'a>(
        &'a self,
        _document: &'a Document,
        _preview: &'a Preview,
    ) -> PortFuture<'a, WriteOutcome> {
        Box::pin(async { WriteOutcome::Rejected })
    }
}
/// Compatibility name for existing Sheets adapters; new adapters use WorkspacePort.
pub use WorkspacePort as SpreadsheetPort;

/// Durable intent and atomic lifecycle persistence; no mutation is sent without it.
pub trait OperationStore: Send + Sync {
    /// Configuration setup must resolve a previous ambiguous effect before a new intent.
    /// Stores without this capability fail closed.
    fn unresolved_configuration(&self) -> PortFuture<'_, Result<bool, CoreError>> {
        Box::pin(async {
            Err(CoreError(
                crate::domain::error::ErrorKind::Unavailable,
                "setup_store_required",
            ))
        })
    }
    fn audit<'a>(
        &'a self,
        id: Option<&'a str>,
        event: &'a str,
    ) -> PortFuture<'a, Result<(), CoreError>>;
    fn find<'a>(&'a self, id: &'a str) -> PortFuture<'a, Result<Option<Operation>, CoreError>>;
    fn get<'a>(&'a self, id: &'a str) -> PortFuture<'a, Result<Operation, CoreError>>;
    fn create(&self, preview: Preview) -> PortFuture<'_, Result<Preview, CoreError>>;
    fn approve<'a>(
        &'a self,
        id: &'a str,
        digest: &'a str,
        decision: &'a str,
    ) -> PortFuture<'a, Result<Operation, CoreError>>;
    fn begin_apply<'a>(&'a self, id: &'a str) -> PortFuture<'a, Result<Operation, CoreError>>;
    fn finish<'a>(
        &'a self,
        id: &'a str,
        outcome: Outcome,
    ) -> PortFuture<'a, Result<Operation, CoreError>>;
    fn history<'a>(
        &'a self,
        id: Option<&'a str>,
        limit: usize,
        cursor: usize,
    ) -> PortFuture<'a, Result<Value, CoreError>>;
}

/// One fixed, private registry snapshot; it contains no secret configuration.
#[derive(Clone)]
pub struct RegistrySetupSnapshot {
    /// None means this selected registry file has not been created.
    pub registry: Option<Registry>,
    /// Fingerprint of the exact observed bytes, or the absent-file sentinel.
    pub revision: String,
}

/// Publication classification, independent of durable operation completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistrySetupWrite {
    /// The target and its directory were durably synchronized.
    Applied,
    /// The selected before-image no longer matches.
    Conflict,
    /// Publication failed before the target could change.
    KnownFailure,
    /// The target may have changed; observe rather than resend.
    Uncertain,
}

/// Fixed-target registry IO; caller inputs never select a filesystem path.
pub trait RegistrySetupPort: Send + Sync {
    /// Read bounded validated registry bytes and their source fingerprint.
    ///
    /// # Errors
    /// Returns a sanitized error for unavailable, unsafe or malformed data.
    fn snapshot(&self) -> Result<RegistrySetupSnapshot, CoreError>;

    /// Observe and synchronize a possible prior publication without rewriting it.
    ///
    /// # Errors
    /// Returns a sanitized error when durable observation cannot be established.
    fn observe(&self) -> Result<RegistrySetupSnapshot, CoreError>;

    /// Compare the before-image and atomically publish exactly this registry.
    fn publish(&self, revision: &str, registry: &Registry) -> RegistrySetupWrite;
}
