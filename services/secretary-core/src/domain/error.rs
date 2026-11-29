#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    InvalidInput,
    Unauthorized,
    Forbidden,
    NotFound,
    Conflict,
    Unavailable,
    ProviderUnavailable,
    PayloadTooLarge,
}
#[derive(Debug)]
pub struct CoreError(pub ErrorKind, pub &'static str);
impl CoreError {
    /// Classify an observed Google HTTP status without retaining its private body.
    pub fn google_status(status: u16) -> Self {
        let code = match status {
            400 => "google_http_400",
            401 => "google_http_401",
            403 => "google_http_403",
            404 => "google_http_404",
            409 => "google_http_409",
            412 => "google_http_412",
            422 => "google_http_422",
            429 => "google_http_429",
            500 => "google_http_500",
            502 => "google_http_502",
            503 => "google_http_503",
            504 => "google_http_504",
            _ => "provider_unavailable",
        };
        Self(ErrorKind::ProviderUnavailable, code)
    }

    /// Safe provider evidence and recovery hints; no provider prose is forwarded.
    pub fn diagnostic(&self) -> Option<serde_json::Value> {
        let (status, category, guidance) = match self.1 {
            "google_http_400" | "google_http_422" => (Some(if self.1 == "google_http_400" {400} else {422}), "invalid_request", "Check the registered file, tab and area. Do not broaden permissions to repair a malformed request."),
            "google_http_401" => (Some(401), "authentication", "Ask the operator to check credential validity and principal. Never paste credential contents into chat."),
            "google_http_403" => (Some(403), "access_denied", "Check resource sharing, the configured principal, OAuth scope, enabled API and organization policy. HTTP 403 alone does not identify the cause."),
            "google_http_404" => (Some(404), "not_found_or_hidden", "Check the selected link and sharing. The resource may be missing or hidden from the configured principal; do not unregister it automatically."),
            "google_http_409" | "google_http_412" => (Some(if self.1 == "google_http_409" {409} else {412}), "conflict", "Reread current source and inspect the operation. Changed content requires a new preview."),
            "google_http_429" => (Some(429), "rate_limited", "Wait before another bounded read. Do not enable billing or upgrade quota automatically."),
            "google_http_500" => (Some(500), "provider_temporary", "Google returned a server error. A bounded read retry is allowed; an ambiguous write must be observed, never resent."),
            "google_http_502" => (Some(502), "provider_temporary", "Google returned a gateway error. A bounded read retry is allowed; an ambiguous write must be observed, never resent."),
            "google_http_503" => (Some(503), "provider_temporary", "Google is temporarily unavailable. A bounded read retry is allowed; an ambiguous write must be observed, never resent."),
            "google_http_504" => (Some(504), "provider_temporary", "Google returned a timeout. A bounded read retry is allowed; an ambiguous write must be observed, never resent."),
            "google_timeout" => (None, "timeout", "The request timed out. A write may have happened; inspect its operation before any further edit."),
            "google_transport" => (None, "connection", "Check network connectivity. No HTTP status was observed; do not claim that access was revoked."),
            _ => return None,
        };
        Some(
            serde_json::json!({"provider":"google","http_status":status,"category":category,"guidance":guidance}),
        )
    }

    /// Serialize the bounded owner-facing error, including only known diagnostics.
    pub fn public_error(&self) -> serde_json::Value {
        let mut error =
            serde_json::json!({"code":self.1,"message":self.1,"retryable":self.retryable_read()});
        if let Some(diagnostic) = self.diagnostic() {
            error["diagnostic"] = diagnostic;
        }
        error
    }

    /// Whether another bounded read may help; this never authorizes a write retry.
    pub fn retryable_read(&self) -> bool {
        matches!(
            self.1,
            "provider_unavailable"
                | "google_timeout"
                | "google_transport"
                | "google_http_429"
                | "google_http_500"
                | "google_http_502"
                | "google_http_503"
                | "google_http_504"
        ) && self.0 == ErrorKind::ProviderUnavailable
    }
    pub fn invalid() -> Self {
        Self(ErrorKind::InvalidInput, "invalid_input")
    }
    pub fn drift() -> Self {
        Self(ErrorKind::Conflict, "schema_drift")
    }
    pub fn upstream() -> Self {
        Self(ErrorKind::ProviderUnavailable, "provider_unavailable")
    }
}
