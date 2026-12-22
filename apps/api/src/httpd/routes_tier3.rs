use axum::extract::{Path, State};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};

use crate::error::AppResult;
use crate::net::speedtest::run_speedtest;
use crate::types::{
    AutoSimPolicyConfig, AutoSimPolicyResponse, EsimMetadataListResponse, EsimProfileMetadata,
    EsimProfileMetadataUpdateRequest, RouterAlertConfig, RouterAlertTestRequest,
    RouterAlertTestResponse, RouterAlertsResponse, SpeedtestRequest, SpeedtestResponse,
    WebPushDeleteResponse, WebPushSubscribeRequest, WebPushSubscriptionSummary,
    WebPushSubscriptionsResponse, WebPushVapidKeyResponse,
};

use super::auth::{Authed, AuthedOrLcd};
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route(
            "/api/esim/auto-policy",
            get(get_esim_auto_policy).put(put_esim_auto_policy),
        )
        .route("/api/esim/metadata", get(get_esim_metadata))
        .route(
            "/api/esim/metadata/{profile_key}",
            put(put_esim_metadata).delete(delete_esim_metadata),
        )
        .route(
            "/api/services/alerts",
            get(get_services_alerts).put(put_services_alerts),
        )
        .route("/api/services/alerts/test", post(post_services_alerts_test))
        .route(
            "/api/services/push/vapid-key",
            get(get_services_push_vapid_key),
        )
        .route(
            "/api/services/push/subscriptions",
            get(get_services_push_subscriptions).post(post_services_push_subscriptions),
        )
        .route(
            "/api/services/push/subscriptions/{id}",
            delete(delete_services_push_subscription),
        )
        .route("/api/diagnostics/speedtest", post(post_diag_speedtest))
}

pub async fn get_esim_auto_policy(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<AutoSimPolicyResponse>> {
    let locked = ctx.app.modem.rf_auto().arbitrator().is_esim_locked();
    Ok(Json(ctx.app.esim.auto_sim.response(locked)))
}

pub async fn put_esim_auto_policy(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<AutoSimPolicyConfig>,
) -> AppResult<Json<AutoSimPolicyResponse>> {
    let locked = ctx.app.modem.rf_auto().arbitrator().is_esim_locked();
    Ok(Json(
        ctx.app.esim.auto_sim.update_policy(req, locked).await?,
    ))
}

pub async fn get_esim_metadata(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<EsimMetadataListResponse>> {
    Ok(Json(ctx.app.esim.auto_sim.metadata().list()))
}

pub async fn put_esim_metadata(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(profile_key): Path<String>,
    Json(req): Json<EsimProfileMetadataUpdateRequest>,
) -> AppResult<Json<EsimProfileMetadata>> {
    Ok(Json(
        ctx.app
            .esim
            .auto_sim
            .metadata()
            .upsert(&profile_key, req)
            .await?,
    ))
}

pub async fn delete_esim_metadata(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(profile_key): Path<String>,
) -> AppResult<Json<EsimMetadataListResponse>> {
    Ok(Json(
        ctx.app
            .esim
            .auto_sim
            .metadata()
            .delete(&profile_key)
            .await?,
    ))
}

pub async fn get_services_alerts(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<RouterAlertsResponse>> {
    Ok(Json(ctx.app.services.alerts.get_status().await))
}

pub async fn put_services_alerts(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<RouterAlertConfig>,
) -> AppResult<Json<RouterAlertsResponse>> {
    Ok(Json(ctx.app.services.alerts.update_config(req).await?))
}

pub async fn post_services_alerts_test(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    req: Option<Json<RouterAlertTestRequest>>,
) -> AppResult<Json<RouterAlertTestResponse>> {
    let body = req.map(|j| j.0).unwrap_or_default();
    Ok(Json(ctx.app.services.alerts.send_test(body).await?))
}

pub async fn get_services_push_vapid_key(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<WebPushVapidKeyResponse>> {
    Ok(Json(ctx.app.services.push.vapid_key().await))
}

pub async fn get_services_push_subscriptions(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<WebPushSubscriptionsResponse>> {
    Ok(Json(ctx.app.services.push.list_subscriptions().await))
}

pub async fn post_services_push_subscriptions(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<WebPushSubscribeRequest>,
) -> AppResult<Json<WebPushSubscriptionSummary>> {
    Ok(Json(ctx.app.services.push.subscribe(req).await?))
}

pub async fn delete_services_push_subscription(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<String>,
) -> AppResult<Json<WebPushDeleteResponse>> {
    Ok(Json(ctx.app.services.push.delete_subscription(&id).await?))
}

pub async fn post_diag_speedtest(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    req: Option<Json<SpeedtestRequest>>,
) -> AppResult<Json<SpeedtestResponse>> {
    let body = req.map(|j| j.0).unwrap_or_default();
    Ok(Json(run_speedtest(ctx.app.net.runner(), body).await?))
}
