//! SSRF-safe loopback HTTP/1.1 reverse-proxy helper for `ui_proxy` sidecar plugins.
//!
//! `apps/api/Cargo.toml` intentionally does not enable `axum`'s `ws` feature, so standard
//! HTTP/1.1 methods and streaming bodies are proxied without WebSockets; requests asking
//! for `Upgrade: websocket` return `501 Not Implemented`.

use std::sync::OnceLock;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{HeaderName, HeaderValue, Request, StatusCode};
use axum::response::Response;
use futures_util::StreamExt;
use serde_json::json;

use crate::error::AppResult;
use crate::plugins::manifest::{
    validate_plugin_id, PluginCapability, AGENT_LISTEN_PORT, MIN_UNPRIVILEGED_PORT,
};
use crate::plugins::registry::PluginRegistry;

pub const DEFAULT_MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const PROXY_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const PROXY_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

fn shared_proxy_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .use_preconfigured_tls(crate::config::shared_tls_config())
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(PROXY_CONNECT_TIMEOUT)
            .timeout(PROXY_REQUEST_TIMEOUT)
            .no_proxy()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

pub fn sanitize_rest_path(rest_path: &str) -> AppResult<String> {
    if rest_path.starts_with("//") {
        return Err(crate::error::AppError::bad_request(
            "scheme-relative plugin proxy paths are rejected",
        ));
    }
    if rest_path.contains('\0')
        || rest_path.contains('\\')
        || rest_path.contains('?')
        || rest_path.contains('#')
        || rest_path.chars().any(char::is_control)
    {
        return Err(crate::error::AppError::bad_request(
            "plugin proxy path contains forbidden characters",
        ));
    }
    let trimmed = rest_path.strip_prefix('/').unwrap_or(rest_path);
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.starts_with('/') {
        return Err(crate::error::AppError::bad_request(
            "scheme-relative plugin proxy paths are rejected",
        ));
    }
    let decoded_full = percent_decode_lossy(trimmed);
    if decoded_full.starts_with("//")
        || decoded_full.contains('\0')
        || decoded_full.contains('\\')
        || decoded_full.chars().any(char::is_control)
    {
        return Err(crate::error::AppError::bad_request(
            "encoded plugin proxy path contains forbidden sequence",
        ));
    }
    for segment in trimmed.split('/') {
        if segment == ".." {
            return Err(crate::error::AppError::bad_request(
                "path traversal in plugin proxy path is rejected",
            ));
        }
        let decoded_seg = percent_decode_lossy(segment);
        if decoded_seg == ".."
            || decoded_seg.contains('/')
            || decoded_seg.contains('\\')
            || decoded_seg.contains('\0')
            || decoded_seg.chars().any(char::is_control)
        {
            return Err(crate::error::AppError::bad_request(
                "encoded path traversal in plugin proxy path is rejected",
            ));
        }
    }
    Ok(trimmed.to_string())
}

fn sanitize_query(query: Option<&str>) -> AppResult<Option<&str>> {
    let Some(q) = query else {
        return Ok(None);
    };
    if q.is_empty() {
        return Ok(None);
    }
    if q.contains('\0') || q.contains('#') || q.chars().any(char::is_control) {
        return Err(crate::error::AppError::bad_request(
            "plugin proxy query contains forbidden characters",
        ));
    }
    Ok(Some(q))
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn rewrite_location_header(raw: &str, plugin_id: &str, ui_port: u16) -> String {
    let prefix = format!("/plugins/{plugin_id}");
    let ipv4_origin = format!("http://127.0.0.1:{ui_port}");
    let localhost_origin = format!("http://localhost:{ui_port}");

    for origin in [ipv4_origin.as_str(), localhost_origin.as_str()] {
        if raw == origin {
            return format!("{prefix}/");
        }
        if let Some(rest) = raw.strip_prefix(origin) {
            if rest.starts_with('/') {
                return format!("{prefix}{rest}");
            }
        }
    }
    if raw.starts_with('/') && !raw.starts_with("//") {
        if raw == prefix || raw.starts_with(&format!("{prefix}/")) {
            return raw.to_string();
        }
        return format!("{prefix}{raw}");
    }
    raw.to_string()
}

type ProxyErr = (StatusCode, &'static str, String);

fn perr(status: StatusCode, code: &'static str, msg: impl Into<String>) -> ProxyErr {
    (status, code, msg.into())
}

pub async fn proxy_plugin_request(
    registry: &PluginRegistry,
    plugin_id: &str,
    rest_path: &str,
    query: Option<&str>,
    req: Request<Body>,
) -> Response {
    match proxy_plugin_request_inner(registry, plugin_id, rest_path, query, req).await {
        Ok(resp) => resp,
        Err((status, code, msg)) => proxy_error(status, code, msg),
    }
}

async fn proxy_plugin_request_inner(
    registry: &PluginRegistry,
    plugin_id: &str,
    rest_path: &str,
    query: Option<&str>,
    req: Request<Body>,
) -> Result<Response, ProxyErr> {
    validate_plugin_id(plugin_id)
        .map_err(|e| perr(StatusCode::BAD_REQUEST, "bad_request", e.to_string()))?;
    let sup = registry.supervisor(plugin_id).map_err(|_| {
        perr(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("plugin '{plugin_id}' not found"),
        )
    })?;
    let manifest = sup.manifest();
    let ui_port = manifest.ui_port.ok_or_else(|| {
        perr(
            StatusCode::FORBIDDEN,
            "forbidden",
            format!("plugin '{plugin_id}' does not expose a UI proxy port"),
        )
    })?;
    if !manifest.has_capability(PluginCapability::UiProxy) {
        return Err(perr(
            StatusCode::FORBIDDEN,
            "forbidden",
            format!("plugin '{plugin_id}' lacks ui_proxy capability"),
        ));
    }
    if ui_port < MIN_UNPRIVILEGED_PORT || ui_port == AGENT_LISTEN_PORT {
        return Err(perr(
            StatusCode::FORBIDDEN,
            "forbidden",
            format!("plugin '{plugin_id}' targets a disallowed port"),
        ));
    }
    if is_websocket_upgrade(req.headers()) {
        return Err(perr(
            StatusCode::NOT_IMPLEMENTED,
            "websocket_unsupported",
            "WebSocket proxying is not supported",
        ));
    }
    let clean_rest = sanitize_rest_path(rest_path)
        .map_err(|e| perr(StatusCode::BAD_REQUEST, "bad_request", e.to_string()))?;
    let clean_query = sanitize_query(query)
        .map_err(|e| perr(StatusCode::BAD_REQUEST, "bad_request", e.to_string()))?;
    if !sup.is_running() {
        return Err(perr(
            StatusCode::SERVICE_UNAVAILABLE,
            "plugin_stopped",
            format!("plugin '{plugin_id}' is not running"),
        ));
    }

    let target_str = match clean_query {
        Some(q) => format!("http://127.0.0.1:{ui_port}/{clean_rest}?{q}"),
        None => format!("http://127.0.0.1:{ui_port}/{clean_rest}"),
    };
    let target_url = reqwest::Url::parse(&target_str).map_err(|_| {
        perr(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "invalid plugin proxy target URL",
        )
    })?;
    if target_url.scheme() != "http"
        || target_url.host_str() != Some("127.0.0.1")
        || target_url.port() != Some(ui_port)
        || !target_url.username().is_empty()
        || target_url.password().is_some()
    {
        return Err(perr(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "plugin proxy target must remain on loopback ui_port",
        ));
    }

    let (parts, body) = req.into_parts();
    let too_large = || {
        perr(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "request body exceeds plugin proxy limit",
        )
    };
    if parts
        .headers
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok())
        .is_some_and(|cl| cl > DEFAULT_MAX_BODY_BYTES)
    {
        return Err(too_large());
    }
    let body_bytes = to_bytes(body, DEFAULT_MAX_BODY_BYTES)
        .await
        .map_err(|_| too_large())?;
    let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes()).map_err(|_| {
        perr(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "unsupported HTTP method",
        )
    })?;

    let dynamic_hop = connection_listed_headers(&parts.headers);
    let mut fwd_headers = reqwest::header::HeaderMap::new();
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if is_hop_by_hop(&lower, &dynamic_hop) || is_stripped_auth_header(&lower) {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes()),
            reqwest::header::HeaderValue::from_bytes(value.as_bytes()),
        ) {
            fwd_headers.append(hn, hv);
        }
    }

    let upstream = shared_proxy_client()
        .request(method, target_url)
        .headers(fwd_headers)
        .body(body_bytes)
        .send()
        .await
        .map_err(|err| {
            if err.is_timeout() {
                perr(
                    StatusCode::GATEWAY_TIMEOUT,
                    "gateway_timeout",
                    "plugin upstream request timed out",
                )
            } else {
                perr(
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    "plugin upstream connection failed",
                )
            }
        })?;

    let status =
        StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let resp_hop = connection_listed_headers(upstream.headers());
    let mut resp_builder = Response::builder().status(status);
    for (name, value) in upstream.headers() {
        let lower = name.as_str().to_ascii_lowercase();
        if is_hop_by_hop(&lower, &resp_hop) || lower == "set-cookie" {
            continue;
        }
        let Ok(ax_name) = HeaderName::from_bytes(name.as_str().as_bytes()) else {
            continue;
        };
        let ax_value = if lower == "location" {
            let Ok(raw_loc) = value.to_str() else {
                continue;
            };
            let Ok(v) =
                HeaderValue::from_str(&rewrite_location_header(raw_loc, plugin_id, ui_port))
            else {
                continue;
            };
            v
        } else {
            let Ok(v) = HeaderValue::from_bytes(value.as_bytes()) else {
                continue;
            };
            v
        };
        resp_builder = resp_builder.header(ax_name, ax_value);
    }

    let stream = upstream
        .bytes_stream()
        .map(|chunk| chunk.map_err(std::io::Error::other));
    resp_builder.body(Body::from_stream(stream)).map_err(|_| {
        perr(
            StatusCode::BAD_GATEWAY,
            "bad_gateway",
            "failed to construct proxied response",
        )
    })
}

fn is_websocket_upgrade(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("upgrade")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
}

fn is_stripped_auth_header(lower_name: &str) -> bool {
    matches!(lower_name, "authorization" | "cookie")
}

fn is_hop_by_hop(lower_name: &str, dynamic_hop: &[String]) -> bool {
    matches!(
        lower_name,
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailers"
            | "transfer-encoding"
            | "upgrade"
            | "host"
    ) || lower_name.starts_with("proxy-")
        || dynamic_hop.iter().any(|h| h == lower_name)
}

fn connection_listed_headers(headers: &axum::http::HeaderMap) -> Vec<String> {
    headers
        .get_all("connection")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(|tok| tok.trim().to_ascii_lowercase())
        .filter(|tok| !tok.is_empty())
        .collect()
}

fn proxy_error(status: StatusCode, code: &'static str, message: impl Into<String>) -> Response {
    let body = serde_json::to_vec(&json!({
        "code": code,
        "message": message.into(),
        "retryable": status.is_server_error(),
    }))
    .unwrap_or_else(|_| b"{}".to_vec());
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}
