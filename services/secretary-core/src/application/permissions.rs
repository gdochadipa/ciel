use super::ports::PortFuture;
use crate::domain::{
    error::CoreError,
    permission::{PermissionBinding, PermissionCommand},
};
use serde_json::Value;
use std::sync::Arc;

/// Core time sampled only after the ledger owns its write transaction.
pub type PermissionClock = dyn Fn() -> i64 + Send + Sync;

/// Atomic permission decisions in the existing operation journal.
pub trait PermissionLedger: Send + Sync {
    fn binding(&self) -> &PermissionBinding;
    fn execute<'a>(
        &'a self,
        command: PermissionCommand,
        clock: &'a PermissionClock,
        timezone: &'a str,
    ) -> PortFuture<'a, Result<Value, CoreError>>;
}

/// Permission-only composition; it cannot dispatch provider effects.
pub struct PermissionAuthority {
    ledger: Arc<dyn PermissionLedger>,
    timezone: String,
    clock: Arc<PermissionClock>,
}
impl PermissionAuthority {
    /// Compose Core's clock and a configured owner timezone, never model timestamps.
    /// # Errors
    /// Rejects an unknown IANA timezone before accepting any control command.
    pub fn new(ledger: impl PermissionLedger + 'static, timezone: &str) -> Result<Self, CoreError> {
        timezone
            .parse::<chrono_tz::Tz>()
            .map_err(|_| crate::domain::permission::invalid())?;
        Ok(Self {
            timezone: timezone.into(),
            ledger: Arc::new(ledger),
            clock: Arc::new(|| chrono::Utc::now().timestamp()),
        })
    }
    /// Supply a trusted clock adapter, including deterministic integration fixtures.
    pub fn with_clock(mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }
    pub(crate) fn owner(&self) -> &str {
        &self.ledger.binding().owner
    }
    pub(crate) async fn execute(&self, command: PermissionCommand) -> Result<Value, CoreError> {
        self.ledger
            .execute(command, self.clock.as_ref(), &self.timezone)
            .await
    }
}
