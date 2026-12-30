use super::*;

/// Trusted coordinator ceilings for one registered physical spreadsheet.
/// Construct at composition, never from a command or an owner message.
/// This policy governs bookkeeping only, and grants no provider capability.
pub struct JobPolicy {
    pub physical_id: String,
    pub principal: String,
    pub scope: PermissionScope,
    pub ceiling: JobBudget,
    pub max_open_jobs: std::num::NonZeroU16,
    pub expires_at: i64,
}

impl JobPolicy {
    pub(crate) fn check(
        &self,
        grant: &Grant,
        limits: JobBudget,
        now: i64,
    ) -> Result<(), CoreError> {
        validate_scope(&self.scope)?;
        let resource = &grant.resource.definition;
        if self.physical_id != resource.physical_id
            || self.principal != resource.principal
            || self.expires_at <= now
            || self.expires_at < grant.expires_at
            || chrono::DateTime::from_timestamp(self.expires_at, 0).is_none()
            || !includes(&self.scope, &grant.scope)
            || !self.ceiling.valid_limits()
            || !limits.fits(self.ceiling)
        {
            return Err(CoreError(ErrorKind::Forbidden, "job_policy_required"));
        }
        Ok(())
    }
}
