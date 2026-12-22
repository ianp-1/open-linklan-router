use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::error::{AppError, AppResult};
use crate::types::{
    BlockClientRequest, ClientsResponse, ConnectedClient, DeleteSmsResponse, DohStatus,
    DohUpdateRequest, MarkSmsReadRequest, SchedulerConfig, SchedulerUpdateRequest, SendSmsRequest,
    SmsForwardQueueStatus, SmsForwardTestRequest, SmsForwardTestResponse, SmsForwardingConfig,
    SmsForwardingUpdateRequest, SmsMessage, SmsThreadsResponse, SoftApConfig, SoftApUpdateRequest,
    TailscaleLoginRequest, TailscaleLoginResponse, TailscaleStatus, TailscaleUpdateRequest,
    TrafficSummary, UpdateClientRequest,
};

use super::auth::{Authed, AuthedOrLcd};
use super::routes_modem::extract_idempotency_key;
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route("/api/sms", get(get_sms).post(post_sms).delete(delete_sms))
        .route("/api/sms/read", post(post_sms_read))
        .route(
            "/api/services/sms-forwarding",
            get(get_sms_forwarding).put(put_sms_forwarding),
        )
        .route(
            "/api/services/sms-forwarding/test",
            post(post_sms_forwarding_test),
        )
        .route(
            "/api/services/sms-forwarding/queue",
            get(get_sms_forwarding_queue),
        )
        .route("/api/clients", get(get_clients))
        .route("/api/clients/{id}", patch(patch_client))
        .route("/api/clients/{id}/block", post(post_client_block))
        .route("/api/wifi/softap", get(get_softap).put(put_softap))
        .route(
            "/api/services/tailscale",
            get(get_tailscale).put(put_tailscale),
        )
        .route("/api/services/tailscale/login", post(post_tailscale_login))
        .route("/api/services/tailscale/up", post(post_tailscale_up))
        .route("/api/services/tailscale/down", post(post_tailscale_down))
        .route("/api/services/doh", get(get_doh).put(put_doh))
        .route("/api/traffic", get(get_traffic))
        .route(
            "/api/services/scheduler",
            get(get_scheduler).put(put_scheduler),
        )
}

#[derive(Debug, Deserialize)]
pub struct DeleteSmsQuery {
    pub thread_id: Option<String>,
    #[serde(alias = "id")]
    pub message_id: Option<String>,
}

pub async fn get_sms(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<SmsThreadsResponse>> {
    Ok(Json(ctx.app.services.sms.list().await?))
}

pub async fn post_sms(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    headers: HeaderMap,
    Json(req): Json<SendSmsRequest>,
) -> AppResult<(StatusCode, Json<SmsMessage>)> {
    let idem = match extract_idempotency_key(&headers, "X-Idempotency-Key", false)? {
        Some(key) => key,
        None => extract_idempotency_key(&headers, "Idempotency-Key", false)?
            .ok_or_else(|| AppError::bad_request("missing X-Idempotency-Key header"))?,
    };
    if !(2..=32).contains(&req.recipient.len()) || req.body.is_empty() || req.body.len() > 1600 {
        return Err(AppError::bad_request(
            "invalid recipient or SMS body length",
        ));
    }
    let msg = ctx.app.services.sms.send_sms(req, &idem).await?;
    Ok((StatusCode::CREATED, Json(msg)))
}

pub async fn delete_sms(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Query(q): Query<DeleteSmsQuery>,
) -> AppResult<Json<DeleteSmsResponse>> {
    Ok(Json(
        ctx.app
            .services
            .sms
            .delete_sms(q.thread_id.as_deref(), q.message_id.as_deref())
            .await?,
    ))
}

pub async fn post_sms_read(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<MarkSmsReadRequest>,
) -> AppResult<Json<SmsThreadsResponse>> {
    Ok(Json(
        ctx.app
            .services
            .sms
            .mark_read(req.thread_id.as_deref(), req.message_id.as_deref())
            .await?,
    ))
}

pub async fn get_sms_forwarding(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<SmsForwardingConfig>> {
    Ok(Json(ctx.app.services.forwarder.get_config().await?))
}

pub async fn put_sms_forwarding(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<SmsForwardingUpdateRequest>,
) -> AppResult<Json<SmsForwardingConfig>> {
    Ok(Json(ctx.app.services.forwarder.update_config(req).await?))
}

pub async fn post_sms_forwarding_test(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    req: Option<Json<SmsForwardTestRequest>>,
) -> AppResult<Json<SmsForwardTestResponse>> {
    let body = req.map(|j| j.0).unwrap_or_default();
    Ok(Json(ctx.app.services.forwarder.test_sink(body).await?))
}

pub async fn get_sms_forwarding_queue(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<SmsForwardQueueStatus>> {
    Ok(Json(ctx.app.services.forwarder.get_queue().await?))
}

pub async fn get_clients(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ClientsResponse>> {
    Ok(Json(ctx.app.net.clients.list_clients().await?))
}

pub async fn patch_client(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
    Json(req): Json<UpdateClientRequest>,
) -> AppResult<Json<ConnectedClient>> {
    if id.is_empty() {
        return Err(AppError::bad_request("client id cannot be empty"));
    }
    Ok(Json(ctx.app.net.clients.update_client(&id, req).await?))
}

pub async fn post_client_block(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
    Json(req): Json<BlockClientRequest>,
) -> AppResult<Json<ConnectedClient>> {
    if id.is_empty() {
        return Err(AppError::bad_request("client id cannot be empty"));
    }
    Ok(Json(
        ctx.app.net.clients.block_client(&id, req.blocked).await?,
    ))
}

pub async fn get_softap(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<SoftApConfig>> {
    Ok(Json(ctx.app.net.softap.get_softap().await?))
}

pub async fn put_softap(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<SoftApUpdateRequest>,
) -> AppResult<Json<SoftApConfig>> {
    Ok(Json(ctx.app.net.softap.update_softap(req).await?))
}

pub async fn get_tailscale(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<TailscaleStatus>> {
    Ok(Json(ctx.app.net.tailscale.get_status().await?))
}

pub async fn put_tailscale(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<TailscaleUpdateRequest>,
) -> AppResult<Json<TailscaleStatus>> {
    Ok(Json(ctx.app.net.tailscale.update(req).await?))
}

pub async fn post_tailscale_login(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    req: Option<Json<TailscaleLoginRequest>>,
) -> AppResult<Json<TailscaleLoginResponse>> {
    let login_server = req.and_then(|j| j.0.login_server);
    Ok(Json(ctx.app.net.tailscale.login(login_server).await?))
}

pub async fn post_tailscale_up(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<TailscaleStatus>> {
    Ok(Json(ctx.app.net.tailscale.up().await?))
}

pub async fn post_tailscale_down(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<TailscaleStatus>> {
    Ok(Json(ctx.app.net.tailscale.down().await?))
}

pub async fn get_doh(_auth: Authed, State(ctx): State<HttpContext>) -> AppResult<Json<DohStatus>> {
    Ok(Json(ctx.app.net.doh.get_status().await?))
}

pub async fn put_doh(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<DohUpdateRequest>,
) -> AppResult<Json<DohStatus>> {
    Ok(Json(ctx.app.net.doh.update(req).await?))
}

pub async fn get_traffic(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<TrafficSummary>> {
    let (summary, should_enforce) = ctx.app.net.traffic.get_summary_checked().await?;
    if should_enforce {
        super::routes_net::enforce_quota_cap_best_effort(&ctx).await;
    }
    Ok(Json(summary))
}

pub async fn get_scheduler(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<SchedulerConfig>> {
    Ok(Json(ctx.app.services.scheduler.get_config().await?))
}

pub async fn put_scheduler(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<SchedulerUpdateRequest>,
) -> AppResult<Json<SchedulerConfig>> {
    if !is_valid_hhmm(&req.nightly_reboot_time) {
        return Err(AppError::bad_request(
            "nightly_reboot_time must match HH:MM (00:00..23:59)",
        ));
    }
    Ok(Json(ctx.app.services.scheduler.update_config(req).await?))
}

fn is_valid_hhmm(raw: &str) -> bool {
    let Some((hh, mm)) = raw.split_once(':') else {
        return false;
    };
    if hh.len() != 2 || mm.len() != 2 {
        return false;
    }
    let Ok(h) = hh.parse::<u8>() else {
        return false;
    };
    let Ok(m) = mm.parse::<u8>() else {
        return false;
    };
    h < 24 && m < 60
}

#[cfg(test)]
mod tests {
    use reqwest::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN, SET_COOKIE};
    use reqwest::StatusCode;

    use crate::httpd::spawn_test_server;
    use crate::test_support::{test_app_state, write_sh_stubs};
    use crate::types::{AuthTokenCreatedResponse, SmsMessage};

    #[tokio::test]
    async fn post_sms_accepts_idempotency_key_fallback_and_prefers_x_idempotency_key() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _) = test_app_state(tmp.path());
        #[cfg(unix)]
        write_sh_stubs(&state.args.bin_dir, &[("am", "#!/bin/sh\nexit 0\n")]);
        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let setup = client
            .post(format!("{base}/api/auth/setup"))
            .json(&serde_json::json!({"password": "sms-idem-password-01"}))
            .send()
            .await
            .unwrap();
        assert_eq!(setup.status(), StatusCode::CREATED);
        let cookie_kv = setup
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        let tok: AuthTokenCreatedResponse = client
            .post(format!("{base}/api/auth/tokens"))
            .header(HOST, "127.0.0.1:9090")
            .header(COOKIE, &cookie_kv)
            .header(ORIGIN, "http://127.0.0.1:9090")
            .json(&serde_json::json!({"label": "sms-test"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

        let missing = client
            .post(format!("{base}/api/sms"))
            .header(AUTHORIZATION, format!("Bearer {}", tok.token))
            .json(&serde_json::json!({"recipient": "+15550101234", "body": "hello"}))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::BAD_REQUEST);

        let fallback_resp = client
            .post(format!("{base}/api/sms"))
            .header(AUTHORIZATION, format!("Bearer {}", tok.token))
            .header("Idempotency-Key", "fallback-key-0001")
            .json(&serde_json::json!({"recipient": "+15550101234", "body": "hello fallback"}))
            .send()
            .await
            .unwrap();
        assert_eq!(fallback_resp.status(), StatusCode::CREATED);
        let m1: SmsMessage = fallback_resp.json().await.unwrap();

        let replay_resp = client
            .post(format!("{base}/api/sms"))
            .header(AUTHORIZATION, format!("Bearer {}", tok.token))
            .header("X-Idempotency-Key", "fallback-key-0001")
            .json(&serde_json::json!({"recipient": "+15550101234", "body": "hello fallback"}))
            .send()
            .await
            .unwrap();
        assert_eq!(replay_resp.status(), StatusCode::CREATED);
        let m2: SmsMessage = replay_resp.json().await.unwrap();
        assert_eq!(m1.id, m2.id);

        let canonical_invalid = client
            .post(format!("{base}/api/sms"))
            .header(AUTHORIZATION, format!("Bearer {}", tok.token))
            .header("X-Idempotency-Key", "short")
            .header("Idempotency-Key", "valid-fallback-key-0002")
            .json(&serde_json::json!({"recipient": "+15550101234", "body": "bad canonical"}))
            .send()
            .await
            .unwrap();
        assert_eq!(canonical_invalid.status(), StatusCode::BAD_REQUEST);

        handle.abort();
    }
}
