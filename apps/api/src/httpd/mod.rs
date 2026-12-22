pub mod assets;
pub mod auth;
pub mod bootstrap_cache;
pub mod http_cache;
pub mod routes_controls;
pub mod routes_core;
pub mod routes_dataplane;
pub mod routes_modem;
pub mod routes_net;
pub mod routes_observability;
pub mod routes_platform;
pub mod routes_plugins;
pub mod routes_power;
pub mod routes_profiles;
pub mod routes_services;
pub mod routes_system;
pub mod routes_tier3;
pub mod routes_vpn;
pub mod routes_wan;
pub mod sse;
pub mod tls;

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::HOST;
use axum::http::{HeaderMap, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::Router;
use tokio::net::TcpListener;

use crate::clock::boottime_secs;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

use auth::AuthManager;
use bootstrap_cache::BootstrapCache;

#[derive(Clone)]
pub struct HttpContext {
    pub app: AppState,
    pub auth: Arc<AuthManager>,
    pub bootstrap_cache: Arc<BootstrapCache>,
    pub agent_port: u16,
    pub start_boottime_s: u64,
}

impl HttpContext {
    pub fn new(app: AppState) -> AppResult<Self> {
        let tokens = ensure_loopback_tokens(&app.args.data_dir, &app.auth_tokens)?;
        let auth = Arc::new(AuthManager::new(&app.args.data_dir, tokens));
        let agent_port = app.args.listen.port();
        Ok(Self {
            app,
            auth,
            bootstrap_cache: Arc::new(BootstrapCache::new()),
            agent_port,
            start_boottime_s: boottime_secs(),
        })
    }
}

pub fn persist_agent_port(data_dir: &std::path::Path, port: u16) {
    if port == 0 {
        return;
    }
    let body = format!("{port}\n");
    let state_path = data_dir.join("state/agent_port");
    let _ = crate::config::write_atomic_bytes(&state_path, body.as_bytes(), 0o600);
    let ipc_path = data_dir.join("ipc/agent_port");
    if crate::config::write_atomic_bytes(&ipc_path, body.as_bytes(), 0o640).is_ok() {
        let _ = crate::config::ensure_group_system_perms(&ipc_path, 0o640);
    }
}

pub fn ensure_loopback_tokens(
    data_dir: &std::path::Path,
    existing: &crate::state::AuthTokens,
) -> AppResult<Arc<crate::state::AuthTokens>> {
    Ok(Arc::new(crate::state::AuthTokens {
        lcd_token: load_or_create_token(&data_dir.join("lcd.token"), &existing.lcd_token)?,
        stub_token: load_or_create_token(&data_dir.join("stub.token"), &existing.stub_token)?,
    }))
}

fn load_or_create_token(path: &std::path::Path, fallback: &str) -> AppResult<String> {
    if let Ok(raw) = std::fs::read_to_string(path) {
        let trimmed = raw.trim().to_string();
        if !trimmed.is_empty() {
            crate::config::ensure_group_system_perms(path, 0o640)?;
            return Ok(trimmed);
        }
    }
    let tok = if !fallback.trim().is_empty() {
        fallback.trim().to_string()
    } else {
        auth::random_hex(32)
    };
    crate::config::write_atomic_bytes(path, format!("{tok}\n").as_bytes(), 0o640)?;
    crate::config::ensure_group_system_perms(path, 0o640)?;
    Ok(tok)
}

pub fn build_router(ctx: HttpContext) -> Router {
    let wan_routes = routes_wan::wan_router(ctx.app.net.wan.clone());
    Router::new()
        .route("/api/auth/setup", post(auth::post_setup))
        .route("/api/auth/login", post(auth::post_login))
        .route("/api/auth/logout", post(auth::post_logout))
        .route("/api/auth/password", put(auth::put_password))
        .route(
            "/api/auth/tokens",
            get(auth::get_tokens).post(auth::post_tokens),
        )
        .route("/api/auth/tokens/{id}", delete(auth::delete_token))
        .route("/api/events", get(sse::stream_events))
        .merge(routes_controls::router())
        .merge(routes_core::router())
        .merge(routes_dataplane::router())
        .merge(routes_modem::router())
        .merge(routes_net::router())
        .merge(routes_services::router())
        .merge(routes_power::router())
        .merge(routes_profiles::router())
        .merge(routes_system::router())
        .merge(routes_observability::router())
        .merge(wan_routes)
        .merge(routes_platform::router())
        .merge(routes_tier3::router())
        .fallback(assets::serve_asset)
        .layer(axum::middleware::from_fn(coverage_middleware))
        .layer(axum::middleware::from_fn(
            http_cache::api_cache_and_compression_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            ctx.clone(),
            invalidate_bootstrap_on_mutation,
        ))
        .layer(axum::middleware::from_fn_with_state(
            ctx.clone(),
            routes_observability::otel_trace_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            ctx.clone(),
            host_allowlist_middleware,
        ))
        .with_state(ctx)
}

pub async fn serve_http(state: AppState) -> AppResult<()> {
    let listener = TcpListener::bind(state.args.listen)
        .await
        .map_err(|e| AppError::internal(format!("bind {} failed: {e}", state.args.listen)))?;
    serve_on_listener(listener, state).await
}

async fn coverage_middleware(req: Request, next: Next) -> Response {
    let method = req.method().as_str().to_string();
    let matched = req
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map(|p| p.as_str().to_string());
    let resp = next.run(req).await;
    if let Some(path) = matched {
        if path.starts_with("/api/") {
            crate::coverage::record_http(&method, &path, resp.status().as_u16());
        }
    }
    resp
}

async fn invalidate_bootstrap_on_mutation(
    State(ctx): State<HttpContext>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let path = req.uri().path();
    let should_invalidate = method != axum::http::Method::GET
        && method != axum::http::Method::HEAD
        && path.starts_with("/api/")
        && path != "/api/telemetry/ingest";
    let resp = next.run(req).await;
    if should_invalidate && resp.status().is_success() {
        ctx.bootstrap_cache.invalidate();
    }
    resp
}

pub async fn serve_on_listener(listener: TcpListener, state: AppState) -> AppResult<()> {
    let shutdown = state.shutdown.clone();
    let bound_port = listener
        .local_addr()
        .map(|a| a.port())
        .unwrap_or_else(|_| state.args.listen.port());
    persist_agent_port(&state.args.data_dir, bound_port);
    let mut ctx = HttpContext::new(state)?;
    ctx.agent_port = bound_port;
    let router = build_router(ctx.clone());
    let warm_ctx = ctx.clone();
    tokio::spawn(async move {
        let _ = warm_ctx.auth.is_password_configured().await;
        let _ = warm_ctx.bootstrap_cache.get_or_build(&warm_ctx).await;
    });
    let tls_handle = tls::maybe_spawn_tls(&ctx.app, router.clone(), shutdown.signal()).await?;
    let res = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .map_err(|e| AppError::internal(format!("serve: {e}")));
    shutdown.trigger();
    if let Some(handle) = tls_handle {
        let _ = handle.await;
    }
    res
}

pub async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = term => {}
    }
}

pub(crate) fn request_host<'a>(headers: &'a HeaderMap, uri: &'a Uri) -> Option<&'a str> {
    headers
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .or_else(|| uri.authority().map(|a| a.as_str()))
}

pub async fn host_allowlist_middleware(
    State(ctx): State<HttpContext>,
    req: Request,
    next: Next,
) -> Response {
    let Some(host_raw) = request_host(req.headers(), req.uri()) else {
        return AppError::Misdirected("missing Host header".to_string()).into_response();
    };
    let allow_lan = ctx.app.args.allow_lan_hosts;
    if !is_allowed_host_with_suffix(host_raw, allow_lan, None) {
        let extra_suffix = ctx
            .app
            .config
            .read()
            .await
            .tailscale_magic_dns_suffix
            .clone();
        if !is_allowed_host_with_suffix(host_raw, allow_lan, extra_suffix.as_deref()) {
            return AppError::Misdirected(format!("disallowed Host header: {host_raw}"))
                .into_response();
        }
    }
    next.run(req).await
}

pub fn is_allowed_host(host_header: &str, allow_lan: bool) -> bool {
    is_allowed_host_with_suffix(host_header, allow_lan, None)
}

#[inline]
fn ends_with_ascii_ci(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len()
        && s.as_bytes()[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

pub fn is_allowed_host_with_suffix(
    host_header: &str,
    allow_lan: bool,
    extra_dns_suffix: Option<&str>,
) -> bool {
    let host = strip_host_port(host_header.trim());
    if host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1" {
        return true;
    }
    if host.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        if let Ok(ip) = host.parse::<Ipv4Addr>() {
            let o = ip.octets();
            if o[0] == 192 && o[1] == 168 && (42..=49).contains(&o[2]) && o[3] == 1 {
                return true;
            }
            if o[0] == 100 && (o[1] & 0xc0) == 64 {
                return true;
            }
            return allow_lan && (ip.is_private() || ip.is_loopback() || ip.is_link_local());
        }
    }
    if host.as_bytes().contains(&b':') {
        if let Ok(ip6) = host.parse::<Ipv6Addr>() {
            let s = ip6.segments();
            if s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0 {
                return true;
            }
        }
    }
    if has_allowed_dns_suffix(host, "ts.net") {
        return true;
    }
    if let Some(raw_suffix) = extra_dns_suffix {
        let suffix = raw_suffix.trim().trim_start_matches('.');
        if !suffix.is_empty() && suffix.contains('.') && has_allowed_dns_suffix(host, suffix) {
            return true;
        }
    }
    allow_lan
        && (ends_with_ascii_ci(host, ".local")
            || ends_with_ascii_ci(host, ".lan")
            || host.eq_ignore_ascii_case("test"))
}

fn has_allowed_dns_suffix(host: &str, suffix: &str) -> bool {
    let need = suffix.len() + 1;
    if host.len() <= need {
        return false;
    }
    let split = host.len() - suffix.len();
    let bytes = host.as_bytes();
    if bytes[split - 1] != b'.' || !bytes[split..].eq_ignore_ascii_case(suffix.as_bytes()) {
        return false;
    }
    let prefix = &bytes[..split - 1];
    !prefix.is_empty()
        && prefix[0] != b'.'
        && prefix
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

pub(crate) fn strip_host_port(raw: &str) -> &str {
    if let Some(rest) = raw.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            return &rest[..end];
        }
    }
    if raw.matches(':').count() == 1 {
        if let Some((host, _)) = raw.split_once(':') {
            return host;
        }
    }
    raw
}

#[cfg(test)]
mod perf_bench_tests;

#[cfg(test)]
pub(crate) async fn spawn_test_server(app: AppState) -> (String, tokio::task::JoinHandle<()>) {
    async fn test_peer_mw(mut req: Request, next: Next) -> Response {
        if let Some(raw) = req
            .headers()
            .get("x-test-peer")
            .and_then(|v| v.to_str().ok())
        {
            if let Ok(addr) = format!("{raw}:12345").parse::<SocketAddr>() {
                req.extensions_mut().insert(auth::PeerAddr(addr));
            }
        }
        next.run(req).await
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ctx = HttpContext::new(app).unwrap();
    let router = build_router(ctx).layer(axum::middleware::from_fn(test_peer_mw));
    let handle = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    (format!("http://{addr}"), handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_allowlist_accepts_tailnet_ips_and_configured_headscale_suffix() {
        assert!(is_allowed_host("100.64.100.45:9090", false));
        assert!(is_allowed_host("100.127.255.254:9090", false));
        assert!(!is_allowed_host("100.128.0.1:9090", false));
        assert!(!is_allowed_host("8.8.8.8:9090", false));
        assert!(is_allowed_host("[fd7a:115c:a1e0::2d]:9090", false));
        assert!(!is_allowed_host("[2001:db8::1]:9090", false));
        assert!(is_allowed_host("la7-5g.tailnet.ts.net:9090", false));
        assert!(!is_allowed_host("la7-5g.clients.example.test:9090", false));
        assert!(is_allowed_host_with_suffix(
            "la7-5g.clients.example.test:9090",
            false,
            Some("clients.example.test")
        ));
        assert!(!is_allowed_host_with_suffix(
            "evil.example.test:9090",
            false,
            Some("clients.example.test")
        ));
    }

    #[test]
    fn host_allowlist_accepts_legacy_dhcp_tether_gateways_only() {
        for oct in 42..=49 {
            assert!(is_allowed_host(&format!("192.168.{oct}.1:9090"), false));
            assert!(is_allowed_host(&format!("192.168.{oct}.1"), false));
        }
        assert!(!is_allowed_host("192.168.41.1:9090", false));
        assert!(!is_allowed_host("192.168.50.1:9090", false));
        assert!(!is_allowed_host("192.168.43.2:9090", false));
        assert!(!is_allowed_host("192.168.44.50:9090", false));
        assert!(!is_allowed_host("1.1.1.1:9090", false));
    }

    #[test]
    fn request_host_falls_back_to_uri_authority_for_http2() {
        let mut headers = HeaderMap::new();
        let uri_with_auth: Uri = "https://router.ts.example/api/health".parse().unwrap();
        assert_eq!(
            request_host(&headers, &uri_with_auth),
            Some("router.ts.example")
        );

        let uri_path_only: Uri = "/api/health".parse().unwrap();
        assert_eq!(request_host(&headers, &uri_path_only), None);

        headers.insert(HOST, axum::http::HeaderValue::from_static("127.0.0.1:9090"));
        assert_eq!(
            request_host(&headers, &uri_with_auth),
            Some("127.0.0.1:9090")
        );
    }
}
