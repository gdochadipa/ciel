//! Explicit zero-provider entry; production preflight and router remain separate.
use super::{journal::Journal, setup_protocol::SetupProtocol, setup_registry::SetupRegistry};
use crate::{
    application::{bus::CommandBus, setup::RegistrySetup},
    presentation::setup_http,
};
use std::{path::Path, sync::Arc};

/// Start configuration-only serving under the existing protected service identity.
///
/// # Errors
/// Returns sanitized startup errors. Never constructs a Google client, loads its
/// credential file, enables source routes or writes qualification records.
#[tokio::main]
pub async fn run() -> Result<(), &'static str> {
    platform()?;
    if std::env::var("SECRETARY_SETUP_ENABLED").as_deref() != Ok("true") {
        return Err("setup_profile_not_enabled");
    }
    for flag in [
        "CIEL_PERMISSION_CONTROL_ENABLED",
        "SECRETARY_WRITES_ENABLED",
        "SECRETARY_WRITE_TASKS_ENABLED",
        "SECRETARY_MOCK_MODE",
    ] {
        if !matches!(
            std::env::var(flag).as_deref(),
            Err(std::env::VarError::NotPresent) | Ok("false")
        ) {
            return Err("setup_incompatible_profile");
        }
    }
    let owner = std::env::var("SECRETARY_OWNER").map_err(|_| "setup_owner_required")?;
    let agent = std::env::var("SECRETARY_SETUP_AGENT").map_err(|_| "setup_agent_required")?;
    let secret = std::env::var("SECRETARY_SETUP_TOKEN").map_err(|_| "setup_key_required")?;
    for other in ["SECRETARY_CORE_TOKEN", "SECRETARY_APPROVAL_TOKEN"] {
        if std::env::var(other).is_ok_and(|value| value == secret) {
            return Err("setup_distinct_key_required");
        }
    }
    let directory = std::env::var("SECRETARY_STATE_DIR").map_err(|_| "setup_state_required")?;
    let path = Path::new(&directory);
    let target = SetupRegistry::open(path).map_err(|_| "setup_unsafe_state")?;
    safe_state(path)?;
    // Opening the existing journal also acquires its single-writer process lock.
    let journal = Journal::open_setup_bound(path, &owner, &agent)
        .await
        .map_err(|e| e.1)?;
    let generation = uuid::Uuid::new_v4().to_string();
    let protocol = SetupProtocol::new(&secret, generation.clone(), owner.clone(), agent.clone())
        .map_err(|e| e.1)?;
    let setup = RegistrySetup::new(
        owner,
        agent,
        generation,
        Arc::new(journal),
        Arc::new(target),
    )
    .map_err(|e| e.1)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8787")
        .await
        .map_err(|_| "setup_listener_unavailable")?;
    axum::serve(
        listener,
        setup_http::router(CommandBus::new_setup(setup), protocol),
    )
    .await
    .map_err(|_| "setup_server_unavailable")
}

fn safe_state(path: &Path) -> Result<(), &'static str> {
    use std::os::unix::fs::MetadataExt;
    for entry in std::fs::read_dir(path).map_err(|_| "setup_unsafe_state")? {
        let entry = entry.map_err(|_| "setup_unsafe_state")?;
        let meta = std::fs::symlink_metadata(entry.path()).map_err(|_| "setup_unsafe_state")?;
        if !meta.is_file()
            || meta.uid() != unsafe { libc::geteuid() }
            || meta.nlink() != 1
            || meta.mode() & 0o7777 != 0o600
        {
            return Err("setup_unsafe_state");
        }
        let name = entry.file_name();
        let name = name.to_str().ok_or("setup_unsafe_state")?;
        if ![
            "registry.json",
            "secretary.lock",
            "secretary.sqlite3",
            "secretary.sqlite3-wal",
            "secretary.sqlite3-shm",
        ]
        .contains(&name)
            && name
                .strip_prefix(".ciel-registry-")
                .is_none_or(|suffix| uuid::Uuid::parse_str(suffix).is_err())
        {
            return Err("setup_unsafe_state");
        }
    }
    Ok(())
}
#[cfg(target_os = "linux")]
pub(crate) fn platform() -> Result<(), &'static str> {
    if unsafe { libc::geteuid() } == 0
        || unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) } != 1
    {
        return Err("setup_protected_identity_required");
    }
    Ok(())
}
#[cfg(not(target_os = "linux"))]
pub(crate) fn platform() -> Result<(), &'static str> {
    Err("setup_linux_required")
}
