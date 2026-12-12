use super::ports::PortFuture;
use crate::domain::{
    error::CoreError,
    permission::{validate_clock, PermissionCommand},
};
use serde_json::Value;
use std::sync::Arc;
mod decisions;
mod proposals;
mod resources;
mod store;
pub use store::{
    PermissionLedger, PermissionTransaction, PermissionUpdate, ProposalHistory, ReplyEvidence,
};

/// Core time sampled only after the ledger owns its write transaction.
pub type PermissionClock = dyn Fn() -> i64 + Send + Sync;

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
    pub(crate) fn binding(&self) -> &crate::domain::permission::PermissionBinding {
        self.ledger.binding()
    }
    pub(crate) fn owner(&self) -> &str {
        &self.ledger.binding().owner
    }
    pub(crate) async fn execute(&self, command: PermissionCommand) -> Result<Value, CoreError> {
        let mut transaction = self.ledger.begin().await?;
        // The adapter has acquired the write reservation; queued replies use current time.
        let now = (self.clock)();
        validate_clock(now, transaction.last_observed_at())?;
        let result = match command {
            PermissionCommand::Register { resource } => {
                self.register(transaction.as_mut(), resource, now).await?
            }
            PermissionCommand::Propose(request) => {
                self.propose(transaction.as_mut(), request, now).await?
            }
            PermissionCommand::Delivery(delivery) => {
                self.delivery(transaction.as_mut(), delivery, now).await?
            }
            PermissionCommand::Decide(reply) => {
                self.decide(transaction.as_mut(), reply, now).await?
            }
            PermissionCommand::Inspect { resource_id } => {
                self.inspect(transaction.as_mut(), &resource_id, now)
                    .await?
            }
            PermissionCommand::PrepareDelivery { proposal_id } => {
                self.prepare_delivery(transaction.as_mut(), &proposal_id, now)
                    .await?
            }
            PermissionCommand::InspectProposal { proposal_id } => {
                self.inspect_proposal(transaction.as_mut(), &proposal_id)
                    .await?
            }
            PermissionCommand::Revoke { resource_id } => {
                self.revoke(transaction.as_mut(), &resource_id, now).await?
            }
        };
        transaction.commit(now).await?;
        Ok(result)
    }
}
