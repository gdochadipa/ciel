//! This profile mounts configuration commands only; no source/business router.
use crate::{
    application::{bus::CommandBus, commands::Command},
    domain::error::ErrorKind,
    infrastructure::setup_protocol::SetupProtocol,
};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::json;
use std::sync::Arc;

#[derive(Clone)]
struct SetupState {
    bus: CommandBus,
    protocol: Arc<SetupProtocol>,
}

/// Compose a bounded, mutually authenticated loopback configuration API.
pub fn router(bus: CommandBus, protocol: SetupProtocol) -> Router {
    Router::new()
        .route("/v1/setup/challenge", get(challenge))
        .route("/v1/setup", post(dispatch))
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state(SetupState {
            bus,
            protocol: Arc::new(protocol),
        })
}
async fn challenge(State(state): State<SetupState>) -> impl IntoResponse {
    Json(state.protocol.challenge())
}
async fn dispatch(State(state): State<SetupState>, headers: HeaderMap, bytes: Bytes) -> Response {
    let proof = headers
        .get("x-ciel-setup-proof")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let frame = match state.protocol.accept(&bytes, proof) {
        Ok(frame) => frame,
        Err(_) => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"ok":false,"error":{"code":"setup_authentication_failed"}})),
            )
                .into_response()
        }
    };
    let (status, value) = match state.bus.execute(Command::Setup(frame.command)).await {
        Ok(data) => (StatusCode::OK, json!({"ok":true,"data":data})),
        Err(e) => {
            let status = match e.0 {
                ErrorKind::InvalidInput => StatusCode::BAD_REQUEST,
                ErrorKind::Forbidden => StatusCode::FORBIDDEN,
                ErrorKind::NotFound => StatusCode::NOT_FOUND,
                ErrorKind::Conflict => StatusCode::CONFLICT,
                ErrorKind::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            (status, json!({"ok":false,"error":{"code":e.1}}))
        }
    };
    let Ok(bytes) = serde_json::to_vec(&value) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let proof = state
        .protocol
        .response_proof(&frame.nonce, status.as_u16(), &bytes);
    (
        status,
        [
            ("content-type", "application/json"),
            ("x-ciel-setup-proof", proof.as_str()),
        ],
        bytes,
    )
        .into_response()
}
