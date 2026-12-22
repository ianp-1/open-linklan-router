use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::error::{AppError, AppResult};
use crate::types::{
    ActionAcceptedResponse, DebloatStatus, DebloatUpdateRequest, LcdSettings,
    LcdSettingsUpdateRequest, OtaApplyRequest, OtaCheckRequest, OtaCheckResponse, OtaStatus,
};

use super::auth::{Authed, AuthedOrLcd};
use super::routes_modem::extract_idempotency_key;
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route("/api/system/debloat", get(get_debloat).put(put_debloat))
        .route("/api/system/reboot", post(post_system_reboot))
        .route("/api/ota/check", post(post_ota_check))
        .route("/api/ota/apply", post(post_ota_apply))
        .route("/api/ota/rollback", post(post_ota_rollback))
        .route("/api/ota/status", get(get_ota_status))
        .route(
            "/api/lcd/settings",
            get(get_lcd_settings).put(put_lcd_settings),
        )
}

pub async fn get_debloat(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<DebloatStatus>> {
    Ok(Json(ctx.app.services.debloat.get_status().await?))
}

pub async fn put_debloat(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<DebloatUpdateRequest>,
) -> AppResult<Json<DebloatStatus>> {
    let status = ctx.app.services.debloat.update(req).await?;
    ctx.app.services.lcd.invalidate_stock_lcd_mode();
    Ok(Json(status))
}

pub async fn post_system_reboot(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<(StatusCode, Json<ActionAcceptedResponse>)> {
    ctx.app
        .logs
        .push("INFO", "system", "device reboot requested (delay=2s)");
    let runner = ctx.app.runner.clone();
    let logs = ctx.app.logs.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        match runner.run("svc", ["power", "reboot"]).await {
            Ok(out) if out.status.success() => {
                logs.push("INFO", "system", "svc power reboot succeeded");
            }
            Ok(out) => {
                logs.push(
                    "WARN",
                    "system",
                    &format!("svc power reboot exited {:?}", out.status.code()),
                );
            }
            Err(err) => {
                logs.push(
                    "ERROR",
                    "system",
                    &format!("svc power reboot failed: {err}"),
                );
            }
        }
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(ActionAcceptedResponse {
            ok: true,
            delay_s: Some(2),
            message: "device reboot scheduled".to_string(),
        }),
    ))
}

pub async fn post_ota_check(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    req: Option<Json<OtaCheckRequest>>,
) -> AppResult<Json<OtaCheckResponse>> {
    let body = req.map(|j| j.0).unwrap_or_default();
    let ch = body.channel.map(|c| c.as_str()).unwrap_or("default");
    ctx.app
        .logs
        .push("INFO", "ota", &format!("OTA check started (channel={ch})"));
    match ctx.app.updater.check_ota(body).await {
        Ok(res) => {
            let target = res
                .latest_manifest
                .as_ref()
                .map(|m| m.version.as_str())
                .unwrap_or("none");
            ctx.app.logs.push(
                "INFO",
                "ota",
                &format!(
                    "OTA check complete: update_available={} current={}#{} latest={} boot_stub_ok={}",
                    res.update_available,
                    res.current_version,
                    res.current_build_seq,
                    target,
                    res.boot_stub_compatible
                ),
            );
            Ok(Json(res))
        }
        Err(err) => {
            ctx.app
                .logs
                .push("ERROR", "ota", &format!("OTA check failed: {err}"));
            Err(err)
        }
    }
}

pub async fn post_ota_apply(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    headers: HeaderMap,
    req: Option<Json<OtaApplyRequest>>,
) -> AppResult<(StatusCode, Json<OtaStatus>)> {
    let idem = match extract_idempotency_key(&headers, "Idempotency-Key", false) {
        Ok(k) => k,
        Err(err) => {
            ctx.app
                .logs
                .push("WARN", "ota", &format!("OTA apply rejected: {err}"));
            return Err(err);
        }
    };
    let body = req.map(|j| j.0).unwrap_or_default();
    let ch = body.channel.map(|c| c.as_str()).unwrap_or("default");
    let ver = body.version.as_deref().unwrap_or("latest");
    ctx.app.logs.push(
        "INFO",
        "ota",
        &format!("OTA apply started (channel={ch} version={ver})"),
    );
    match ctx.app.updater.apply_ota(body, idem.as_deref()).await {
        Ok(status) => {
            ctx.app.logs.push(
                "INFO",
                "ota",
                &format!(
                    "OTA apply staged: active_slot={} trial_slot={:?} pending={:?} supervised_restart={}",
                    status.active_slot,
                    status.trial_slot,
                    status.pending_version,
                    std::env::var_os("LINKLAN_SUPERVISED").is_some()
                ),
            );
            schedule_supervised_restart();
            Ok((StatusCode::ACCEPTED, Json(status)))
        }
        Err(err) => {
            ctx.app
                .logs
                .push("ERROR", "ota", &format!("OTA apply failed: {err}"));
            Err(err)
        }
    }
}

pub async fn post_ota_rollback(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<(StatusCode, Json<OtaStatus>)> {
    ctx.app.logs.push("INFO", "ota", "OTA rollback requested");
    match ctx.app.updater.rollback_ota().await {
        Ok(status) => {
            ctx.app.logs.push(
                "WARN",
                "ota",
                &format!(
                    "OTA rollback applied: active_slot={} version={}#{} reason={:?}",
                    status.active_slot,
                    status.current_version,
                    status.current_build_seq,
                    status.last_rollback_reason
                ),
            );
            schedule_supervised_restart();
            Ok((StatusCode::ACCEPTED, Json(status)))
        }
        Err(err) => {
            ctx.app
                .logs
                .push("ERROR", "ota", &format!("OTA rollback failed: {err}"));
            Err(err)
        }
    }
}

fn schedule_supervised_restart() {
    if std::env::var_os("LINKLAN_SUPERVISED").is_some() {
        tokio::spawn(async {
            tokio::time::sleep(Duration::from_millis(250)).await;
            std::process::exit(0);
        });
    }
}

pub async fn get_ota_status(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<OtaStatus>> {
    Ok(Json(ctx.app.updater.get_ota_status().await?))
}

pub async fn get_lcd_settings(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<LcdSettings>> {
    Ok(Json(ctx.app.services.lcd.get_settings().await?))
}

pub async fn put_lcd_settings(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
    Json(req): Json<LcdSettingsUpdateRequest>,
) -> AppResult<Json<LcdSettings>> {
    if let Some(timeout) = req.screen_timeout_s {
        if !(10..=600).contains(&timeout) {
            return Err(AppError::bad_request(
                "screen_timeout_s must be between 10 and 600",
            ));
        }
    }
    Ok(Json(ctx.app.services.lcd.update_settings(req).await?))
}

#[cfg(test)]
mod tests {
    use reqwest::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN, SET_COOKIE};
    use reqwest::StatusCode;

    use crate::httpd::spawn_test_server;
    use crate::test_support::test_app_state;
    use crate::types::{AuthTokenCreatedResponse, PowerLedsStatus};

    #[tokio::test]
    async fn httpd_enforces_host_auth_csrf_rate_limit_tokens_and_loopback() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, tokens) = test_app_state(tmp.path());
        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let bad_host = client
            .get(format!("{base}/api/health"))
            .header(HOST, "evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_host.status(), StatusCode::MISDIRECTED_REQUEST);

        let setup_body = r#"{"password":"correcthorsebattery"}"#;
        let setup_resp = client
            .post(format!("{base}/api/auth/setup"))
            .header("content-type", "application/json")
            .body(setup_body)
            .send()
            .await
            .unwrap();
        assert_eq!(setup_resp.status(), StatusCode::CREATED);
        let set_cookie = setup_resp
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Strict"));
        let cookie_kv = set_cookie.split(';').next().unwrap().to_string();

        let setup_dup = client
            .post(format!("{base}/api/auth/setup"))
            .header("content-type", "application/json")
            .body(setup_body)
            .send()
            .await
            .unwrap();
        assert_eq!(setup_dup.status(), StatusCode::CONFLICT);

        let csrf_bad = client
            .post(format!("{base}/api/auth/tokens"))
            .header(COOKIE, &cookie_kv)
            .header(ORIGIN, "http://evil.example")
            .header("content-type", "application/json")
            .body(r#"{"label":"ios"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(csrf_bad.status(), StatusCode::FORBIDDEN);

        let tok_resp = client
            .post(format!("{base}/api/auth/tokens"))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &cookie_kv)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header("content-type", "application/json")
            .body(r#"{"label":"ios"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(tok_resp.status(), StatusCode::CREATED);
        let tok_json: AuthTokenCreatedResponse = tok_resp.json().await.unwrap();
        assert!(tok_json
            .qr_payload
            .starts_with("openlinklan://pair?token=llk_"));

        let bearer_ok = client
            .get(format!("{base}/api/auth/tokens"))
            .header(HOST, "192.168.43.1:9090")
            .header("x-test-peer", "192.168.43.25")
            .header(AUTHORIZATION, format!("Bearer {}", tok_json.token))
            .send()
            .await
            .unwrap();
        assert_eq!(bearer_ok.status(), StatusCode::OK);

        let lcd_ok = client
            .get(format!("{base}/api/health"))
            .header(AUTHORIZATION, format!("Bearer {}", tokens.lcd_token))
            .send()
            .await
            .unwrap();
        assert_eq!(lcd_ok.status(), StatusCode::OK);

        let leds: PowerLedsStatus = client
            .put(format!("{base}/api/power/leds"))
            .header(AUTHORIZATION, format!("Bearer {}", tokens.lcd_token))
            .header("content-type", "application/json")
            .body(r#"{"stealth_mode":false}"#)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(leds.stealth_mode && leds.leds.is_empty());

        let lcd_remote_deny = client
            .get(format!("{base}/api/health"))
            .header(HOST, "192.168.43.1:9090")
            .header("x-test-peer", "192.168.43.25")
            .header(AUTHORIZATION, format!("Bearer {}", tokens.lcd_token))
            .send()
            .await
            .unwrap();
        assert_eq!(lcd_remote_deny.status(), StatusCode::UNAUTHORIZED);

        let stub_ok = client
            .post(format!("{base}/_internal/boot-stub/sms"))
            .header(AUTHORIZATION, format!("Bearer {}", tokens.stub_token))
            .header("content-type", "application/json")
            .body(r#"{"address":"+15551234567","body":"hello"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(stub_ok.status(), StatusCode::NO_CONTENT);

        for attempt in 0..6 {
            let resp = client
                .post(format!("{base}/api/auth/login"))
                .header("x-test-peer", "192.168.43.99")
                .header("content-type", "application/json")
                .body(r#"{"password":"wrongpassword"}"#)
                .send()
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                if attempt < 5 {
                    StatusCode::UNAUTHORIZED
                } else {
                    StatusCode::TOO_MANY_REQUESTS
                }
            );
        }

        let no_idem = client
            .post(format!("{base}/api/esim/download"))
            .header(AUTHORIZATION, format!("Bearer {}", tok_json.token))
            .header("content-type", "application/json")
            .body(r#"{"activation_code":"LPA:1$smdp$code"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(no_idem.status(), StatusCode::BAD_REQUEST);

        handle.abort();
    }
}
