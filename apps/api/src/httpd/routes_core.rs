use std::fs;
use std::path::Path;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_NONE_MATCH, VARY,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::clock::{boottime_secs, now_rfc3339};
use crate::error::{AppError, AppResult};
use crate::modem::ModemTelemetrySnapshot;
use crate::net::wan::RouterWanFields;
use crate::plugins::PluginState;
use crate::redact::LogRedactor;
use crate::types::{
    BootstrapSnapshot, ClientsResponse, CooldownStage, DiagnosticsBundle, HealthRuntimeState,
    HealthStatus, PowerChargingStatus, PowerProfile, RfAutoState, RouterStatus, SignalQuality,
    StockLcdMode, TelemetryHistory,
};

use super::auth::{Authed, AuthedOrLcd, StubLoopback};
use super::http_cache::{accepts_gzip, etag_matches};
use super::HttpContext;

async fn resolve_local_iface_ips(ctx: &HttpContext) -> (String, String) {
    let (lan, usb) = ctx.app.net.clients.local_iface_ips().await;
    (lan.to_string(), usb.to_string())
}

const BOOTSTRAP_CAPABILITIES: &[&str] = &[
    "multi_wan",
    "plugins",
    "vpn_wireguard",
    "vpn_tailscale",
    "dns_coordinator",
    "net_diagnostics",
    "boot_stub_callback_ipc",
    "rf_auto",
    "signal_finder",
    "dataplane_tuner",
    "wifi_acs",
    "adblock",
    "desk_battery_care",
    "power_hardware_telemetry",
    "thermal_governor",
    "auto_sim",
    "config_profiles",
    "router_alerts",
    "telemetry_history",
    "speedtest",
];

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route("/api/health", get(get_health))
        .route("/api/diagnostics/bundle", get(get_diagnostics_bundle))
        .route("/api/bootstrap", get(get_bootstrap))
        .route("/api/status", get(get_status))
        .route("/api/telemetry/history", get(get_telemetry_history))
        .route("/_internal/boot-stub/sms", post(post_boot_stub_sms))
        .route(
            "/_internal/boot-stub/delivery",
            post(post_boot_stub_delivery),
        )
        .route("/_internal/boot-stub/reply", post(post_boot_stub_reply))
}

pub async fn get_health(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<HealthStatus>> {
    Ok(Json(build_health(&ctx).await?))
}

pub async fn build_health(ctx: &HttpContext) -> AppResult<HealthStatus> {
    let data_dir = ctx.app.args.data_dir.clone();
    let (rss_bytes, fd_count, last_panic_summary) =
        tokio::task::spawn_blocking(move || read_proc_and_panic(&data_dir))
            .await
            .map_err(|e| AppError::internal(format!("health proc read failed: {e}")))?;

    let (active_slot, version, build_seq, trial_active, trial_seconds_remaining, last_rollback) =
        ctx.app.updater.health_slot_info().await;
    let modem = ctx.app.modem.snapshot().await;
    let uptime_s = boottime_secs().saturating_sub(ctx.start_boottime_s);
    let status = if modem.rild_connected {
        HealthRuntimeState::Ok
    } else {
        HealthRuntimeState::Degraded
    };

    Ok(HealthStatus {
        status,
        rss_bytes,
        fd_count,
        uptime_s,
        active_slot,
        version,
        build_seq,
        trial_active,
        trial_seconds_remaining,
        rild_connected: modem.rild_connected,
        last_panic_summary,
        last_rollback_reason: last_rollback,
        timestamp: now_rfc3339(),
    })
}

pub async fn get_diagnostics_bundle(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<DiagnosticsBundle>> {
    let (health, modem, (iptables_diff, ip_rules), debloat_disabled_packages, router_model) = tokio::join!(
        build_health(&ctx),
        ctx.app.modem.snapshot(),
        ctx.app.net.diagnostics_net_state(),
        ctx.app.services.debloat.disabled_packages(),
        async { ctx.app.config.read().await.device_name.clone() },
    );
    let health = health?;
    let recent_logs = ctx
        .app
        .logs
        .snapshot()
        .into_iter()
        .map(|l| LogRedactor::redact(&l))
        .collect();

    Ok(Json(DiagnosticsBundle {
        generated_at: now_rfc3339(),
        router_model,
        firmware_version: health.version.clone(),
        active_slot: health.active_slot.clone(),
        last_panic_summary: health
            .last_panic_summary
            .as_deref()
            .map(LogRedactor::redact),
        last_rollback_reason: health
            .last_rollback_reason
            .as_deref()
            .map(LogRedactor::redact),
        health,
        rild_error_counts: modem.error_counts,
        iptables_diff: iptables_diff
            .into_iter()
            .map(|s| LogRedactor::redact(&s))
            .collect(),
        ip_rules: ip_rules
            .into_iter()
            .map(|s| LogRedactor::redact(&s))
            .collect(),
        debloat_disabled_packages,
        recent_logs,
        redacted: true,
    }))
}

#[allow(clippy::too_many_arguments)]
fn compose_router_status(
    device_name: String,
    version: String,
    active_slot: String,
    stock_lcd_mode: StockLcdMode,
    modem: ModemTelemetrySnapshot,
    charging: &PowerChargingStatus,
    dl_mbps: f64,
    ul_mbps: f64,
    lan_ip: String,
    usb_ip: String,
    tailscale_connected: bool,
    tailscale_ip: Option<String>,
    doh_enabled: bool,
    clients: &ClientsResponse,
    wan: RouterWanFields,
    active_vpn_count: usize,
    active_plugin_count: usize,
    rf_auto_state: RfAutoState,
    thermal_stage: CooldownStage,
    power_profile: PowerProfile,
    agent_port: u16,
) -> RouterStatus {
    RouterStatus {
        device_name,
        version,
        active_slot,
        stock_lcd_mode,
        sim_slot: modem.sim_slot,
        carrier_name: modem.carrier_name,
        network_mode: modem.network_mode,
        ca_summary: modem.ca_summary,
        primary_band: modem.primary_band,
        rsrp: modem.rsrp,
        sinr: modem.sinr,
        rsrq: modem.rsrq,
        rssi: modem.rssi,
        signal_quality: SignalQuality::from_rsrp(modem.rsrp),
        dl_mbps,
        ul_mbps,
        nr_mode: modem.nr_mode,
        airplane_mode: modem.airplane_mode,
        mobile_data_enabled: modem.mobile_data_enabled,
        data_roaming_enabled: modem.data_roaming_enabled,
        lan_ip,
        usb_ip,
        wan_ip: modem.wan_ip,
        tailscale_ip,
        tailscale_connected,
        doh_enabled,
        clients_count: clients.total_count as u64,
        battery_pct: charging.battery_pct,
        charging_state: charging.charging_state,
        enable_sc: charging.enable_sc,
        sc_tuisoc: charging.sc_tuisoc,
        uptime_s: boottime_secs(),
        timestamp: now_rfc3339(),
        active_wan: Some(wan.active_wan),
        wan_failover_active: Some(wan.wan_failover_active),
        captive_portal_active: Some(wan.captive_portal_active),
        ethernet_role: Some(wan.ethernet_role),
        wifi_wan_ssid: wan.wifi_wan_ssid,
        active_vpn_count: Some(u32::try_from(active_vpn_count).unwrap_or(u32::MAX)),
        active_plugin_count: Some(u32::try_from(active_plugin_count).unwrap_or(u32::MAX)),
        rf_score: Some(modem.rf_score),
        ca_bandwidth_mhz: Some(modem.ca_bandwidth_mhz),
        rf_auto_state: Some(rf_auto_state),
        endc_deactivated: Some(modem.endc_deactivated),
        serving_pci: modem.serving_pci,
        serving_arfcn: modem.serving_arfcn,
        serving_rat: modem.serving_rat,
        lte_rsrp: modem.lte_rsrp,
        lte_sinr: modem.lte_sinr,
        nr_rsrp: modem.nr_rsrp,
        nr_sinr: modem.nr_sinr,
        router_watts: charging.router_watts,
        thermal_stage: Some(thermal_stage),
        power_profile: Some(power_profile),
        agent_port: Some(agent_port),
    }
}

pub async fn get_status(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<RouterStatus>> {
    let wan_fields = ctx.app.net.wan.status_fields();
    let (
        modem,
        charging,
        (dl_mbps, ul_mbps),
        (lan_ip, usb_ip),
        (ts_running, ts_ip),
        doh,
        clients,
        stock_lcd_mode,
        (active_slot, version, _, _, _, _),
        device_name,
        tunnels,
    ) = tokio::join!(
        ctx.app.modem.snapshot(),
        ctx.app.sysfs.get_enriched_charging(),
        ctx.app.sysfs.read_net_rates(),
        resolve_local_iface_ips(&ctx),
        ctx.app.net.tailscale.get_summary(),
        ctx.app.net.doh.get_status(),
        ctx.app.net.clients.list_clients(),
        ctx.app.services.stock_lcd_mode(),
        ctx.app.updater.health_slot_info(),
        async { ctx.app.config.read().await.device_name.clone() },
        ctx.app.net.vpn.statuses(),
    );
    let active_vpn_count = tunnels.iter().filter(|t| t.running || t.connected).count();
    let active_plugin_count = ctx
        .app
        .plugins
        .summaries()
        .iter()
        .filter(|p| p.state == PluginState::Running)
        .count();
    let charging = charging?;
    let doh = doh?;
    let clients = clients?;
    let rf_auto_state = ctx.app.modem.rf_auto().status().state;
    let (thermal_stage, power_profile) = ctx.app.services.thermal.status_summary();
    Ok(Json(compose_router_status(
        device_name,
        version,
        active_slot,
        stock_lcd_mode,
        modem,
        &charging,
        dl_mbps,
        ul_mbps,
        lan_ip,
        usb_ip,
        ts_running,
        ts_ip,
        doh.enabled,
        &clients,
        wan_fields,
        active_vpn_count,
        active_plugin_count,
        rf_auto_state,
        thermal_stage,
        power_profile,
        ctx.agent_port,
    )))
}

pub async fn get_bootstrap(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let entry = ctx.bootstrap_cache.get_or_build(&ctx).await?;
    let if_none_match = headers.get(IF_NONE_MATCH).and_then(|v| v.to_str().ok());
    if if_none_match.is_some_and(|raw| etag_matches(raw, &entry.etag)) {
        let mut resp = Response::new(Body::empty());
        *resp.status_mut() = StatusCode::NOT_MODIFIED;
        resp.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        resp.headers_mut()
            .insert(VARY, HeaderValue::from_static("Accept-Encoding"));
        if let Ok(hv) = HeaderValue::from_str(&entry.etag) {
            resp.headers_mut().insert(ETAG, hv);
        }
        return Ok(resp);
    }

    let (body_bytes, is_gzipped) = match (accepts_gzip(&headers), entry.gz_json.as_ref()) {
        (true, Some(gz)) => (gz.clone(), true),
        _ => (entry.raw_json.clone(), false),
    };
    let len = body_bytes.len();
    let mut resp = Response::new(Body::from(body_bytes));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    resp.headers_mut()
        .insert(VARY, HeaderValue::from_static("Accept-Encoding"));
    if let Ok(hv) = HeaderValue::from_str(&entry.etag) {
        resp.headers_mut().insert(ETAG, hv);
    }
    if is_gzipped {
        resp.headers_mut()
            .insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    if let Ok(hv) = HeaderValue::from_str(&len.to_string()) {
        resp.headers_mut().insert(CONTENT_LENGTH, hv);
    }
    Ok(resp)
}

pub(super) async fn build_bootstrap_snapshot(ctx: &HttpContext) -> AppResult<BootstrapSnapshot> {
    let wan_fields = ctx.app.net.wan.status_fields();
    let (
        modem,
        charging,
        thermals,
        (dl_mbps, ul_mbps),
        (lan_ip, usb_ip),
        (ts_running, ts_ip),
        doh,
        clients,
        stock_lcd_mode,
        ota,
        lcd,
        device_name,
        tunnels,
    ) = tokio::join!(
        ctx.app.modem.snapshot(),
        ctx.app.sysfs.get_enriched_charging(),
        ctx.app.sysfs.get_thermals(),
        ctx.app.sysfs.read_net_rates(),
        resolve_local_iface_ips(ctx),
        ctx.app.net.tailscale.get_summary(),
        ctx.app.net.doh.get_status(),
        ctx.app.net.clients.list_clients(),
        ctx.app.services.stock_lcd_mode(),
        ctx.app.updater.get_ota_status(),
        ctx.app.services.lcd.get_settings(),
        async { ctx.app.config.read().await.device_name.clone() },
        ctx.app.net.vpn.statuses(),
    );
    let plugins = ctx.app.plugins.summaries();
    let active_vpn_count = tunnels.iter().filter(|t| t.running || t.connected).count();
    let active_plugin_count = plugins
        .iter()
        .filter(|p| p.state == PluginState::Running)
        .count();
    let charging = charging?;
    let thermals = thermals?;
    let doh = doh?;
    let clients = clients?;
    let ota = ota?;
    let rf_auto_state = ctx.app.modem.rf_auto().status().state;
    let (thermal_stage, power_profile) = ctx.app.services.thermal.status_summary();
    let status = compose_router_status(
        device_name,
        ota.current_version.clone(),
        ota.active_slot.clone(),
        stock_lcd_mode,
        modem,
        &charging,
        dl_mbps,
        ul_mbps,
        lan_ip,
        usb_ip,
        ts_running,
        ts_ip,
        doh.enabled,
        &clients,
        wan_fields,
        active_vpn_count,
        active_plugin_count,
        rf_auto_state,
        thermal_stage,
        power_profile,
        ctx.agent_port,
    );
    Ok(BootstrapSnapshot {
        status,
        history: ctx.app.events.history(),
        clients,
        charging,
        thermals,
        ota,
        lcd: lcd?,
        observability: ctx.app.otel.status(),
        capabilities: Some(
            BOOTSTRAP_CAPABILITIES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        ),
        plugins: Some(plugins),
        tunnels: Some(tunnels),
    })
}

#[derive(Debug, Default, Deserialize)]
pub struct TelemetryHistoryQuery {
    pub window: Option<String>,
}

pub async fn get_telemetry_history(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Query(q): Query<TelemetryHistoryQuery>,
) -> AppResult<Json<TelemetryHistory>> {
    match q.window.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None | Some("live") | Some("2m") => Ok(Json(ctx.app.events.history())),
        Some(win @ ("24h" | "7d")) => ctx
            .app
            .rf_history
            .query_window(win)
            .map(Json)
            .ok_or_else(|| AppError::bad_request("invalid window")),
        Some(_) => Err(AppError::bad_request(
            "window must be one of: live, 24h, 7d",
        )),
    }
}

pub async fn post_boot_stub_sms(
    _auth: StubLoopback,
    State(ctx): State<HttpContext>,
    Json(payload): Json<serde_json::Value>,
) -> AppResult<StatusCode> {
    ctx.app.services.sms.ingest_boot_stub_sms(payload).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn post_boot_stub_delivery(
    _auth: StubLoopback,
    State(ctx): State<HttpContext>,
    Json(payload): Json<serde_json::Value>,
) -> AppResult<StatusCode> {
    ctx.app
        .services
        .sms
        .ingest_boot_stub_delivery(payload)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn post_boot_stub_reply(
    _auth: StubLoopback,
    State(ctx): State<HttpContext>,
    headers: HeaderMap,
    body: String,
) -> AppResult<StatusCode> {
    let req_id = headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::bad_request("missing X-Request-Id header"))?;
    let accepted = ctx
        .app
        .runner
        .callback_hub()
        .is_some_and(|hub| hub.complete(req_id, body));
    if accepted {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::not_found(
            "unknown or expired callback request_id",
        ))
    }
}

fn read_proc_and_panic(data_dir: &Path) -> (u64, u64, Option<String>) {
    let rss_bytes = read_vm_rss_bytes().unwrap_or(0);
    let fd_count = fs::read_dir("/proc/self/fd")
        .map(|rd| rd.count() as u64)
        .unwrap_or(0);
    let last_panic = fs::read_to_string(data_dir.join("state/last_panic.txt"))
        .ok()
        .map(|s| LogRedactor::redact(s.trim()))
        .filter(|s| !s.is_empty());
    (rss_bytes, fd_count, last_panic)
}

fn read_vm_rss_bytes() -> Option<u64> {
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
                return Some(kb.saturating_mul(1024));
            }
        }
    }
    let statm = fs::read_to_string("/proc/self/statm").ok()?;
    let pages = statm.split_whitespace().nth(1)?.parse::<u64>().ok()?;
    Some(pages.saturating_mul(4096))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::process::Output;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;
    use crate::shim_exec::{CommandFuture, CommandRunner};
    use crate::test_support::test_app_state;

    struct IfaceIpRunner {
        calls: AtomicUsize,
        ap0: Option<&'static str>,
        rndis0: Option<&'static str>,
    }

    impl CommandRunner for IfaceIpRunner {
        fn run(&self, _exe: PathBuf, args: Vec<OsString>, _path_env: String) -> CommandFuture {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let iface = args.get(5).map(|s| s.to_string_lossy().into_owned());
            let body = match iface.as_deref() {
                Some("ap0") => self.ap0,
                Some("rndis0") => self.rndis0,
                _ => None,
            };
            Box::pin(async move {
                let code = if body.is_some() { 0 } else { 1 };
                #[cfg(unix)]
                let status = std::os::unix::process::ExitStatusExt::from_raw(code << 8);
                #[cfg(windows)]
                let status = std::os::windows::process::ExitStatusExt::from_raw(code as u32);
                Ok(Output {
                    status,
                    stdout: body.unwrap_or_default().as_bytes().to_vec(),
                    stderr: Vec::new(),
                })
            })
        }
    }

    #[tokio::test]
    async fn resolve_local_iface_ips_reads_live_ip_and_caches_within_ttl() {
        let tmp = tempfile::tempdir().unwrap();
        let runner = Arc::new(IfaceIpRunner {
            calls: AtomicUsize::new(0),
            ap0: Some("14: ap0    inet 10.20.43.1/24 brd 10.20.43.255 scope global ap0\n"),
            rndis0: Some("15: rndis0 inet 10.20.42.1/24 brd 10.20.42.255 scope global rndis0\n"),
        });
        let clients = crate::net::clients::ClientsManager::new(
            crate::shim_exec::BinRunner::new(tmp.path().join("bin")).with_runner(runner.clone()),
            tmp.path().to_path_buf(),
            tmp.path().join("sys"),
            tmp.path().join("ctrl"),
            tmp.path().join("dnsmasq.leases"),
            tmp.path().join("wlan_driver"),
            crate::redact::LogRing::new(),
            false,
        );
        let (lan1, usb1) = clients.local_iface_ips().await;
        assert_eq!(lan1.to_string(), "10.20.43.1");
        assert_eq!(usb1.to_string(), "10.20.42.1");
        assert_eq!(runner.calls.load(Ordering::SeqCst), 2);

        // Second call within TTL hits shared cache without spawning additional `ip` commands.
        let (lan2, usb2) = clients.local_iface_ips().await;
        assert_eq!(lan2.to_string(), "10.20.43.1");
        assert_eq!(usb2.to_string(), "10.20.42.1");
        assert_eq!(runner.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn resolve_local_iface_ips_falls_back_and_filters_invalid_addrs() {
        let tmp = tempfile::tempdir().unwrap();
        let mk_clients = |ap0, rndis0| {
            crate::net::clients::ClientsManager::new(
                crate::shim_exec::BinRunner::new(tmp.path().join("bin")).with_runner(Arc::new(
                    IfaceIpRunner {
                        calls: AtomicUsize::new(0),
                        ap0,
                        rndis0,
                    },
                )),
                tmp.path().to_path_buf(),
                tmp.path().join("sys"),
                tmp.path().join("ctrl"),
                tmp.path().join("dnsmasq.leases"),
                tmp.path().join("wlan_driver"),
                crate::redact::LogRing::new(),
                false,
            )
        };
        assert_eq!(
            mk_clients(Some("14: ap0 inet 10.99.43.1/24 scope global ap0\n"), None)
                .local_iface_ips()
                .await,
            (
                std::net::Ipv4Addr::new(10, 99, 43, 1),
                crate::net::clients::DEFAULT_ROUTER_USB_IP
            )
        );
        assert_eq!(
            mk_clients(
                Some("14: ap0 inet 0.0.0.0/24 scope global ap0\n"),
                Some("15: rndis0 inet 127.0.0.1/8 scope host rndis0\n"),
            )
            .local_iface_ips()
            .await,
            (
                crate::net::clients::DEFAULT_ROUTER_LAN_IP,
                crate::net::clients::DEFAULT_ROUTER_USB_IP
            )
        );
        let (state, _) = test_app_state(tmp.path());
        let ctx = HttpContext::new(state).unwrap();
        assert_eq!(
            resolve_local_iface_ips(&ctx).await,
            (
                crate::net::clients::DEFAULT_ROUTER_LAN_IP.to_string(),
                crate::net::clients::DEFAULT_ROUTER_USB_IP.to_string()
            )
        );
    }
}
