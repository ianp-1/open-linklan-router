use std::path::PathBuf;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use super::state::{ControlState, WanControlResponse};
use crate::rild::RildState;
use crate::shims::{
    apply_ap_channel, sync_softap_status_map, sync_wan_network_state, write_dnsmasq_leases_atomic,
    write_softap_xml_atomic, SoftApClient, SCORE_WIFI_DEFAULT,
};
use crate::sysfs::FakeSysfs;
use crate::SimError;

pub fn build_router(state: ControlState) -> Router {
    Router::new()
        .route("/_sim/health", get(get_health))
        .route("/_sim/state", get(get_state))
        .route("/_sim/wan", get(get_wan).post(post_wan))
        .route("/_sim/scenario", post(post_scenario))
        .route("/_sim/reset", post(post_reset))
        .route(
            "/_sim/speedtest",
            get(get_sim_speedtest).post(post_sim_speedtest),
        )
        .with_state(state)
}

#[derive(Debug, Serialize)]
struct OkResponse {
    ok: bool,
}

#[derive(Debug, Serialize)]
struct ActionResponse {
    ok: bool,
    action: String,
}

#[derive(Debug, Deserialize)]
struct ScenarioRequest {
    action: String,
    #[serde(default)]
    rsrp: Option<f64>,
    #[serde(default)]
    sinr: Option<f64>,
    #[serde(default)]
    rat: Option<String>,
    #[serde(default)]
    temp_millic: Option<i64>,
    #[serde(default)]
    zones: Option<Vec<String>>,
    #[serde(default)]
    mac: Option<String>,
    #[serde(default)]
    ip: Option<String>,
    #[serde(default)]
    hostname: Option<String>,
    #[serde(default)]
    signal_dbm: Option<i32>,
    #[serde(default, alias = "address")]
    sender: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    agent_url: Option<String>,
    #[serde(default)]
    stub_token: Option<String>,
    #[serde(default)]
    data_dir: Option<PathBuf>,
    #[serde(default)]
    slot: Option<u8>,
    #[serde(default)]
    subscription_id: Option<i32>,
}

struct HttpErr(StatusCode, String);

impl From<SimError> for HttpErr {
    fn from(err: SimError) -> Self {
        let code = match err {
            SimError::InvalidArg(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self(code, err.to_string())
    }
}

impl IntoResponse for HttpErr {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(serde_json::json!({ "ok": false, "error": self.1 })),
        )
            .into_response()
    }
}

async fn get_health() -> impl IntoResponse {
    Json(OkResponse { ok: true })
}

#[derive(Debug, Default, Deserialize)]
struct SimSpeedtestQuery {
    ping: Option<u8>,
    bytes: Option<usize>,
}

async fn get_sim_speedtest(Query(q): Query<SimSpeedtestQuery>) -> impl IntoResponse {
    if q.ping.is_some() {
        return Bytes::from_static(b"ok");
    }
    let size = q.bytes.unwrap_or(512 * 1024).min(2 * 1024 * 1024);
    Bytes::from(vec![0x5Au8; size])
}

async fn post_sim_speedtest(_body: Bytes) -> impl IntoResponse {
    Json(OkResponse { ok: true })
}

async fn get_state(
    State(state): State<ControlState>,
) -> std::result::Result<Json<super::state::SimStateResponse>, HttpErr> {
    let snap = tokio::task::spawn_blocking(move || state.snapshot())
        .await
        .map_err(|e| HttpErr(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(snap))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WanPatchRequest {
    cellular_inet_ok: Option<bool>,
    wifi_enabled: Option<bool>,
    wifi_inet_ok: Option<bool>,
    wifi_captive: Option<bool>,
    wifi_score: Option<u8>,
    eth_plugged: Option<bool>,
    eth_carrier: Option<bool>,
    eth_role: Option<String>,
    eth_speed_mbps: Option<u32>,
    eth_duplex: Option<String>,
    eth_inet_ok: Option<bool>,
    eth_captive: Option<bool>,
    usb_role: Option<String>,
    rndis_up: Option<bool>,
    ap_channel: Option<u16>,
    tether_eth_enabled: Option<bool>,
}

async fn get_wan(
    State(state): State<ControlState>,
) -> std::result::Result<Json<WanControlResponse>, HttpErr> {
    let resp = tokio::task::spawn_blocking(move || -> crate::Result<WanControlResponse> {
        let ledger = state.sync_shims_from_disk()?;
        Ok(WanControlResponse::from_ledger(&ledger))
    })
    .await
    .map_err(|e| HttpErr(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(resp))
}

async fn post_wan(
    State(state): State<ControlState>,
    Json(req): Json<WanPatchRequest>,
) -> std::result::Result<Json<WanControlResponse>, HttpErr> {
    if let Some(score) = req.wifi_score {
        if score > SCORE_WIFI_DEFAULT {
            return Err(HttpErr(
                StatusCode::BAD_REQUEST,
                format!("wifi_score must be 0..={SCORE_WIFI_DEFAULT}"),
            ));
        }
    }
    if let Some(ref role) = req.eth_role {
        if !matches!(role.as_str(), "wan" | "lan_tether") {
            return Err(HttpErr(
                StatusCode::BAD_REQUEST,
                format!("invalid eth_role: {role}"),
            ));
        }
        if let Some(tether) = req.tether_eth_enabled {
            if (role == "lan_tether") != tether {
                return Err(HttpErr(
                    StatusCode::BAD_REQUEST,
                    "eth_role conflicts with tether_eth_enabled".to_string(),
                ));
            }
        }
    }
    if let Some(ref usb) = req.usb_role {
        if !matches!(usb.as_str(), "ufp" | "dfp" | "none") {
            return Err(HttpErr(
                StatusCode::BAD_REQUEST,
                format!("invalid usb_role: {usb}"),
            ));
        }
    }
    if let Some(ch) = req.ap_channel {
        if !(1..=165).contains(&ch) {
            return Err(HttpErr(
                StatusCode::BAD_REQUEST,
                format!("invalid ap_channel: {ch}"),
            ));
        }
    }
    if let Some(ref dup) = req.eth_duplex {
        if !matches!(dup.as_str(), "full" | "half") {
            return Err(HttpErr(
                StatusCode::BAD_REQUEST,
                format!("invalid eth_duplex: {dup}"),
            ));
        }
    }

    let resp = tokio::task::spawn_blocking(
        move || -> std::result::Result<WanControlResponse, HttpErr> {
            let softap_xml = state.softap_xml.clone();
            let sysfs_root = state.sysfs_root.clone();
            let ledger = state.mutate_shims(|ledger| {
                let mut softap_dirty = false;
                let w = &mut ledger.current.wan;
                if let Some(v) = req.cellular_inet_ok {
                    w.cellular_inet_ok = v;
                }
                if let Some(v) = req.wifi_enabled {
                    w.set_wifi_enabled(v);
                }
                if let Some(v) = req.wifi_inet_ok {
                    w.wifi_inet_ok = v;
                }
                if let Some(v) = req.wifi_captive {
                    w.wifi_captive = v;
                }
                if let Some(v) = req.wifi_score {
                    w.wifi_score = v;
                }
                if let Some(v) = req.eth_plugged {
                    w.eth_plugged = v;
                    if req.eth_carrier.is_none() {
                        w.eth_carrier = v;
                    }
                }
                if let Some(v) = req.eth_carrier {
                    w.eth_carrier = v;
                }
                if let Some(ref role) = req.eth_role {
                    w.eth_role = role.clone();
                    if req.tether_eth_enabled.is_none() {
                        w.tether_eth_enabled = role == "lan_tether";
                    }
                }
                if let Some(v) = req.tether_eth_enabled {
                    w.tether_eth_enabled = v;
                    if req.eth_role.is_none() {
                        w.eth_role = if v { "lan_tether" } else { "wan" }.to_string();
                    }
                }
                if let Some(v) = req.eth_speed_mbps {
                    w.eth_speed_mbps = v;
                }
                if let Some(ref dup) = req.eth_duplex {
                    w.eth_duplex = dup.clone();
                }
                if let Some(v) = req.eth_inet_ok {
                    w.eth_inet_ok = v;
                }
                if let Some(v) = req.eth_captive {
                    w.eth_captive = v;
                }
                if let Some(ref usb) = req.usb_role {
                    w.usb_role = usb.clone();
                }
                if let Some(v) = req.rndis_up {
                    w.rndis_up = v;
                }
                if let Some(ch) = req.ap_channel {
                    apply_ap_channel(ledger, ch);
                    softap_dirty = true;
                }
                sync_wan_network_state(ledger);
                if softap_dirty {
                    write_softap_xml_atomic(&softap_xml, &ledger.current.softap)?;
                }
                Ok(())
            })?;
            let _g = lock_sysfs(&state)?;
            FakeSysfs::sync_wan_minimal(
                &sysfs_root,
                &ledger.current.wan,
                ledger.current.softap.enabled,
            )?;
            Ok(WanControlResponse::from_ledger(&ledger))
        },
    )
    .await
    .map_err(|e| HttpErr(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(resp))
}

async fn post_reset(
    State(state): State<ControlState>,
) -> std::result::Result<Json<OkResponse>, HttpErr> {
    tokio::task::spawn_blocking(move || state.reset_all())
        .await
        .map_err(|e| HttpErr(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(OkResponse { ok: true }))
}

async fn post_scenario(
    State(state): State<ControlState>,
    Json(req): Json<ScenarioRequest>,
) -> std::result::Result<Json<ActionResponse>, HttpErr> {
    let action = req.action.clone();
    match action.as_str() {
        "signal_loss" => lock_rild(&state)?.signal.connected = false,
        "signal_restore" => {
            let mut r = lock_rild(&state)?;
            r.signal.connected = true;
            if r.cfun == 0 {
                r.cfun = 1;
            }
            if req.rsrp.is_some() || req.sinr.is_some() || req.rat.is_some() {
                if let Some(rsrp) = req.rsrp {
                    r.signal.rsrp = rsrp;
                }
                if let Some(sinr) = req.sinr {
                    r.signal.sinr = sinr;
                }
                if let Some(rat) = req.rat {
                    r.signal.rat = rat;
                }
                r.signal.customized = true;
            } else {
                r.signal = Default::default();
            }
        }
        "thermal_spike" => {
            let temp = req.temp_millic.unwrap_or(84_000);
            let zones = req
                .zones
                .unwrap_or_else(|| vec!["mtktsbtsnrpa".into(), "mtktspa".into()]);
            let _g = lock_sysfs(&state)?;
            FakeSysfs::set_thermal_zones(&state.sysfs_root, &state.fixtures, &zones, temp)?;
        }
        "thermal_normal" => {
            let _g = lock_sysfs(&state)?;
            FakeSysfs::restore_thermals(&state.sysfs_root, &state.fixtures)?;
        }
        "client_join" => {
            let mac = required_field(req.mac, "client_join requires mac")?.to_ascii_lowercase();
            let ip = required_field(req.ip, "client_join requires ip")?;
            let hostname = req.hostname.or_else(|| Some("SimClient".into()));
            let signal_dbm = req.signal_dbm.unwrap_or(-52);
            update_clients(&state, |clients| {
                clients.retain(|c| !c.mac.eq_ignore_ascii_case(&mac));
                clients.push(SoftApClient {
                    mac,
                    ip,
                    hostname,
                    signal_dbm,
                    rx_bytes: 65_536,
                    tx_bytes: 16_384,
                });
            })?;
        }
        "client_leave" => {
            let mac = required_field(req.mac, "client_leave requires mac")?.to_ascii_lowercase();
            update_clients(&state, |clients| {
                clients.retain(|c| !c.mac.eq_ignore_ascii_case(&mac));
            })?;
        }
        "sms_inject" => handle_sms_inject(&state, &req).await?,
        other => {
            return Err(HttpErr(
                StatusCode::BAD_REQUEST,
                format!("unknown scenario action: {other}"),
            ));
        }
    }
    Ok(Json(ActionResponse { ok: true, action }))
}

fn required_field(val: Option<String>, msg: &str) -> std::result::Result<String, HttpErr> {
    val.map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| HttpErr(StatusCode::BAD_REQUEST, msg.into()))
}

fn update_clients(
    state: &ControlState,
    mutate: impl FnOnce(&mut Vec<SoftApClient>),
) -> std::result::Result<(), HttpErr> {
    let leases_path = state.dnsmasq_leases.clone();
    state.mutate_shims(|ledger| {
        mutate(&mut ledger.current.softap_clients);
        sync_softap_status_map(
            &ledger.current.softap,
            &mut ledger.softap_status,
            ledger.current.softap_clients.len(),
        );
        write_dnsmasq_leases_atomic(&leases_path, &ledger.current.softap_clients)
    })?;
    Ok(())
}

async fn handle_sms_inject(
    state: &ControlState,
    req: &ScenarioRequest,
) -> std::result::Result<(), HttpErr> {
    let sender = req
        .sender
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| HttpErr(StatusCode::BAD_REQUEST, "sms_inject requires sender".into()))?;
    let body = req
        .body
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| HttpErr(StatusCode::BAD_REQUEST, "sms_inject requires body".into()))?;
    let agent_url = req
        .agent_url
        .as_deref()
        .or(state.default_agent_url.as_deref())
        .unwrap_or(super::DEFAULT_AGENT_URL)
        .trim_end_matches('/');
    let token = if let Some(tok) = req
        .stub_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        tok.to_string()
    } else {
        let mut loaded = None;
        let mut last_err = String::from("sms_inject requires stub_token or data_dir");
        for dir in [req.data_dir.as_deref(), state.default_data_dir.as_deref()]
            .into_iter()
            .flatten()
        {
            let tok_path = dir.join("stub.token");
            match std::fs::read_to_string(&tok_path) {
                Ok(raw) if !raw.trim().is_empty() => {
                    loaded = Some(raw.trim().to_string());
                    break;
                }
                Ok(_) => last_err = format!("{} is empty", tok_path.display()),
                Err(e) => last_err = format!("failed to read {}: {e}", tok_path.display()),
            }
        }
        loaded.ok_or(HttpErr(StatusCode::BAD_REQUEST, last_err))?
    };
    let payload = serde_json::json!({
        "address": sender,
        "body": body,
        "slot": req.slot.unwrap_or(1),
        "subscription_id": req.subscription_id.unwrap_or(5),
        "is_flash": false,
        "segments": 1,
        "encoding": if body.is_ascii() { "gsm7" } else { "ucs2" },
    });
    let url = format!("{agent_url}/_internal/boot-stub/sms");
    let resp = state
        .http
        .post(&url)
        .bearer_auth(token)
        .json(&payload)
        .send()
        .await
        .map_err(|e| HttpErr(StatusCode::BAD_GATEWAY, format!("sms POST {url}: {e}")))?;
    if !resp.status().is_success() {
        let code = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(HttpErr(
            StatusCode::BAD_GATEWAY,
            format!("sms POST {url} returned {code}: {text}"),
        ));
    }
    Ok(())
}

fn lock_rild(
    state: &ControlState,
) -> std::result::Result<std::sync::MutexGuard<'_, RildState>, HttpErr> {
    state
        .rild
        .lock()
        .map_err(|e| HttpErr(StatusCode::INTERNAL_SERVER_ERROR, format!("rild lock: {e}")))
}

fn lock_sysfs(state: &ControlState) -> std::result::Result<std::sync::MutexGuard<'_, ()>, HttpErr> {
    state.sysfs_lock.lock().map_err(|e| {
        HttpErr(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("sysfs lock: {e}"),
        )
    })
}
