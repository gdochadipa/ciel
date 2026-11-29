//! Connection evidence contains test metadata, never source contents or credentials.
use super::{error::CoreError, source_activation::ActivationResource};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Admitted principal context for evidence; independent from budget counters.
#[derive(Clone)]
pub struct ReadCheckScope {
    /// Exact configured owner.
    pub owner: String,
    /// Selected owner agent.
    pub agent: String,
    /// Existing deployment generation.
    pub generation: String,
    principal: String,
}
impl ReadCheckScope {
    /// Validate context supplied by protected composition, never tool arguments.
    /// # Errors
    /// Rejects missing/oversized/control-bearing values and invalid generation.
    pub fn new(
        owner: String,
        agent: String,
        generation: String,
        principal: String,
    ) -> Result<Self, CoreError> {
        if [&owner, &agent, &principal]
            .iter()
            .any(|s| s.is_empty() || s.len() > 256 || s.chars().any(char::is_control))
            || !super::service_config::revision(&generation)
        {
            return Err(CoreError::invalid());
        }
        Ok(Self {
            owner,
            agent,
            generation,
            principal,
        })
    }
    /// Opaque context binding without key/token contents or their hashes.
    pub fn key(&self) -> String {
        fingerprint(&serde_json::json!([
            "ciel.read-check-scope.v1",
            self.owner,
            self.agent,
            self.generation,
            self.principal
        ]))
    }
}

/// Exact registered read target; alias reuse cannot transplant its test evidence.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReadCheckTarget {
    /// Saved selector, normalized to one view for Sheets.
    pub resource: ActivationResource,
    /// Registered physical file ID.
    pub physical_id: String,
    /// Hash of the registered read identity/schema, excluding write grants.
    pub definition: String,
}
impl ReadCheckTarget {
    /// Bind one registered read definition, independent of requested write grants.
    /// # Errors
    /// Rejects unknown/unreadable targets and ambiguous spreadsheet views.
    pub fn from_registry(
        registry: &super::registry::Registry,
        resource: &ActivationResource,
    ) -> Result<Self, CoreError> {
        use super::error::ErrorKind;
        let (resource, physical_id, definition) = match resource {
            ActivationResource::Document { alias } => {
                let doc = registry.document(alias)?;
                (
                    resource.clone(),
                    doc.id.clone(),
                    fingerprint(&serde_json::json!(["document-read", alias, doc.id])),
                )
            }
            ActivationResource::Spreadsheet { alias, view } => {
                let sheet = registry.lookup(alias)?;
                let name = match view {
                    Some(name) => name,
                    None if sheet.views.len() == 1 => &sheet.views[0].name,
                    _ => {
                        return Err(CoreError(
                            ErrorKind::InvalidInput,
                            "source_check_view_required",
                        ))
                    }
                };
                let selected = sheet
                    .views
                    .iter()
                    .find(|v| v.name == *name)
                    .ok_or(CoreError::invalid())?;
                let mut read = selected.clone();
                read.writable_range = None;
                read.write_schema = None;
                (
                    ActivationResource::Spreadsheet {
                        alias: alias.clone(),
                        view: Some(name.clone()),
                    },
                    sheet.id.clone(),
                    fingerprint(&serde_json::to_value(read).map_err(|_| CoreError::invalid())?),
                )
            }
        };
        Ok(Self {
            resource,
            physical_id,
            definition,
        })
    }
    /// Bind reuse to the complete target rather than its alias alone.
    /// # Errors
    /// Returns a sanitized serialization error.
    pub fn key(&self) -> Result<String, CoreError> {
        Ok(fingerprint(
            &serde_json::to_value(self).map_err(|_| CoreError::invalid())?,
        ))
    }
}

/// Classified source read; owner approval cannot promote a failure to a pass.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReadCheckOutcome {
    /// Validated provider data yielded this hash without retaining source text.
    Passed {
        /// SHA-256 source fingerprint.
        fingerprint: String,
    },
    /// Sanitized adapter/application code, without provider prose.
    Failed {
        /// Bounded static code selected by Core.
        code: String,
    },
}

/// Durable test evidence and its independent owner acknowledgement.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReadCheckRecord {
    /// Server-generated UUID.
    pub id: String,
    /// Exact target observed.
    pub target: ReadCheckTarget,
    /// Test completion time, in Unix seconds.
    pub checked_at: i64,
    /// Actual source result.
    pub outcome: ReadCheckOutcome,
    /// Exact applied owner acknowledgement operation, if present.
    pub confirmation_operation: Option<String>,
}
impl ReadCheckRecord {
    /// Whether confirmation can reference this successful recent test.
    pub fn confirmable(&self, now: i64) -> bool {
        matches!(self.outcome, ReadCheckOutcome::Passed { .. })
            && self.checked_at <= now
            && now - self.checked_at < 900
    }
    /// Bounded result excluding source contents and credential identity.
    pub fn public(&self) -> serde_json::Value {
        let (state, fingerprint, code) = match &self.outcome {
            ReadCheckOutcome::Passed { fingerprint } => {
                ("passed", Some(fingerprint.as_str()), None)
            }
            ReadCheckOutcome::Failed { code } => ("failed", None, Some(code.as_str())),
        };
        serde_json::json!({"check_id":self.id,"target":self.target,"checked_at":self.checked_at,
            "read_test":state,"write_test":"not_checked","source_fingerprint":fingerprint,"error_code":code,
            "owner_confirmation":if self.confirmation_operation.is_some(){"confirmed"}else if state=="passed"{"pending"}else{"unavailable"},
            "confirmation_operation_id":self.confirmation_operation})
    }
}
pub(crate) fn fingerprint(value: &serde_json::Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
