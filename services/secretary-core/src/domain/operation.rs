//! Pure operation decisions. Callers supply time and evidence; this module performs
//! no I/O. A legal transition still needs the journal's durable commit before use.

use super::error::{CoreError, ErrorKind};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    #[default]
    Sheets,
    GoogleDocs,
    SheetsTab,
    SheetsGrid,
    Registry,
}
impl ResourceKind {
    fn is_sheets(&self) -> bool {
        *self == Self::Sheets
    }
}
/// Legacy `spreadsheet`/`view` fields also identify Docs targets; renaming them
/// changes persisted JSON and approval digests.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preview {
    #[serde(default, skip_serializing_if = "ResourceKind::is_sheets")]
    pub resource_kind: ResourceKind,
    pub operation_id: String,
    pub actor: String,
    pub spreadsheet: String,
    pub view: String,
    pub action: String,
    pub record_id: String,
    pub fields: Value,
    pub before: Value,
    pub after: Value,
    pub mapping_version: String,
    pub source_revision: String,
    pub expires_at: i64,
    pub preview_digest: String,
}
impl Preview {
    pub fn request_digest(&self) -> String {
        if self.resource_kind == ResourceKind::Registry {
            return digest(
                &json!({"domain":"ciel.setup.registry.v1","operation_id":self.operation_id,
                "actor":self.actor,"fields":self.fields}),
            );
        }
        if self.resource_kind == ResourceKind::SheetsGrid {
            return digest(
                &json!({"resource_kind":"sheets_grid","operation_id":self.operation_id,"actor":self.actor,"spreadsheet":self.spreadsheet,"view":self.view,"fields":self.fields}),
            );
        }
        if self.resource_kind == ResourceKind::SheetsTab {
            return digest(
                &json!({"resource_kind":"sheets_tab","operation_id":self.operation_id,"actor":self.actor,"spreadsheet":self.spreadsheet,"fields":self.fields}),
            );
        }
        if self.resource_kind == ResourceKind::GoogleDocs {
            return digest(
                &json!({"resource_kind":"google_docs","operation_id":self.operation_id,"actor":self.actor,"document":self.spreadsheet,"tab_id":self.view,"action":self.action,"fields":self.fields}),
            );
        }
        digest(
            &json!({"operation_id":self.operation_id,"actor":self.actor,"spreadsheet":self.spreadsheet,"view":self.view,"action":self.action,"record_id":if self.action=="update"{Some(&self.record_id)}else{None},"fields":self.fields}),
        )
    }
    pub fn public(&self, state: &str) -> Value {
        let mut out = serde_json::to_value(self).unwrap_or(Value::Null);
        out["state"] = json!(state);
        if self.resource_kind == ResourceKind::GoogleDocs {
            if let Some(object) = out.as_object_mut() {
                let document = object.remove("spreadsheet").unwrap_or(Value::Null);
                let tab = object.remove("view").unwrap_or(Value::Null);
                object.insert("document".into(), document);
                object.insert("tab_id".into(), tab);
            }
        }
        out["expires_at"] = json!(chrono::DateTime::from_timestamp(self.expires_at, 0)
            .map(|t| t.to_rfc3339())
            .unwrap_or_default());
        out
    }
}
pub(crate) fn digest(v: &Value) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(v).unwrap_or_default())
    )
}
#[derive(Clone, Debug)]
pub struct Operation {
    pub preview: Preview,
    pub state: OperationState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    Previewed,
    Approved,
    Rejected,
    Expired,
    Applying,
    Applied,
    KnownFailure,
    Uncertain,
    Conflict,
    Reconciliation,
}
#[derive(Clone, Copy, Debug)]
pub enum OperationEvent {
    Approve,
    Reject,
    Expire,
    BeginApply,
    Finish(Outcome),
    Recover,
}
#[derive(Clone, Copy, Debug)]
pub enum Outcome {
    Applied,
    KnownFailure,
    Uncertain,
    Conflict,
    Reconciliation,
}
impl OperationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Previewed => "previewed",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
            Self::Applying => "applying",
            Self::Applied => "applied",
            Self::KnownFailure => "known_failure",
            Self::Uncertain => "uncertain",
            Self::Conflict => "conflict",
            Self::Reconciliation => "reconciliation",
        }
    }
    /// Decide a legal transition without performing effects or granting authority.
    ///
    /// # Errors
    /// Returns `operation_conflict` for a state/event pair outside the FSM contract.
    pub fn transition(self, event: OperationEvent) -> Result<Self, CoreError> {
        use OperationEvent::*;
        match (self, event) {
            (Self::Previewed, Approve) | (Self::Approved, Approve) => Ok(Self::Approved),
            (Self::Previewed, Reject) | (Self::Rejected, Reject) => Ok(Self::Rejected),
            (Self::Previewed | Self::Approved, Expire) => Ok(Self::Expired),
            (Self::Approved, BeginApply) => Ok(Self::Applying),
            // Interrupted execution cannot prove rejection: recovery observes,
            // rather than making the approved intent executable again.
            (Self::Applying, Recover) => Ok(Self::Reconciliation),
            (Self::Applying, Finish(outcome)) => Ok(outcome.state()),
            (
                Self::Uncertain | Self::Reconciliation,
                Finish(outcome @ (Outcome::Applied | Outcome::Conflict | Outcome::Reconciliation)),
            ) => Ok(outcome.state()),
            _ => Err(CoreError(ErrorKind::Conflict, "operation_conflict")),
        }
    }
}
impl std::str::FromStr for OperationState {
    type Err = CoreError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "previewed" => Ok(Self::Previewed),
            "approved" => Ok(Self::Approved),
            "rejected" => Ok(Self::Rejected),
            "expired" => Ok(Self::Expired),
            "applying" => Ok(Self::Applying),
            "applied" => Ok(Self::Applied),
            "known_failure" => Ok(Self::KnownFailure),
            "uncertain" => Ok(Self::Uncertain),
            "conflict" => Ok(Self::Conflict),
            "reconciliation" => Ok(Self::Reconciliation),
            _ => Err(CoreError(ErrorKind::Unavailable, "journal_unavailable")),
        }
    }
}
impl Outcome {
    pub fn state(self) -> OperationState {
        match self {
            Self::Applied => OperationState::Applied,
            Self::KnownFailure => OperationState::KnownFailure,
            Self::Uncertain => OperationState::Uncertain,
            Self::Conflict => OperationState::Conflict,
            Self::Reconciliation => OperationState::Reconciliation,
        }
    }
}

impl Operation {
    pub fn approval_event(
        &self,
        preview_digest: &str,
        decision: &str,
        now: i64,
    ) -> Result<OperationEvent, CoreError> {
        if self.preview.preview_digest != preview_digest {
            return Err(CoreError(ErrorKind::Conflict, "operation_conflict"));
        }
        if self.preview.expires_at <= now
            && matches!(
                self.state,
                OperationState::Previewed | OperationState::Approved
            )
        {
            return Ok(OperationEvent::Expire);
        }
        match decision {
            "approve" => Ok(OperationEvent::Approve),
            "reject" => Ok(OperationEvent::Reject),
            _ => Err(CoreError::invalid()),
        }
    }
    pub fn apply_event(&self, now: i64) -> OperationEvent {
        if self.preview.expires_at <= now && self.state == OperationState::Approved {
            OperationEvent::Expire
        } else {
            OperationEvent::BeginApply
        }
    }
}
