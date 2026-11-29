//! Pure registry planning for bounded setup; publication and authority live elsewhere.
use super::{
    error::{CoreError, ErrorKind},
    registry::{Document, Kind, Registry, Spreadsheet, View},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Owner-selected Ciel access, independent of the Google account's wider grants.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ResourcePermission {
    /// Permit registered bounded reads only.
    ReadOnly,
    /// Request supported edits, subject to separate admission and task approval.
    ReadWrite,
}

/// One owner-selected registration; grants become effective only after admission.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Registration {
    /// A readable Google Doc; a changed physical identity receives no write grant.
    Document {
        /// Logical resource name.
        alias: String,
        /// Selected physical Google file identifier.
        id: String,
        /// Omission preserves an unchanged target's existing grant.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        permission: Option<ResourcePermission>,
    },
    /// One bounded grid view inside a selected spreadsheet.
    Spreadsheet {
        /// Logical spreadsheet name.
        alias: String,
        /// Selected physical spreadsheet identifier.
        id: String,
        /// Logical view name.
        view: String,
        /// Physical tab identifier, including zero.
        sheet_id: i64,
        /// Exact physical tab title.
        title: String,
        /// Bounded readable A1 rectangle.
        range: String,
        /// Omission preserves only an identical existing view's grant.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        permission: Option<ResourcePermission>,
        /// Optional narrower write rectangle; read-write defaults to the read range.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        writable_range: Option<String>,
        /// Creating a tab is a separate explicit spreadsheet-wide grant.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create_tabs: Option<bool>,
    },
}

/// Explicit configuration removal; it never deletes a Google file or tab.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Removal {
    /// Unregister one document alias.
    Document {
        /// Existing document alias.
        alias: String,
    },
    /// Unregister one spreadsheet alias and all its views.
    Spreadsheet {
        /// Existing spreadsheet alias.
        alias: String,
    },
    /// Remove one view; removing the last view unregisters its parent.
    View {
        /// Existing spreadsheet alias.
        spreadsheet: String,
        /// Existing view name.
        view: String,
    },
}

/// A finite declarative change set, without actors, paths, secrets or approval flags.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrySelection {
    #[serde(default)]
    resources: Vec<Registration>,
    #[serde(default)]
    remove: Vec<Removal>,
}

fn invalid(code: &'static str) -> CoreError {
    CoreError(ErrorKind::InvalidInput, code)
}

impl RegistrySelection {
    /// Build a candidate while preserving unrelated registrations and permissions.
    ///
    /// New physical targets and changed grid definitions start read-only. This
    /// function reads no files and supplies no approval or publication authority.
    ///
    /// # Examples
    /// ```
    /// use secretary_core::domain::{registry::Registry, setup::RegistrySelection};
    /// let base = Registry { version: "v1".into(), spreadsheets: vec![], documents: vec![] };
    /// let input: RegistrySelection = serde_json::from_str(
    ///     r#"{"resources":[{"kind":"document","alias":"notes","id":"synthetic-doc"}]}"#).expect("static example");
    /// let candidate = input.candidate(&base, "v2")?;
    /// assert!(candidate.documents[0].readable);
    /// assert!(!candidate.documents[0].writable);
    /// # Ok::<(), secretary_core::CoreError>(())
    /// ```
    ///
    /// # Errors
    /// Rejects invalid bases, conflicting/oversized selections, unknown removals,
    /// unchanged versions and candidates that fail the complete registry contract.
    pub fn candidate(&self, base: &Registry, version: &str) -> Result<Registry, CoreError> {
        base.validate().map_err(|_| invalid("setup_invalid_base"))?;
        if version.is_empty()
            || version.len() > 128
            || version.chars().any(char::is_control)
            || version == base.version
            || self.resources.len() + self.remove.len() == 0
            || self.resources.len() + self.remove.len() > 8
        {
            return Err(invalid("setup_invalid_selection"));
        }
        self.validate_selection()?;
        let mut candidate = base.clone();
        for removal in &self.remove {
            remove(&mut candidate, removal)?;
        }
        for resource in &self.resources {
            upsert(&mut candidate, resource);
        }
        candidate.version = version.into();
        candidate
            .validate()
            .map_err(|_| invalid("setup_invalid_registry"))?;
        Ok(candidate)
    }

    fn validate_selection(&self) -> Result<(), CoreError> {
        let mut aliases: BTreeMap<&str, &str> = BTreeMap::new();
        let mut ids: BTreeMap<&str, &str> = BTreeMap::new();
        let mut entries = BTreeSet::new();
        for registration in &self.resources {
            let (alias, id, view) = match registration {
                Registration::Document { alias, id, .. } => (alias.as_str(), id.as_str(), None),
                Registration::Spreadsheet {
                    alias, id, view, ..
                } => (alias.as_str(), id.as_str(), Some(view.as_str())),
            };
            if !bounded(alias, 100)
                || !bounded(id, 200)
                || view.is_some_and(|name| !bounded(name, 100))
            {
                return Err(invalid("setup_invalid_selection"));
            }
            if aliases.get(alias).is_some_and(|old| *old != id)
                || ids.get(id).is_some_and(|old| *old != alias)
                || !entries.insert((alias, view))
                || self.remove.iter().any(|removal| match removal {
                    Removal::Document { alias: removed } => {
                        view.is_none() && alias == removed.as_str()
                    }
                    Removal::Spreadsheet { alias: removed } => {
                        view.is_some() && alias == removed.as_str()
                    }
                    Removal::View {
                        spreadsheet,
                        view: removed,
                    } => alias == spreadsheet.as_str() && view == Some(removed.as_str()),
                })
            {
                return Err(invalid("setup_target_conflict"));
            }
            aliases.insert(alias, id);
            ids.insert(id, alias);
            if let Registration::Spreadsheet {
                permission,
                writable_range,
                create_tabs,
                ..
            } = registration
            {
                if (writable_range.is_some() && *permission != Some(ResourcePermission::ReadWrite))
                    || (*create_tabs == Some(true)
                        && *permission != Some(ResourcePermission::ReadWrite))
                {
                    return Err(invalid("setup_write_permission_required"));
                }
                if self.resources.iter().any(|other| matches!(other,
                    Registration::Spreadsheet { alias: other_alias, create_tabs: Some(other_grant), .. }
                    if other_alias == alias && create_tabs.is_some_and(|grant| grant != *other_grant)))
                {
                    return Err(invalid("setup_target_conflict"));
                }
            }
        }
        Ok(())
    }
}

fn bounded(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn remove(registry: &mut Registry, removal: &Removal) -> Result<(), CoreError> {
    let found = match removal {
        Removal::Document { alias } => {
            let before = registry.documents.len();
            registry.documents.retain(|item| item.alias != *alias);
            before != registry.documents.len()
        }
        Removal::Spreadsheet { alias } => {
            let before = registry.spreadsheets.len();
            registry.spreadsheets.retain(|item| item.alias != *alias);
            before != registry.spreadsheets.len()
        }
        Removal::View { spreadsheet, view } => {
            let Some(parent) = registry
                .spreadsheets
                .iter_mut()
                .find(|s| s.alias == *spreadsheet)
            else {
                return Err(invalid("setup_target_not_found"));
            };
            let before = parent.views.len();
            parent.views.retain(|item| item.name != *view);
            let found = before != parent.views.len();
            registry.spreadsheets.retain(|item| !item.views.is_empty());
            found
        }
    };
    if !found {
        return Err(invalid("setup_target_not_found"));
    }
    Ok(())
}

fn upsert(registry: &mut Registry, resource: &Registration) {
    match resource {
        Registration::Document {
            alias,
            id,
            permission,
        } => {
            if let Some(document) = registry.documents.iter_mut().find(|d| d.alias == *alias) {
                if document.id != *id {
                    document.writable = false;
                }
                document.id.clone_from(id);
                document.readable = true;
                if let Some(permission) = permission {
                    document.writable = *permission == ResourcePermission::ReadWrite;
                }
            } else {
                registry.documents.push(Document {
                    alias: alias.clone(),
                    id: id.clone(),
                    readable: true,
                    writable: *permission == Some(ResourcePermission::ReadWrite),
                });
            }
        }
        Registration::Spreadsheet {
            alias,
            id,
            view,
            sheet_id,
            title,
            range,
            permission,
            writable_range,
            create_tabs,
        } => {
            let replacement = View {
                name: view.clone(),
                sheet_id: *sheet_id,
                title: title.clone(),
                kind: Kind::Grid,
                range: range.clone(),
                headers: BTreeMap::new(),
                merges: vec![],
                writable_range: (*permission == Some(ResourcePermission::ReadWrite))
                    .then(|| writable_range.as_ref().unwrap_or(range).clone()),
                write_schema: None,
                formulas: BTreeMap::new(),
            };
            if let Some(parent) = registry.spreadsheets.iter_mut().find(|s| s.alias == *alias) {
                if parent.id != *id {
                    // A new physical workbook must not inherit another workbook's grants.
                    parent.id.clone_from(id);
                    parent.create_tabs = false;
                    parent.views.clear();
                }
                parent.readable = true;
                if let Some(grant) = create_tabs {
                    parent.create_tabs = *grant;
                }
                if let Some(existing) = parent.views.iter_mut().find(|v| v.name == *view) {
                    if existing.kind != Kind::Grid
                        || existing.sheet_id != *sheet_id
                        || existing.title != *title
                        || existing.range != *range
                    {
                        *existing = replacement;
                    } else if let Some(permission) = permission {
                        existing.writable_range = (*permission == ResourcePermission::ReadWrite)
                            .then(|| writable_range.as_ref().unwrap_or(range).clone());
                    }
                } else {
                    parent.views.push(replacement);
                }
            } else {
                registry.spreadsheets.push(Spreadsheet {
                    alias: alias.clone(),
                    id: id.clone(),
                    readable: true,
                    create_tabs: create_tabs.unwrap_or(false),
                    views: vec![replacement],
                });
            }
        }
    }
}

#[cfg(test)]
mod tests;
