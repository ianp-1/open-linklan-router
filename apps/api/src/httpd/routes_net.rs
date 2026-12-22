use axum::extract::State;
use axum::routing::{get, post, put};
use axum::{Json, Router};

use crate::config::write_json_atomic;
use crate::error::{AppError, AppResult};
use crate::net::diagnostics::{run_dns, run_ping, run_traceroute};
use crate::types::{
    DnsLookupRequest, DnsLookupResponse, MobileDataRequest, NetConfig, PingRequest, PingResponse,
    TracerouteRequest, TracerouteResponse, TrafficQuotaUpdateRequest, TrafficResetRequest,
    TrafficSummary, UpdateDeviceRequest, UpdateDeviceResponse, UserFirewallConfig,
};

use super::auth::Authed;
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route("/api/diagnostics/ping", post(post_diag_ping))
        .route("/api/diagnostics/traceroute", post(post_diag_traceroute))
        .route("/api/diagnostics/dns", post(post_diag_dns))
        .route("/api/traffic/quota", put(put_traffic_quota))
        .route("/api/traffic/reset", post(post_traffic_reset))
        .route("/api/net/config", get(get_net_config).put(put_net_config))
        .route(
            "/api/net/firewall",
            get(get_net_firewall).put(put_net_firewall),
        )
        .route("/api/system/device", put(put_system_device))
}

pub async fn post_diag_ping(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<PingRequest>,
) -> AppResult<Json<PingResponse>> {
    Ok(Json(run_ping(ctx.app.net.runner(), req).await?))
}

pub async fn post_diag_traceroute(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<TracerouteRequest>,
) -> AppResult<Json<TracerouteResponse>> {
    Ok(Json(run_traceroute(ctx.app.net.runner(), req).await?))
}

pub async fn post_diag_dns(
    _auth: Authed,
    Json(req): Json<DnsLookupRequest>,
) -> AppResult<Json<DnsLookupResponse>> {
    Ok(Json(run_dns(req).await?))
}

pub async fn put_traffic_quota(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<TrafficQuotaUpdateRequest>,
) -> AppResult<Json<TrafficSummary>> {
    let (summary, should_enforce) = ctx.app.net.traffic.update_quota(req).await?;
    if should_enforce {
        enforce_quota_cap_best_effort(&ctx).await;
    }
    Ok(Json(summary))
}

pub async fn post_traffic_reset(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<TrafficResetRequest>,
) -> AppResult<Json<TrafficSummary>> {
    Ok(Json(ctx.app.net.traffic.reset_counters(req.scope).await?))
}

pub(crate) async fn enforce_quota_cap_best_effort(ctx: &HttpContext) {
    let snap = ctx.app.modem.snapshot().await;
    let res = ctx
        .app
        .modem
        .set_mobile_data(MobileDataRequest {
            mobile_data_enabled: false,
            data_roaming_enabled: snap.data_roaming_enabled,
        })
        .await;
    match res {
        Ok(_) => ctx.app.logs.push(
            "WARN",
            "net::traffic",
            "cellular data cap exceeded; mobile data disabled",
        ),
        Err(e) => ctx.app.logs.push(
            "WARN",
            "net::traffic",
            &format!("cellular data cap exceeded but disabling mobile data failed: {e}"),
        ),
    }
}

pub async fn get_net_config(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<NetConfig>> {
    Ok(Json(ctx.app.net.user_firewall.get_net_config().await))
}

pub async fn put_net_config(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<NetConfig>,
) -> AppResult<Json<NetConfig>> {
    Ok(Json(
        ctx.app.net.user_firewall.update_net_config(req).await?,
    ))
}

pub async fn get_net_firewall(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<UserFirewallConfig>> {
    Ok(Json(ctx.app.net.user_firewall.get_firewall_config().await))
}

pub async fn put_net_firewall(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<UserFirewallConfig>,
) -> AppResult<Json<UserFirewallConfig>> {
    Ok(Json(
        ctx.app
            .net
            .user_firewall
            .update_firewall_config(req)
            .await?,
    ))
}

pub async fn put_system_device(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<UpdateDeviceRequest>,
) -> AppResult<Json<UpdateDeviceResponse>> {
    let trimmed = req.device_name.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return Err(AppError::bad_request(
            "device_name must be between 1 and 32 UTF-8 bytes",
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(AppError::bad_request(
            "device_name must not contain control characters",
        ));
    }
    let next = UpdateDeviceResponse {
        device_name: trimmed.to_string(),
    };
    write_json_atomic(
        ctx.app.args.data_dir.join("state/device_settings.json"),
        &next,
        0o600,
    )
    .await?;
    ctx.app.config.write().await.device_name = next.device_name.clone();
    ctx.app.logs.push(
        "INFO",
        "system",
        &format!("device renamed to {}", next.device_name),
    );
    Ok(Json(next))
}

#[cfg(test)]
mod tests {
    use reqwest::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN, SET_COOKIE};
    use reqwest::StatusCode;

    use crate::config::AgentConfig;
    use crate::httpd::spawn_test_server;
    use crate::test_support::test_app_state;
    use crate::types::{
        AuthTokenCreatedResponse, AuthTokenListResponse, AuthTokenRevokedResponse,
        UpdateDeviceResponse,
    };

    #[tokio::test]
    async fn password_rotation_token_revocation_and_device_rename_work_end_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _) = test_app_state(tmp.path());
        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let setup = client
            .post(format!("{base}/api/auth/setup"))
            .json(&serde_json::json!({"password": "initial-password-1"}))
            .send()
            .await
            .unwrap();
        assert_eq!(setup.status(), StatusCode::CREATED);
        let session_a = setup
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        let login_b = client
            .post(format!("{base}/api/auth/login"))
            .json(&serde_json::json!({"password": "initial-password-1"}))
            .send()
            .await
            .unwrap();
        assert_eq!(login_b.status(), StatusCode::OK);
        let session_b = login_b
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        // Short new password rejected with 400.
        let short_pw = client
            .put(format!("{base}/api/auth/password"))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &session_a)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .json(&serde_json::json!({"current_password": "initial-password-1", "new_password": "short"}))
            .send()
            .await
            .unwrap();
        assert_eq!(short_pw.status(), StatusCode::BAD_REQUEST);

        // Wrong current password rejected with 401.
        let wrong_pw = client
            .put(format!("{base}/api/auth/password"))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &session_a)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .json(&serde_json::json!({"current_password": "wrong-password-123", "new_password": "rotated-password-2"}))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_pw.status(), StatusCode::UNAUTHORIZED);

        // Valid rotation succeeds, keeps caller session_a, revokes session_b.
        let ok_pw = client
            .put(format!("{base}/api/auth/password"))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &session_a)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .json(&serde_json::json!({"current_password": "initial-password-1", "new_password": "rotated-password-2"}))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_pw.status(), StatusCode::OK);

        let a_still_ok = client
            .get(format!("{base}/api/auth/tokens"))
            .header(COOKIE, &session_a)
            .send()
            .await
            .unwrap();
        assert_eq!(a_still_ok.status(), StatusCode::OK);

        let b_revoked = client
            .get(format!("{base}/api/auth/tokens"))
            .header(COOKIE, &session_b)
            .send()
            .await
            .unwrap();
        assert_eq!(b_revoked.status(), StatusCode::UNAUTHORIZED);

        // Old password no longer logs in; new password does.
        let old_login = client
            .post(format!("{base}/api/auth/login"))
            .json(&serde_json::json!({"password": "initial-password-1"}))
            .send()
            .await
            .unwrap();
        assert_eq!(old_login.status(), StatusCode::UNAUTHORIZED);
        let new_login = client
            .post(format!("{base}/api/auth/login"))
            .json(&serde_json::json!({"password": "rotated-password-2"}))
            .send()
            .await
            .unwrap();
        assert_eq!(new_login.status(), StatusCode::OK);

        // Create and revoke bearer token; second delete returns 404.
        let tok: AuthTokenCreatedResponse = client
            .post(format!("{base}/api/auth/tokens"))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &session_a)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .json(&serde_json::json!({"label": "temp-ios"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

        let del = client
            .delete(format!("{base}/api/auth/tokens/{}", tok.id))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &session_a)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .send()
            .await
            .unwrap();
        assert_eq!(del.status(), StatusCode::OK);
        let revoked: AuthTokenRevokedResponse = del.json().await.unwrap();
        assert_eq!(revoked.id, tok.id);
        assert!(revoked.revoked);

        let del_again = client
            .delete(format!("{base}/api/auth/tokens/{}", tok.id))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &session_a)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .send()
            .await
            .unwrap();
        assert_eq!(del_again.status(), StatusCode::NOT_FOUND);

        let tok_rejected = client
            .get(format!("{base}/api/auth/tokens"))
            .header(AUTHORIZATION, format!("Bearer {}", tok.token))
            .send()
            .await
            .unwrap();
        assert_eq!(tok_rejected.status(), StatusCode::UNAUTHORIZED);

        let list: AuthTokenListResponse = client
            .get(format!("{base}/api/auth/tokens"))
            .header(COOKIE, &session_a)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(list.tokens.is_empty());

        // Device rename validation + persistence.
        let bad_name = client
            .put(format!("{base}/api/system/device"))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &session_a)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .json(&serde_json::json!({"device_name": "   "}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_name.status(), StatusCode::BAD_REQUEST);

        let renamed: UpdateDeviceResponse = client
            .put(format!("{base}/api/system/device"))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &session_a)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .json(&serde_json::json!({"device_name": "  Travel-LA7  "}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(renamed.device_name, "Travel-LA7");

        let reloaded = AgentConfig::load_or_default(&tmp.path().join("config.toml"));
        assert_eq!(reloaded.device_name, "Travel-LA7");

        // Diagnostics rejects command injection over HTTP.
        let bad_ping = client
            .post(format!("{base}/api/diagnostics/ping"))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &session_a)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .json(&serde_json::json!({"target": "1.1.1.1; rm -rf /"}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_ping.status(), StatusCode::BAD_REQUEST);

        handle.abort();
    }
}
