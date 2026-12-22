use std::io::Read;
use std::sync::{Arc, Once, OnceLock};
use std::time::Duration;

use flate2::read::GzDecoder;
use linklan_types::{
    ApiError, AuthPasswordRequest, AuthSetupResponse, AuthTokenCreatedResponse,
    AuthTokenListResponse, AuthTokenRevokedResponse, CreateAuthTokenRequest, TokenScope,
};
use rand::Rng;
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, ACCEPT_ENCODING, AUTHORIZATION, CONTENT_ENCODING, COOKIE,
    ORIGIN,
};
use reqwest::{Method, Response};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use url::Url;

use crate::config::{ResolvedTarget, TransportKind};
use crate::error::{CliError, CliResult};
use crate::openapi::{self, IdempotencyHeader};
use crate::output::{confirm_guard, emit_dry_run, DryRunPlan, OutputConfig, SafetyTier};
use crate::redact;

static RUSTLS_INIT: Once = Once::new();
const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 5;
const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 30;
const USER_AGENT: &str = concat!("linklan-cli/", env!("CARGO_PKG_VERSION"));

fn env_timeout_secs(key: &str, default_secs: u64) -> Duration {
    std::env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&v| v > 0)
        .map(Duration::from_secs)
        .unwrap_or_else(|| Duration::from_secs(default_secs))
}

pub fn ensure_rustls_provider() {
    RUSTLS_INIT.call_once(|| {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[derive(Debug, Clone)]
pub struct RawResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    sse_http: Arc<OnceLock<reqwest::Client>>,
    connect_timeout: Duration,
    base_url: String,
    transport: TransportKind,
    profile_name: String,
    token: Option<String>,
    read_only: bool,
    verbose: bool,
}

impl Client {
    pub fn from_target(target: ResolvedTarget, verbose: bool) -> CliResult<Self> {
        ensure_rustls_provider();
        let connect_timeout =
            env_timeout_secs("LINKLAN_CONNECT_TIMEOUT_SECS", DEFAULT_CONNECT_TIMEOUT_SECS);
        let request_timeout =
            env_timeout_secs("LINKLAN_REQUEST_TIMEOUT_SECS", DEFAULT_REQUEST_TIMEOUT_SECS);
        let http = reqwest::Client::builder()
            .connect_timeout(connect_timeout)
            .timeout(request_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| CliError::Server(format!("failed to build HTTP client: {e}")))?;

        Ok(Self {
            http,
            sse_http: Arc::new(OnceLock::new()),
            connect_timeout,
            base_url: target.base_url.trim_end_matches('/').to_string(),
            transport: target.transport,
            profile_name: target.profile_name,
            token: target.token,
            read_only: target.read_only,
            verbose,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn transport(&self) -> TransportKind {
        self.transport
    }

    pub fn profile_name(&self) -> &str {
        &self.profile_name
    }

    pub fn has_token(&self) -> bool {
        self.token.as_deref().is_some_and(|t| !t.trim().is_empty())
    }

    pub fn token_prefix(&self) -> Option<String> {
        self.token.as_deref().map(redact::mask_token_prefix)
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn sse_http(&self) -> &reqwest::Client {
        self.sse_http.get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(self.connect_timeout)
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(USER_AGENT)
                .build()
                .unwrap_or_else(|_| self.http.clone())
        })
    }

    pub fn auth_header_value(&self) -> Option<String> {
        self.token
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .map(|t| format!("Bearer {}", t.trim()))
    }

    pub fn full_url(&self, path: &str) -> String {
        if path.starts_with('/') {
            format!("{}{path}", self.base_url)
        } else {
            format!("{}/{path}", self.base_url)
        }
    }

    pub fn origin_header_value(&self) -> CliResult<String> {
        let parsed = Url::parse(&self.base_url)
            .map_err(|e| CliError::Usage(format!("invalid base URL '{}': {e}", self.base_url)))?;
        let host = parsed
            .host_str()
            .ok_or_else(|| CliError::Usage(format!("base URL '{}' missing host", self.base_url)))?;
        Ok(match parsed.port() {
            Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
            None => format!("{}://{host}", parsed.scheme()),
        })
    }

    pub fn check_write_allowed(&self) -> CliResult<()> {
        if self.read_only {
            return Err(CliError::GuardRefused(format!(
                "profile '{}' is marked read_only in config.toml; mutating requests are refused",
                self.profile_name
            )));
        }
        Ok(())
    }

    pub fn dry_run_if(
        &self,
        out: &OutputConfig,
        method: &str,
        path: &str,
        payload: Option<Value>,
        blast_radius: Option<&str>,
    ) -> CliResult<bool> {
        if !out.dry_run {
            return Ok(false);
        }
        emit_dry_run(
            out,
            &DryRunPlan {
                base_url: &self.base_url,
                transport: self.transport,
                method,
                path,
                payload,
                idempotency_header: openapi::idempotency_header_for(method, path).header_name(),
                blast_radius,
            },
        )?;
        Ok(true)
    }

    pub fn guard_destructive(
        &self,
        out: &OutputConfig,
        action: impl Into<String>,
        blast_radius: impl Into<String>,
    ) -> CliResult<()> {
        confirm_guard(
            out,
            self.read_only,
            &SafetyTier::Destructive {
                action: action.into(),
                blast_radius: blast_radius.into(),
            },
            None,
        )
    }

    pub fn guard_typed(
        &self,
        out: &OutputConfig,
        action: impl Into<String>,
        blast_radius: impl Into<String>,
        expected: impl Into<String>,
        flag_name: impl Into<String>,
        provided: Option<&str>,
    ) -> CliResult<()> {
        confirm_guard(
            out,
            self.read_only,
            &SafetyTier::TypedConfirm {
                action: action.into(),
                blast_radius: blast_radius.into(),
                expected: expected.into(),
                flag_name: flag_name.into(),
            },
            provided,
        )
    }

    pub async fn get_and_emit<T: DeserializeOwned + Serialize>(
        &self,
        out: &OutputConfig,
        path: &str,
        human: impl FnOnce(&T) -> String,
    ) -> CliResult<()> {
        let data: T = self.get_json(path).await?;
        out.emit_data(&data, human)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn mutate_and_emit<B: Serialize + ?Sized, T: DeserializeOwned + Serialize>(
        &self,
        out: &OutputConfig,
        method: Method,
        path: &str,
        body: Option<&B>,
        idem_key: Option<&str>,
        dry_risk: Option<&str>,
        guard: Option<(String, &str)>,
        human: impl FnOnce(&T) -> String,
    ) -> CliResult<()> {
        let payload = body.and_then(|b| serde_json::to_value(b).ok());
        if self.dry_run_if(out, method.as_str(), path, payload, dry_risk)? {
            return Ok(());
        }
        if let Some((action, blast_radius)) = guard {
            self.guard_destructive(out, action, blast_radius)?;
        }
        let res: T = self.request_json(method, path, body, idem_key, &[]).await?;
        out.emit_data(&res, human)
    }

    pub async fn get_json<T: DeserializeOwned>(&self, path: &str) -> CliResult<T> {
        self.request_json(Method::GET, path, None::<&()>, None, &[])
            .await
    }

    pub async fn post_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        path: &str,
        body: Option<&B>,
    ) -> CliResult<T> {
        self.request_json(Method::POST, path, body, None, &[]).await
    }

    pub async fn post_json_with_idempotency<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        path: &str,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> CliResult<T> {
        self.request_json(Method::POST, path, body, idempotency_key, &[])
            .await
    }

    pub async fn put_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> CliResult<T> {
        self.request_json(Method::PUT, path, Some(body), None, &[])
            .await
    }

    pub async fn patch_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> CliResult<T> {
        self.request_json(Method::PATCH, path, Some(body), None, &[])
            .await
    }

    pub async fn delete_json<T: DeserializeOwned>(
        &self,
        path: &str,
        idempotency_key: Option<&str>,
    ) -> CliResult<T> {
        self.request_json(Method::DELETE, path, None::<&()>, idempotency_key, &[])
            .await
    }

    pub async fn delete_no_content(&self, path: &str) -> CliResult<()> {
        let resp = self
            .send_raw(Method::DELETE, path, None, None, &[], &[])
            .await?;
        if resp.status().is_success() {
            return Ok(());
        }
        Err(self.parse_error_response(resp).await)
    }

    pub async fn request_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        idempotency_key: Option<&str>,
        extra_headers: &[(String, String)],
    ) -> CliResult<T> {
        let json_body = body
            .map(|b| {
                serde_json::to_value(b)
                    .map_err(|e| CliError::Usage(format!("failed to encode request body: {e}")))
            })
            .transpose()?;
        let raw = self
            .raw_request(
                method,
                path,
                &[],
                json_body.as_ref(),
                idempotency_key,
                extra_headers,
            )
            .await?;

        if raw.body.is_empty() {
            return Err(CliError::Server(format!(
                "empty 200 OK JSON body from {path} (possible router 512 KiB buffer truncation in http_cache; try narrowing query or upgrading apps/api)"
            )));
        }

        serde_json::from_slice(&raw.body).map_err(|e| {
            let preview = String::from_utf8_lossy(&raw.body[..raw.body.len().min(200)]);
            CliError::Server(format!(
                "invalid JSON response from {path}: {e} (preview: {})",
                redact::redact_text(&preview)
            ))
        })
    }

    pub async fn raw_request(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&Value>,
        idempotency_key: Option<&str>,
        extra_headers: &[(String, String)],
    ) -> CliResult<RawResponse> {
        let resp = self
            .send_raw(method, path, body, idempotency_key, extra_headers, query)
            .await?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(self.parse_error_response(resp).await);
        }
        let is_gzip = resp
            .headers()
            .get(CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.eq_ignore_ascii_case("gzip"));
        let headers = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let raw_bytes = resp
            .bytes()
            .await
            .map_err(|e| CliError::Unreachable(format!("failed reading response body: {e}")))?
            .to_vec();
        let body = decode_response_body(path, raw_bytes, is_gzip)?;
        Ok(RawResponse {
            status,
            headers,
            body,
        })
    }

    async fn send_raw(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        idempotency_key: Option<&str>,
        extra_headers: &[(String, String)],
        query: &[(String, String)],
    ) -> CliResult<Response> {
        if method != Method::GET && method != Method::HEAD {
            self.check_write_allowed()?;
        }

        let url = self.full_url(path);
        let mut req = self.http.request(method.clone(), &url);
        if !query.is_empty() {
            req = req.query(query);
        }

        let mut headers = HeaderMap::new();
        if let Some(auth) = self.auth_header_value() {
            if let Ok(val) = HeaderValue::from_str(&auth) {
                headers.insert(AUTHORIZATION, val);
            }
        }

        let mut has_user_idem = false;
        let mut has_accept_encoding = false;
        for (k, v) in extra_headers {
            let k_trim = k.trim();
            has_user_idem |= k_trim.eq_ignore_ascii_case("idempotency-key")
                || k_trim.eq_ignore_ascii_case("x-idempotency-key");
            has_accept_encoding |= k_trim.eq_ignore_ascii_case("accept-encoding");
            let hname = HeaderName::from_bytes(k_trim.as_bytes())
                .map_err(|e| CliError::Usage(format!("invalid header name '{k}': {e}")))?;
            let hval = HeaderValue::from_str(v.trim())
                .map_err(|e| CliError::Usage(format!("invalid header value for '{k}': {e}")))?;
            headers.insert(hname, hval);
        }
        if !has_accept_encoding {
            headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
        }

        if !has_user_idem {
            let hdr_name = openapi::idempotency_header_for(method.as_str(), path)
                .header_name()
                .or_else(|| idempotency_key.map(|_| "idempotency-key"));
            if let Some(hdr_name) = hdr_name {
                let key = resolve_idem_key(idempotency_key)?;
                let hname = HeaderName::from_bytes(hdr_name.as_bytes())
                    .map_err(|e| CliError::Usage(e.to_string()))?;
                let hval =
                    HeaderValue::from_str(&key).map_err(|e| CliError::Usage(e.to_string()))?;
                headers.insert(hname, hval);
            }
        }

        if self.verbose {
            eprintln!("> {method} {}", redact::redact_text(&url));
            log_verbose_headers(">", &headers);
        }

        req = req.headers(headers);
        if let Some(payload) = body {
            req = req.json(payload);
        }

        // Strict policy: NEVER auto-retry any request regardless of ApiError.retryable.
        let resp = req.send().await.map_err(|e| self.map_transport_error(e))?;

        if self.verbose {
            eprintln!("< HTTP {}", resp.status().as_u16());
            log_verbose_headers("<", resp.headers());
        }

        Ok(resp)
    }

    async fn post_password_for_cookie(
        &self,
        path: &str,
        password: &str,
    ) -> CliResult<(Response, Option<String>)> {
        let resp = self
            .http
            .post(self.full_url(path))
            .json(&AuthPasswordRequest {
                password: password.to_string(),
                remember_me: false,
            })
            .send()
            .await
            .map_err(|e| self.map_transport_error(e))?;
        let cookie = extract_session_cookie(resp.headers());
        if !resp.status().is_success() {
            return Err(self.parse_error_response(resp).await);
        }
        Ok((resp, cookie))
    }

    pub async fn login_and_mint_token(
        &self,
        password: &str,
        label: &str,
        expires_in_days: Option<u64>,
        scope: Option<TokenScope>,
    ) -> CliResult<AuthTokenCreatedResponse> {
        let (_, maybe_cookie) = self
            .post_password_for_cookie("/api/auth/login", password)
            .await?;
        let cookie = maybe_cookie.ok_or_else(|| {
            CliError::Auth("router login succeeded without issuing a linklan_session cookie".into())
        })?;
        self.mint_and_logout_with_cookie(&cookie, label, expires_in_days, scope)
            .await
    }

    pub async fn setup_and_mint_token(
        &self,
        password: &str,
        label: &str,
        expires_in_days: Option<u64>,
        scope: Option<TokenScope>,
    ) -> CliResult<(AuthSetupResponse, AuthTokenCreatedResponse)> {
        let (resp, maybe_cookie) = self
            .post_password_for_cookie("/api/auth/setup", password)
            .await?;
        let setup_resp: AuthSetupResponse = resp
            .json()
            .await
            .map_err(|e| CliError::Server(format!("invalid setup response: {e}")))?;
        let created = match maybe_cookie {
            Some(cookie) => {
                self.mint_and_logout_with_cookie(&cookie, label, expires_in_days, scope)
                    .await?
            }
            None => {
                self.login_and_mint_token(password, label, expires_in_days, scope)
                    .await?
            }
        };
        Ok((setup_resp, created))
    }

    async fn mint_and_logout_with_cookie(
        &self,
        cookie: &str,
        label: &str,
        expires_in_days: Option<u64>,
        scope: Option<TokenScope>,
    ) -> CliResult<AuthTokenCreatedResponse> {
        let origin = self.origin_header_value()?;
        let req = CreateAuthTokenRequest {
            label: label.to_string(),
            expires_in_days,
            scope,
        };
        let mint_resp = self
            .http
            .post(self.full_url("/api/auth/tokens"))
            .header(COOKIE, cookie)
            .header(ORIGIN, &origin)
            .json(&req)
            .send()
            .await
            .map_err(|e| self.map_transport_error(e));

        // Always revoke the transient browser cookie regardless of mint outcome.
        let _ = self
            .http
            .post(self.full_url("/api/auth/logout"))
            .header(COOKIE, cookie)
            .header(ORIGIN, &origin)
            .send()
            .await;

        let resp = mint_resp?;
        if !resp.status().is_success() {
            return Err(self.parse_error_response(resp).await);
        }
        resp.json()
            .await
            .map_err(|e| CliError::Server(format!("invalid token mint response: {e}")))
    }

    pub async fn list_auth_tokens(&self) -> CliResult<AuthTokenListResponse> {
        self.get_json("/api/auth/tokens").await
    }

    pub async fn create_auth_token(
        &self,
        label: &str,
        expires_in_days: Option<u64>,
        scope: Option<TokenScope>,
    ) -> CliResult<AuthTokenCreatedResponse> {
        let req = CreateAuthTokenRequest {
            label: label.to_string(),
            expires_in_days,
            scope,
        };
        self.post_json("/api/auth/tokens", Some(&req)).await
    }

    pub async fn delete_auth_token(&self, id: &str) -> CliResult<AuthTokenRevokedResponse> {
        let encoded: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let path = format!("/api/auth/tokens/{encoded}");
        let raw = self
            .raw_request(Method::DELETE, &path, &[], None, None, &[])
            .await?;
        if raw.body.is_empty() {
            return Ok(AuthTokenRevokedResponse {
                id: id.to_string(),
                revoked: true,
            });
        }
        serde_json::from_slice(&raw.body).map_err(|e| {
            CliError::Server(format!("invalid token revoke response from {path}: {e}"))
        })
    }

    pub async fn check_health(&self) -> CliResult<linklan_types::HealthStatus> {
        self.get_json("/api/health").await
    }

    fn map_transport_error(&self, err: reqwest::Error) -> CliError {
        let detail = redact::redact_text(&err.to_string());
        if err.is_timeout() {
            CliError::Unreachable(format!("request to {} timed out ({detail})", self.base_url))
        } else if err.is_connect() {
            CliError::Unreachable(format!(
                "cannot connect to {} via {} transport: {detail}",
                self.base_url,
                self.transport.as_str()
            ))
        } else {
            CliError::Unreachable(format!(
                "HTTP transport error for {}: {detail}",
                self.base_url
            ))
        }
    }

    async fn parse_error_response(&self, resp: Response) -> CliError {
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();

        if status == 421 {
            return CliError::Unreachable(format!(
                "421 Misdirected Request from {}: Host header rejected by router allowlist. \
                 Fix: configure `tailscale_magic_dns_suffix` in router config.toml, start agent with `--allow-lan-hosts`, \
                 or target the router's Tailscale IP (100.64.x.y:9090) directly.",
                self.base_url
            ));
        }

        if let Ok(mut api_err) = serde_json::from_str::<ApiError>(&text) {
            api_err.message = redact::redact_text(&api_err.message);
            if let Some(d) = api_err.details.as_mut() {
                *d = redact::redact_text(d);
            }
            if status == 401 && !self.has_token() {
                api_err.details = Some(
                    "no token configured; run `linklan login`, `linklan pair`, or set LINKLAN_TOKEN"
                        .to_string(),
                );
            }
            return CliError::from_api(status, api_err);
        }

        let summary = redact::redact_text(text.trim());
        let msg = if summary.is_empty() {
            format!("HTTP {status} from {}", self.base_url)
        } else {
            format!("HTTP {status}: {summary}")
        };

        match status {
            400 | 422 => CliError::Usage(msg),
            401 | 403 => CliError::Auth(msg),
            409 => CliError::Conflict(msg),
            _ => CliError::Server(msg),
        }
    }
}

fn log_verbose_headers(prefix: &str, headers: &HeaderMap) {
    for (k, v) in headers {
        let val = redact::redact_header_value(k.as_str(), v.to_str().unwrap_or(""));
        eprintln!("{prefix} {}: {val}", k.as_str());
    }
}

fn resolve_idem_key(idempotency_key: Option<&str>) -> CliResult<String> {
    match idempotency_key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) if !k.eq_ignore_ascii_case("auto") => {
            validate_idempotency_key(k)?;
            Ok(k.to_string())
        }
        _ => Ok(generate_idempotency_key()),
    }
}

pub fn generate_idempotency_key() -> String {
    let mut b = [0u8; 16];
    rand::rng().fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:04x}{:08x}",
        u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
        u16::from_be_bytes([b[4], b[5]]),
        u16::from_be_bytes([b[6], b[7]]),
        u16::from_be_bytes([b[8], b[9]]),
        u16::from_be_bytes([b[10], b[11]]),
        u32::from_be_bytes([b[12], b[13], b[14], b[15]]),
    )
}

pub fn validate_idempotency_key(key: &str) -> CliResult<()> {
    if !(8..=128).contains(&key.len()) {
        return Err(CliError::Usage(
            "idempotency key must be 8..=128 characters".to_string(),
        ));
    }
    Ok(())
}

pub fn idempotency_note(method: &str, path: &str) -> Option<&'static str> {
    match openapi::idempotency_header_for(method, path) {
        IdempotencyHeader::Required(h) | IdempotencyHeader::Optional(h) => Some(h),
        IdempotencyHeader::None => None,
    }
}

fn extract_session_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|s| s.split(';').next().map(str::trim))
        .find(|pair| pair.starts_with("linklan_session="))
        .map(str::to_string)
}

const MAX_RESPONSE_BODY_BYTES: usize = 16 * 1024 * 1024;

fn decode_response_body(path: &str, raw_bytes: Vec<u8>, is_gzip: bool) -> CliResult<Vec<u8>> {
    if !is_gzip || raw_bytes.is_empty() {
        if raw_bytes.len() > MAX_RESPONSE_BODY_BYTES {
            return Err(CliError::Server(format!(
                "response body from {path} exceeded {MAX_RESPONSE_BODY_BYTES} byte limit"
            )));
        }
        return Ok(raw_bytes);
    }
    let mut decoded = Vec::new();
    GzDecoder::new(&raw_bytes[..])
        .take((MAX_RESPONSE_BODY_BYTES + 1) as u64)
        .read_to_end(&mut decoded)
        .map_err(|e| {
            CliError::Server(format!(
                "failed decompressing gzip response from {path}: {e}"
            ))
        })?;
    if decoded.len() > MAX_RESPONSE_BODY_BYTES {
        return Err(CliError::Server(format!(
            "decompressed gzip response from {path} exceeded {MAX_RESPONSE_BODY_BYTES} byte limit"
        )));
    }
    Ok(decoded)
}

#[cfg(test)]
mod decode_tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn bounded_gzip_decoder_rejects_gzip_bomb() {
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        let zeros = vec![0u8; 64 * 1024];
        for _ in 0..=MAX_RESPONSE_BODY_BYTES / zeros.len() {
            enc.write_all(&zeros).unwrap();
        }
        let gz = enc.finish().unwrap();
        assert!(gz.len() < 128 * 1024);
        let err = decode_response_body("/api/test", gz, true).unwrap_err();
        assert!(err.to_string().contains("exceeded"));
    }
}
