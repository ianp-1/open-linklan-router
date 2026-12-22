use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::clock::now_rfc3339;
use crate::config::write_json_atomic;
use crate::error::{AppError, AppResult};
use crate::net::util::{load_json_or_default, write_atomic_async};
use crate::net::wifi_acs::parse_hostapd_channel;
use crate::redact::{LogRedactor, LogRing};
use crate::shim_exec::BinRunner;
use crate::types::{
    WifiBand, WifiConcurrencyMode, WifiScanNetwork, WifiSecurity, WifiWanConnectRequest,
    WifiWanProfile, WifiWanProfilesResponse, WifiWanScanResponse, WifiWanStatus,
};

#[derive(Clone, Serialize, Deserialize)]
pub struct StoredWifiWanProfile {
    pub id: String,
    pub ssid: String,
    pub security: WifiSecurity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passphrase: Option<String>,
    pub auto_join: bool,
    pub priority: u32,
    pub prefer_opposite_band: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub auto_randomize_mac: bool,
    #[serde(default)]
    pub last_connected_at: Option<String>,
}

impl std::fmt::Debug for StoredWifiWanProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredWifiWanProfile")
            .field("id", &self.id)
            .field("ssid", &self.ssid)
            .field("security", &self.security)
            .field("psk_saved", &self.psk_saved())
            .field("auto_join", &self.auto_join)
            .field("priority", &self.priority)
            .field("prefer_opposite_band", &self.prefer_opposite_band)
            .field("hidden", &self.hidden)
            .finish()
    }
}

impl StoredWifiWanProfile {
    pub fn psk_saved(&self) -> bool {
        self.passphrase.as_deref().is_some_and(|p| !p.is_empty())
    }

    pub fn to_public(&self) -> WifiWanProfile {
        WifiWanProfile {
            id: self.id.clone(),
            ssid: self.ssid.clone(),
            security: self.security,
            auto_join: self.auto_join,
            priority: self.priority,
            prefer_opposite_band: self.prefer_opposite_band,
            psk_saved: self.psk_saved(),
            hidden: self.hidden,
            auto_randomize_mac: self.auto_randomize_mac,
            last_connected_at: self.last_connected_at.clone(),
        }
    }
}

struct ResolvedConnectParams {
    ssid: String,
    security: WifiSecurity,
    passphrase: Option<String>,
    prefer_opposite_band: bool,
    hidden: bool,
    auto_randomize_mac: bool,
    matched_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct InternalScanEntry {
    pub network: WifiScanNetwork,
    pub raw_bssid: String,
    pub is_owe: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CachedScan {
    pub scanned_at: Option<String>,
    pub entries: Vec<InternalScanEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiLinkInfo {
    pub radio_enabled: bool,
    pub connected_ssid: Option<String>,
    pub freq_mhz: Option<u32>,
    pub rssi_dbm: Option<i32>,
    pub link_speed_mbps: Option<u32>,
    pub score: Option<u8>,
}

struct ConnectGuard(Arc<AtomicBool>);
impl Drop for ConnectGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Clone)]
pub struct WifiStaController {
    runner: BinRunner,
    data_dir: PathBuf,
    hostapd_ctrl_dir: PathBuf,
    logs: LogRing,
    profiles: Arc<Mutex<Vec<StoredWifiWanProfile>>>,
    scan_cache: Arc<Mutex<CachedScan>>,
    connect_in_flight: Arc<AtomicBool>,
    baseline_ap_channel: Arc<Mutex<Option<u16>>>,
}

impl WifiStaController {
    pub fn new(
        runner: BinRunner,
        data_dir: PathBuf,
        hostapd_ctrl_dir: PathBuf,
        logs: LogRing,
    ) -> Self {
        let loaded = load_json_or_default(&data_dir.join("state/wifi_wan_profiles.json"));
        Self {
            runner,
            data_dir,
            hostapd_ctrl_dir,
            logs,
            profiles: Arc::new(Mutex::new(loaded)),
            scan_cache: Arc::new(Mutex::new(CachedScan::default())),
            connect_in_flight: Arc::new(AtomicBool::new(false)),
            baseline_ap_channel: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_connecting(&self) -> bool {
        self.connect_in_flight.load(Ordering::Acquire)
    }

    pub async fn should_auto_randomize_mac(&self, req: &WifiWanConnectRequest) -> bool {
        if let Some(flag) = req.auto_randomize_mac {
            return flag;
        }
        let guard = self.profiles.lock().await;
        if let Some(ref pid) = req.profile_id {
            return guard
                .iter()
                .find(|p| &p.id == pid)
                .is_some_and(|p| p.auto_randomize_mac);
        }
        req.ssid
            .as_deref()
            .map(str::trim)
            .and_then(|s| guard.iter().find(|p| p.ssid == s))
            .is_some_and(|p| p.auto_randomize_mac)
    }

    pub async fn has_saved_profiles(&self) -> bool {
        !self.profiles.lock().await.is_empty()
    }

    pub async fn list_profiles(&self) -> WifiWanProfilesResponse {
        let guard = self.profiles.lock().await;
        WifiWanProfilesResponse {
            profiles: guard.iter().map(StoredWifiWanProfile::to_public).collect(),
        }
    }

    pub async fn ensure_wifi_on_base_saved(&self) {
        let path = self.data_dir.join("state/wifi_on_base");
        if path.is_file() {
            return;
        }
        let raw = self
            .runner
            .run_ok("settings", ["get", "global", "wifi_on"])
            .await
            .unwrap_or_default();
        let val = if raw.trim() == "0" { "0" } else { "1" };
        let _ = write_atomic_async(path, val.as_bytes().to_vec(), 0o600).await;
    }

    pub async fn set_radio_enabled(&self, enabled: bool) -> AppResult<()> {
        if !enabled {
            self.ensure_wifi_on_base_saved().await;
        }
        let arg = if enabled { "enabled" } else { "disabled" };
        self.runner
            .run_ok("cmd", ["wifi", "set-wifi-enabled", arg])
            .await?;
        if !enabled {
            *self.scan_cache.lock().await = CachedScan::default();
        }
        Ok(())
    }

    pub async fn set_score(&self, score: u8) -> AppResult<()> {
        let s = score.to_string();
        self.runner
            .run_ok("cmd", ["wifi", "set-connected-score", &s])
            .await?;
        Ok(())
    }

    pub async fn disconnect(&self) -> AppResult<()> {
        let _ = self.runner.run_ok("cmd", ["wifi", "disconnect"]).await;
        let _ = self
            .runner
            .run_boot_stub_ipc(
                &self.data_dir,
                "wifi_disc",
                "com.openlinklan.bootstub.ACTION_WIFI_DISCONNECT",
                &[],
            )
            .await;
        Ok(())
    }

    pub async fn read_ap_channel(&self) -> Option<u16> {
        let ctrl = self.hostapd_ctrl_dir.to_string_lossy().to_string();
        let out = self
            .runner
            .run_ok("hostapd_cli", ["-p", &ctrl, "status"])
            .await
            .ok()?;
        let ch = parse_hostapd_channel(&out)?;
        let mut base = self.baseline_ap_channel.lock().await;
        if base.is_none() && ch > 0 {
            *base = Some(ch);
        }
        Some(ch)
    }

    pub async fn read_status(&self) -> WifiLinkInfo {
        let out = self
            .runner
            .run_ok("cmd", ["wifi", "status"])
            .await
            .unwrap_or_default();
        parse_wifi_status(&out)
    }

    pub async fn build_wifi_status(
        &self,
        link: &WifiLinkInfo,
        fallback_radio: bool,
        mac_clone: Option<String>,
    ) -> WifiWanStatus {
        let ap_channel = self.read_ap_channel().await;
        let baseline = *self.baseline_ap_channel.lock().await;
        let ap_drifted =
            matches!((baseline, ap_channel), (Some(b), Some(c)) if b > 0 && c > 0 && b != c);
        let concurrency = detect_concurrency(link.freq_mhz, ap_channel);
        WifiWanStatus {
            radio_enabled: link.radio_enabled || fallback_radio,
            connected_ssid: link.connected_ssid.clone(),
            band: link.freq_mhz.map(band_from_freq),
            freq_mhz: link.freq_mhz,
            rssi_dbm: link.rssi_dbm,
            link_speed_mbps: link.link_speed_mbps,
            score: link.score,
            concurrency,
            ap_channel,
            ap_drifted,
            mac_clone,
        }
    }

    pub async fn get_cached_scan(&self, radio_enabled: bool) -> WifiWanScanResponse {
        let cache = self.scan_cache.lock().await;
        let stale = !radio_enabled || cache.scanned_at.is_none();
        WifiWanScanResponse {
            radio_enabled,
            scanned_at: cache.scanned_at.clone(),
            stale,
            networks: deduplicate_scan_networks(&cache.entries),
        }
    }

    pub async fn scan(&self, post_wake_wait: bool) -> AppResult<WifiWanScanResponse> {
        if self.is_connecting() {
            return Err(AppError::conflict(
                "Wi-Fi connect in progress; scan rejected",
            ));
        }
        let ap_channel = self.read_ap_channel().await;
        let saved_ssids: Vec<String> = self
            .profiles
            .lock()
            .await
            .iter()
            .map(|p| p.ssid.clone())
            .collect();

        let _ = self.runner.run_ok("cmd", ["wifi", "start-scan"]).await;
        let on_device = self.runner.bin_dir() == Path::new("/system/bin");
        let max_attempts = if post_wake_wait && on_device { 10 } else { 1 };
        let mut parsed = Vec::new();
        for attempt in 0..max_attempts {
            if post_wake_wait && on_device && attempt > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            let out = self
                .runner
                .run_ok("cmd", ["wifi", "list-scan-results"])
                .await
                .unwrap_or_default();
            parsed = parse_scan_results(&out, &saved_ssids, ap_channel);
            if !parsed.is_empty() || !post_wake_wait || !on_device {
                break;
            }
        }
        let scanned_at = Some(now_rfc3339());
        let resp = WifiWanScanResponse {
            radio_enabled: true,
            scanned_at: scanned_at.clone(),
            stale: false,
            networks: deduplicate_scan_networks(&parsed),
        };
        *self.scan_cache.lock().await = CachedScan {
            scanned_at,
            entries: parsed,
        };
        Ok(resp)
    }

    pub async fn connect(
        &self,
        req: WifiWanConnectRequest,
        initial_score: u8,
        disable_mac_rand: bool,
    ) -> AppResult<String> {
        if self
            .connect_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(AppError::conflict("Wi-Fi connect already in progress"));
        }
        let _guard = ConnectGuard(Arc::clone(&self.connect_in_flight));

        let params = self.resolve_connect_params(&req).await?;
        let sec_arg = security_to_cmd_arg(params.security)?;
        if sec_arg != "open" && sec_arg != "owe" {
            let psk = params.passphrase.as_deref().unwrap_or("");
            if !(8..=63).contains(&psk.len()) {
                return Err(AppError::bad_request("passphrase must be 8..=63 chars"));
            }
        }

        let ap_channel = self.read_ap_channel().await;
        let (bssid, matched_owe) = {
            let cache = self.scan_cache.lock().await;
            let best_bssid = select_best_bssid(
                &cache.entries,
                &params.ssid,
                req.bssid.as_deref(),
                params.prefer_opposite_band,
                ap_channel,
            );
            let owe = cache
                .entries
                .iter()
                .any(|e| e.network.ssid == params.ssid && e.is_owe);
            (best_bssid, owe)
        };
        let sec_arg = if params.security == WifiSecurity::Open && matched_owe {
            "owe"
        } else {
            sec_arg
        };

        let mut used_boot_stub = false;
        if params.hidden || disable_mac_rand {
            let mut ipc_args = vec![
                "--es",
                "ssid",
                params.ssid.as_str(),
                "--es",
                "security",
                sec_arg,
            ];
            if sec_arg != "open" && sec_arg != "owe" {
                if let Some(ref psk) = params.passphrase {
                    ipc_args.extend(["--es", "passphrase", psk.as_str()]);
                }
            }
            if let Some(ref b) = bssid {
                ipc_args.extend(["--es", "bssid", b.as_str()]);
            }
            if params.hidden {
                ipc_args.extend(["--ez", "hidden", "true"]);
            }
            if disable_mac_rand {
                ipc_args.extend(["--ez", "disable_mac_rand", "true"]);
            }

            match self
                .runner
                .run_boot_stub_ipc(
                    &self.data_dir,
                    "wifi_conn",
                    "com.openlinklan.bootstub.ACTION_WIFI_CONNECT",
                    &ipc_args,
                )
                .await
            {
                Some(raw) => {
                    let ok = serde_json::from_str::<serde_json::Value>(&raw)
                        .ok()
                        .and_then(|v| v.get("ok").and_then(|b| b.as_bool()))
                        .unwrap_or(false);
                    if !ok {
                        let clean = sanitize_with_secret(&raw, params.passphrase.as_deref());
                        self.logs.push(
                            "WARN",
                            "net::wan::wifi",
                            &format!("wifi connect rejected by boot-stub: {clean}"),
                        );
                        return Err(AppError::internal(format!(
                            "wifi connect failed: network rejected ({clean})"
                        )));
                    }
                    used_boot_stub = true;
                }
                None => {
                    self.logs.push(
                        "WARN",
                        "net::wan::wifi",
                        "Wi-Fi boot-stub IPC unavailable; falling back to cmd wifi connect-network",
                    );
                }
            }
        }

        if !used_boot_stub {
            let mut args = vec![
                "wifi".to_string(),
                "connect-network".to_string(),
                params.ssid.clone(),
                sec_arg.to_string(),
            ];
            if sec_arg != "open" && sec_arg != "owe" {
                if let Some(ref psk) = params.passphrase {
                    args.push(psk.clone());
                }
            }
            if let Some(ref b) = bssid {
                args.push("-b".to_string());
                args.push(b.clone());
            }

            let err_msg = match self.runner.run("cmd", &args).await {
                Ok(out) if out.status.success() => None,
                Ok(out) => Some((
                    "connect exited nonzero",
                    String::from_utf8_lossy(&out.stderr).trim().to_string(),
                )),
                Err(e) => Some(("connect failed", e.to_string())),
            };
            if let Some((prefix, raw)) = err_msg {
                let clean = sanitize_with_secret(&raw, params.passphrase.as_deref());
                self.logs
                    .push("WARN", "net::wan::wifi", &format!("{prefix}: {clean}"));
                return Err(AppError::internal(format!("wifi connect failed: {clean}")));
            }
        }

        let _ = self.set_score(initial_score).await;
        if req.save_profile.unwrap_or(true) || params.matched_id.is_some() {
            self.upsert_profile(&params).await?;
        }
        self.logs
            .push("INFO", "net::wan::wifi", "connected Wi-Fi STA profile");
        Ok(params.ssid)
    }

    pub async fn forget_profile(&self, id: &str) -> AppResult<WifiWanProfilesResponse> {
        let removed = {
            let mut guard = self.profiles.lock().await;
            let Some(pos) = guard.iter().position(|p| p.id == id) else {
                return Err(AppError::not_found(format!("wifi profile {id} not found")));
            };
            guard.remove(pos)
        };
        let list_out = self
            .runner
            .run_ok("cmd", ["wifi", "list-networks"])
            .await
            .unwrap_or_default();
        if let Some(net_id) = find_network_id(&list_out, &removed.ssid) {
            let id_str = net_id.to_string();
            let _ = self
                .runner
                .run_ok("cmd", ["wifi", "forget-network", &id_str])
                .await;
        }
        let _ = self
            .runner
            .run_boot_stub_ipc(
                &self.data_dir,
                "wifi_forget",
                "com.openlinklan.bootstub.ACTION_WIFI_FORGET",
                &["--es", "ssid", &removed.ssid],
            )
            .await;
        self.persist_profiles().await?;
        Ok(self.list_profiles().await)
    }

    async fn resolve_connect_params(
        &self,
        req: &WifiWanConnectRequest,
    ) -> AppResult<ResolvedConnectParams> {
        let guard = self.profiles.lock().await;
        let (ssid, existing, default_pref_opp) = if let Some(ref pid) = req.profile_id {
            let prof = guard
                .iter()
                .find(|p| &p.id == pid)
                .ok_or_else(|| AppError::not_found(format!("wifi profile {pid} not found")))?;
            (prof.ssid.clone(), Some(prof), prof.prefer_opposite_band)
        } else {
            let ssid = req
                .ssid
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 32)
                .ok_or_else(|| {
                    AppError::bad_request("ssid (1..=32 bytes) or profile_id is required")
                })?
                .to_string();
            let existing = guard.iter().find(|p| p.ssid == ssid);
            (ssid, existing, true)
        };
        Ok(ResolvedConnectParams {
            ssid,
            security: req
                .security
                .unwrap_or_else(|| existing.map_or(WifiSecurity::Wpa2, |p| p.security)),
            passphrase: req
                .passphrase
                .clone()
                .or_else(|| existing.and_then(|p| p.passphrase.clone())),
            prefer_opposite_band: req.prefer_opposite_band.unwrap_or(default_pref_opp),
            hidden: req
                .hidden
                .unwrap_or_else(|| existing.is_some_and(|p| p.hidden)),
            auto_randomize_mac: req
                .auto_randomize_mac
                .unwrap_or_else(|| existing.is_some_and(|p| p.auto_randomize_mac)),
            matched_id: existing.map(|p| p.id.clone()),
        })
    }

    async fn upsert_profile(&self, params: &ResolvedConnectParams) -> AppResult<()> {
        let now = now_rfc3339();
        {
            let mut guard = self.profiles.lock().await;
            if let Some(prof) = params
                .matched_id
                .as_deref()
                .and_then(|id| guard.iter_mut().find(|p| p.id == id))
            {
                prof.security = params.security;
                if params.passphrase.is_some() {
                    prof.passphrase = params.passphrase.clone();
                }
                prof.prefer_opposite_band = params.prefer_opposite_band;
                prof.hidden = params.hidden;
                prof.auto_randomize_mac = params.auto_randomize_mac;
                prof.last_connected_at = Some(now);
            } else {
                let next_idx = guard
                    .iter()
                    .filter_map(|p| p.id.strip_prefix("wp_").and_then(|n| n.parse::<u32>().ok()))
                    .max()
                    .unwrap_or(0)
                    + 1;
                guard.push(StoredWifiWanProfile {
                    id: format!("wp_{next_idx:03}"),
                    ssid: params.ssid.clone(),
                    security: params.security,
                    passphrase: params.passphrase.clone(),
                    auto_join: true,
                    priority: 100,
                    prefer_opposite_band: params.prefer_opposite_band,
                    hidden: params.hidden,
                    auto_randomize_mac: params.auto_randomize_mac,
                    last_connected_at: Some(now),
                });
            }
        }
        self.persist_profiles().await
    }

    async fn persist_profiles(&self) -> AppResult<()> {
        let snapshot = self.profiles.lock().await.clone();
        write_json_atomic(
            self.data_dir.join("state/wifi_wan_profiles.json"),
            &snapshot,
            0o600,
        )
        .await
    }
}

pub fn band_from_freq(freq_mhz: u32) -> WifiBand {
    if freq_mhz >= 4900 {
        WifiBand::FiveGhz
    } else {
        WifiBand::TwoFourGhz
    }
}

pub use crate::net::wifi_acs::freq_for_channel as channel_to_freq_mhz;

pub fn is_opposite_band(sta_band: WifiBand, ap_channel: Option<u16>) -> bool {
    let ap_is_5g = ap_channel.is_none_or(|ch| ch > 14);
    matches!(
        (sta_band, ap_is_5g),
        (WifiBand::TwoFourGhz, true) | (WifiBand::FiveGhz, false)
    )
}

pub fn detect_concurrency(
    sta_freq_mhz: Option<u32>,
    ap_channel: Option<u16>,
) -> WifiConcurrencyMode {
    let (Some(sta_freq), Some(ap_ch)) = (sta_freq_mhz, ap_channel) else {
        return WifiConcurrencyMode::Idle;
    };
    let Some(ap_freq) = channel_to_freq_mhz(ap_ch) else {
        return WifiConcurrencyMode::Idle;
    };
    if band_from_freq(sta_freq) != band_from_freq(ap_freq) {
        WifiConcurrencyMode::Dbdc
    } else if sta_freq == ap_freq {
        WifiConcurrencyMode::Scc
    } else {
        WifiConcurrencyMode::Mcc
    }
}

pub fn parse_scan_results(
    raw: &str,
    saved_ssids: &[String],
    ap_channel: Option<u16>,
) -> Vec<InternalScanEntry> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("BSSID")
            || trimmed.starts_with("No scan results")
        {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let (Some(bssid), Some(freq_s), Some(rssi_s), Some(_age)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(freq_mhz), Ok(rssi_dbm)) = (freq_s.parse::<u32>(), rssi_s.parse::<i32>()) else {
            continue;
        };
        let after_age = parts.collect::<Vec<_>>().join(" ");
        let (ssid, flags) = split_ssid_and_flags(&after_age);
        if ssid.is_empty() || ssid == "<redacted>" || ssid == "<unknown ssid>" {
            continue;
        }
        let (security, is_owe) = parse_security_flags(flags);
        let band = band_from_freq(freq_mhz);
        entries.push(InternalScanEntry {
            network: WifiScanNetwork {
                saved: saved_ssids.iter().any(|s| s == ssid),
                ssid: ssid.to_string(),
                bssid_masked: LogRedactor::mask_mac(bssid),
                band,
                freq_mhz,
                rssi_dbm,
                security,
                dbdc_preferred: is_opposite_band(band, ap_channel),
            },
            raw_bssid: bssid.to_string(),
            is_owe,
        });
    }
    entries.sort_by(|a, b| {
        b.network
            .dbdc_preferred
            .cmp(&a.network.dbdc_preferred)
            .then_with(|| b.network.rssi_dbm.cmp(&a.network.rssi_dbm))
    });
    entries
}

pub fn deduplicate_scan_networks(entries: &[InternalScanEntry]) -> Vec<WifiScanNetwork> {
    let mut seen = HashSet::new();
    entries
        .iter()
        .filter(|e| seen.insert(e.network.ssid.as_str()))
        .map(|e| e.network.clone())
        .collect()
}

fn split_ssid_and_flags(rest: &str) -> (&str, &str) {
    let trimmed = rest.trim();
    if let Some(idx) = trimmed.rfind(" [") {
        let mut start = idx + 1;
        while let Some(prev) = trimmed[..start].rfind('[') {
            if trimmed[prev..start].trim_end().ends_with(']') {
                start = prev;
            } else {
                break;
            }
        }
        return (trimmed[..start].trim(), trimmed[start..].trim());
    }
    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        return ("", trimmed);
    }
    (trimmed, "")
}

fn parse_security_flags(flags: &str) -> (WifiSecurity, bool) {
    let upper = flags.to_ascii_uppercase();
    let is_owe = upper.contains("OWE");
    if upper.contains("EAP") {
        (WifiSecurity::Enterprise, false)
    } else if upper.contains("SAE") && (upper.contains("WPA2") || upper.contains("PSK")) {
        (WifiSecurity::Wpa2Wpa3, false)
    } else if upper.contains("SAE") {
        (WifiSecurity::Wpa3, false)
    } else if upper.contains("WPA2") || upper.contains("RSN") || upper.contains("WPA") {
        if is_owe {
            (WifiSecurity::Open, true)
        } else {
            (WifiSecurity::Wpa2, false)
        }
    } else if upper.contains("WEP") {
        (WifiSecurity::Wep, false)
    } else {
        (WifiSecurity::Open, is_owe)
    }
}

pub fn select_best_bssid(
    entries: &[InternalScanEntry],
    ssid: &str,
    explicit_bssid: Option<&str>,
    prefer_opposite_band: bool,
    ap_channel: Option<u16>,
) -> Option<String> {
    if let Some(b) = explicit_bssid.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(b.to_string());
    }
    entries
        .iter()
        .filter(|e| e.network.ssid == ssid)
        .max_by_key(|e| {
            let opp = prefer_opposite_band && is_opposite_band(e.network.band, ap_channel);
            (opp, e.network.rssi_dbm)
        })
        .map(|e| e.raw_bssid.clone())
}

fn clean_ssid(raw: &str) -> Option<String> {
    let ssid = raw.trim().trim_matches('"');
    (!ssid.is_empty() && ssid != "<unknown ssid>").then(|| ssid.to_string())
}

pub fn parse_wifi_status(raw: &str) -> WifiLinkInfo {
    let mut info = WifiLinkInfo::default();
    for t in raw.lines().map(str::trim) {
        if t.eq_ignore_ascii_case("Wifi is enabled") {
            info.radio_enabled = true;
        } else if t.eq_ignore_ascii_case("Wifi is disabled") {
            info.radio_enabled = false;
        } else if let Some(rest) = t.strip_prefix("Wifi is connected to ") {
            info.radio_enabled = true;
            if let Some(ssid) = clean_ssid(rest) {
                info.connected_ssid = Some(ssid);
            }
        } else if t.starts_with("WifiInfo:") {
            info.radio_enabled = true;
            if let Some(ssid) = extract_field(t, "SSID:").and_then(clean_ssid) {
                info.connected_ssid = Some(ssid);
            }
            info.rssi_dbm = extract_field(t, "RSSI:").and_then(|s| s.parse().ok());
            info.link_speed_mbps = extract_field(t, "Link speed:")
                .and_then(|s| s.trim_end_matches("Mbps").trim().parse().ok());
            info.freq_mhz = extract_field(t, "Frequency:")
                .and_then(|s| s.trim_end_matches("MHz").trim().parse().ok());
            info.score = extract_field(t, "score:")
                .or_else(|| extract_field(t, "Score:"))
                .and_then(|s| s.parse().ok());
        }
    }
    info
}

fn extract_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let start = line.find(key)? + key.len();
    let rest = line[start..].trim_start();
    let end = rest.find(',').unwrap_or(rest.len());
    let val = rest[..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

pub fn find_network_id(list_networks_out: &str, ssid: &str) -> Option<u32> {
    for line in list_networks_out.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("Network Id")
            || trimmed.starts_with("No networks")
        {
            continue;
        }
        let mut cols = trimmed.split_whitespace();
        let id = cols.next()?.parse::<u32>().ok()?;
        let rest: Vec<&str> = cols.collect();
        if rest.len() < 2 {
            continue;
        }
        let candidate = rest[..rest.len() - 1].join(" ");
        if candidate.trim_matches('"') == ssid {
            return Some(id);
        }
    }
    None
}

fn security_to_cmd_arg(sec: WifiSecurity) -> AppResult<&'static str> {
    match sec {
        WifiSecurity::Open => Ok("open"),
        WifiSecurity::Wpa2 | WifiSecurity::Wpa2Wpa3 => Ok("wpa2"),
        WifiSecurity::Wpa3 => Ok("wpa3"),
        WifiSecurity::Wep | WifiSecurity::Enterprise => Err(AppError::bad_request(
            "WEP and Enterprise networks are not supported via CLI",
        )),
    }
}

fn sanitize_with_secret(raw: &str, secret: Option<&str>) -> String {
    let mut out = raw.to_string();
    if let Some(s) = secret.filter(|p| !p.is_empty()) {
        out = out.replace(s, "[REDACTED]");
    }
    LogRedactor::redact(&out)
}

#[cfg(test)]
#[path = "wifi_sta_tests.rs"]
mod tests;
