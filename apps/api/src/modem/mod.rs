pub mod at_cmds;
pub mod rf_auto;
pub mod rild;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use linklan_modem::parser::{
    parse_android_bool_setting, parse_cgcontrdp, parse_clmutt_thermal, parse_cops_current,
    parse_e5gopt, parse_ecainfo, parse_ecasw, parse_ecell_full, parse_ecsq_with_rat,
    parse_egmc_endc, parse_elce, parse_ip_addr_show, resolve_active_rat, ActiveRat, CaInfo,
};

use self::rf_auto::score::{compute_rf_score, RfScoreInput};
use crate::clock::now_rfc3339;
use crate::config::write_json_atomic_sync;
use crate::error::{AppError, AppResult};
use crate::shim_exec::BinRunner;
use crate::types::{
    ApnListResponse, ApnProfile, LteAnchorMetrics, ModemThermalThrottle, NeighborCell,
    NrLegMetrics, NrMode, RfDiagnosticsResponse, UpdateApnRequest,
};
pub use at_cmds::ModemService;
pub use linklan_modem::denylist::{is_at_denylisted, is_user_at_denylisted};
pub use linklan_modem::parser::{
    decode_band_mask, parse_cme_error, strip_prefix_ci, EcellSummary, EcsqMetrics, EpbsehMasks,
    PdnAddressContext,
};
pub(crate) use linklan_modem::parser::{select_carrier_name, select_loaded_sim_slot};
pub use rf_auto::RfAutoEngine;
pub use rild::{EsimLockGuard, PriorityLane, RildClient, RildReply};

pub const ATCI_SIM_PROP: &str = "persist.vendor.service.atci.sim";
pub(crate) const DEFAULT_SIM_SLOT: u8 = 1;
pub(crate) const CELLULAR_IFACES: &[&str] = &["ccmni1", "ccmni0"];
pub(crate) const FAST_TIMEOUT: Duration = Duration::from_secs(2);
pub(crate) const USER_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const SCAN_TIMEOUT: Duration = Duration::from_secs(45);
pub(crate) const USSD_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct ModemTelemetrySnapshot {
    pub sim_slot: u8,
    pub carrier_name: String,
    pub network_mode: String,
    pub ca_summary: String,
    pub primary_band: String,
    pub rsrp: f64,
    pub sinr: f64,
    pub rsrq: f64,
    pub rssi: f64,
    pub nr_mode: NrMode,
    pub airplane_mode: bool,
    pub mobile_data_enabled: bool,
    pub data_roaming_enabled: bool,
    pub wan_ip: Option<String>,
    pub rild_connected: bool,
    pub error_counts: BTreeMap<String, u64>,
    pub serving_pci: Option<u32>,
    pub serving_arfcn: Option<u32>,
    pub lte_anchor: Option<LteAnchorMetrics>,
    pub nr_leg: Option<NrLegMetrics>,
    pub ca_bandwidth_mhz: f64,
    pub ca_active: bool,
    pub ca_carriers_mhz: Vec<f64>,
    pub ca_switch_enabled: Option<bool>,
    pub lce_kbps: Option<u32>,
    pub nr_restricted: bool,
    pub endc_deactivated: bool,
    pub rf_score: u8,
    pub thermal_throttle: ModemThermalThrottle,
    pub cells: Vec<NeighborCell>,
    /// Internal-only tower identity fields (NEVER exposed or logged raw; hashed via SHA-256).
    pub(crate) serving_tac: Option<String>,
    pub(crate) serving_cid: Option<String>,
    pub(crate) serving_plmn: Option<String>,
    pub serving_rat: Option<u8>,
    pub lte_rsrp: Option<i32>,
    pub lte_sinr: Option<i32>,
    pub nr_rsrp: Option<i32>,
    pub nr_sinr: Option<i32>,
}

impl Default for ModemTelemetrySnapshot {
    fn default() -> Self {
        Self {
            sim_slot: DEFAULT_SIM_SLOT,
            carrier_name: String::new(),
            network_mode: "Unknown".into(),
            ca_summary: String::new(),
            primary_band: String::new(),
            rsrp: -120.0,
            sinr: 0.0,
            rsrq: 0.0,
            rssi: -120.0,
            nr_mode: NrMode::SaNsa,
            airplane_mode: false,
            mobile_data_enabled: true,
            data_roaming_enabled: false,
            wan_ip: None,
            rild_connected: false,
            error_counts: BTreeMap::new(),
            serving_pci: None,
            serving_arfcn: None,
            lte_anchor: None,
            nr_leg: None,
            ca_bandwidth_mhz: 0.0,
            ca_active: false,
            ca_carriers_mhz: Vec::new(),
            ca_switch_enabled: None,
            lce_kbps: None,
            nr_restricted: false,
            endc_deactivated: false,
            rf_score: 0,
            thermal_throttle: ModemThermalThrottle::default(),
            cells: Vec::new(),
            serving_tac: None,
            serving_cid: None,
            serving_plmn: None,
            serving_rat: None,
            lte_rsrp: None,
            lte_sinr: None,
            nr_rsrp: None,
            nr_sinr: None,
        }
    }
}

impl ModemTelemetrySnapshot {
    pub(crate) fn update_nr_restricted(&mut self) {
        self.nr_restricted = self.nr_mode == NrMode::LteOnly
            || self.endc_deactivated
            || self.thermal_throttle.scg_off;
    }

    pub(crate) fn apply_ca_info(&mut self, ca: CaInfo) {
        self.ca_bandwidth_mhz = ca.total_bandwidth_mhz;
        self.ca_active = ca.ca_active;
        self.ca_carriers_mhz = ca.carriers_mhz;
    }

    pub(crate) fn refresh_rf_score(&mut self, rtt_ms: Option<u32>, rild: &RildClient) {
        self.rf_score = compute_rf_score(RfScoreInput {
            network_mode: &self.network_mode,
            rsrp: self.rsrp,
            rsrq: self.rsrq,
            sinr: self.sinr,
            ca_bandwidth_mhz: self.ca_bandwidth_mhz,
            ca_summary: &self.ca_summary,
            rtt_ms,
            lte_anchor: self.lte_anchor.as_ref(),
            nr_leg: self.nr_leg.as_ref(),
        });
        self.rild_connected = rild.is_connected();
        self.error_counts = rild.error_counts();
    }
}

pub(crate) fn read_clmutt_thermal_sync(dir: &Path) -> ModemThermalThrottle {
    let read_opt = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    parse_clmutt_thermal(
        read_opt("clmutt_cooler_lv").as_deref(),
        read_opt("clmutt_scg_off").as_deref(),
        read_opt("clmutt_ca_ctrl").as_deref(),
        read_opt("clmutt_tx_pwr").as_deref(),
        read_opt("clmutt_pa_ctrl").as_deref(),
    )
}

pub(crate) async fn read_active_sim_slot(runner: &BinRunner) -> u8 {
    runner
        .getprop(ATCI_SIM_PROP)
        .await
        .trim()
        .parse::<u8>()
        .ok()
        .filter(|&s| s <= 3)
        .unwrap_or(DEFAULT_SIM_SLOT)
}

pub fn encode_band_mask(bands: &[u32], min_words: usize) -> AppResult<String> {
    linklan_modem::parser::encode_band_mask(bands, min_words).map_err(AppError::from)
}

fn split_plmn(plmn: Option<&str>) -> (String, String) {
    match plmn.map(str::trim) {
        Some(raw) if matches!(raw.len(), 5 | 6) && raw.bytes().all(|b| b.is_ascii_digit()) => {
            (raw[..3].to_string(), raw[3..].to_string())
        }
        _ => (String::new(), String::new()),
    }
}

pub(crate) fn update_fallback_apn(
    data_dir: &Path,
    req: UpdateApnRequest,
    active_sub_id: i32,
    serving_plmn: Option<&str>,
) -> AppResult<ApnListResponse> {
    let mut apns = at_cmds::fallback_apns(data_dir);
    let req_has_password = req.password.as_ref().map(|p| !p.is_empty());
    if let Some(id) = req.id {
        let t = apns
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| AppError::not_found(format!("APN id {id} not found")))?;
        (
            t.name,
            t.apn,
            t.protocol,
            t.roaming_protocol,
            t.apn_type,
            t.mtu,
        ) = (
            req.name,
            req.apn,
            req.protocol,
            req.roaming_protocol,
            req.apn_type,
            req.mtu,
        );
        t.user = req.user.or(t.user.take());
        t.has_password = req_has_password.or(t.has_password);
        t.auth_type = req.auth_type.or(t.auth_type);
        t.proxy = req.proxy.or(t.proxy.take());
        t.port = req.port.or(t.port);
        if let (Some(mcc), Some(mnc)) = (req.mcc, req.mnc) {
            t.numeric = format!("{mcc}{mnc}");
            (t.mcc, t.mnc) = (mcc, mnc);
        }
    } else {
        let next_id = apns.iter().map(|a| a.id).max().unwrap_or(0) + 1;
        let (live_mcc, live_mnc) = split_plmn(serving_plmn);
        let (mcc, mnc) = (req.mcc.unwrap_or(live_mcc), req.mnc.unwrap_or(live_mnc));
        apns.push(ApnProfile {
            id: next_id,
            name: req.name,
            apn: req.apn,
            numeric: format!("{mcc}{mnc}"),
            mcc,
            mnc,
            protocol: req.protocol,
            roaming_protocol: req.roaming_protocol,
            apn_type: req.apn_type,
            mtu: req.mtu,
            carrier_enabled: true,
            active: true,
            ipv6_dotted_raw: None,
            user: req.user,
            has_password: req_has_password,
            auth_type: req.auth_type,
            proxy: req.proxy,
            port: req.port,
        });
    }
    write_json_atomic_sync(&data_dir.join("state/apns.json"), &apns, 0o600)?;
    Ok(ApnListResponse {
        active_sub_id,
        apns,
    })
}

pub(crate) fn delete_fallback_apn(
    data_dir: &Path,
    id: i64,
    active_sub_id: i32,
) -> AppResult<ApnListResponse> {
    let mut apns = at_cmds::fallback_apns(data_dir);
    let before = apns.len();
    apns.retain(|a| a.id != id);
    if apns.len() == before {
        return Err(AppError::not_found(format!("APN id {id} not found")));
    }
    write_json_atomic_sync(&data_dir.join("state/apns.json"), &apns, 0o600)?;
    Ok(ApnListResponse {
        active_sub_id,
        apns,
    })
}

pub(crate) async fn read_ipv6_dotted_by_apn(svc: &ModemService) -> BTreeMap<String, String> {
    let raw = svc
        .send_at(PriorityLane::Slow, "AT+CGCONTRDP", FAST_TIMEOUT)
        .await
        .unwrap_or_default();
    parse_cgcontrdp(&raw)
        .into_iter()
        .filter_map(|p| p.ipv6_dotted_raw.map(|v| (p.apn, v)))
        .collect()
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct SimSlotBridgeReply {
    pub telephony_sub_id: Option<i32>,
}

pub(crate) async fn invoke_sim_slot_bridge(
    svc: &ModemService,
    slot: u8,
) -> Option<SimSlotBridgeReply> {
    let json = serde_json::json!({ "slot": slot }).to_string();
    let raw = svc
        .runner
        .run_boot_stub_ipc(
            &svc.data_dir,
            "sim",
            "com.openlinklan.bootstub.ACTION_SET_SIM_SLOT",
            &["--es", "json", &json],
        )
        .await?;
    serde_json::from_str::<SimSlotBridgeReply>(&raw).ok()
}

pub(crate) async fn invoke_apn_bridge(
    svc: &ModemService,
    action: &str,
    extra_json: Option<&str>,
) -> Option<ApnListResponse> {
    let extra: Vec<&str> = extra_json.map_or_else(Vec::new, |j| vec!["--es", "json", j]);
    let raw = svc
        .runner
        .run_boot_stub_ipc(&svc.data_dir, "apns", action, &extra)
        .await?;
    serde_json::from_str::<ApnListResponse>(&raw).ok()
}

async fn resolve_wan_ip_fallback(svc: &ModemService) -> Option<String> {
    for family in ["-4", "-6"] {
        for iface in CELLULAR_IFACES {
            let mut args = vec![family, "-o", "addr", "show", "dev", iface];
            if family == "-6" {
                args.extend(["scope", "global"]);
            }
            if let Ok(out) = svc.runner.run_ok("ip", args).await {
                if let Some(ip) = parse_ip_addr_show(&out) {
                    return Some(ip);
                }
            }
        }
    }
    None
}

impl ModemService {
    async fn rild_ok(&self, lane: PriorityLane, cmd: &str) -> Option<String> {
        self.rild
            .send(lane, cmd, FAST_TIMEOUT)
            .await
            .ok()
            .filter(|r| r.ok)
            .map(|r| r.raw)
    }

    pub async fn rf_diagnostics(&self) -> RfDiagnosticsResponse {
        let snap = self.snapshot().await;
        RfDiagnosticsResponse {
            timestamp: now_rfc3339(),
            network_mode: snap.network_mode,
            primary_band: snap.primary_band,
            ca_summary: snap.ca_summary,
            serving_pci: snap.serving_pci,
            serving_arfcn: snap.serving_arfcn,
            lte_anchor: snap.lte_anchor,
            nr_leg: snap.nr_leg,
            ca_bandwidth_mhz: snap.ca_bandwidth_mhz,
            ca_active: snap.ca_active,
            ca_carriers_mhz: snap.ca_carriers_mhz,
            ca_switch_enabled: snap.ca_switch_enabled,
            lce_kbps: snap.lce_kbps,
            nr_restricted: snap.nr_restricted,
            endc_deactivated: snap.endc_deactivated,
            rf_score: snap.rf_score,
            rtt_ms: self.rf_auto.last_rtt_ms(),
            thermal_throttle: snap.thermal_throttle,
            cells: snap.cells,
        }
    }

    pub async fn poll_fast(&self) {
        let ecsq = self.rild_ok(PriorityLane::Fast, "AT+ECSQ").await;
        let egreg = self.rild_ok(PriorityLane::Fast, "AT+EGREG?").await;
        let ecell = self.rild_ok(PriorityLane::Fast, "AT+ECELL").await;
        let ecainfo_fast = if self.rf_auto.is_signal_finder_active() {
            self.rild_ok(PriorityLane::Fast, "AT+ECAINFO?").await
        } else {
            None
        };
        let mut active_rat = egreg
            .as_deref()
            .and_then(|r| resolve_active_rat(Some(r), None));
        if active_rat.is_none() && ecsq.as_deref().is_some_and(|r| r.contains(",32768,")) {
            if let Some(c5) = self.rild_ok(PriorityLane::Fast, "AT+C5GREG?").await {
                active_rat = resolve_active_rat(None, Some(&c5));
            }
        }
        let rtt_ms = self.rf_auto.last_rtt_ms();
        let mut snap = self.snapshot.write().await;
        if let Some(raw) = ecsq {
            let m = parse_ecsq_with_rat(&raw, active_rat);
            (snap.rsrp, snap.rsrq, snap.sinr, snap.rssi) = (m.rsrp, m.rsrq, m.sinr, m.rssi);
            (snap.primary_band, snap.ca_summary, snap.network_mode) =
                (m.primary_band, m.ca_summary, m.network_mode);
            (snap.lte_anchor, snap.nr_leg) = (m.lte_anchor, m.nr_leg);
            (snap.lte_rsrp, snap.lte_sinr, snap.nr_rsrp, snap.nr_sinr) =
                (m.lte_rsrp, m.lte_sinr, m.nr_rsrp, m.nr_sinr);
        }
        if let Some(raw) = ecell {
            let full = parse_ecell_full(&raw);
            if full.summary.cell_count == 0 {
                (snap.serving_pci, snap.serving_arfcn, snap.serving_rat) = (None, None, None);
                (snap.serving_tac, snap.serving_cid, snap.serving_plmn) = (None, None, None);
                snap.cells.clear();
                if snap.primary_band.is_empty() {
                    snap.network_mode = "No Service".into();
                }
            } else {
                (snap.serving_pci, snap.serving_arfcn, snap.serving_rat) = (
                    full.summary.pci,
                    full.summary.arfcn,
                    full.summary.serving_rat,
                );
                (snap.serving_tac, snap.serving_cid, snap.serving_plmn) =
                    (full.serving_tac, full.serving_cid, full.serving_plmn);
                snap.cells = full.cells;
            }
        }
        if let Some(ca) = ecainfo_fast.as_deref().and_then(parse_ecainfo) {
            snap.apply_ca_info(ca);
        }
        snap.refresh_rf_score(rtt_ms, &self.rild);
    }

    pub async fn poll_slow(&self) {
        let mut active_slot = read_active_sim_slot(&self.runner).await;
        let sim_state_csv = self.runner.getprop("gsm.sim.state").await;
        let user_pinned = self.user_selected_sim_slot.load(Ordering::Acquire) != u8::MAX;
        if !user_pinned {
            if let Some(target) = select_loaded_sim_slot(&sim_state_csv, active_slot) {
                if self
                    .runner
                    .setprop(ATCI_SIM_PROP, &target.to_string())
                    .await
                    .is_ok()
                {
                    active_slot = target;
                }
            }
        }
        let gsm_oper_alpha = self.runner.getprop("gsm.operator.alpha").await;
        let gsm_sim_alpha = self.runner.getprop("gsm.sim.operator.alpha").await;

        let cops = self.rild_ok(PriorityLane::Slow, "AT+COPS?").await;
        let e5gopt = self.rild_ok(PriorityLane::Slow, "AT+E5GOPT?").await;
        let cfun = self.rild_ok(PriorityLane::Slow, "AT+CFUN?").await;
        let cgcontrdp = self.rild_ok(PriorityLane::Slow, "AT+CGCONTRDP").await;
        let ecainfo = self.rild_ok(PriorityLane::Slow, "AT+ECAINFO?").await;
        let ecasw = self.rild_ok(PriorityLane::Slow, "AT+ECASW?").await;
        let elce = self.rild_ok(PriorityLane::Slow, "AT+ELCE?").await;
        let egmc_endc = self
            .rild_ok(PriorityLane::Slow, "AT+EGMC=0,\"endc_deactivation\"")
            .await;

        // Avoid duplicate AT+EGREG? / AT+C5GREG? when poll_fast has already resolved network_mode.
        let (egreg, c5greg) = if self.snapshot.read().await.network_mode == "Unknown" {
            (
                self.rild_ok(PriorityLane::Slow, "AT+EGREG?").await,
                self.rild_ok(PriorityLane::Slow, "AT+C5GREG?").await,
            )
        } else {
            (None, None)
        };

        let clmutt_dir = self
            .clmutt_dir
            .read()
            .await
            .clone()
            .unwrap_or_else(|| PathBuf::from("/proc/driver/thermal"));
        let thermal_throttle =
            tokio::task::spawn_blocking(move || read_clmutt_thermal_sync(&clmutt_dir))
                .await
                .unwrap_or_default();

        let cgcontrdp_ip = cgcontrdp
            .as_deref()
            .and_then(|raw| parse_cgcontrdp(raw).into_iter().next())
            .and_then(|pdn| pdn.local_ip.map(|ip| ip.to_string()));
        let wan_ip = match cgcontrdp_ip {
            Some(ip) => Some(ip),
            None => resolve_wan_ip_fallback(self).await,
        };

        let read_setting = |key: String| async move {
            self.runner
                .run_ok("settings", ["get", "global", &key])
                .await
                .ok()
                .and_then(|s| parse_android_bool_setting(&s))
        };
        let mobile_data_opt = read_setting("mobile_data".into()).await;
        let sub_id = self.current_sub_id();
        let data_roaming_opt = match read_setting("data_roaming".into()).await {
            Some(v) => Some(v),
            None if sub_id >= 0 => read_setting(format!("data_roaming{sub_id}")).await,
            None => None,
        };

        let rtt_ms = self.rf_auto.last_rtt_ms();
        let mut snap = self.snapshot.write().await;
        let cops_oper = cops
            .as_deref()
            .and_then(parse_cops_current)
            .map(|(o, _)| o)
            .filter(|o| !o.is_empty());
        if let Some(oper) =
            select_carrier_name(cops_oper, &gsm_oper_alpha, &gsm_sim_alpha, active_slot)
        {
            snap.carrier_name = oper;
        }
        if let Some((_, mode)) = e5gopt.as_deref().and_then(parse_e5gopt) {
            snap.nr_mode = mode;
        }
        if let Some(v) = cfun.as_deref().and_then(|raw| {
            raw.lines()
                .find_map(|l| strip_prefix_ci(l.trim(), "+CFUN:"))
                .and_then(|s| s.trim().parse::<u8>().ok())
        }) {
            snap.airplane_mode = v == 4 || v == 0;
        }
        if let Some(ca) = ecainfo.as_deref().and_then(parse_ecainfo) {
            snap.apply_ca_info(ca);
        }
        if let Some(raw) = ecasw {
            snap.ca_switch_enabled = parse_ecasw(&raw);
        }
        if let Some(info) = elce.as_deref().and_then(parse_elce) {
            snap.lce_kbps = info.dl_kbps;
        }
        if let Some(deact) = egmc_endc.as_deref().and_then(parse_egmc_endc) {
            snap.endc_deactivated = deact;
        }
        snap.thermal_throttle = thermal_throttle;
        snap.update_nr_restricted();
        snap.wan_ip = wan_ip;
        if let Some(v) = mobile_data_opt {
            snap.mobile_data_enabled = v;
        }
        if let Some(v) = data_roaming_opt {
            snap.data_roaming_enabled = v;
        }
        if snap.network_mode == "Unknown" {
            if let Some(rat) = resolve_active_rat(egreg.as_deref(), c5greg.as_deref()) {
                snap.network_mode = match rat {
                    ActiveRat::NrSa => "5G SA",
                    ActiveRat::NrNsa => "5G NSA",
                    ActiveRat::Lte => "LTE",
                    ActiveRat::Legacy => "3G",
                }
                .into();
            }
        }
        snap.sim_slot = active_slot;
        snap.refresh_rf_score(rtt_ms, &self.rild);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixListener;

    use super::{ModemService, ModemTelemetrySnapshot};
    use crate::redact::LogRing;
    use crate::shim_exec::BinRunner;
    use crate::types::SignalQuality;

    async fn spawn_rild(
        responses: Vec<(&'static str, &'static str)>,
        default_reply: &'static str,
    ) -> (
        tempfile::TempDir,
        PathBuf,
        Arc<Mutex<Vec<String>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("rild-atci.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen_srv = Arc::clone(&seen);
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            loop {
                let mut len_buf = [0u8; 4];
                if stream.read_exact(&mut len_buf).await.is_err() {
                    break;
                }
                let mut body = vec![0u8; u32::from_be_bytes(len_buf) as usize];
                if stream.read_exact(&mut body).await.is_err() {
                    break;
                }
                let cmd = String::from_utf8(body).unwrap().trim().to_string();
                seen_srv.lock().unwrap().push(cmd.clone());
                let reply = responses
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&cmd))
                    .map(|(_, v)| *v)
                    .unwrap_or(default_reply);
                stream.write_all(reply.as_bytes()).await.unwrap();
                stream.flush().await.unwrap();
            }
        });
        (dir, sock, seen, task)
    }

    async fn spawn_fake_rild(
        responses: Vec<(&'static str, &'static str)>,
    ) -> (tempfile::TempDir, PathBuf, tokio::task::JoinHandle<()>) {
        let (dir, sock, _, task) = spawn_rild(responses, "\r\n+CME ERROR: 100\r\n").await;
        (dir, sock, task)
    }

    fn mk_modem(dir: &std::path::Path, sock: PathBuf) -> ModemService {
        ModemService::new(sock, BinRunner::new(dir), dir.to_path_buf(), LogRing::new())
    }

    #[test]
    fn default_snapshot_uses_contract_valid_disconnected_rf_floor() {
        let snap = ModemTelemetrySnapshot::default();
        assert!(!snap.rild_connected);
        assert_eq!(snap.rsrp, -120.0);
        assert_eq!(snap.rssi, -120.0);
        assert!(snap.rsrp >= -140.0 && snap.rsrp <= -40.0);
        assert!(snap.rssi >= -120.0 && snap.rssi <= -30.0);
        assert_eq!(SignalQuality::from_rsrp(snap.rsrp), SignalQuality::Weak);
    }

    #[tokio::test]
    async fn poll_fast_ignores_stale_nr_ecsq_when_egreg_reports_lte_ca() {
        let (dir, sock, srv) = spawn_fake_rild(vec![
            (
                "AT+ECSQ",
                "\r\n+ECSQ: 21,60,-284,1,1,-37,-321,4096,130,7\r\n+ECSQ: 57,44,-391,1,1,-60,-451,32768,21,78,32767,32767,32767\r\n+ECSQ: 0,0,0,0,0,0,0,256,0,0\r\n+ECSQ: 0,0,0,0,0,0,0,512,0,0\r\n\r\nOK\r\n",
            ),
            (
                "AT+EGREG?",
                "\r\n+EGREG: 3,1,\"0001\",\"00000101\",8192,0,0,0,0,0\r\n\r\nOK\r\n",
            ),
            ("AT+C5GREG?", "\r\n+C5GREG: 0\r\n\r\nOK\r\n"),
            (
                "AT+ECELL",
                "\r\n+ECELL: 1,7,\"00000101\",\"0001\",001,01,101,64,26,-308,-28,1,21,,1,3125\r\n\r\nOK\r\n",
            ),
        ])
        .await;
        let modem = mk_modem(dir.path(), sock);
        modem.poll_fast().await;
        let snap = modem.snapshot().await;
        srv.abort();

        assert_eq!(snap.network_mode, "LTE");
        assert_eq!(snap.primary_band, "B7");
        assert_eq!(snap.ca_summary, "B7");
        assert_eq!(snap.rsrp, -80.25);
        assert_eq!(snap.sinr, 32.5);
        assert_eq!(snap.rsrq, -9.25);
        assert_eq!(snap.rssi, -71.0);
        assert_eq!(snap.serving_pci, Some(101));
        assert_eq!(snap.serving_arfcn, Some(3125));
        assert_eq!(snap.serving_rat, Some(7));
        assert_eq!(snap.lte_rsrp, Some(-80));
        assert_eq!(snap.lte_sinr, Some(33));
        assert_eq!(snap.nr_rsrp, None);
        assert_eq!(SignalQuality::from_rsrp(snap.rsrp), SignalQuality::Strong);
    }

    #[tokio::test]
    async fn poll_fast_reports_nsa_and_sa_from_active_reg_state() {
        let dual_ecsq = "\r\n+ECSQ: 21,60,-284,1,1,-37,-321,4096,130,7\r\n+ECSQ: 57,44,-391,1,1,-60,-451,32768,21,78,32767,32767,32767\r\n\r\nOK\r\n";

        let (dir_nsa, sock_nsa, srv_nsa) = spawn_fake_rild(vec![
            ("AT+ECSQ", dual_ecsq),
            (
                "AT+EGREG?",
                "\r\n+EGREG: 3,1,\"0001\",\"00000101\",16384,0,0,0,0,0\r\n\r\nOK\r\n",
            ),
            ("AT+C5GREG?", "\r\n+C5GREG: 0\r\n\r\nOK\r\n"),
            ("AT+ECELL", "\r\n+ECELL: 0\r\n\r\nOK\r\n"),
        ])
        .await;
        let modem_nsa = mk_modem(dir_nsa.path(), sock_nsa);
        modem_nsa.poll_fast().await;
        let snap_nsa = modem_nsa.snapshot().await;
        srv_nsa.abort();

        assert_eq!(snap_nsa.network_mode, "5G NSA");
        assert_eq!(snap_nsa.primary_band, "B7");
        assert_eq!(snap_nsa.ca_summary, "B7 + n78");
        assert_eq!(snap_nsa.rsrp, -112.75);

        let (dir_sa, sock_sa, srv_sa) = spawn_fake_rild(vec![
            ("AT+ECSQ", dual_ecsq),
            ("AT+EGREG?", "\r\n+EGREG: 3,0\r\n\r\nOK\r\n"),
            (
                "AT+C5GREG?",
                "\r\n+C5GREG: 2,1,\"0001\",\"00000101\",11\r\n\r\nOK\r\n",
            ),
            ("AT+ECELL", "\r\n+ECELL: 0\r\n\r\nOK\r\n"),
        ])
        .await;
        let modem_sa = mk_modem(dir_sa.path(), sock_sa);
        modem_sa.poll_fast().await;
        let snap_sa = modem_sa.snapshot().await;
        srv_sa.abort();

        assert_eq!(snap_sa.network_mode, "5G SA");
        assert_eq!(snap_sa.primary_band, "n78");
        assert_eq!(snap_sa.ca_summary, "n78");
        assert_eq!(snap_sa.rsrp, -112.75);
    }

    #[tokio::test]
    async fn poll_slow_maps_unknown_network_mode_using_mtk_eact() {
        for (egreg, c5greg, expected) in [
            (
                "\r\n+EGREG: 3,1,\"0001\",\"00000101\",8192,0,0,0,0,0\r\n\r\nOK\r\n",
                "\r\n+C5GREG: 0\r\n\r\nOK\r\n",
                "LTE",
            ),
            (
                "\r\n+EGREG: 3,1,\"0001\",\"00000101\",16384,0,0,0,0,0\r\n\r\nOK\r\n",
                "\r\n+C5GREG: 0\r\n\r\nOK\r\n",
                "5G NSA",
            ),
            (
                "\r\n+EGREG: 3,1,\"0001\",\"00000101\",32768,0,0,0,0,0\r\n\r\nOK\r\n",
                "\r\n+C5GREG: 0\r\n\r\nOK\r\n",
                "5G SA",
            ),
        ] {
            let (dir, sock, srv) = spawn_fake_rild(vec![
                ("AT+COPS?", "\r\n+COPS: 0,2,\"00101\",13\r\n\r\nOK\r\n"),
                ("AT+E5GOPT?", "\r\n+E5GOPT: 7\r\n\r\nOK\r\n"),
                ("AT+CFUN?", "\r\n+CFUN: 1\r\n\r\nOK\r\n"),
                ("AT+CGCONTRDP", "\r\nOK\r\n"),
                ("AT+EGREG?", egreg),
                ("AT+C5GREG?", c5greg),
            ])
            .await;
            let modem = mk_modem(dir.path(), sock);
            modem.poll_slow().await;
            let snap = modem.snapshot().await;
            srv.abort();
            assert_eq!(snap.network_mode, expected);
        }
    }

    #[tokio::test]
    async fn select_plmn_validates_mcc_mnc_and_sends_cops() {
        let (dir, sock, seen, srv) = spawn_rild(
            vec![("AT+COPS?", "\r\n+COPS: 0,2,\"00101\",11\r\n\r\nOK\r\n")],
            "\r\nOK\r\n",
        )
        .await;
        let modem = mk_modem(dir.path(), sock);
        let auto = modem
            .select_plmn(linklan_types::PlmnSelectRequest {
                mode: linklan_types::PlmnSelectMode::Auto,
                mcc_mnc: None,
                rat: None,
            })
            .await
            .unwrap();
        assert!(auto.ok);
        let manual = modem
            .select_plmn(linklan_types::PlmnSelectRequest {
                mode: linklan_types::PlmnSelectMode::Manual,
                mcc_mnc: Some("00101".into()),
                rat: Some("5G_NR".into()),
            })
            .await
            .unwrap();
        assert!(manual.ok);
        assert_eq!(manual.mcc_mnc.as_deref(), Some("00101"));
        for bad in ["00101\";AT+CFUN=0", "1234"] {
            assert!(modem
                .select_plmn(linklan_types::PlmnSelectRequest {
                    mode: linklan_types::PlmnSelectMode::Manual,
                    mcc_mnc: Some(bad.into()),
                    rat: None,
                })
                .await
                .is_err());
        }
        srv.abort();
        let cmds = seen.lock().unwrap();
        assert!(cmds.iter().any(|c| c == "AT+COPS=0"));
        assert!(cmds.iter().any(|c| c == "AT+COPS=1,2,\"00101\",11"));
    }

    #[tokio::test]
    async fn set_nr_mode_uses_erat_for_umts_modes_and_back() {
        let (dir, sock, seen, srv) = spawn_rild(vec![], "\r\nOK\r\n").await;
        let modem = mk_modem(dir.path(), sock);
        for mode in [
            linklan_types::NrMode::LteUmts,
            linklan_types::NrMode::UmtsOnly,
            linklan_types::NrMode::SaNsa,
        ] {
            modem
                .set_nr_mode(linklan_types::NrModeRequest { nr_mode: mode })
                .await
                .unwrap();
        }
        srv.abort();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                "AT+E5GOPT?",
                "AT+ERAT=5",
                "AT+E5GOPT=1",
                "AT+E5GOPT?",
                "AT+ERAT=1",
                "AT+E5GOPT=1",
                "AT+E5GOPT?",
                "AT+ERAT=21",
                "AT+E5GOPT=7",
            ]
        );
    }

    #[tokio::test]
    async fn poll_slow_never_overrides_user_selected_sim_slot() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log_file = dir.path().join("setprop.log");
        let getprop = bin.join("getprop");
        std::fs::write(
            &getprop,
            "#!/bin/sh\ncase \"$1\" in\n  gsm.sim.state) echo 'ABSENT,LOADED' ;;\n  persist.vendor.service.atci.sim) echo '0' ;;\n  *) echo '' ;;\nesac\n",
        )
        .unwrap();
        let setprop = bin.join("setprop");
        std::fs::write(
            &setprop,
            format!("#!/bin/sh\necho \"$1=$2\" >> '{}'\n", log_file.display()),
        )
        .unwrap();
        std::fs::set_permissions(&getprop, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&setprop, std::fs::Permissions::from_mode(0o755)).unwrap();

        let (sock_dir, sock, srv) = spawn_fake_rild(vec![
            ("AT+COPS?", "\r\n+COPS: 0,2,\"00101\",7\r\n\r\nOK\r\n"),
            ("AT+E5GOPT?", "\r\n+E5GOPT: 7\r\n\r\nOK\r\n"),
            ("AT+CFUN?", "\r\n+CFUN: 1\r\n\r\nOK\r\n"),
            ("AT+CGCONTRDP", "\r\nOK\r\n"),
            (
                "AT+EGREG?",
                "\r\n+EGREG: 3,1,\"0001\",\"00000101\",4096,0\r\n\r\nOK\r\n",
            ),
            ("AT+C5GREG?", "\r\n+C5GREG: 0\r\n\r\nOK\r\n"),
        ])
        .await;
        let modem = ModemService::new(
            sock,
            BinRunner::new(&bin),
            sock_dir.path().to_path_buf(),
            LogRing::new(),
        );
        let _ = modem.set_sim_slot(0).await.unwrap();
        let before = std::fs::read_to_string(&log_file).unwrap_or_default();
        assert!(before.contains("persist.vendor.service.atci.sim=0"));
        modem.poll_slow().await;
        let after = std::fs::read_to_string(&log_file).unwrap_or_default();
        srv.abort();
        assert!(
            !after.contains("persist.vendor.service.atci.sim=1"),
            "poll_slow must not override explicit user SIM switch: {after}"
        );
        assert_eq!(modem.snapshot().await.sim_slot, 0);
    }
}
