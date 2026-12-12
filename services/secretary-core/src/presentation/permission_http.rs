//! Consent-only routes; role authentication precedes typed command dispatch.
use crate::{
    application::{bus::CommandBus, commands::Command},
    domain::error::{CoreError, ErrorKind},
    infrastructure::permission_protocol::{PermissionProtocol, Role, MAX_BYTES},
};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone)]
struct PermissionState {
    bus: CommandBus,
    protocol: Arc<PermissionProtocol>,
}
/// Mount only native/operator permission routes on a matching permission bus.
/// # Errors
/// Rejects legacy buses or a configured owner/agent/deployment mismatch.
pub fn router(bus: CommandBus, protocol: PermissionProtocol) -> Result<Router, CoreError> {
    if bus.permission_binding() != Some(protocol.binding()) {
        return Err(CoreError(
            ErrorKind::Forbidden,
            "permission_profile_required",
        ));
    }
    Ok(Router::new()
        .route("/v1/permissions/native/challenge", get(native_challenge))
        .route(
            "/v1/permissions/operator/challenge",
            get(operator_challenge),
        )
        .route("/v1/permissions/native", post(native_dispatch))
        .route("/v1/permissions/operator", post(operator_dispatch))
        .layer(DefaultBodyLimit::max(MAX_BYTES))
        .with_state(PermissionState {
            bus,
            protocol: Arc::new(protocol),
        }))
}
async fn native_challenge(State(state): State<PermissionState>) -> impl IntoResponse {
    challenge(&state, Role::Native)
}
async fn operator_challenge(State(state): State<PermissionState>) -> impl IntoResponse {
    challenge(&state, Role::Operator)
}
fn challenge(state: &PermissionState, role: Role) -> impl IntoResponse {
    (
        [("cache-control", "no-store")],
        Json(state.protocol.challenge(role)),
    )
}
async fn native_dispatch(
    State(state): State<PermissionState>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    dispatch(state, Role::Native, headers, bytes).await
}
async fn operator_dispatch(
    State(state): State<PermissionState>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    dispatch(state, Role::Operator, headers, bytes).await
}
async fn dispatch(
    state: PermissionState,
    role: Role,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let proof = headers
        .get("x-ciel-permission-proof")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let frame = match state.protocol.accept(role, &bytes, proof) {
        Ok(frame) => frame,
        Err(_) => {
            return (
                StatusCode::UNAUTHORIZED,
                [("cache-control", "no-store")],
                Json(json!({"ok":false,"error":{"code":"permission_authentication_failed"}})),
            )
                .into_response()
        }
    };
    let result = if role.permits(&frame.command) {
        state.bus.execute(Command::Permission(frame.command)).await
    } else {
        Err(CoreError(ErrorKind::Forbidden, "permission_role_forbidden"))
    };
    let (status, body) = match result {
        Ok(data) => (StatusCode::OK, json!({"ok":true,"data":data})),
        Err(error) => (
            status(error.0),
            json!({"ok":false,"error":{"code":error.1}}),
        ),
    };
    signed(&state.protocol, role, &frame.nonce, status, body)
}
fn signed(
    protocol: &PermissionProtocol,
    role: Role,
    nonce: &str,
    mut status: StatusCode,
    body: Value,
) -> Response {
    let bytes = match serde_json::to_vec(&body) {
        Ok(bytes) if bytes.len() <= MAX_BYTES => bytes,
        _ => {
            status = StatusCode::PAYLOAD_TOO_LARGE;
            br#"{"ok":false,"error":{"code":"permission_response_too_large"}}"#.to_vec()
        }
    };
    let proof = protocol.response_proof(role, nonce, status.as_u16(), &bytes);
    (
        status,
        [
            ("content-type", "application/json"),
            ("cache-control", "no-store"),
            ("x-ciel-permission-proof", proof.as_str()),
        ],
        bytes,
    )
        .into_response()
}
fn status(kind: ErrorKind) -> StatusCode {
    match kind {
        ErrorKind::InvalidInput => StatusCode::BAD_REQUEST,
        ErrorKind::Unauthorized => StatusCode::UNAUTHORIZED,
        ErrorKind::Forbidden => StatusCode::FORBIDDEN,
        ErrorKind::NotFound => StatusCode::NOT_FOUND,
        ErrorKind::Conflict => StatusCode::CONFLICT,
        ErrorKind::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}
