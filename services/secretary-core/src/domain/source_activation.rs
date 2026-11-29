//! Select requested source access without enlarging saved permissions.
use super::{
    error::{CoreError, ErrorKind},
    registry::Registry,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// A saved resource selected for an independent owner activation decision.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActivationResource {
    /// One saved document and its configured permission.
    Document {
        /// Existing logical alias.
        alias: String,
    },
    /// A saved spreadsheet, or one of its registered views.
    Spreadsheet {
        /// Existing logical alias.
        alias: String,
        /// Omit to select all registered views.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<String>,
    },
}

/// Retain still-registered admitted reads and add only explicit saved selections.
///
/// # Errors
/// Rejects invalid/duplicate/oversized selections, unknown aliases/views, invalid
/// saved data and an unsupported write-active baseline. No provider IO occurs.
pub fn candidate(
    saved: &Registry,
    active: Option<&Registry>,
    resources: &[ActivationResource],
) -> Result<Registry, CoreError> {
    let invalid = || CoreError(ErrorKind::InvalidInput, "setup_activation_selection");
    saved.validate().map_err(|_| invalid())?;
    if resources.is_empty() || resources.len() > 8 {
        return Err(invalid());
    }
    let mut result = Registry {
        version: saved.version.clone(),
        documents: vec![],
        spreadsheets: vec![],
    };
    if let Some(active) = active {
        active.validate_read_only().map_err(|_| invalid())?;
        result.documents = active
            .documents
            .iter()
            .filter(|old| {
                saved
                    .documents
                    .iter()
                    .any(|d| d.alias == old.alias && d.id == old.id && d.readable)
            })
            .cloned()
            .collect();
        for old in &active.spreadsheets {
            if let Some(current) = saved
                .spreadsheets
                .iter()
                .find(|s| s.alias == old.alias && s.id == old.id && s.readable)
            {
                let mut retained = old.clone();
                retained
                    .views
                    .retain(|v| current.views.iter().any(|n| n.same_read_definition(v)));
                if !retained.views.is_empty() {
                    result.spreadsheets.push(retained);
                }
            }
        }
    }
    let mut selected = BTreeSet::new();
    for resource in resources {
        let alias = match resource {
            ActivationResource::Document { alias }
            | ActivationResource::Spreadsheet { alias, .. } => alias,
        };
        if !selected.insert(alias) {
            return Err(invalid());
        }
        match resource {
            ActivationResource::Document { alias } => {
                let source = saved
                    .documents
                    .iter()
                    .find(|d| d.alias == *alias && d.readable)
                    .ok_or_else(invalid)?;
                result.documents.retain(|d| d.alias != *alias);
                result.documents.push(source.clone());
            }
            ActivationResource::Spreadsheet { alias, view } => {
                let mut source = saved
                    .spreadsheets
                    .iter()
                    .find(|s| s.alias == *alias && s.readable)
                    .ok_or_else(invalid)?
                    .clone();
                if let Some(view) = view {
                    source.views.retain(|v| v.name == *view);
                }
                if source.views.is_empty() {
                    return Err(invalid());
                }
                if let Some(old) = result
                    .spreadsheets
                    .iter_mut()
                    .find(|s| s.alias == *alias && s.id == source.id)
                {
                    for view in source.views {
                        old.views.retain(|v| v.name != view.name);
                        old.views.push(view);
                    }
                    old.create_tabs = source.create_tabs;
                } else {
                    result.spreadsheets.retain(|s| s.alias != *alias);
                    result.spreadsheets.push(source);
                }
            }
        }
    }
    result.validate().map_err(|_| invalid())?;
    Ok(result)
}
