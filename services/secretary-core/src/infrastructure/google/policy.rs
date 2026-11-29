//! Current registration narrows an admitted read snapshot; it never adds grants.
use super::GoogleClient;
use crate::{
    application::ports::RegistrySetupPort,
    domain::{
        error::{CoreError, ErrorKind},
        registry::{Document, Spreadsheet},
    },
};
use std::sync::Arc;

fn revoked() -> CoreError {
    CoreError(ErrorKind::Forbidden, "source_permission_revoked")
}

impl GoogleClient {
    /// Enforce saved revocations alongside the immutable admitted read snapshot.
    ///
    /// New registrations cannot enlarge this client's registered command targets
    /// or OAuth scopes. Each source dispatch and result delivery rechecks policy.
    ///
    /// # Errors
    /// Rejects write clients, replacement guards and unavailable desired state.
    pub fn with_registration_policy(
        mut self,
        policy: Arc<dyn RegistrySetupPort>,
    ) -> Result<Self, String> {
        if !self.read_only
            || self.registration_policy.is_some()
            || policy
                .snapshot()
                .map_err(|_| "registration policy unavailable")?
                .registry
                .is_none()
        {
            return Err(
                "registration policy requires a read-only client and saved registry".into(),
            );
        }
        self.registration_policy = Some(policy);
        Ok(self)
    }

    pub(super) fn check_document(&self, source: &Document) -> Result<(), CoreError> {
        let Some(policy) = &self.registration_policy else {
            return Ok(());
        };
        let current = policy.snapshot()?.registry.ok_or_else(revoked)?;
        if !source.readable
            || !current
                .documents
                .iter()
                .any(|d| d.alias == source.alias && d.id == source.id && d.readable)
        {
            return Err(revoked());
        }
        Ok(())
    }

    pub(super) fn check_sheet(&self, source: &Spreadsheet) -> Result<(), CoreError> {
        let Some(policy) = &self.registration_policy else {
            return Ok(());
        };
        let current = policy.snapshot()?.registry.ok_or_else(revoked)?;
        let selected = current
            .spreadsheets
            .iter()
            .find(|s| s.alias == source.alias && s.id == source.id && s.readable)
            .ok_or_else(revoked)?;
        // A changed/narrowed view requires a new admitted source snapshot. Do not
        // fetch an old wider rectangle and then discard the excess after reading.
        if !source.readable
            || source.views.is_empty()
            || !source
                .views
                .iter()
                .all(|v| selected.views.iter().any(|n| n.same_read_definition(v)))
        {
            return Err(revoked());
        }
        Ok(())
    }
}
