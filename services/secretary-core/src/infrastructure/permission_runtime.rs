//! Explicit consent-only startup; provider credentials are never opened here.
use super::{journal::Journal, permission_protocol::PermissionProtocol};
use crate::{
    application::permissions::PermissionAuthority, domain::permission::PermissionBinding,
    presentation::permission_http, CommandBus,
};

/// Start the explicitly selected permission-control profile on loopback.
/// # Errors
/// Refuses unprotected identity, disabled/competing profiles or invalid bindings/keys.
#[tokio::main]
pub async fn run() -> Result<(), &'static str> {
    super::setup_runtime::platform().map_err(|_| "permission_protected_identity_required")?;
    if std::env::var("CIEL_PERMISSION_CONTROL_ENABLED").as_deref() != Ok("true") {
        return Err("permission_profile_not_enabled");
    }
    for flag in [
        "SECRETARY_SETUP_ENABLED",
        "SECRETARY_WRITES_ENABLED",
        "SECRETARY_WRITE_TASKS_ENABLED",
        "SECRETARY_MOCK_MODE",
    ] {
        if !matches!(
            std::env::var(flag).as_deref(),
            Err(std::env::VarError::NotPresent) | Ok("false")
        ) {
            return Err("permission_incompatible_profile");
        }
    }
    let required =
        |name: &str| std::env::var(name).map_err(|_| "permission_configuration_required");
    let binding = PermissionBinding {
        owner: required("SECRETARY_OWNER")?,
        agent: required("CIEL_PERMISSION_AGENT")?,
        deployment: required("CIEL_PERMISSION_DEPLOYMENT")?,
    };
    let native = required("CIEL_PERMISSION_NATIVE_KEY")?;
    let operator = required("CIEL_PERMISSION_OPERATOR_KEY")?;
    for name in [
        "SECRETARY_CORE_TOKEN",
        "SECRETARY_APPROVAL_TOKEN",
        "SECRETARY_SETUP_TOKEN",
    ] {
        if std::env::var(name).is_ok_and(|other| other == native || other == operator) {
            return Err("permission_distinct_keys_required");
        }
    }
    let timezone = required("CIEL_PERMISSION_TIMEZONE")?;
    if timezone.parse::<chrono_tz::Tz>().is_err() {
        return Err("permission_timezone_invalid");
    }
    let protocol = PermissionProtocol::new(
        &native,
        &operator,
        uuid::Uuid::new_v4().to_string(),
        binding.clone(),
    )
    .map_err(|error| error.1)?;
    let directory = required("SECRETARY_STATE_DIR")?;
    let journal = Journal::open_permission_bound(std::path::Path::new(&directory), &binding)
        .await
        .map_err(|error| error.1)?;
    let authority = PermissionAuthority::new(
        journal
            .permission_ledger(binding)
            .map_err(|error| error.1)?,
        &timezone,
    )
    .map_err(|error| error.1)?;
    let router = permission_http::router(CommandBus::new_permissions(authority), protocol)
        .map_err(|error| error.1)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8787")
        .await
        .map_err(|_| "permission_listener_unavailable")?;
    axum::serve(listener, router)
        .await
        .map_err(|_| "permission_server_unavailable")
}
