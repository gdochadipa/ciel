//! File permission decisions; execution still needs host, job and source authority.
use crate::domain::{
    error::{CoreError, ErrorKind},
    operation::digest,
    projection,
    write_model::valid_id,
};
use chrono::{DateTime, Duration, LocalResult, Months, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;

pub mod jobs;
mod policy;
pub(crate) use policy::{validate_clock, MAX_DELIVERIES};

/// Response window for new proposals. Retained proposals use their stored expiry.
pub const PROPOSAL_SECONDS: i64 = 900;
pub const GRANT_MONTHS: u32 = 3;

/// Configured identity of one journal; never selected by a model request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionBinding {
    pub owner: String,
    pub agent: String,
    pub deployment: String,
}
impl PermissionBinding {
    pub(crate) fn validate(&self) -> Result<(), CoreError> {
        if !text(&self.owner, 256)
            || !text(&self.agent, 256)
            || !crate::domain::service_config::revision(&self.deployment)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

/// Operator-supplied physical file/principal identity and discovery labels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceDefinition {
    pub physical_id: String,
    pub principal: String,
    pub alias: String,
    pub display_name: String,
}
impl ResourceDefinition {
    pub(crate) fn validate(&self) -> Result<(), CoreError> {
        if (!text(&self.physical_id, 256)
            || !self
                .physical_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
            || !text(&self.principal, 256)
            || !valid_id(&self.alias)
            || !text(&self.display_name, 160)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

/// Trusted transport metadata; shape validation alone is not authentication.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrivateRoute {
    pub host: String,
    pub channel: String,
    pub account: String,
    pub conversation: String,
    pub private: bool,
}
impl PrivateRoute {
    pub(crate) fn validate(&self) -> Result<(), CoreError> {
        if !self.private
            || [&self.host, &self.channel, &self.account, &self.conversation]
                .iter()
                .any(|s| !text(s, 256))
        {
            return Err(CoreError(
                ErrorKind::Forbidden,
                "permission_private_route_required",
            ));
        }
        Ok(())
    }
    pub(crate) fn key(&self) -> String {
        digest(&json!({"domain":"ciel.permission.route.v1","route":self}))
    }
}

/// Consent action classes; installed execution support is checked independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionAction {
    Read,
    LiteralWrite,
    FormulaWrite,
    Append,
    Format,
    CreateTab,
    RenameTab,
    Clear,
    DeleteRows,
    DeleteColumns,
    DeleteTab,
}
/// Existing/future tabs of one file, or an explicit finite tab selection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TabScope {
    All,
    Selected { tabs: Vec<SelectedTab> },
}
/// One physical tab and its bounded A1 selection; gid zero is valid.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedTab {
    pub sheet_id: u32,
    pub range: String,
}
/// One-file consent, not a provider-dispatch permit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionScope {
    pub tabs: TabScope,
    pub actions: BTreeSet<PermissionAction>,
}
impl PermissionScope {
    pub(crate) fn canonicalize(&mut self) {
        if let TabScope::Selected { tabs } = &mut self.tabs {
            tabs.sort_by_key(|tab| tab.sheet_id);
        }
    }

    pub(crate) fn validate(&self) -> Result<(), CoreError> {
        if !self.actions.contains(&PermissionAction::Read) {
            return Err(invalid());
        }
        if let TabScope::Selected { tabs } = &self.tabs {
            let mut ids = BTreeSet::new();
            if tabs.is_empty()
                || tabs.len() > 64
                || self.actions.contains(&PermissionAction::CreateTab)
            {
                return Err(invalid());
            }
            for tab in tabs {
                if tab.sheet_id > i32::MAX as u32
                    || !ids.insert(tab.sheet_id)
                    || projection::parse_range(&tab.range).is_none()
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}

/// Idempotent native proposal input; owner and timezone come from configuration.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalRequest {
    pub request_id: String,
    pub resource_id: String,
    pub route: PrivateRoute,
    pub scope: PermissionScope,
    #[serde(default)]
    pub renew: bool,
    #[serde(default)]
    pub replace_pending: bool,
}
/// Only observed sent evidence can correlate an owner decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryState {
    Sent,
    Unknown,
    Failed,
}
/// Native delivery evidence for the exact rendered proposal digest.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryReceipt {
    pub delivery_id: String,
    pub proposal_id: String,
    pub route: PrivateRoute,
    pub scope_digest: String,
    pub proposal_digest: String,
    pub state: DeliveryState,
    pub message_id: Option<String>,
}
/// Native owner intent; unsupported text is not a decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerDecision {
    Allow,
    Deny,
}

/// Authorization preview lifecycle, independent of provider operation outcomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    Pending,
    Accepted,
    Denied,
    Expired,
    Cancelled,
}
impl ProposalState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Denied => "denied",
            Self::Expired => "expired",
            Self::Cancelled => "cancelled",
        }
    }
}

/// A decision result cannot claim that a provider effect was performed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionOutcome {
    Accepted,
    Denied,
    Expired,
    Stale,
    Ambiguous,
}
impl DecisionOutcome {
    pub(crate) fn resolved_state(self) -> Option<ProposalState> {
        match self {
            Self::Accepted => Some(ProposalState::Accepted),
            Self::Denied => Some(ProposalState::Denied),
            Self::Expired => Some(ProposalState::Expired),
            Self::Stale | Self::Ambiguous => None,
        }
    }
}

pub(crate) struct DecisionContext<'a> {
    pub state: ProposalState,
    pub resource: &'a Resource,
    pub current_head: Option<&'a str>,
    pub decision: OwnerDecision,
    pub correlated: bool,
    pub now: i64,
}

/// Reply metadata requiring authentication at the native presentation boundary.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerReply {
    pub route: PrivateRoute,
    pub sender: String,
    pub message_id: String,
    pub reply_to: Option<String>,
    pub text: String,
}
impl OwnerReply {
    pub(crate) fn decision(&self, binding: &PermissionBinding) -> Result<OwnerDecision, CoreError> {
        self.route.validate()?;
        if self.sender != binding.owner {
            return Err(CoreError(ErrorKind::Forbidden, "permission_owner_required"));
        }
        if !text(&self.message_id, 256)
            || self.reply_to.as_ref().is_some_and(|s| !text(s, 256))
            || self.text.len() > 128
        {
            return Err(invalid());
        }
        match self.text.trim().to_lowercase().as_str() {
            "setuju" | "allow" | "approve" | "yes" => Ok(OwnerDecision::Allow),
            "tidak" | "deny" | "reject" | "no" => Ok(OwnerDecision::Deny),
            _ => Err(CoreError(
                ErrorKind::InvalidInput,
                "permission_decision_unrecognized",
            )),
        }
    }
    pub(crate) fn identity(&self) -> String {
        digest(
            &json!({"domain":"ciel.permission.inbound.v1","route":self.route,"message":self.message_id}),
        )
    }
}

/// Internal control messages. Presentation must authenticate native decisions separately.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PermissionCommand {
    /// In-process only. No role on the consent transport admits job commands.
    #[serde(skip)]
    Job(jobs::JobCommand),
    Register {
        resource: ResourceDefinition,
    },
    Propose(ProposalRequest),
    Delivery(DeliveryReceipt),
    Decide(OwnerReply),
    Inspect {
        resource_id: String,
    },
    InspectProposal {
        proposal_id: String,
    },
    PrepareDelivery {
        proposal_id: String,
    },
    Revoke {
        resource_id: String,
    },
}

/// Persisted physical binding and revocation epoch, independent of display labels.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resource {
    pub resource_id: String,
    pub definition: ResourceDefinition,
    pub epoch: i64,
    pub binding_digest: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ConsentStatus {
    Active,
    Expired,
    Revoked,
    NotGranted,
    ClockInvalid,
}
impl Resource {
    pub(crate) fn consent_status(&self, grant: Option<&Grant>, now: i64) -> ConsentStatus {
        match grant {
            Some(grant)
                if grant.resource.epoch != self.epoch
                    || grant.resource.binding_digest != self.binding_digest =>
            {
                ConsentStatus::Revoked
            }
            Some(grant) if now < grant.starts_at => ConsentStatus::ClockInvalid,
            Some(grant) if now >= grant.expires_at => ConsentStatus::Expired,
            Some(_) => ConsentStatus::Active,
            None if self.epoch > 0 => ConsentStatus::Revoked,
            None => ConsentStatus::NotGranted,
        }
    }
}
/// Immutable consent preview; resolution is stored separately.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub proposal_id: String,
    pub timezone: String,
    pub resource: Resource,
    pub request: ProposalRequest,
    pub scope_digest: String,
    pub proposal_digest: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub expected_head: Option<String>,
    pub requires_reply: bool,
}
impl Proposal {
    pub(crate) fn decide(
        &self,
        context: DecisionContext<'_>,
    ) -> Result<DecisionOutcome, CoreError> {
        if context.state != ProposalState::Pending
            || context.resource.epoch != self.resource.epoch
            || context.resource.binding_digest != self.resource.binding_digest
            || context.current_head != self.expected_head.as_deref()
        {
            return Ok(DecisionOutcome::Stale);
        }
        if context.now >= self.expires_at {
            return Ok(DecisionOutcome::Expired);
        }
        if context.now < self.created_at {
            return Err(CoreError(
                ErrorKind::Unavailable,
                "permission_clock_regressed",
            ));
        }
        if !context.correlated {
            return Ok(DecisionOutcome::Ambiguous);
        }
        Ok(match context.decision {
            OwnerDecision::Allow => DecisionOutcome::Accepted,
            OwnerDecision::Deny => DecisionOutcome::Denied,
        })
    }

    pub(crate) fn seal(&self) -> String {
        let mut value = serde_json::to_value(self).expect("serializable permission proposal");
        value
            .as_object_mut()
            .expect("proposal object")
            .remove("proposal_digest");
        digest(&json!({"domain":"ciel.permission.proposal.v1","proposal":value}))
    }
}
/// Immutable accepted consent; changing runtime configuration does not slide expiry.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub grant_id: String,
    pub resource: Resource,
    pub source_receipt_id: String,
    pub scope: PermissionScope,
    pub scope_digest: String,
    pub renewed_from: Option<String>,
    pub starts_at: i64,
    pub expires_at: i64,
    pub calendar_months: u32,
    pub timezone: String,
}
/// Durable result for one exact inbound identity and original request bytes.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionReceipt {
    pub receipt_id: String,
    pub proposal_id: String,
    pub request_digest: String,
    pub decision: OwnerDecision,
    pub outcome: DecisionOutcome,
    pub grant_id: Option<String>,
    pub committed_at: i64,
}

/// Add calendar months in the configured IANA zone, not a fixed day count.
/// # Errors
/// Rejects unknown zones, invalid timestamps and out-of-range calendar results.
pub(crate) fn grant_expiry(starts_at: i64, timezone: &str) -> Result<i64, CoreError> {
    let zone: Tz = timezone.parse().map_err(|_| invalid())?;
    let start = DateTime::<Utc>::from_timestamp(starts_at, 0)
        .filter(|_| starts_at > 0)
        .ok_or_else(invalid)?;
    let local = start
        .naive_utc()
        .checked_add_signed(Duration::seconds(i64::from(
            start.with_timezone(&zone).offset().fix().local_minus_utc(),
        )))
        .and_then(|local| local.checked_add_months(Months::new(GRANT_MONTHS)))
        .ok_or_else(invalid)?;
    // A skipped local time advances to the first valid second; overlaps choose
    // the earliest instant. Two days also bounds historical date-line changes.
    for seconds in 0..=172_800 {
        let target = local
            .checked_add_signed(Duration::seconds(seconds))
            .ok_or_else(invalid)?;
        let expiry = match zone.from_local_datetime(&target) {
            LocalResult::Single(value) => Some(value.timestamp()),
            LocalResult::Ambiguous(a, b) => Some(a.timestamp().min(b.timestamp())),
            LocalResult::None => None,
        };
        if let Some(expiry) = expiry {
            return (expiry > starts_at
                && expiry <= starts_at.checked_add(93 * 86_400).ok_or_else(invalid)?)
            .then_some(expiry)
            .ok_or_else(invalid);
        }
    }
    Err(invalid())
}
pub(super) fn text(value: &str, limit: usize) -> bool {
    !value.is_empty()
        && value.len() <= limit
        && value.trim() == value
        && !value.chars().any(char::is_control)
}
pub(crate) fn invalid() -> CoreError {
    CoreError(ErrorKind::InvalidInput, "permission_invalid_input")
}
pub(crate) fn scope_digest(
    binding: &PermissionBinding,
    resource: &Resource,
    scope: &PermissionScope,
) -> String {
    digest(&json!({
        "domain": "ciel.permission.scope.v1",
        "binding": binding,
        "physical_id": resource.definition.physical_id,
        "principal": resource.definition.principal,
        "epoch": resource.epoch,
        "scope": scope,
        "rules_version": 1
    }))
}
pub(crate) fn request_digest<T: Serialize>(label: &str, request: &T) -> String {
    digest(&json!({"domain":label,"request":request}))
}
