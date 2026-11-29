//! The public HTTP error contract carries safe, actionable provider evidence.
use axum::{body::to_bytes, response::IntoResponse};
use secretary_core::CoreError;
use serde_json::Value;

#[tokio::test]
async fn forbidden_google_response_reports_status_without_claiming_a_missing_share() {
    let response = CoreError::google_status(403).into_response();
    assert_eq!(response.status(), 502);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "google_http_403");
    assert_eq!(body["error"]["diagnostic"]["http_status"], 403);
    assert_eq!(body["error"]["diagnostic"]["category"], "access_denied");
    assert_eq!(body["error"]["retryable"], false);
    assert!(body["error"]["diagnostic"]["guidance"]
        .as_str()
        .unwrap()
        .contains("API"));
}

#[tokio::test]
async fn http_status_matrix_is_sanitized_and_only_transient_reads_are_retryable() {
    for (status, code, retryable) in [
        (400, "google_http_400", false),
        (401, "google_http_401", false),
        (403, "google_http_403", false),
        (404, "google_http_404", false),
        (409, "google_http_409", false),
        (412, "google_http_412", false),
        (422, "google_http_422", false),
        (429, "google_http_429", true),
        (500, "google_http_500", true),
        (502, "google_http_502", true),
        (503, "google_http_503", true),
        (504, "google_http_504", true),
    ] {
        let response = CoreError::google_status(status).into_response();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], code);
        assert_eq!(body["error"]["retryable"], retryable);
        assert_eq!(body["error"]["diagnostic"]["http_status"], status);
    }
}

mod common;
#[tokio::test]
async fn google_adapter_keeps_last_status_retries_reads_boundedly_and_discards_private_body() {
    use axum::{http::StatusCode, routing::get, Json, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    for (status, calls) in [(403, 1), (404, 1), (429, 3), (503, 3)] {
        let requests = Arc::new(AtomicUsize::new(0));
        let observed = requests.clone();
        let app = Router::new().route(
            "/spreadsheets/demo-spreadsheet",
            get(move || {
                let observed = observed.clone();
                async move {
                    observed.fetch_add(1, Ordering::SeqCst);
                    (
                        StatusCode::from_u16(status).unwrap(),
                        Json(serde_json::json!({"private":"synthetic-secret-provider-body"})),
                    )
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (registry, _) = common::fixture();
        let client = secretary_core::GoogleClient::static_token(&base, "synthetic-token").unwrap();
        let error = client.read(&registry.spreadsheets[0]).await.unwrap_err();
        assert_eq!(error.public_error()["diagnostic"]["http_status"], status);
        assert!(!error
            .public_error()
            .to_string()
            .contains("synthetic-secret-provider-body"));
        assert_eq!(requests.load(Ordering::SeqCst), calls);
        server.abort();
        let _ = server.await;
    }
}
