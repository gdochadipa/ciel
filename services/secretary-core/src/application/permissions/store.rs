use super::{CoreError, PortFuture};
use crate::domain::permission::{
    jobs::Job, DecisionReceipt, DeliveryReceipt, Grant, OwnerReply, PermissionBinding,
    PrivateRoute, Proposal, ProposalState, Resource,
};

/// Permission-specific storage; begin must reserve the writer before returning.
pub trait PermissionLedger: Send + Sync {
    /// The immutable configured owner/agent/deployment for every transaction.
    fn binding(&self) -> &PermissionBinding;
    /// Acquire write ownership and validate persisted binding/schema.
    /// # Errors
    /// Returns a sanitized storage or binding error; no permission change is committed.
    fn begin(&self) -> PortFuture<'_, Result<Box<dyn PermissionTransaction>, CoreError>>;
}

/// Route facts observed under the same transaction that will store the preview.
pub struct ProposalHistory {
    pub pending: Option<Proposal>,
    pub has_predecessor: bool,
    pub next_sequence: i64,
}

/// Stored delivery facts; the domain still decides whether they correlate a reply.
pub struct ReplyEvidence {
    pub proposal: Proposal,
    pub state: ProposalState,
    pub sent_deliveries: Vec<DeliveryReceipt>,
}

/// Named persistence effects computed by the application/domain, never model input.
pub enum PermissionUpdate<'a> {
    /// Save the new head and immutable command receipt in the same transaction.
    Job {
        job: &'a Job,
        request_id: &'a str,
        request_digest: &'a str,
    },
    Registered {
        resource: &'a Resource,
        revoked_previous: bool,
    },
    Proposed {
        proposal: &'a Proposal,
        sequence: i64,
        previous_resolution: Option<(&'a str, ProposalState)>,
    },
    Delivered(&'a DeliveryReceipt),
    Decided {
        receipt: &'a DecisionReceipt,
        inbound_key: &'a str,
        grant: Option<&'a Grant>,
        resolution: Option<ProposalState>,
    },
    Revoked {
        resource_id: &'a str,
        epoch: i64,
    },
}

/// One held write transaction; dropping without commit rolls back its updates.
/// Adapters must retain journal ownership and validate persisted record integrity.
/// All methods return sanitized storage/not-found/replay-conflict errors.
pub trait PermissionTransaction: Send {
    /// Last committed Core timestamp, read after acquiring write ownership.
    fn last_observed_at(&self) -> i64;
    /// Current validated snapshot in the job-bound journal.
    fn job<'a>(&'a mut self, id: &'a str) -> PortFuture<'a, Result<Option<Job>, CoreError>>;
    /// A receipt is historical. Reject any changed use of its request identity.
    fn job_receipt<'a>(
        &'a mut self,
        id: &'a str,
        digest: &'a str,
    ) -> PortFuture<'a, Result<Option<Job>, CoreError>>;
    /// Nonterminal objectives, including paused and unresolved reservations.
    fn open_jobs(&mut self) -> PortFuture<'_, Result<i64, CoreError>>;
    /// The sole running job or a page of (ordinal, ID) pairs for the selected unfenced file.
    fn job_candidates<'a>(
        &'a mut self,
        physical_id: Option<&'a str>,
        after: Option<i64>,
    ) -> PortFuture<'a, Result<Vec<(i64, String)>, CoreError>>;
    fn resource<'a>(&'a mut self, id: &'a str) -> PortFuture<'a, Result<Resource, CoreError>>;
    fn find_resource<'a>(
        &'a mut self,
        physical: &'a str,
    ) -> PortFuture<'a, Result<Option<Resource>, CoreError>>;
    fn alias_physical<'a>(
        &'a mut self,
        alias: &'a str,
    ) -> PortFuture<'a, Result<Option<String>, CoreError>>;
    /// Validated historical record for checking renewal continuity only.
    fn historical_grant<'a>(
        &'a mut self,
        resource_id: &'a str,
        id: &'a str,
    ) -> PortFuture<'a, Result<Grant, CoreError>>;
    fn head<'a>(
        &'a mut self,
        resource_id: &'a str,
    ) -> PortFuture<'a, Result<Option<Grant>, CoreError>>;
    /// Exact stored-request match returns the immutable preview; changed reuse conflicts.
    fn replay_proposal<'a>(
        &'a mut self,
        id: &'a str,
        digest: &'a str,
    ) -> PortFuture<'a, Result<Option<Proposal>, CoreError>>;
    fn proposal<'a>(
        &'a mut self,
        id: &'a str,
    ) -> PortFuture<'a, Result<(Proposal, ProposalState), CoreError>>;
    fn proposal_history<'a>(
        &'a mut self,
        route: &'a PrivateRoute,
    ) -> PortFuture<'a, Result<ProposalHistory, CoreError>>;
    /// True means an exact serialized delivery replay; changed reuse conflicts.
    fn replay_delivery<'a>(
        &'a mut self,
        delivery: &'a DeliveryReceipt,
    ) -> PortFuture<'a, Result<bool, CoreError>>;
    /// At most sixteen immutable delivery records, ordered by delivery ID.
    fn delivery_history<'a>(
        &'a mut self,
        proposal: &'a Proposal,
    ) -> PortFuture<'a, Result<Vec<DeliveryReceipt>, CoreError>>;
    fn delivery_count<'a>(
        &'a mut self,
        proposal_id: &'a str,
    ) -> PortFuture<'a, Result<i64, CoreError>>;
    /// Exact original-request match returns its historical receipt, not current consent.
    fn replay_decision<'a>(
        &'a mut self,
        inbound: &'a str,
        digest: &'a str,
    ) -> PortFuture<'a, Result<Option<DecisionReceipt>, CoreError>>;
    fn reply_evidence<'a>(
        &'a mut self,
        reply: &'a OwnerReply,
    ) -> PortFuture<'a, Result<ReplyEvidence, CoreError>>;
    /// Persist the named effect and its audit records without committing independently.
    fn persist<'a>(
        &'a mut self,
        update: PermissionUpdate<'a>,
        now: i64,
    ) -> PortFuture<'a, Result<(), CoreError>>;
    /// Atomically commit all changes and the observed Core time; failure may be unknown.
    fn commit(self: Box<Self>, now: i64) -> PortFuture<'static, Result<(), CoreError>>;
}
