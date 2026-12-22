mod sessions;
mod store;

#[cfg(test)]
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::extract::{ConnectInfo, FromRequestParts, Path, State};
use axum::http::header::{AUTHORIZATION, HOST, ORIGIN, REFERER};
#[cfg(test)]
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::clock::{boottime_secs, now_rfc3339, secs_from_now_rfc3339};
use crate::config::write_atomic_bytes;
use crate::error::{AppError, AppResult};
use crate::types::{
    AuthPasswordRequest, AuthSessionResponse, AuthSetupResponse, AuthTokenCreatedResponse,
    AuthTokenListResponse, AuthTokenRevokedResponse, AuthTokenSummary, ChangePasswordRequest,
    ChangePasswordResponse, CreateAuthTokenRequest, TokenScope,
};

use super::{strip_host_port, HttpContext};
use sessions::{
    clear_session_cookie_header, extract_session_cookie, set_session_cookie_header,
    SessionPersistence,
};
pub(crate) use store::random_hex;
pub use store::{ct_str_eq, AuthManager};
use store::{
    hash_password_blocking, sha256_hex, verify_password_blocking, StoredAuthFile, StoredTokenRecord,
};

#[derive(Clone, Copy, Debug)]
pub struct PeerAddr(pub SocketAddr);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthPrincipal {
    CookieSession,
    BearerToken(TokenScope),
    LoopbackLcd,
}

pub(crate) fn extract_peer(parts: &Parts) -> Option<PeerAddr> {
    parts.extensions.get::<PeerAddr>().copied().or_else(|| {
        parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| PeerAddr(c.0))
    })
}

pub struct PeerInfo(pub Option<PeerAddr>);

impl<S: Send + Sync> FromRequestParts<S> for PeerInfo {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(extract_peer(parts)))
    }
}

pub struct Authed(pub AuthPrincipal);

impl FromRequestParts<HttpContext> for Authed {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, ctx: &HttpContext) -> Result<Self, AppError> {
        require_auth(
            ctx,
            &parts.headers,
            parts.uri.authority().map(|a| a.as_str()),
            extract_peer(parts),
            &parts.method,
            false,
        )
        .await
        .map(Self)
    }
}

pub struct AuthedOrLcd(pub AuthPrincipal);

impl FromRequestParts<HttpContext> for AuthedOrLcd {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, ctx: &HttpContext) -> Result<Self, AppError> {
        require_auth(
            ctx,
            &parts.headers,
            parts.uri.authority().map(|a| a.as_str()),
            extract_peer(parts),
            &parts.method,
            true,
        )
        .await
        .map(Self)
    }
}

pub struct StubLoopback;

impl FromRequestParts<HttpContext> for StubLoopback {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, ctx: &HttpContext) -> Result<Self, AppError> {
        if !extract_peer(parts).is_some_and(|p| p.0.ip().is_loopback()) {
            return Err(AppError::forbidden("internal boot-stub requires loopback"));
        }
        let bearer = extract_bearer(&parts.headers)
            .ok_or_else(|| AppError::unauthorized("missing stub.token bearer"))?;
        if !ct_str_eq(bearer, &ctx.auth.loopback_tokens.stub_token) {
            return Err(AppError::unauthorized("invalid stub.token"));
        }
        Ok(Self)
    }
}

pub async fn require_auth(
    ctx: &HttpContext,
    headers: &HeaderMap,
    uri_authority: Option<&str>,
    peer: Option<PeerAddr>,
    method: &Method,
    allow_loopback_lcd: bool,
) -> AppResult<AuthPrincipal> {
    let is_loopback = peer.is_some_and(|p| p.0.ip().is_loopback());
    if let Some(bearer) = extract_bearer(headers) {
        if allow_loopback_lcd
            && is_loopback
            && ct_str_eq(bearer, &ctx.auth.loopback_tokens.lcd_token)
        {
            return Ok(AuthPrincipal::LoopbackLcd);
        }
        if let Some(scope) = ctx.auth.verify_and_touch_bearer(bearer).await {
            if scope == TokenScope::ReadOnly && !matches!(*method, Method::GET | Method::HEAD) {
                return Err(AppError::forbidden(
                    "read_only token cannot perform write operations",
                ));
            }
            return Ok(AuthPrincipal::BearerToken(scope));
        }
        return Err(AppError::unauthorized("invalid bearer token"));
    }
    if let Some(session_raw) = extract_session_cookie(headers) {
        if !ctx.auth.sessions.verify(session_raw).await {
            return Err(AppError::unauthorized("invalid or expired session cookie"));
        }
        if matches!(
            *method,
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        ) {
            validate_csrf_origin(headers, uri_authority)?;
        }
        return Ok(AuthPrincipal::CookieSession);
    }
    Err(AppError::unauthorized("authentication required"))
}

fn validate_csrf_origin(headers: &HeaderMap, uri_authority: Option<&str>) -> AppResult<()> {
    if headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.eq_ignore_ascii_case("cross-site"))
    {
        return Err(AppError::forbidden("cross-site request blocked"));
    }
    let expected_host = headers
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .or(uri_authority)
        .map(|h| strip_host_port(h).to_ascii_lowercase())
        .ok_or_else(|| AppError::forbidden("missing Host for Origin check"))?;
    let source = headers
        .get(ORIGIN)
        .or_else(|| headers.get(REFERER))
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::forbidden("missing Origin header on cookie mutation"))?;
    let origin_host = source
        .strip_prefix("http://")
        .or_else(|| source.strip_prefix("https://"))
        .and_then(|rest| rest.split('/').next())
        .map(|auth| strip_host_port(auth).to_ascii_lowercase())
        .ok_or_else(|| AppError::forbidden("invalid Origin header"))?;
    if origin_host != expected_host {
        return Err(AppError::forbidden("Origin does not match Host"));
    }
    Ok(())
}

pub fn extract_bearer(headers: &HeaderMap) -> Option<&str> {
    let val = headers.get(AUTHORIZATION)?.to_str().ok()?.trim();
    val.strip_prefix("Bearer ")
        .or_else(|| val.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub async fn post_setup(
    State(ctx): State<HttpContext>,
    Json(req): Json<AuthPasswordRequest>,
) -> AppResult<Response> {
    if !(8..=128).contains(&req.password.len()) {
        return Err(AppError::bad_request("password must be 8..=128 characters"));
    }
    let _auth_guard = ctx.auth.auth_lock.lock().await;
    let auth_path = ctx.auth.auth_path();
    let existing = tokio::task::spawn_blocking({
        let p = auth_path.clone();
        move || store::read_or_quarantine_auth_sync(&p)
    })
    .await
    .map_err(|e| AppError::internal(format!("auth check join: {e}")))??;
    if existing.is_some() {
        return Err(AppError::conflict("admin password already configured"));
    }
    ctx.auth.clear_password_configured();
    let _permit = ctx
        .auth
        .argon_sem
        .clone()
        .acquire_owned()
        .await
        .map_err(|e| AppError::internal(format!("argon semaphore: {e}")))?;
    let pw = req.password;
    let hash = tokio::task::spawn_blocking(move || hash_password_blocking(pw))
        .await
        .map_err(|e| AppError::internal(format!("argon2 join: {e}")))??;
    let stored = StoredAuthFile {
        password_hash: hash,
        created_at: now_rfc3339(),
    };
    let encoded = serde_json::to_vec_pretty(&stored)?;
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        if store::read_or_quarantine_auth_sync(&auth_path)?.is_some() {
            return Err(AppError::conflict("admin password already configured"));
        }
        write_atomic_bytes(&auth_path, &encoded, 0o600)
    })
    .await
    .map_err(|e| AppError::internal(format!("auth write join: {e}")))??;

    let persistence = SessionPersistence::from_remember_me(req.remember_me);
    let session_raw = ctx.auth.sessions.issue(persistence).await?;
    ctx.auth.mark_password_configured();
    ctx.app
        .logs
        .push("INFO", "auth", "admin password configured");
    let mut resp = (
        StatusCode::CREATED,
        Json(AuthSetupResponse {
            setup_complete: true,
            user: "admin".into(),
        }),
    )
        .into_response();
    set_session_cookie_header(&mut resp, &session_raw, persistence);
    Ok(resp)
}

pub async fn post_login(
    State(ctx): State<HttpContext>,
    PeerInfo(peer): PeerInfo,
    Json(req): Json<AuthPasswordRequest>,
) -> AppResult<Response> {
    let peer_ip = peer
        .map(|p| p.0.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    // Fast-path reject already-limited peers before queuing on auth_lock / argon_sem.
    ctx.auth.check_rate_limit(peer_ip)?;

    // Serialize credential verification + session issuance with put_password/revoke_except
    // and re-check the rate limit after acquiring the locks to prevent burst TOCTOU bypass.
    let _auth_guard = ctx.auth.auth_lock.lock().await;
    let _permit = ctx
        .auth
        .argon_sem
        .clone()
        .acquire_owned()
        .await
        .map_err(|e| AppError::internal(format!("argon semaphore: {e}")))?;
    ctx.auth.check_rate_limit(peer_ip)?;

    let auth_path = ctx.auth.auth_path();
    let stored_opt =
        tokio::task::spawn_blocking(move || store::read_or_quarantine_auth_sync(&auth_path))
            .await
            .map_err(|e| AppError::internal(format!("auth read join: {e}")))??;
    let Some(stored) = stored_opt else {
        ctx.auth.clear_password_configured();
        ctx.auth.record_login_failure(peer_ip);
        ctx.app
            .logs
            .push("WARN", "auth", "login failed: device setup not completed");
        return Err(AppError::unauthorized("device setup not completed"));
    };

    let (pw, hash_str) = (req.password, stored.password_hash);
    let valid = tokio::task::spawn_blocking(move || verify_password_blocking(pw, hash_str))
        .await
        .map_err(|e| AppError::internal(format!("argon2 join: {e}")))??;
    if !valid {
        ctx.auth.record_login_failure(peer_ip);
        ctx.app
            .logs
            .push("WARN", "auth", "login failed: invalid password");
        return Err(AppError::unauthorized("invalid password"));
    }
    ctx.auth.clear_login_failures(peer_ip);
    ctx.app
        .logs
        .push("INFO", "auth", "admin session authenticated");
    let persistence = SessionPersistence::from_remember_me(req.remember_me);
    let session_raw = ctx.auth.sessions.issue(persistence).await?;
    let mut resp = (
        StatusCode::OK,
        Json(AuthSessionResponse {
            authenticated: true,
            expires_at: Some(secs_from_now_rfc3339(persistence.ttl_secs())),
        }),
    )
        .into_response();
    set_session_cookie_header(&mut resp, &session_raw, persistence);
    Ok(resp)
}

pub async fn post_logout(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    headers: HeaderMap,
) -> AppResult<Response> {
    if let Some(raw) = extract_session_cookie(&headers) {
        ctx.auth.sessions.revoke(raw).await?;
    }
    ctx.app
        .logs
        .push("INFO", "auth", "admin session logged out");
    let mut resp = (
        StatusCode::OK,
        Json(AuthSessionResponse {
            authenticated: false,
            expires_at: None,
        }),
    )
        .into_response();
    clear_session_cookie_header(&mut resp);
    Ok(resp)
}

fn require_admin_principal(principal: AuthPrincipal) -> AppResult<()> {
    match principal {
        AuthPrincipal::CookieSession | AuthPrincipal::BearerToken(TokenScope::Admin) => Ok(()),
        AuthPrincipal::BearerToken(TokenScope::ReadOnly) => Err(AppError::forbidden(
            "read_only token cannot manage auth tokens",
        )),
        AuthPrincipal::LoopbackLcd => Err(AppError::forbidden(
            "loopback lcd token cannot manage auth tokens",
        )),
    }
}

pub async fn get_tokens(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<AuthTokenListResponse>> {
    let _guard = ctx.auth.tokens_lock.lock().await;
    let tokens = ctx
        .auth
        .read_tokens_async()
        .await
        .tokens
        .into_iter()
        .map(|t| AuthTokenSummary {
            id: t.id,
            label: t.label,
            token_prefix: t.token_prefix,
            scope: t.scope,
            created_at: t.created_at,
            expires_at: t.expires_at,
            last_used_at: t.last_used_at,
        })
        .collect();
    Ok(Json(AuthTokenListResponse { tokens }))
}

pub async fn post_tokens(
    Authed(principal): Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<CreateAuthTokenRequest>,
) -> AppResult<(StatusCode, Json<AuthTokenCreatedResponse>)> {
    require_admin_principal(principal)?;
    if req.label.is_empty() || req.label.len() > 64 {
        return Err(AppError::bad_request("label must be 1..=64 characters"));
    }
    if req
        .expires_in_days
        .is_some_and(|d| !(1..=3650).contains(&d))
    {
        return Err(AppError::bad_request("expires_in_days must be 1..=3650"));
    }
    let scope = req.scope.unwrap_or_default();
    let token = format!("llk_{}", random_hex(32));
    let token_prefix: String = token.chars().take(12).collect();
    let id = format!("tok_{}", random_hex(8));
    let created_at = now_rfc3339();
    let (expires_at, expires_boottime_s) = match req.expires_in_days {
        Some(days) => {
            let secs = days.saturating_mul(86_400);
            (
                Some(secs_from_now_rfc3339(secs)),
                Some(boottime_secs().saturating_add(secs)),
            )
        }
        None => (None, None),
    };
    ctx.auth
        .append_token_record(StoredTokenRecord {
            id: id.clone(),
            label: req.label.clone(),
            token_prefix,
            token_hash_hex: sha256_hex(token.as_bytes()),
            scope,
            created_at: created_at.clone(),
            expires_at: expires_at.clone(),
            expires_boottime_s,
            last_used_at: None,
        })
        .await?;
    ctx.app.logs.push(
        "INFO",
        "auth",
        &format!(
            "created bearer token id={id} label={} scope={}",
            req.label,
            scope.as_str()
        ),
    );
    Ok((
        StatusCode::CREATED,
        Json(AuthTokenCreatedResponse {
            id,
            label: req.label,
            qr_payload: format!("openlinklan://pair?token={token}"),
            token,
            scope,
            created_at,
            expires_at,
        }),
    ))
}

pub async fn put_password(
    Authed(principal): Authed,
    State(ctx): State<HttpContext>,
    headers: HeaderMap,
    Json(req): Json<ChangePasswordRequest>,
) -> AppResult<Json<ChangePasswordResponse>> {
    require_admin_principal(principal)?;
    if !(8..=128).contains(&req.new_password.len()) {
        return Err(AppError::bad_request(
            "new_password must be 8..=128 characters",
        ));
    }
    let _auth_guard = ctx.auth.auth_lock.lock().await;
    let auth_path = ctx.auth.auth_path();
    let read_path = auth_path.clone();
    let stored =
        tokio::task::spawn_blocking(move || store::read_or_quarantine_auth_sync(&read_path))
            .await
            .map_err(|e| AppError::internal(format!("auth read join: {e}")))??
            .ok_or_else(|| {
                ctx.auth.clear_password_configured();
                AppError::unauthorized("device setup not completed")
            })?;

    let _permit = ctx
        .auth
        .argon_sem
        .clone()
        .acquire_owned()
        .await
        .map_err(|e| AppError::internal(format!("argon semaphore: {e}")))?;
    let (cur_pw, hash_str) = (req.current_password, stored.password_hash);
    let valid = tokio::task::spawn_blocking(move || verify_password_blocking(cur_pw, hash_str))
        .await
        .map_err(|e| AppError::internal(format!("argon2 join: {e}")))??;
    if !valid {
        ctx.app
            .logs
            .push("WARN", "auth", "password change rejected: wrong password");
        return Err(AppError::unauthorized("current password is incorrect"));
    }

    let new_pw = req.new_password;
    let new_hash = tokio::task::spawn_blocking(move || hash_password_blocking(new_pw))
        .await
        .map_err(|e| AppError::internal(format!("argon2 join: {e}")))??;
    let updated = StoredAuthFile {
        password_hash: new_hash,
        created_at: now_rfc3339(),
    };
    let encoded = serde_json::to_vec_pretty(&updated)?;
    tokio::task::spawn_blocking(move || write_atomic_bytes(&auth_path, &encoded, 0o600))
        .await
        .map_err(|e| AppError::internal(format!("auth write join: {e}")))??;

    let caller_session = extract_session_cookie(&headers);
    ctx.auth.sessions.revoke_except(caller_session).await?;
    ctx.app.logs.push(
        "INFO",
        "auth",
        "admin password rotated; other sessions revoked",
    );
    Ok(Json(ChangePasswordResponse { ok: true }))
}

pub async fn delete_token(
    Authed(principal): Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<AuthTokenRevokedResponse>> {
    require_admin_principal(principal)?;
    let id = id.trim();
    if id.is_empty() || id.len() > 64 {
        return Err(AppError::bad_request("token id must be 1..=64 characters"));
    }
    let removed = ctx.auth.revoke_token_by_id(id).await?;
    if !removed {
        return Err(AppError::not_found(format!("token '{id}' not found")));
    }
    ctx.app
        .logs
        .push("INFO", "auth", &format!("revoked bearer token id={id}"));
    Ok(Json(AuthTokenRevokedResponse {
        id: id.to_string(),
        revoked: true,
    }))
}

#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod tests;
