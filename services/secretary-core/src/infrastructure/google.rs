pub use crate::application::ports::WriteOutcome;
mod policy;
use crate::domain::{error::CoreError, registry::Spreadsheet};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[derive(Clone, Copy)]
pub enum GoogleAccess {
    None,
    Read,
    Write,
}
#[derive(Clone)]
pub struct GoogleClient {
    client: reqwest::Client,
    base: Arc<str>,
    docs_base: Arc<str>,
    auth: Arc<Auth>,
    read_only: bool,
    write_statuses: Arc<std::sync::Mutex<std::collections::BTreeMap<String, u16>>>,
    write_fence: Option<Arc<dyn crate::application::ports::WriteEffectFence>>,
    registration_policy: Option<Arc<dyn crate::application::ports::RegistrySetupPort>>,
}
enum Auth {
    Static(String),
    Service {
        email: String,
        key: jsonwebtoken::EncodingKey,
        scopes: Vec<&'static str>,
        cache: tokio::sync::Mutex<Option<(String, Instant)>>,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceAccount {
    pub client_email: String,
    pub private_key: String,
}
impl GoogleClient {
    /// Permanently lower this client's capabilities to source observation only.
    ///
    /// This cannot raise grants or qualify a host. Production composition uses
    /// protected credentials/read scopes; disposable tests may lower a static client.
    ///
    /// # Examples
    /// ```
    /// let client = secretary_core::GoogleClient::static_token("http://127.0.0.1:9", "synthetic")?.read_only();
    /// # Ok::<(), String>(())
    /// ```
    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }
    /// Attach one immutable final-send fence. This foundation does not qualify a host.
    /// # Errors
    /// Rejects readonly clients and attempts to replace a previously installed fence.
    pub fn with_write_fence(
        mut self,
        fence: Arc<dyn crate::application::ports::WriteEffectFence>,
    ) -> Result<Self, String> {
        if self.read_only || self.write_fence.is_some() {
            return Err("write effect fence incompatible".into());
        }
        self.write_fence = Some(fence);
        Ok(self)
    }
    async fn permit_effect(&self, preview: &crate::domain::operation::Preview) -> bool {
        match &self.write_fence {
            Some(fence) => fence.permit(preview).await.is_ok(),
            None => true,
        }
    }
    fn record_write_status(&self, id: &str, status: u16) {
        // Optional diagnostics cannot change the source outcome. A poisoned
        // diagnostic cache leaves status unknown; no provider body is retained.
        if let Ok(mut records) = self.write_statuses.lock() {
            if records.len() >= 64 {
                records.pop_first();
            }
            records.insert(id.into(), status);
        }
    }
    fn client() -> Result<reqwest::Client, String> {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(3))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "HTTP client initialization failed".into())
    }
    /// Test/disposable provider injection. Production main always constructs service_account.
    pub fn static_token(base: &str, token: &str) -> Result<Self, String> {
        let url = reqwest::Url::parse(base).map_err(|_| "invalid provider URL")?;
        if url.scheme() != "https"
            && !(url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
        {
            return Err("provider URL must use TLS or loopback".into());
        }
        Ok(Self {
            client: Self::client()?,
            base: base.trim_end_matches('/').into(),
            docs_base: base.trim_end_matches('/').into(),
            auth: Arc::new(Auth::Static(token.into())),
            read_only: false,
            registration_policy: None,
            write_fence: None,
            write_statuses: Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new())),
        })
    }
    pub fn service_account(email: String, pem: &str) -> Result<Self, String> {
        Self::service_account_with_writes(email, pem, false)
    }
    pub fn service_account_with_writes(
        email: String,
        pem: &str,
        writes: bool,
    ) -> Result<Self, String> {
        Self::service_account_with_capabilities(
            email,
            pem,
            if writes {
                GoogleAccess::Write
            } else {
                GoogleAccess::Read
            },
            GoogleAccess::None,
        )
    }
    pub fn service_account_with_capabilities(
        email: String,
        pem: &str,
        sheets: GoogleAccess,
        documents: GoogleAccess,
    ) -> Result<Self, String> {
        let mut scopes = Vec::new();
        match sheets {
            GoogleAccess::None => {}
            GoogleAccess::Read => {
                scopes.push("https://www.googleapis.com/auth/spreadsheets.readonly")
            }
            GoogleAccess::Write => scopes.push("https://www.googleapis.com/auth/spreadsheets"),
        };
        match documents {
            GoogleAccess::None => {}
            GoogleAccess::Read => scopes.push("https://www.googleapis.com/auth/documents.readonly"),
            GoogleAccess::Write => scopes.push("https://www.googleapis.com/auth/documents"),
        };
        if scopes.is_empty() {
            return Err("at least one Google resource capability is required".into());
        }
        let key = jsonwebtoken::EncodingKey::from_rsa_pem(pem.as_bytes())
            .map_err(|_| "invalid service account RSA key")?;
        if email.is_empty() {
            return Err("missing service account email".into());
        }
        Self::with_key(email, key, scopes, false)
    }

    #[cfg(any(test, all(target_os = "linux", target_env = "gnu")))]
    pub(crate) fn read_only_key(
        email: String,
        key: jsonwebtoken::EncodingKey,
        sheets: bool,
        documents: bool,
    ) -> Result<Self, String> {
        let scopes = [
            (
                sheets,
                "https://www.googleapis.com/auth/spreadsheets.readonly",
            ),
            (
                documents,
                "https://www.googleapis.com/auth/documents.readonly",
            ),
        ]
        .into_iter()
        .filter_map(|(enabled, scope)| enabled.then_some(scope))
        .collect::<Vec<_>>();
        if scopes.is_empty() || email.is_empty() {
            return Err("read-only credential capabilities missing".into());
        }
        Self::with_key(email, key, scopes, true)
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    pub(crate) fn workspace_key(
        email: String,
        key: jsonwebtoken::EncodingKey,
        sheets: bool,
        documents: bool,
    ) -> Result<Self, String> {
        let scopes = [
            (sheets, "https://www.googleapis.com/auth/spreadsheets"),
            (documents, "https://www.googleapis.com/auth/documents"),
        ]
        .into_iter()
        .filter_map(|(enabled, scope)| enabled.then_some(scope))
        .collect::<Vec<_>>();
        if scopes.is_empty() || email.is_empty() {
            return Err("workspace credential capabilities missing".into());
        }
        Self::with_key(email, key, scopes, false)
    }
    fn with_key(
        email: String,
        key: jsonwebtoken::EncodingKey,
        scopes: Vec<&'static str>,
        read_only: bool,
    ) -> Result<Self, String> {
        Ok(Self {
            client: Self::client()?,
            base: "https://sheets.googleapis.com/v4".into(),
            docs_base: "https://docs.googleapis.com/v1".into(),
            auth: Arc::new(Auth::Service {
                email,
                key,
                scopes,
                cache: tokio::sync::Mutex::new(None),
            }),
            read_only,
            registration_policy: None,
            write_fence: None,
            write_statuses: Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new())),
        })
    }
    async fn token(&self) -> Result<String, CoreError> {
        match self.auth.as_ref() {
            Auth::Static(t) => Ok(t.clone()),
            Auth::Service {
                email,
                key,
                cache,
                scopes,
            } => {
                let mut cache = cache.lock().await;
                if let Some((token, expiry)) = cache.as_ref() {
                    if *expiry > Instant::now() {
                        return Ok(token.clone());
                    }
                }
                let now = chrono::Utc::now().timestamp();
                let claims = json!({"iss":email,"scope":scopes.join(" "),"aud":"https://oauth2.googleapis.com/token","iat":now,"exp":now+3600});
                let assertion = jsonwebtoken::encode(
                    &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
                    &claims,
                    key,
                )
                .map_err(|_| CoreError::upstream())?;
                let response = self
                    .client
                    .post("https://oauth2.googleapis.com/token")
                    .form(&[
                        ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                        ("assertion", &assertion),
                    ])
                    .send()
                    .await
                    .map_err(|_| CoreError::upstream())?;
                if !response.status().is_success() {
                    return Err(CoreError::google_status(response.status().as_u16()));
                }
                let body = bounded(response).await?;
                let token = body["access_token"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(CoreError::upstream)?
                    .to_owned();
                let ttl = body["expires_in"]
                    .as_u64()
                    .unwrap_or(0)
                    .min(3600)
                    .saturating_sub(60);
                *cache = Some((token.clone(), Instant::now() + Duration::from_secs(ttl)));
                Ok(token)
            }
        }
    }
    pub fn with_disposable_docs_base(mut self, base: &str) -> Result<Self, String> {
        if !matches!(self.auth.as_ref(), Auth::Static(_)) {
            return Err("Docs endpoint injection requires disposable static auth".into());
        }
        let validated = Self::static_token(base, "endpoint-validation")?;
        self.docs_base = validated.base;
        Ok(self)
    }
    pub async fn read_document(
        &self,
        document: &crate::domain::registry::Document,
    ) -> Result<Value, CoreError> {
        self.check_document(document)?;
        tokio::time::timeout(Duration::from_secs(10), async {
            let token = self.token().await?;
            self.check_document(document)?;
            let response = self
                .client
                .get(format!("{}/documents/{}", self.docs_base, document.id))
                .bearer_auth(token)
                .query(&[
                    ("includeTabsContent", "true"),
                    ("suggestionsViewMode", "SUGGESTIONS_INLINE"),
                ])
                .send()
                .await
                .map_err(transport)?;
            if !response.status().is_success() {
                return Err(CoreError::google_status(response.status().as_u16()));
            }
            let value = bounded(response).await?;
            self.check_document(document)?;
            Ok(value)
        })
        .await
        .map_err(|_| {
            CoreError(
                crate::domain::error::ErrorKind::ProviderUnavailable,
                "google_timeout",
            )
        })?
    }
    pub async fn write_document(
        &self,
        document: &crate::domain::registry::Document,
        preview: &crate::domain::operation::Preview,
    ) -> WriteOutcome {
        if self.read_only
            || (self.write_fence.is_some()
                && (preview.record_id != document.id || preview.spreadsheet != document.alias))
        {
            return WriteOutcome::Rejected;
        }
        let result = tokio::time::timeout(Duration::from_secs(10), async {
            let request = crate::domain::documents::requests(preview)?;
            let token = self.token().await?;
            if !self.permit_effect(preview).await {
                return Ok(WriteOutcome::Rejected);
            }
            let response = self
                .client
                .post(format!(
                    "{}/documents/{}:batchUpdate",
                    self.docs_base, document.id
                ))
                .bearer_auth(token)
                .json(&request)
                .send()
                .await
                .map_err(|_| CoreError::upstream())?;
            let status = response.status();
            self.record_write_status(&preview.operation_id, status.as_u16());
            if status.is_success() {
                return Ok::<WriteOutcome, CoreError>(if bounded(response).await.is_ok() {
                    WriteOutcome::Accepted
                } else {
                    WriteOutcome::Uncertain
                });
            }
            Ok(if matches!(status.as_u16(), 400 | 401 | 403 | 404 | 422) {
                WriteOutcome::Rejected
            } else {
                WriteOutcome::Uncertain
            })
        })
        .await;
        match result {
            Ok(Ok(outcome)) => outcome,
            _ => WriteOutcome::Uncertain,
        }
    }
    async fn tab_get(
        &self,
        s: &Spreadsheet,
        p: Option<&crate::domain::operation::Preview>,
    ) -> Result<Value, CoreError> {
        self.check_sheet(s)?;
        tokio::time::timeout(Duration::from_secs(10), async {
            let token = self.token().await?;
            let mut query = vec![("includeGridData", "false".to_owned()), ("fields", "spreadsheetId,sheets(properties(sheetId,title,sheetType,gridProperties(rowCount,columnCount)))".to_owned())];
            if let Some(p) = p {
                query = vec![("includeGridData", "true".to_owned()), ("fields", "spreadsheetId,sheets(properties(sheetId,title),data(startRow,startColumn,rowData(values(userEnteredValue))))".to_owned()), ("ranges", format!("'{}'!A1:{}1", p.view.replace('\'', "''"), (b'A' + p.after["columns"].as_u64().ok_or_else(CoreError::invalid)? as u8 - 1) as char))];
            }
            self.check_sheet(s)?;
            let response = self.client.get(format!("{}/spreadsheets/{}", self.base, s.id)).bearer_auth(token).query(&query).send().await.map_err(transport)?;
            if !response.status().is_success() { return Err(CoreError::google_status(response.status().as_u16())); }
            let value=bounded(response).await?;
            self.check_sheet(s)?;
            Ok(value)
        }).await.map_err(|_| CoreError(crate::domain::error::ErrorKind::ProviderUnavailable,"google_timeout"))?
    }
    async fn write_batch(
        &self,
        s: &Spreadsheet,
        p: &crate::domain::operation::Preview,
    ) -> WriteOutcome {
        if self.read_only
            || (self.write_fence.is_some()
                && (p.spreadsheet != s.alias
                    || p.record_id
                        .rsplit_once(':')
                        .is_none_or(|(id, _)| id != s.id)))
        {
            return WriteOutcome::Rejected;
        }
        let result = tokio::time::timeout(Duration::from_secs(10), async {
            let token = self.token().await?;
            if !self.permit_effect(p).await {
                return Ok(WriteOutcome::Rejected);
            }
            let response = self
                .client
                .post(format!("{}/spreadsheets/{}:batchUpdate", self.base, s.id))
                .bearer_auth(token)
                .json(
                    &if p.resource_kind == crate::domain::operation::ResourceKind::SheetsGrid {
                        crate::domain::grids::requests(p)
                    } else {
                        crate::domain::tabs::requests(p)
                    },
                )
                .send()
                .await
                .map_err(|_| CoreError::upstream())?;
            let status = response.status();
            self.record_write_status(&p.operation_id, status.as_u16());
            Ok::<_, CoreError>(if status.is_success() {
                if bounded(response).await.is_ok() {
                    WriteOutcome::Accepted
                } else {
                    WriteOutcome::Uncertain
                }
            } else if matches!(status.as_u16(), 400 | 401 | 403 | 404 | 422) {
                WriteOutcome::Rejected
            } else {
                WriteOutcome::Uncertain
            })
        })
        .await;
        result
            .unwrap_or(Ok(WriteOutcome::Uncertain))
            .unwrap_or(WriteOutcome::Uncertain)
    }
    pub async fn read(&self, s: &Spreadsheet) -> Result<Value, CoreError> {
        // Bound whole operation, including OAuth and retries, independently of socket timeout.
        tokio::time::timeout(Duration::from_secs(10), self.read_inner(s))
            .await
            .map_err(|_| {
                CoreError(
                    crate::domain::error::ErrorKind::ProviderUnavailable,
                    "google_timeout",
                )
            })?
    }
    /// Exactly one send. Any ambiguous transport/server outcome must be reconciled by row operation_id.
    pub async fn write_values(
        &self,
        s: &Spreadsheet,
        v: &crate::domain::registry::View,
        p: &crate::domain::operation::Preview,
        row: Option<usize>,
    ) -> WriteOutcome {
        if self.read_only {
            return WriteOutcome::Rejected;
        }
        let result =
            tokio::time::timeout(Duration::from_secs(10), self.write_inner(s, v, p, row)).await;
        match result {
            Ok(Ok(outcome)) => outcome,
            _ => WriteOutcome::Uncertain,
        }
    }
    async fn write_inner(
        &self,
        s: &Spreadsheet,
        v: &crate::domain::registry::View,
        p: &crate::domain::operation::Preview,
        row: Option<usize>,
    ) -> Result<WriteOutcome, CoreError> {
        let schema = v.write_schema.as_ref().ok_or_else(CoreError::invalid)?;
        let token = self.token().await?;
        if !self.permit_effect(p).await {
            return Ok(WriteOutcome::Rejected);
        }
        let title = v.title.replace('\'', "''");
        let request = if p.action == "append" {
            let last = (b'A' + 1 + schema.fields.len() as u8) as char;
            let range = format!("'{title}'!A2:{last}1001");
            let mut url =
                reqwest::Url::parse(&format!("{}/spreadsheets/{}/values/", self.base, s.id))
                    .map_err(|_| CoreError::invalid())?;
            url.path_segments_mut()
                .map_err(|_| CoreError::invalid())?
                .pop_if_empty()
                .push(&format!("{range}:append"));
            let mut values = vec![Value::Null; schema.fields.len() + 2];
            values[0] = json!(p.record_id);
            values[1] = json!(p.operation_id);
            for (name, f) in &schema.fields {
                let i = (f.column.as_bytes()[0] - b'A') as usize;
                values[i] = raw(&p.after[name]);
            }
            self.client
                .post(url)
                .query(&[
                    ("valueInputOption", "RAW"),
                    ("insertDataOption", "INSERT_ROWS"),
                    ("includeValuesInResponse", "true"),
                ])
                .json(&json!({"majorDimension":"ROWS","values":[values]}))
        } else {
            let row = row.ok_or_else(CoreError::invalid)?;
            let mut data = vec![
                json!({"range":format!("'{title}'!B{row}"),"majorDimension":"ROWS","values":[[p.operation_id]]}),
            ];
            for (name, value) in p.fields.as_object().ok_or_else(CoreError::invalid)? {
                let f = schema.fields.get(name).ok_or_else(CoreError::invalid)?;
                data.push(json!({"range":format!("'{title}'!{}{row}",f.column),"majorDimension":"ROWS","values":[[raw(value)]]}));
            }
            self.client
                .post(format!(
                    "{}/spreadsheets/{}/values:batchUpdate",
                    self.base, s.id
                ))
                .json(&json!({"valueInputOption":"RAW","data":data}))
        };
        let response = match request.bearer_auth(token).send().await {
            Ok(r) => r,
            Err(_) => return Ok(WriteOutcome::Uncertain),
        };
        let status = response.status();
        if status.is_success() {
            return Ok(if bounded(response).await.is_ok() {
                WriteOutcome::Accepted
            } else {
                WriteOutcome::Uncertain
            });
        }
        if matches!(status.as_u16(), 400 | 401 | 403 | 404 | 422) {
            Ok(WriteOutcome::Rejected)
        } else {
            Ok(WriteOutcome::Uncertain)
        }
    }
    async fn read_inner(&self, s: &Spreadsheet) -> Result<Value, CoreError> {
        self.check_sheet(s)?;
        let token = self.token().await?;
        let mut params=vec![("includeGridData".to_owned(),"true".to_owned()),("fields".to_owned(),"spreadsheetId,sheets(properties(sheetId,title),merges,data(startRow,startColumn,rowData(values(userEnteredValue,effectiveValue,formattedValue))))".to_owned())];
        for v in &s.views {
            params.push((
                "ranges".into(),
                format!("'{}'!{}", v.title.replace('\'', "''"), v.range),
            ))
        }
        let mut last = CoreError::upstream();
        for attempt in 0..=2 {
            self.check_sheet(s)?;
            let response = self
                .client
                .get(format!("{}/spreadsheets/{}", self.base, s.id))
                .bearer_auth(&token)
                .query(&params)
                .send()
                .await;
            match response {
                Ok(r) if r.status().is_success() => {
                    let value = bounded(r).await?;
                    self.check_sheet(s)?;
                    return Ok(value);
                }
                Ok(r) if r.status().as_u16() == 429 || r.status().is_server_error() => {
                    last = CoreError::google_status(r.status().as_u16());
                }
                Ok(r) => return Err(CoreError::google_status(r.status().as_u16())),
                Err(e) if e.is_timeout() || e.is_connect() => {
                    last = transport(e);
                }
                Err(e) => return Err(transport(e)),
            }
            if attempt < 2 {
                tokio::time::sleep(Duration::from_millis(100 * (1 << attempt))).await;
            }
        }
        Err(last)
    }
}
fn transport(error: reqwest::Error) -> CoreError {
    CoreError(
        crate::domain::error::ErrorKind::ProviderUnavailable,
        if error.is_timeout() {
            "google_timeout"
        } else {
            "google_transport"
        },
    )
}
async fn bounded(response: reqwest::Response) -> Result<Value, CoreError> {
    const MAX: usize = 2 * 1024 * 1024;
    if response.content_length().is_some_and(|n| n > MAX as u64) {
        return Err(CoreError::upstream());
    }
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| CoreError::upstream())?;
        if bytes.len() + chunk.len() > MAX {
            return Err(CoreError::upstream());
        }
        bytes.extend_from_slice(&chunk)
    }
    serde_json::from_slice(&bytes).map_err(|_| CoreError::upstream())
}

fn raw(value: &Value) -> Value {
    if value.is_null() {
        json!("")
    } else {
        value.clone()
    }
}

impl crate::application::ports::WorkspacePort for GoogleClient {
    fn take_write_status(&self, operation: &str) -> Option<u16> {
        self.write_statuses.lock().ok()?.remove(operation)
    }
    fn write_grid<'a>(
        &'a self,
        s: &'a Spreadsheet,
        p: &'a crate::domain::operation::Preview,
    ) -> crate::application::ports::PortFuture<'a, WriteOutcome> {
        Box::pin(self.write_batch(s, p))
    }

    fn tab_catalog<'a>(
        &'a self,
        s: &'a Spreadsheet,
    ) -> crate::application::ports::PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(self.tab_get(s, None))
    }
    fn tab_headers<'a>(
        &'a self,
        s: &'a Spreadsheet,
        p: &'a crate::domain::operation::Preview,
    ) -> crate::application::ports::PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move {
            let book = self.tab_get(s, Some(p)).await?;
            if book["spreadsheetId"] != s.id {
                return Err(CoreError::drift());
            }
            let sheets = book["sheets"].as_array().ok_or_else(CoreError::drift)?;
            if sheets.len() != 1
                || sheets[0]["properties"]["sheetId"] != p.after["sheet_id"]
                || sheets[0]["properties"]["title"] != p.view
            {
                return Err(CoreError::drift());
            }
            let cells = crate::domain::projection::cells(&sheets[0]);
            let mut headers = Vec::new();
            for col in 0..p.after["columns"].as_u64().ok_or_else(CoreError::invalid)? {
                let coord = format!("{}1", (b'A' + col as u8) as char);
                // Inspect entered values: an equivalent formula is not an approved literal header.
                let value = cells.get(&coord).and_then(|v| v.get("userEnteredValue"));
                headers.push(match value {
                    None | Some(Value::Null) => json!(""),
                    Some(v)
                        if v.as_object().is_some_and(|o| o.len() == 1)
                            && v["stringValue"].is_string() =>
                    {
                        v["stringValue"].clone()
                    }
                    _ => return Err(CoreError::drift()),
                });
            }
            let expected = p.after["headers"]
                .as_array()
                .ok_or_else(CoreError::invalid)?;
            if headers.iter().skip(expected.len()).any(|v| v != "") {
                return Err(CoreError::drift());
            }
            headers.truncate(expected.len());
            Ok(Value::Array(headers))
        })
    }
    fn create_tab<'a>(
        &'a self,
        s: &'a Spreadsheet,
        p: &'a crate::domain::operation::Preview,
    ) -> crate::application::ports::PortFuture<'a, WriteOutcome> {
        Box::pin(self.write_batch(s, p))
    }
    fn read_document<'a>(
        &'a self,
        document: &'a crate::domain::registry::Document,
    ) -> crate::application::ports::PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(self.read_document(document))
    }
    fn write_document<'a>(
        &'a self,
        document: &'a crate::domain::registry::Document,
        preview: &'a crate::domain::operation::Preview,
    ) -> crate::application::ports::PortFuture<'a, WriteOutcome> {
        Box::pin(self.write_document(document, preview))
    }
    fn read<'a>(
        &'a self,
        s: &'a Spreadsheet,
    ) -> crate::application::ports::PortFuture<'a, Result<Value, CoreError>> {
        Box::pin(self.read(s))
    }
    fn write_values<'a>(
        &'a self,
        s: &'a Spreadsheet,
        v: &'a crate::domain::registry::View,
        p: &'a crate::domain::operation::Preview,
        row: Option<usize>,
    ) -> crate::application::ports::PortFuture<'a, WriteOutcome> {
        Box::pin(self.write_values(s, v, p, row))
    }
}

#[cfg(test)]
mod readonly_tests {
    use super::*;
    use crate::{
        application::ports::WorkspacePort,
        domain::{
            operation::{Preview, ResourceKind},
            registry::Registry,
        },
    };

    #[tokio::test]
    async fn readonly_adapter_rejects_all_mutations_before_auth_or_network() {
        let registry: Registry =
            serde_json::from_str(include_str!("../../../../config/workspace.example.json"))
                .unwrap();
        let client = GoogleClient::static_token("http://127.0.0.1:9", "synthetic")
            .unwrap()
            .read_only();
        let preview = Preview {
            resource_kind: ResourceKind::Sheets,
            operation_id: "synthetic".into(),
            actor: "owner".into(),
            spreadsheet: "operations".into(),
            view: "overview".into(),
            action: "append".into(),
            record_id: String::new(),
            fields: json!({}),
            before: Value::Null,
            after: Value::Null,
            mapping_version: "v1".into(),
            source_revision: "r1".into(),
            expires_at: 0,
            preview_digest: String::new(),
        };
        let sheet = &registry.spreadsheets[0];
        assert_eq!(
            client
                .write_values(sheet, &sheet.views[0], &preview, None)
                .await,
            WriteOutcome::Rejected
        );
        assert_eq!(
            client.write_grid(sheet, &preview).await,
            WriteOutcome::Rejected
        );
        assert_eq!(
            client.create_tab(sheet, &preview).await,
            WriteOutcome::Rejected
        );
        assert_eq!(
            client
                .write_document(&registry.documents[0], &preview)
                .await,
            WriteOutcome::Rejected
        );
    }

    #[test]
    fn snapshot_key_factory_can_only_derive_registered_read_scopes() {
        let key = jsonwebtoken::EncodingKey::from_rsa_pem(include_bytes!(
            "../../tests/support/synthetic-rsa.pem"
        ))
        .unwrap();
        let client = GoogleClient::read_only_key(
            "synthetic@test.iam.gserviceaccount.com".into(),
            key,
            true,
            true,
        )
        .unwrap();
        assert!(client.read_only);
        let Auth::Service { scopes, .. } = client.auth.as_ref() else {
            panic!("service identity required")
        };
        assert_eq!(
            scopes,
            &[
                "https://www.googleapis.com/auth/spreadsheets.readonly",
                "https://www.googleapis.com/auth/documents.readonly"
            ]
        );
        assert_eq!(client.base.as_ref(), "https://sheets.googleapis.com/v4");
        assert_eq!(client.docs_base.as_ref(), "https://docs.googleapis.com/v1");
    }
}
