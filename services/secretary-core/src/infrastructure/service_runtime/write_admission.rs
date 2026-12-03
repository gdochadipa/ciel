//! Additive administrator-controlled write authority; readonly evidence stays readonly.
use super::{admission, ReadOnlyRuntimeSnapshot};
use crate::domain::workspace_policy::WritePolicy;
use crate::{
    application::ports::RuntimeAuthority,
    domain::{registry::Registry, source_checks::ReadCheckScope},
};
use std::{path::Path, sync::Arc};

/// Sealed result of protected-file loading, not a deserializable admission claim.
pub(super) struct AdmittedWritePolicy {
    pub(super) registry: Registry,
    pub(super) digest: String,
    expires_at: i64,
}

/// Runtime checks pin the same files, release, owner and live Gateway as reads.
pub(super) struct ManagedWriteAuthority {
    pub(super) readonly: Arc<super::ReadOnlyRuntimeAuthority>,
    pub(super) policy: AdmittedWritePolicy,
}
impl RuntimeAuthority for ManagedWriteAuthority {
    fn check(&self) -> Result<(), &'static str> {
        self.readonly.check_runtime()?;
        if chrono::Utc::now().timestamp() >= self.policy.expires_at {
            return Err("write_admission_expired");
        }
        Ok(())
    }
}

pub(super) fn load(
    prepared: &mut ReadOnlyRuntimeSnapshot,
    plugin: &Path,
    path: &Path,
) -> Result<AdmittedWritePolicy, &'static str> {
    let base = admission::binding(prepared, plugin)?;
    let (policy, digest): (WritePolicy, String) =
        admission::protected(&mut prepared.snapshot, path)?;
    let input = prepared.inputs()?;
    let transition = input
        .setup_transition
        .ok_or("write_admission_setup_required")?;
    let scope = ReadCheckScope::new(
        input.owner.into(),
        transition.agent.clone(),
        input.deployment_generation.into(),
        input.google_principal.into(),
    )
    .map_err(|_| "write_admission_scope")?;
    policy.validate(
        &base,
        &scope,
        input.registry,
        chrono::Utc::now().timestamp(),
    )?;
    prepared.check_pre_runtime()?;
    Ok(AdmittedWritePolicy {
        registry: policy.registry,
        digest,
        expires_at: policy.expires_at,
    })
}
