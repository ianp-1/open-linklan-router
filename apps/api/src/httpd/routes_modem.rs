use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};

use crate::error::{AppError, AppResult};
use crate::modem::rf_auto::arbitrator::ArbitratorOwner;
use crate::types::{
    ActionAcceptedResponse, AirplaneModeResponse, ApnListResponse, AtCommandRequest,
    AtCommandResponse, CellLockRequest, CellLockState, Es10bAuthenticateServerRequest,
    Es10bAuthenticateServerResponse, Es10bCancelRequest, Es10bCancelResponse,
    Es10bChallengeRequest, Es10bChallengeResponse, Es10bLoadBppRequest, Es10bLoadBppResponse,
    Es10bPrepareDownloadRequest, Es10bPrepareDownloadResponse, EsimActionResponse,
    EsimDownloadAcceptedResponse, EsimDownloadCancelResponse, EsimDownloadRequest,
    EsimNotificationFlushResponse, EsimNotificationsResponse, EsimProfile, EuiccInfo,
    MobileDataRequest, ModemBandsState, ModemResetDefaultsResponse, NrModeRequest, NrModeResponse,
    PlmnScanResponse, PlmnSelectRequest, PlmnSelectResponse, RfAutoConfig, RfAutoResponse,
    RfDiagnosticsResponse, RfPresetRequest, RfSweepResponse, SetEsimNicknameRequest,
    SetModemBandsRequest, SetSimSlotRequest, SignalFinderRequest, SignalFinderResponse,
    SimSlotStatus, ToggleRequest, UpdateApnRequest, UssdRequest, UssdResponse,
};

use super::auth::{Authed, AuthedOrLcd};
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route("/api/modem/sim-slot", get(get_sim_slot).put(put_sim_slot))
        .route("/api/modem/nr-mode", put(put_nr_mode))
        .route("/api/modem/airplane", put(put_airplane))
        .route("/api/modem/bands", get(get_bands).put(put_bands))
        .route("/api/modem/bands/reset", post(post_bands_reset))
        .route(
            "/api/modem/cell-lock",
            get(get_cell_lock)
                .put(put_cell_lock)
                .delete(delete_cell_lock),
        )
        .route("/api/modem/plmn-scan", post(post_plmn_scan))
        .route("/api/modem/plmn-select", post(post_plmn_select))
        .route("/api/modem/ussd", post(post_ussd))
        .route("/api/modem/apns", get(get_apns).put(put_apns))
        .route("/api/modem/apns/{id}", delete(delete_apn))
        .route("/api/modem/data", put(put_mobile_data))
        .route("/api/modem/reset", post(post_modem_reset))
        .route("/api/modem/reset-defaults", post(post_modem_reset_defaults))
        .route("/api/modem/at", post(post_modem_at))
        .route("/api/modem/rf-diagnostics", get(get_rf_diagnostics))
        .route("/api/modem/rf-auto", get(get_rf_auto).put(put_rf_auto))
        .route("/api/modem/rf-auto/preset", post(post_rf_auto_preset))
        .route("/api/modem/rf-auto/sweep", post(post_rf_auto_sweep))
        .route("/api/modem/rf-auto/map", delete(delete_rf_auto_map))
        .route("/api/modem/signal-finder", post(post_signal_finder))
        .route("/api/esim/euicc", get(get_euicc))
        .route("/api/esim/profiles/{iccid}/enable", post(post_esim_enable))
        .route(
            "/api/esim/profiles/{iccid}/disable",
            post(post_esim_disable),
        )
        .route(
            "/api/esim/profiles/{iccid}",
            delete(delete_esim_profile).patch(patch_esim_profile),
        )
        .route("/api/esim/download", post(post_esim_download))
        .route("/api/esim/download/cancel", post(post_esim_download_cancel))
        .route("/api/esim/notifications", get(get_esim_notifications))
        .route(
            "/api/esim/notifications/flush",
            post(post_esim_notifications_flush),
        )
        .route("/api/esim/es10b/challenge", post(post_es10b_challenge))
        .route(
            "/api/esim/es10b/authenticate-server",
            post(post_es10b_authenticate_server),
        )
        .route(
            "/api/esim/es10b/prepare-download",
            post(post_es10b_prepare_download),
        )
        .route("/api/esim/es10b/load-bpp", post(post_es10b_load_bpp))
        .route("/api/esim/es10b/cancel", post(post_es10b_cancel))
}

fn validate_iccid(iccid: &str) -> AppResult<&str> {
    let trimmed = iccid.trim();
    if !(18..=22).contains(&trimmed.len()) {
        return Err(AppError::bad_request("iccid must be 18..=22 characters"));
    }
    Ok(trimmed)
}

pub(crate) fn extract_idempotency_key(
    headers: &HeaderMap,
    name: &str,
    required: bool,
) -> AppResult<Option<String>> {
    match headers.get(name) {
        None => {
            if required {
                Err(AppError::bad_request(format!("missing {name} header")))
            } else {
                Ok(None)
            }
        }
        Some(raw) => {
            let s = raw
                .to_str()
                .map_err(|_| AppError::bad_request(format!("invalid {name} header")))?
                .trim();
            if !(8..=128).contains(&s.len()) {
                return Err(AppError::bad_request(format!(
                    "{name} must be 8..=128 characters"
                )));
            }
            Ok(Some(s.to_string()))
        }
    }
}

pub async fn get_sim_slot(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<SimSlotStatus>> {
    Ok(Json(ctx.app.modem.get_sim_slot().await?))
}

pub async fn put_sim_slot(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<SetSimSlotRequest>,
) -> AppResult<Json<SimSlotStatus>> {
    if req.slot > 1 {
        return Err(AppError::bad_request("slot must be 0 or 1"));
    }
    let status = ctx.app.modem.set_sim_slot(req.slot).await?;
    ctx.app.esim.invalidate_hardware_cache();
    Ok(Json(status))
}

pub async fn put_nr_mode(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<NrModeRequest>,
) -> AppResult<Json<NrModeResponse>> {
    Ok(Json(ctx.app.modem.set_nr_mode(req).await?))
}

pub async fn put_airplane(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<ToggleRequest>,
) -> AppResult<Json<AirplaneModeResponse>> {
    Ok(Json(ctx.app.modem.set_airplane(req.enabled).await?))
}

pub async fn get_bands(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ModemBandsState>> {
    Ok(Json(ctx.app.modem.get_bands().await?))
}

pub async fn put_bands(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<SetModemBandsRequest>,
) -> AppResult<Json<ModemBandsState>> {
    if req.lte_bands.contains(&0) || req.nr_bands.contains(&0) {
        return Err(AppError::bad_request("band numbers must be >= 1"));
    }
    Ok(Json(ctx.app.modem.set_bands(req).await?))
}

pub async fn post_bands_reset(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ModemBandsState>> {
    Ok(Json(ctx.app.modem.reset_bands().await?))
}

pub async fn get_cell_lock(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<CellLockState>> {
    Ok(Json(ctx.app.modem.get_cell_lock().await?))
}

pub async fn put_cell_lock(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<CellLockRequest>,
) -> AppResult<Json<CellLockState>> {
    if req.lock_mode != 0 && req.lock_mode != 3 {
        return Err(AppError::bad_request("invalid lock_mode"));
    }
    if req.lock_mode == 3 && !req.pci.is_some_and(|p| p <= 1007) {
        return Err(AppError::bad_request(
            "lock_mode 3 requires pci in 0..=1007",
        ));
    }
    if req.pci.is_some_and(|p| p > 1007) {
        return Err(AppError::bad_request("pci must be in 0..=1007"));
    }
    Ok(Json(ctx.app.modem.set_cell_lock(req).await?))
}

pub async fn delete_cell_lock(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<CellLockState>> {
    Ok(Json(ctx.app.modem.clear_cell_lock().await?))
}

pub async fn post_plmn_scan(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<PlmnScanResponse>> {
    Ok(Json(ctx.app.modem.plmn_scan().await?))
}

pub async fn post_plmn_select(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<PlmnSelectRequest>,
) -> AppResult<Json<PlmnSelectResponse>> {
    Ok(Json(ctx.app.modem.select_plmn(req).await?))
}

pub async fn post_ussd(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<UssdRequest>,
) -> AppResult<Json<UssdResponse>> {
    if req.code.is_empty() || req.code.len() > 64 {
        return Err(AppError::bad_request("ussd code must be 1..=64 chars"));
    }
    Ok(Json(ctx.app.modem.send_ussd(req).await?))
}

pub async fn get_apns(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ApnListResponse>> {
    Ok(Json(ctx.app.modem.get_apns().await?))
}

pub async fn put_apns(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<UpdateApnRequest>,
) -> AppResult<Json<ApnListResponse>> {
    if req.name.is_empty() || req.apn.is_empty() {
        return Err(AppError::bad_request("apn name and apn must be non-empty"));
    }
    Ok(Json(ctx.app.modem.update_apn(req).await?))
}

pub async fn delete_apn(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(id): Path<i64>,
) -> AppResult<Json<ApnListResponse>> {
    Ok(Json(ctx.app.modem.delete_apn(id).await?))
}

pub async fn put_mobile_data(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<MobileDataRequest>,
) -> AppResult<Json<MobileDataRequest>> {
    Ok(Json(ctx.app.modem.set_mobile_data(req).await?))
}

pub async fn post_modem_reset(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<(StatusCode, Json<ActionAcceptedResponse>)> {
    let resp = ctx.app.modem.reset_modem().await?;
    ctx.app.esim.invalidate_hardware_cache();
    Ok((StatusCode::ACCEPTED, Json(resp)))
}

pub async fn post_modem_reset_defaults(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ModemResetDefaultsResponse>> {
    Ok(Json(ctx.app.modem.reset_radio_defaults().await?))
}

pub async fn post_modem_at(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<AtCommandRequest>,
) -> AppResult<Json<AtCommandResponse>> {
    if req.command.len() < 2 || req.command.len() > 8190 {
        return Err(AppError::bad_request("command must be 2..=8190 chars"));
    }
    Ok(Json(ctx.app.modem.exec_at(req).await?))
}

pub async fn get_rf_diagnostics(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<RfDiagnosticsResponse>> {
    Ok(Json(ctx.app.modem.rf_diagnostics().await))
}

pub async fn get_rf_auto(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<RfAutoResponse>> {
    Ok(Json(ctx.app.modem.rf_auto().response()))
}

pub async fn put_rf_auto(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<RfAutoConfig>,
) -> AppResult<Json<RfAutoResponse>> {
    let clean = ctx.app.modem.rf_auto().set_config(req);
    let clean_for_save = clean.clone();
    ctx.app
        .config_store
        .update(|cfg| {
            cfg.rf_auto = clean_for_save;
        })
        .await?;
    Ok(Json(ctx.app.modem.rf_auto().response()))
}

pub async fn post_rf_auto_preset(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
    Json(req): Json<RfPresetRequest>,
) -> AppResult<Json<RfAutoResponse>> {
    let resp = ctx
        .app
        .modem
        .rf_auto()
        .apply_preset(&ctx.app.modem, req.preset, ArbitratorOwner::Manual)
        .await?;
    let mode = resp.config.mode;
    ctx.app
        .config_store
        .update(|cfg| {
            cfg.rf_auto.mode = mode;
        })
        .await?;
    Ok(Json(resp))
}

pub async fn post_rf_auto_sweep(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<RfSweepResponse>> {
    Ok(Json(
        ctx.app
            .modem
            .rf_auto()
            .run_sweep(&ctx.app.modem, true)
            .await?,
    ))
}

pub async fn delete_rf_auto_map(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<RfAutoResponse>> {
    Ok(Json(ctx.app.modem.rf_auto().clear_map()?))
}

pub async fn post_signal_finder(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
    Json(req): Json<SignalFinderRequest>,
) -> AppResult<Json<SignalFinderResponse>> {
    if let Some(d) = req.duration_s {
        if !(5..=120).contains(&d) {
            return Err(AppError::bad_request(
                "duration_s must be between 5 and 120 seconds",
            ));
        }
    }
    Ok(Json(ctx.app.modem.rf_auto().set_signal_finder(req)))
}

pub async fn get_euicc(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<EuiccInfo>> {
    Ok(Json(ctx.app.esim.get_euicc().await?))
}

pub async fn post_esim_enable(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(iccid): Path<String>,
) -> AppResult<Json<EsimActionResponse>> {
    let iccid = validate_iccid(&iccid)?;
    let resp = ctx.app.esim.enable_profile(iccid).await?;
    ctx.app.modem.invalidate_sim_caches();
    Ok(Json(resp))
}

pub async fn post_esim_disable(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(iccid): Path<String>,
) -> AppResult<Json<EsimActionResponse>> {
    let iccid = validate_iccid(&iccid)?;
    let resp = ctx.app.esim.disable_profile(iccid).await?;
    ctx.app.modem.invalidate_sim_caches();
    Ok(Json(resp))
}

pub async fn delete_esim_profile(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    headers: HeaderMap,
    Path(iccid): Path<String>,
) -> AppResult<Json<EsimActionResponse>> {
    let iccid = validate_iccid(&iccid)?;
    let idem = extract_idempotency_key(&headers, "Idempotency-Key", false)?;
    Ok(Json(
        ctx.app.esim.delete_profile(iccid, idem.as_deref()).await?,
    ))
}

pub async fn patch_esim_profile(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Path(iccid): Path<String>,
    Json(req): Json<SetEsimNicknameRequest>,
) -> AppResult<Json<EsimProfile>> {
    let iccid = validate_iccid(&iccid)?;
    if req.nickname.len() > 64 {
        return Err(AppError::bad_request("nickname max length is 64"));
    }
    Ok(Json(ctx.app.esim.set_nickname(iccid, &req.nickname).await?))
}

pub async fn post_esim_download(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    headers: HeaderMap,
    Json(req): Json<EsimDownloadRequest>,
) -> AppResult<(StatusCode, Json<EsimDownloadAcceptedResponse>)> {
    let idem = extract_idempotency_key(&headers, "Idempotency-Key", true)?
        .ok_or_else(|| AppError::bad_request("missing Idempotency-Key header"))?;
    if req.activation_code.trim().len() < 6 {
        return Err(AppError::bad_request("activation_code too short"));
    }
    let resp = ctx.app.esim.download_profile(req, &idem).await?;
    Ok((StatusCode::ACCEPTED, Json(resp)))
}

pub async fn post_esim_download_cancel(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<EsimDownloadCancelResponse>> {
    Ok(Json(ctx.app.esim.cancel_direct_download().await?))
}

pub async fn get_esim_notifications(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<EsimNotificationsResponse>> {
    Ok(Json(ctx.app.esim.list_notifications().await?))
}

pub async fn post_esim_notifications_flush(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<EsimNotificationFlushResponse>> {
    Ok(Json(ctx.app.esim.flush_notifications().await?))
}

pub async fn post_es10b_challenge(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    req: Option<Json<Es10bChallengeRequest>>,
) -> AppResult<Json<Es10bChallengeResponse>> {
    let body = req.map(|j| j.0).unwrap_or_default();
    Ok(Json(ctx.app.esim.es10b_challenge(body).await?))
}

pub async fn post_es10b_authenticate_server(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<Es10bAuthenticateServerRequest>,
) -> AppResult<Json<Es10bAuthenticateServerResponse>> {
    Ok(Json(ctx.app.esim.es10b_authenticate_server(req).await?))
}

pub async fn post_es10b_prepare_download(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<Es10bPrepareDownloadRequest>,
) -> AppResult<Json<Es10bPrepareDownloadResponse>> {
    Ok(Json(ctx.app.esim.es10b_prepare_download(req).await?))
}

pub async fn post_es10b_load_bpp(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<Es10bLoadBppRequest>,
) -> AppResult<Json<Es10bLoadBppResponse>> {
    Ok(Json(ctx.app.esim.es10b_load_bpp(req).await?))
}

pub async fn post_es10b_cancel(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<Es10bCancelRequest>,
) -> AppResult<Json<Es10bCancelResponse>> {
    Ok(Json(ctx.app.esim.es10b_cancel(req).await?))
}
