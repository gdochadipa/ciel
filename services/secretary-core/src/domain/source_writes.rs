//! Exact write-test scope. Data alone never establishes protected host authority.
use super::{
    documents,
    error::{CoreError, ErrorKind},
    registry::{Kind, Registry},
    source_activation::ActivationResource,
    source_checks::fingerprint,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Independently tested action families; append/formulas/tab creation are excluded.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WriteFamily {
    /// Literal values in a registered grid rectangle.
    GridUpdate,
    /// A unique plain-text replacement within one Docs tab.
    DocsReplace,
}

/// Immutable physical target, permission definition and supported action family.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WriteTarget {
    /// Saved alias and exact Sheets view.
    pub resource: ActivationResource,
    /// Exact Docs tab, absent for Sheets.
    pub tab_id: Option<String>,
    /// Exact numeric Sheets tab identity, absent for Docs.
    pub sheet_id: Option<i64>,
    /// Complete registered editing rectangle, absent for Docs.
    pub write_area: Option<String>,
    /// Physical Google file identity.
    pub physical_id: String,
    /// Fingerprint of the effective saved write permission and source definition.
    pub definition: String,
    /// This test cannot qualify a different mutation family.
    pub family: WriteFamily,
}
impl WriteTarget {
    /// Resolve one explicit saved writable scope, without provider access.
    /// # Errors
    /// Denies readonly, unsupported or ambiguous selections.
    pub fn from_registry(
        registry: &Registry,
        resource: &ActivationResource,
        tab_id: Option<&str>,
    ) -> Result<Self, CoreError> {
        let denied = || CoreError(ErrorKind::Forbidden, "write_scope_unavailable");
        let (physical_id, definition, family, sheet_id, write_area) = match resource {
            ActivationResource::Document { alias } => {
                let doc = registry.document(alias)?;
                if !doc.writable || !tab_id.is_some_and(documents::valid_tab) {
                    return Err(denied());
                }
                (
                    doc.id.clone(),
                    fingerprint(&json!([doc.alias, doc.id, tab_id, "replace_text"])),
                    WriteFamily::DocsReplace,
                    None,
                    None,
                )
            }
            ActivationResource::Spreadsheet {
                alias,
                view: Some(view),
            } if tab_id.is_none() => {
                let sheet = registry.lookup(alias)?;
                let view = sheet
                    .views
                    .iter()
                    .find(|v| v.name == *view)
                    .ok_or_else(denied)?;
                if view.kind != Kind::Grid || view.writable_range.is_none() {
                    return Err(denied());
                }
                (
                    sheet.id.clone(),
                    fingerprint(&json!([sheet.alias, sheet.id, view])),
                    WriteFamily::GridUpdate,
                    Some(view.sheet_id),
                    view.writable_range.clone(),
                )
            }
            _ => return Err(denied()),
        };
        Ok(Self {
            resource: resource.clone(),
            tab_id: tab_id.map(str::to_owned),
            sheet_id,
            write_area,
            physical_id,
            definition,
            family,
        })
    }
    /// Stable identity across unrelated registrations; no alias-only reuse.
    pub fn key(&self) -> String {
        fingerprint(&json!(["ciel.write-target.v1", self]))
    }
}

/// Metadata linking one exact probe to its earlier conditional activation consent.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteProbe {
    /// Exact registered write target.
    pub target: WriteTarget,
    /// Applied conditional owner activation request.
    pub activation_id: String,
    /// Normal operation FSM identity for the actual provider effect.
    pub operation_id: String,
    /// Sanitized original provider HTTP status, independent of observed source state.
    #[serde(default)]
    pub provider_status: Option<u16>,
    /// Monotonic permission epoch; revocation/regrant never revives old consent.
    pub epoch: u64,
    /// Native setup generation that created this exact test preview.
    pub generation: String,
    /// Owner acknowledgement that completes conditional activation.
    pub confirmation_id: Option<String>,
}

/// Derived readiness; persisted operation states remain the only execution FSM.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WriteReadiness {
    /// No source effect has been observed.
    NotTested,
    /// Execution might have reached Google; observation only.
    Reconciliation,
    /// Observed exact result still needs owner acknowledgement.
    AwaitingConfirmation,
    /// Exact result plus conditional consent plus acknowledgement are present.
    Active,
    /// A terminal failure/conflict does not establish write evidence.
    Failed,
}
impl WriteReadiness {
    /// Derive readiness without promoting unknown or failed source outcomes.
    pub fn from_operation(state: super::operation::OperationState, confirmed: bool) -> Self {
        use super::operation::OperationState::*;
        match (state, confirmed) {
            (Applied, true) => Self::Active,
            (Applied, false) => Self::AwaitingConfirmation,
            (Applying | Uncertain | Reconciliation, _) => Self::Reconciliation,
            (Previewed | Approved, _) => Self::NotTested,
            _ => Self::Failed,
        }
    }
}
