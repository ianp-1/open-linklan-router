use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use crate::cache::TtlCache;
use crate::config::{fast_sync_enabled, write_json_atomic, DEFAULT_WLAN_DRIVER_PROC};
use crate::error::AppResult;
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{SoftApConfig, SoftApTxPower, SoftApUpdateRequest};

pub use super::softap_radio::apply_mt6635_perf_mode;
use super::softap_radio::{
    ap_sysfs_link_state, apply_ap_isolation, apply_hostapd_status, apply_kte_softap_hostapd_props,
    apply_mt6635_tx_power, apply_mt6635_wlan_cfg, apply_softap_xml, build_chan_switch_args,
    build_softap_broadcast_args, default_softap_config, effective_tx_power_dbm,
    hostapd_5ghz_vht_recovery_target, is_wlan_driver_proc_writable, mask_softap_passphrase,
    validate_softap_update, BOOTSTUB_RECEIVER, BOOTSTUB_SOFTAP_ACTION,
};
use super::tuner::is_external_power_online;
use super::util::{load_json_opt, HostapdCliProbe};

const DEFAULT_WLAN_PROC_DIR: &str = "/proc/net/wlan";

#[derive(Clone)]
pub struct SoftApManager {
    runner: BinRunner,
    data_dir: PathBuf,
    sysfs_root: PathBuf,
    hostapd_ctrl_dir: String,
    softap_xml_path: PathBuf,
    wlan_proc_dir: PathBuf,
    wlan_driver_proc: PathBuf,
    wlan_driver_lock: Arc<std::sync::Mutex<()>>,
    logs: LogRing,
    cached: Arc<Mutex<Option<SoftApConfig>>>,
    status_cache: Arc<TtlCache<SoftApConfig>>,
    hostapd_probe: HostapdCliProbe,
    boot_ensured_once: Arc<AtomicBool>,
    tx_power_gen: Arc<AtomicU64>,
}

impl SoftApManager {
    pub fn new(
        runner: BinRunner,
        data_dir: PathBuf,
        sysfs_root: PathBuf,
        hostapd_ctrl_dir: PathBuf,
        softap_xml_path: PathBuf,
        logs: LogRing,
    ) -> Self {
        let initial = load_json_opt::<SoftApConfig>(&data_dir.join("state/softap.json"));
        Self {
            runner,
            data_dir,
            sysfs_root,
            hostapd_ctrl_dir: hostapd_ctrl_dir.to_string_lossy().into_owned(),
            softap_xml_path,
            wlan_proc_dir: PathBuf::from(DEFAULT_WLAN_PROC_DIR),
            wlan_driver_proc: PathBuf::from(DEFAULT_WLAN_DRIVER_PROC),
            wlan_driver_lock: Arc::new(std::sync::Mutex::new(())),
            logs,
            cached: Arc::new(Mutex::new(initial)),
            status_cache: Arc::new(TtlCache::new()),
            hostapd_probe: HostapdCliProbe::new(),
            boot_ensured_once: Arc::new(AtomicBool::new(false)),
            tx_power_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn with_wlan_driver_proc(
        mut self,
        driver_proc: PathBuf,
        lock: Arc<std::sync::Mutex<()>>,
    ) -> Self {
        self.wlan_driver_proc = driver_proc;
        self.wlan_driver_lock = lock;
        self
    }

    #[cfg(test)]
    pub fn with_wlan_proc_dir(mut self, dir: PathBuf) -> Self {
        self.wlan_proc_dir = dir;
        self
    }

    async fn tx_power_supported_async(&self) -> bool {
        let path = self.wlan_driver_proc.clone();
        tokio::task::spawn_blocking(move || is_wlan_driver_proc_writable(&path))
            .await
            .unwrap_or(false)
    }

    fn log_proc_task(
        &self,
        label: &str,
        ok_msg: Option<String>,
        res: Result<Result<bool, String>, tokio::task::JoinError>,
    ) -> bool {
        match res {
            Ok(Ok(true)) => {
                if let Some(msg) = ok_msg {
                    self.logs.push("INFO", "net::softap", &msg);
                }
                true
            }
            Ok(Ok(false)) => false,
            Ok(Err(e)) => {
                self.logs.push(
                    "WARN",
                    "net::softap",
                    &format!("{label} update failed: {e}"),
                );
                false
            }
            Err(e) => {
                self.logs.push(
                    "WARN",
                    "net::softap",
                    &format!("{label} task join failed: {e}"),
                );
                false
            }
        }
    }

    async fn apply_tx_power_logged(&self, level: SoftApTxPower) {
        let (path, lock) = (
            self.wlan_driver_proc.clone(),
            Arc::clone(&self.wlan_driver_lock),
        );
        let res =
            tokio::task::spawn_blocking(move || apply_mt6635_tx_power(&path, &lock, level)).await;
        self.log_proc_task(
            "MT6635 RAM-only TX power",
            Some(format!("applied MT6635 RAM-only TX power: {level:?}")),
            res,
        );
    }

    pub async fn apply_power_perf_mode(&self, on_external_power: bool) -> bool {
        let proc_dir = self.wlan_proc_dir.clone();
        let res = tokio::task::spawn_blocking(move || {
            apply_mt6635_perf_mode(&proc_dir, on_external_power)
        })
        .await;
        let mode = if on_external_power {
            "ForceEnable:1 (AC)"
        } else {
            "ForceEnable:0 (battery)"
        };
        self.log_proc_task(
            "MT6635 autoPerfCfg",
            Some(format!("applied MT6635 RAM-only autoPerfCfg: {mode}")),
            res,
        )
    }

    async fn apply_current_power_perf_mode(&self, softap_enabled: bool) {
        let on_external_power = softap_enabled && is_external_power_online(&self.sysfs_root);
        let _ = self.apply_power_perf_mode(on_external_power).await;
    }

    async fn sync_regulatory_country_for(&self, cfg: &SoftApConfig) -> Option<String> {
        super::wifi_acs::sync_regulatory_country_with_proc(
            &self.runner,
            cfg.country_code.as_deref(),
            cfg.auto_country.unwrap_or(true),
            &self.wlan_proc_dir,
            &self.wlan_driver_proc,
            &self.wlan_driver_lock,
            &self.logs,
        )
        .await
    }

    async fn apply_wlan_cfg_logged(&self, cfg: &SoftApConfig) {
        let (proc_dir, band, width, hw_mode) = (
            self.wlan_proc_dir.clone(),
            cfg.band,
            cfg.channel_width,
            cfg.hw_mode,
        );
        let res = tokio::task::spawn_blocking(move || {
            apply_mt6635_wlan_cfg(&proc_dir, band, width, hw_mode).map(|v| !v.is_empty())
        })
        .await;
        self.log_proc_task(
            "MT6635 wlan cfg",
            Some(format!(
                "applied MT6635 wlan cfg ({band:?}/{width:?}/{hw_mode:?})"
            )),
            res,
        );
    }

    async fn recover_5ghz_vht_if_needed(&self, cfg: &SoftApConfig) {
        if !self
            .hostapd_probe
            .check_async(&self.runner, &self.hostapd_ctrl_dir)
            .await
        {
            return;
        }
        let Some(status_out) = self.hostapd_status_out().await else {
            return;
        };
        let Some((ch, freq)) = hostapd_5ghz_vht_recovery_target(&status_out, cfg) else {
            return;
        };
        let args = build_chan_switch_args(
            &self.hostapd_ctrl_dir,
            "5",
            ch,
            freq,
            cfg.channel_width,
            cfg.hw_mode,
        );
        match self.runner.run_ok("hostapd_cli", args).await {
            Ok(_) => self.logs.push(
                "INFO",
                "net::softap",
                &format!(
                    "restored 5 GHz 802.11ac (VHT) on ap0 ch {ch} ({freq} MHz) via hitless CSA"
                ),
            ),
            Err(e) => self.logs.push(
                "WARN",
                "net::softap",
                &format!("5 GHz 802.11ac (VHT) CSA recovery on ch {ch} failed: {e}"),
            ),
        }
    }

    pub fn invalidate_cache(&self) {
        self.status_cache.invalidate();
        self.hostapd_probe.invalidate();
    }

    async fn hostapd_status_out(&self) -> Option<String> {
        self.runner
            .run_ok("hostapd_cli", ["-p", &self.hostapd_ctrl_dir, "status"])
            .await
            .ok()
    }

    async fn broadcast_enabled(&self, enabled: bool) -> AppResult<String> {
        self.runner
            .run_ok(
                "am",
                [
                    "broadcast",
                    "-a",
                    BOOTSTUB_SOFTAP_ACTION,
                    "-n",
                    BOOTSTUB_RECEIVER,
                    "--ez",
                    "enabled",
                    if enabled { "true" } else { "false" },
                ],
            )
            .await
    }

    async fn reapply_post_restart(&self, reapply_tx: bool, reapply_iso: bool, log_iso_err: bool) {
        let settle = if fast_sync_enabled() {
            Duration::from_millis(25)
        } else {
            Duration::from_millis(1500)
        };
        tokio::time::sleep(settle).await;
        if let Some(cur) = self.cached.lock().await.clone().filter(|c| c.enabled) {
            // Re-sync regulatory country AFTER SoftAP start/reconfigure so MT6635 doesn't
            // revert `/proc/net/wlan/country` back to `"00"` (`12336`) World Safe Mode, then
            // re-apply power-aware perf mode, 5 GHz VHT compat check, TX power, and ap_isolate.
            let _ = self.sync_regulatory_country_for(&cur).await;
            self.apply_current_power_perf_mode(true).await;
            self.recover_5ghz_vht_if_needed(&cur).await;
            if reapply_tx {
                self.apply_tx_power_logged(cur.tx_power).await;
            }
            if reapply_iso && cur.ap_isolate {
                if let Err(e) = apply_ap_isolation(&self.runner, &self.hostapd_ctrl_dir, true).await
                {
                    if log_iso_err {
                        self.logs.push(
                            "WARN",
                            "net::softap",
                            &format!("post-restart ap_isolate reapply failed: {e}"),
                        );
                    }
                }
            }
        }
    }

    pub async fn has_live_softap(&self) -> bool {
        let skip = !self
            .hostapd_probe
            .check_async(&self.runner, &self.hostapd_ctrl_dir)
            .await;
        self.has_live_softap_inner(skip).await
    }

    async fn has_live_softap_inner(&self, skip_hostapd: bool) -> bool {
        if let Some(up) = ap_sysfs_link_state(&self.sysfs_root) {
            return up;
        }
        if !skip_hostapd
            && self
                .hostapd_status_out()
                .await
                .is_some_and(|out| hostapd_is_enabled(&out))
        {
            return true;
        }
        self.runner
            .run_ok("ip", ["-4", "-o", "addr", "show", "dev", "ap0"])
            .await
            .is_ok_and(|out| out.contains("inet "))
    }

    pub async fn ensure_started_once(&self) -> bool {
        if self.boot_ensured_once.load(Ordering::Acquire) {
            return true;
        }
        let persisted = self.cached.lock().await.clone();
        let gen_before = self.tx_power_gen.load(Ordering::Acquire);
        if persisted.as_ref().is_some_and(|c| !c.enabled) {
            self.boot_ensured_once.store(true, Ordering::Release);
            return true;
        }
        if self.has_live_softap().await {
            // Only apply boot-time radio tuning if no concurrent `update_softap`/`set_enabled`
            // already took ownership while `has_live_softap()` was awaiting.
            if !self.boot_ensured_once.swap(true, Ordering::AcqRel)
                && self.tx_power_gen.load(Ordering::Acquire) == gen_before
            {
                if let Some(ref cfg) = persisted {
                    let _ = self.sync_regulatory_country_for(cfg).await;
                    self.apply_current_power_perf_mode(true).await;
                    self.recover_5ghz_vht_if_needed(cfg).await;
                    if self.tx_power_supported_async().await
                        && self.tx_power_gen.load(Ordering::Acquire) == gen_before
                    {
                        self.apply_tx_power_logged(cfg.tx_power).await;
                    }
                }
            }
            return true;
        }
        if persisted
            .as_ref()
            .is_some_and(|c| c.auto_shutdown_minutes > 0)
        {
            self.boot_ensured_once.store(true, Ordering::Release);
            return true;
        }
        if ap_sysfs_link_state(&self.sysfs_root) == Some(false)
            && self
                .hostapd_probe
                .check_sync(&self.runner, &self.hostapd_ctrl_dir)
            && self
                .hostapd_status_out()
                .await
                .is_some_and(|out| hostapd_is_enabled(&out))
        {
            let _ = self.runner.setprop("ctl.stop", "hostapd").await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            self.logs.push(
                "INFO",
                "net::softap",
                "stopped orphaned hostapd while ap0 was down",
            );
        }
        if let Some(ref cfg) = persisted {
            self.apply_wlan_cfg_logged(cfg).await;
            apply_kte_softap_hostapd_props(&self.runner, cfg).await;
        }
        let res = self.broadcast_enabled(true).await;
        self.invalidate_cache();
        match res {
            Ok(_) => self
                .logs
                .push("INFO", "net::softap", "softap boot-ensure broadcast sent"),
            Err(e) => self.logs.push(
                "WARN",
                "net::softap",
                &format!("softap boot-ensure broadcast failed: {e}"),
            ),
        }
        false
    }

    pub async fn run_acs(
        &self,
        req: crate::types::WifiAcsRequest,
        wlan0_5ghz_sta_active: bool,
    ) -> AppResult<crate::types::WifiAcsResponse> {
        let cfg = self.load_existing_config().await;
        let engine = super::wifi_acs::WifiAcsEngine::new(
            self.runner.clone(),
            self.hostapd_ctrl_dir.clone(),
            self.logs.clone(),
        );
        let resp = engine
            .run_with_radio(
                req,
                cfg.band,
                cfg.channel_width,
                cfg.hw_mode,
                wlan0_5ghz_sta_active,
            )
            .await?;
        if resp.switched {
            self.invalidate_cache();
        }
        Ok(resp)
    }

    pub async fn sync_boot_radio(&self) {
        let cfg = self.load_existing_config().await;
        let _ = self.sync_regulatory_country_for(&cfg).await;
        self.apply_wlan_cfg_logged(&cfg).await;
        self.apply_current_power_perf_mode(cfg.enabled).await;
    }

    pub fn spawn_boot_ensure(&self) {
        let mgr = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            mgr.sync_boot_radio().await;
            for _ in 0..8 {
                if mgr.ensure_started_once().await {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                if mgr.boot_ensured_once.load(Ordering::Acquire) {
                    break;
                }
                let _ = mgr.ensure_started_once().await;
            }
        });
    }

    async fn load_existing_config(&self) -> SoftApConfig {
        if let Some(existing) = self.cached.lock().await.clone() {
            return existing;
        }
        let mut base = default_softap_config();
        let xml_path = self.softap_xml_path.clone();
        if let Ok(Ok(xml)) =
            tokio::task::spawn_blocking(move || std::fs::read_to_string(xml_path)).await
        {
            apply_softap_xml(&mut base, &xml);
        }
        base
    }

    pub async fn get_softap(&self) -> AppResult<SoftApConfig> {
        let this = self.clone();
        self.status_cache
            .get_or_try_load(Duration::from_secs(10), || async move {
                let run_hostapd = this
                    .hostapd_probe
                    .check_async(&this.runner, &this.hostapd_ctrl_dir)
                    .await;
                let xml_path = this.softap_xml_path.clone();
                let (cached, status_out, xml_res, tx_power_supported) = tokio::join!(
                    async { this.cached.lock().await.clone() },
                    async {
                        if run_hostapd {
                            this.hostapd_status_out().await.unwrap_or_default()
                        } else {
                            String::new()
                        }
                    },
                    tokio::task::spawn_blocking(move || std::fs::read_to_string(xml_path)),
                    this.tx_power_supported_async(),
                );
                let mut cfg = cached.unwrap_or_else(default_softap_config);
                if let Ok(Ok(xml)) = xml_res {
                    apply_softap_xml(&mut cfg, &xml);
                }
                let mut hostapd_probe = cfg.clone();
                hostapd_probe.tx_power_dbm = None;
                let saw_hostapd = apply_hostapd_status(&mut hostapd_probe, &status_out);
                let raw_hw_dbm = if saw_hostapd {
                    cfg.enabled = hostapd_probe.enabled;
                    cfg.ssid = hostapd_probe.ssid;
                    cfg.channel = hostapd_probe.channel;
                    cfg.band = hostapd_probe.band;
                    hostapd_probe.tx_power_dbm
                } else {
                    cfg.enabled = this.has_live_softap_inner(true).await;
                    None
                };
                if saw_hostapd && ap_sysfs_link_state(&this.sysfs_root) == Some(false) {
                    cfg.enabled = false;
                }
                cfg.tx_power_supported = tx_power_supported;
                cfg.tx_power_dbm = effective_tx_power_dbm(
                    cfg.tx_power,
                    tx_power_supported,
                    raw_hw_dbm.or(cfg.tx_power_dbm),
                );
                cfg.passphrase_masked = mask_softap_passphrase(&cfg.passphrase);
                Ok(cfg)
            })
            .await
    }

    pub async fn set_enabled(&self, enabled: bool) -> AppResult<SoftApConfig> {
        let mut cfg = self.load_existing_config().await;
        let tx_power_supported = self.tx_power_supported_async().await;
        cfg.enabled = enabled;
        cfg.tx_power_supported = tx_power_supported;
        cfg.tx_power_dbm =
            effective_tx_power_dbm(cfg.tx_power, tx_power_supported, cfg.tx_power_dbm);
        cfg.passphrase_masked = mask_softap_passphrase(&cfg.passphrase);
        if !enabled {
            self.boot_ensured_once.store(true, Ordering::Release);
        }

        *self.cached.lock().await = Some(cfg.clone());
        self.status_cache.set(cfg.clone());
        write_json_atomic(self.data_dir.join("state/softap.json"), &cfg, 0o600).await?;

        if enabled {
            let _ = self.sync_regulatory_country_for(&cfg).await;
            self.apply_wlan_cfg_logged(&cfg).await;
            apply_kte_softap_hostapd_props(&self.runner, &cfg).await;
        }
        self.apply_current_power_perf_mode(enabled).await;
        let enabled_str = if enabled { "true" } else { "false" };
        match self.broadcast_enabled(enabled).await {
            Ok(_) => self.logs.push(
                "INFO",
                "net::softap",
                &format!("softap set_enabled={enabled_str} broadcast sent"),
            ),
            Err(e) => self.logs.push(
                "WARN",
                "net::softap",
                &format!("softap set_enabled={enabled_str} broadcast failed: {e}"),
            ),
        }
        if enabled {
            let mgr = self.clone();
            let reapply_iso = cfg.ap_isolate;
            tokio::spawn(async move {
                mgr.reapply_post_restart(tx_power_supported, reapply_iso, false)
                    .await;
            });
        }
        Ok(cfg)
    }

    pub async fn update_softap(&self, req: SoftApUpdateRequest) -> AppResult<SoftApConfig> {
        let was_cached = self.cached.lock().await.is_some();
        let existing = self.load_existing_config().await;
        let tx_power_supported = self.tx_power_supported_async().await;
        let mut cfg = validate_softap_update(&req, &existing, tx_power_supported)?;

        // Refresh raw hardware max_txpower when switching to `max` so `tx_power_dbm` reflects
        // the uncapped hostapd regulatory ceiling rather than a previously cached 15/18 dBm cap.
        if tx_power_supported
            && cfg.tx_power == SoftApTxPower::Max
            && self
                .hostapd_probe
                .check_async(&self.runner, &self.hostapd_ctrl_dir)
                .await
        {
            if let Some(status_out) = self.hostapd_status_out().await {
                let mut probe = cfg.clone();
                probe.tx_power_dbm = None;
                if apply_hostapd_status(&mut probe, &status_out) {
                    cfg.tx_power_dbm =
                        effective_tx_power_dbm(cfg.tx_power, true, probe.tx_power_dbm);
                }
            }
        }

        if let Some(synced_cc) = self.sync_regulatory_country_for(&cfg).await {
            if cfg.country_code.is_none() {
                cfg.country_code = Some(synced_cc);
            }
        }

        if req.ap_isolate.is_some() || cfg.ap_isolate != existing.ap_isolate {
            apply_ap_isolation(&self.runner, &self.hostapd_ctrl_dir, cfg.ap_isolate).await?;
        }

        let only_tx_power_changed = was_cached && non_tx_fields_equal(&existing, &cfg);
        if !only_tx_power_changed {
            self.apply_wlan_cfg_logged(&cfg).await;
            if cfg.enabled {
                apply_kte_softap_hostapd_props(&self.runner, &cfg).await;
            }
            self.apply_current_power_perf_mode(cfg.enabled).await;
        }

        self.boot_ensured_once.store(true, Ordering::Release);
        self.tx_power_gen.fetch_add(1, Ordering::AcqRel);
        if tx_power_supported {
            self.apply_tx_power_logged(cfg.tx_power).await;
        }

        *self.cached.lock().await = Some(cfg.clone());
        self.status_cache.set(cfg.clone());
        write_json_atomic(self.data_dir.join("state/softap.json"), &cfg, 0o600).await?;

        if only_tx_power_changed {
            return Ok(cfg);
        }

        let cfg_for_bcast = cfg.clone();
        let mgr = self.clone();
        // Spawn after HTTP response flushes so TetheringManager restart does not drop the reply.
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let res = if !cfg_for_bcast.enabled {
                mgr.broadcast_enabled(false).await
            } else {
                mgr.runner
                    .run_ok("am", build_softap_broadcast_args(&cfg_for_bcast))
                    .await
            };
            if let Err(e) = res {
                mgr.logs.push(
                    "WARN",
                    "net::softap",
                    &format!("boot-stub broadcast failed: {e}"),
                );
            }
            if cfg_for_bcast.enabled {
                mgr.reapply_post_restart(tx_power_supported, cfg_for_bcast.ap_isolate, true)
                    .await;
            }
        });

        Ok(cfg)
    }
}

fn hostapd_is_enabled(status_out: &str) -> bool {
    status_out
        .lines()
        .any(|l| l.trim().eq_ignore_ascii_case("state=ENABLED"))
}

fn non_tx_fields_equal(a: &SoftApConfig, b: &SoftApConfig) -> bool {
    a.enabled
        && b.enabled
        && a.ssid == b.ssid
        && a.passphrase == b.passphrase
        && a.security_type == b.security_type
        && a.band == b.band
        && a.channel == b.channel
        && a.hidden == b.hidden
        && a.max_clients == b.max_clients
        && a.ap_isolate == b.ap_isolate
        && a.auto_shutdown_minutes == b.auto_shutdown_minutes
        && a.channel_width == b.channel_width
        && a.hw_mode == b.hw_mode
        && a.country_code == b.country_code
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{SoftApBand, SoftApChannelWidth, SoftApHwMode, SoftApSecurityType};
    use std::path::Path;

    fn test_update_req() -> SoftApUpdateRequest {
        SoftApUpdateRequest {
            enabled: Some(true),
            ssid: "RouterAP".to_string(),
            passphrase: Some("ValidPass123!".to_string()),
            security_type: Some(SoftApSecurityType::Wpa2Wpa3),
            band: SoftApBand::FiveGhz,
            channel: 149,
            hidden: false,
            max_clients: 12,
            ap_isolate: None,
            auto_shutdown_minutes: Some(30),
            tx_power: None,
            channel_width: Some(SoftApChannelWidth::Mhz40),
            hw_mode: Some(SoftApHwMode::Mode11ax),
            country_code: Some("US".to_string()),
            bandwidth_80mhz: None,
            auto_country: None,
        }
    }

    #[cfg(unix)]
    fn make_mgr(dir: &Path, stubs: &[(&str, &str)]) -> SoftApManager {
        let bin = dir.join("bin");
        crate::test_support::write_sh_stubs(&bin, stubs);
        SoftApManager::new(
            BinRunner::new(&bin),
            dir.to_path_buf(),
            dir.join("sys"),
            dir.join("ctrl"),
            dir.join("softap.xml"),
            LogRing::new(),
        )
    }

    #[cfg(unix)]
    fn log_stub(path: &Path) -> String {
        format!("#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n", path.display())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn softap_reports_live_state_and_boot_ensure_broadcasts_only_when_down() {
        let dir = tempfile::tempdir().unwrap();
        let am_log = dir.path().join("am.log");
        let live_flag = dir.path().join("hostapd_up");
        let hostapd = format!(
            "#!/bin/sh\nif [ -f \"{}\" ]; then echo 'state=ENABLED\nchannel=149\nmax_txpower=20'; exit 0; fi\nexit 1\n",
            live_flag.display()
        );
        let mgr = make_mgr(
            dir.path(),
            &[
                ("hostapd_cli", &hostapd),
                ("ip", "#!/bin/sh\nexit 1\n"),
                ("am", &log_stub(&am_log)),
            ],
        );

        assert!(!mgr.get_softap().await.unwrap().enabled);
        assert!(!mgr.ensure_started_once().await);
        let calls = std::fs::read_to_string(&am_log).unwrap();
        assert!(calls.contains("ACTION_SET_SOFTAP") && calls.contains("--ez enabled true"));
        assert!(!calls.contains("--es ssid"));

        std::fs::write(&am_log, "").unwrap();
        std::fs::write(&live_flag, "1").unwrap();
        mgr.invalidate_cache();
        let live = mgr.get_softap().await.unwrap();
        assert!(live.enabled && live.tx_power_dbm == Some(20) && !live.tx_power_supported);
        assert!(mgr.ensure_started_once().await);
        assert!(std::fs::read_to_string(&am_log).unwrap().is_empty());

        std::fs::remove_file(&live_flag).unwrap();
        mgr.invalidate_cache();
        assert!(mgr.ensure_started_once().await);
        assert!(std::fs::read_to_string(&am_log).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn orphaned_hostapd_on_down_ap0_is_detected_and_recovered() {
        let dir = tempfile::tempdir().unwrap();
        let ap_dir = dir.path().join("sys/class/net/ap0");
        std::fs::create_dir_all(&ap_dir).unwrap();
        std::fs::write(ap_dir.join("flags"), "0x1002\n").unwrap();
        std::fs::write(ap_dir.join("operstate"), "down\n").unwrap();

        let (am_log, sp_log) = (dir.path().join("am.log"), dir.path().join("setprop.log"));
        let mgr = make_mgr(
            dir.path(),
            &[
                (
                    "hostapd_cli",
                    "#!/bin/sh\necho 'state=ENABLED\nchannel=149'\n",
                ),
                ("ip", "#!/bin/sh\necho 'inet 192.168.43.1/24'\n"),
                ("am", &log_stub(&am_log)),
                ("setprop", &log_stub(&sp_log)),
            ],
        );

        assert!(!mgr.has_live_softap().await);
        assert!(!mgr.get_softap().await.unwrap().enabled);
        assert!(!mgr.ensure_started_once().await);
        assert!(std::fs::read_to_string(&sp_log)
            .unwrap()
            .contains("ctl.stop hostapd"));
        let am_calls = std::fs::read_to_string(&am_log).unwrap();
        assert!(am_calls.contains("ACTION_SET_SOFTAP") && am_calls.contains("--ez enabled true"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn up_ap0_sysfs_short_circuits_without_hostapd_cli() {
        let dir = tempfile::tempdir().unwrap();
        let ap_dir = dir.path().join("sys/class/net/ap0");
        std::fs::create_dir_all(&ap_dir).unwrap();
        std::fs::write(ap_dir.join("flags"), "0x1003\n").unwrap();
        std::fs::write(ap_dir.join("operstate"), "up\n").unwrap();

        let hostapd_log = dir.path().join("hostapd.log");
        let mgr = make_mgr(dir.path(), &[("hostapd_cli", &log_stub(&hostapd_log))]);
        assert!(mgr.has_live_softap().await);
        assert!(!hostapd_log.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn set_enabled_and_auto_shutdown_prevent_boot_watchdog_rewake() {
        let dir = tempfile::tempdir().unwrap();
        let am_log = dir.path().join("am.log");
        let mgr = make_mgr(
            dir.path(),
            &[("am", &log_stub(&am_log)), ("ip", "#!/bin/sh\nexit 1\n")],
        );
        let mut initial = default_softap_config();
        initial.ssid = "TravelAP".to_string();
        initial.passphrase = "KeepThisPassword!".to_string();
        initial.passphrase_masked = mask_softap_passphrase("KeepThisPassword!");
        initial.channel = 36;
        initial.hidden = true;
        initial.max_clients = 8;
        *mgr.cached.lock().await = Some(initial);

        let disabled = mgr.set_enabled(false).await.unwrap();
        assert!(!disabled.enabled && disabled.ssid == "TravelAP" && disabled.channel == 36);
        assert!(disabled.hidden && disabled.max_clients == 8);
        assert_eq!(disabled.passphrase, "KeepThisPassword!");

        let persisted: SoftApConfig = load_json_opt(&dir.path().join("state/softap.json")).unwrap();
        assert!(!persisted.enabled);
        let am_calls = std::fs::read_to_string(&am_log).unwrap();
        assert!(am_calls.contains("--ez enabled false") && !am_calls.contains("--es ssid"));

        std::fs::write(&am_log, "").unwrap();
        let restarted = make_mgr(dir.path(), &[]);
        assert!(restarted.ensure_started_once().await);
        assert!(std::fs::read_to_string(&am_log).unwrap().is_empty());

        let mut auto_cfg = default_softap_config();
        auto_cfg.enabled = true;
        auto_cfg.auto_shutdown_minutes = 30;
        let auto_mgr = make_mgr(dir.path(), &[]);
        *auto_mgr.cached.lock().await = Some(auto_cfg);
        assert!(auto_mgr.ensure_started_once().await);
        assert!(std::fs::read_to_string(&am_log).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn update_softap_broadcasts_all_extras_and_handles_manual_disable() {
        let dir = tempfile::tempdir().unwrap();
        let proc_dir = dir.path().join("proc_wlan");
        std::fs::create_dir_all(&proc_dir).unwrap();
        std::fs::write(proc_dir.join("cfg"), "Ap5gBw 2\n").unwrap();
        let (am_log, sp_log) = (dir.path().join("am.log"), dir.path().join("setprop.log"));
        let sp_stub = format!(
            "#!/bin/sh\necho \"$1=$2\" >> \"{}\"\nexit 0\n",
            sp_log.display()
        );
        let mgr = make_mgr(
            dir.path(),
            &[
                ("am", &log_stub(&am_log)),
                ("setprop", &sp_stub),
                ("ip", "#!/bin/sh\nexit 1\n"),
            ],
        )
        .with_wlan_proc_dir(proc_dir.clone())
        .with_wlan_driver_proc(
            proc_dir.join("driver_missing"),
            Arc::new(std::sync::Mutex::new(())),
        );

        let updated = mgr.update_softap(test_update_req()).await.unwrap();
        assert!(updated.enabled && updated.security_type == SoftApSecurityType::Wpa2Wpa3);
        assert!(
            updated.auto_shutdown_minutes == 30 && updated.country_code.as_deref() == Some("US")
        );
        assert!(!updated.tx_power_supported);

        tokio::time::sleep(Duration::from_millis(120)).await;
        let am_calls = std::fs::read_to_string(&am_log).unwrap();
        for expected in [
            "--ez enabled true",
            "--es ssid RouterAP",
            "--es passphrase ValidPass123!",
            "--es security_type wpa2_wpa3",
            "--es band 5ghz",
            "--ei channel 149",
            "--ez hidden false",
            "--ei max_clients 12",
            "--ei auto_shutdown_minutes 30",
            "--es country_code US",
        ] {
            assert!(
                am_calls.contains(expected),
                "missing '{expected}' in: {am_calls}"
            );
        }

        let cfg_map = super::super::softap_radio::read_mt6635_wlan_cfg(&proc_dir);
        assert_eq!(cfg_map.get("Ap5gBw").map(String::as_str), Some("1"));
        assert_eq!(cfg_map.get("ApHE").map(String::as_str), Some("1"));
        let setprops = std::fs::read_to_string(&sp_log).unwrap();
        for expected in [
            "kte.softap.ap_isolate=0",
            "kte.softap.force_band=2",
            "kte.softap.hw_mode=13",
            "kte.softap.channel_width=2",
        ] {
            assert!(
                setprops.contains(expected),
                "missing '{expected}' in: {setprops}"
            );
        }

        std::fs::write(&am_log, "").unwrap();
        let mut disable_req = test_update_req();
        disable_req.enabled = Some(false);
        assert!(!mgr.update_softap(disable_req).await.unwrap().enabled);
        tokio::time::sleep(Duration::from_millis(120)).await;
        let disable_calls = std::fs::read_to_string(&am_log).unwrap();
        assert!(
            disable_calls.contains("--ez enabled false") && !disable_calls.contains("--es ssid")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn update_softap_applies_ram_only_tx_power_live_without_bouncing_ap() {
        let dir = tempfile::tempdir().unwrap();
        let driver_proc = dir.path().join("wlan_driver");
        std::fs::write(&driver_proc, "").unwrap();
        let am_log = dir.path().join("am.log");
        let mgr = make_mgr(
            dir.path(),
            &[
                (
                    "hostapd_cli",
                    "#!/bin/sh\necho 'state=ENABLED\nchannel=149\nmax_txpower=20'\n",
                ),
                ("am", &log_stub(&am_log)),
                ("ip", "#!/bin/sh\nexit 1\n"),
            ],
        )
        .with_wlan_driver_proc(driver_proc.clone(), Arc::new(std::sync::Mutex::new(())));

        let initial = mgr.get_softap().await.unwrap();
        assert!(initial.tx_power_supported && initial.tx_power == SoftApTxPower::Normal);
        assert_eq!(initial.tx_power_dbm, Some(18));

        let mut req = test_update_req();
        req.tx_power = Some(SoftApTxPower::Low);
        let low = mgr.update_softap(req.clone()).await.unwrap();
        assert!(
            low.tx_power_supported
                && low.tx_power == SoftApTxPower::Low
                && low.tx_power_dbm == Some(15)
        );
        assert_eq!(
            std::fs::read_to_string(&driver_proc).unwrap(),
            "SET_PWR_CTRL _G_Scenario 1 [ALL,30]"
        );

        tokio::time::sleep(Duration::from_millis(120)).await;
        std::fs::write(&am_log, "").unwrap();

        req.tx_power = Some(SoftApTxPower::Max);
        let max = mgr.update_softap(req).await.unwrap();
        assert!(
            max.tx_power_supported
                && max.tx_power == SoftApTxPower::Max
                && max.tx_power_dbm == Some(20)
        );
        assert_eq!(
            std::fs::read_to_string(&driver_proc).unwrap(),
            "SET_PWR_CTRL _G_Scenario 0"
        );
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(std::fs::read_to_string(&am_log).unwrap().is_empty());

        std::fs::write(&driver_proc, "").unwrap();
        let restarted = make_mgr(dir.path(), &[])
            .with_wlan_driver_proc(driver_proc.clone(), Arc::new(std::sync::Mutex::new(())));
        assert!(restarted.ensure_started_once().await);
        assert_eq!(
            std::fs::read_to_string(&driver_proc).unwrap(),
            "SET_PWR_CTRL _G_Scenario 0"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn boot_ensure_and_post_restart_resync_country_perf_mode_and_5ghz_vht() {
        let dir = tempfile::tempdir().unwrap();
        let proc_dir = dir.path().join("proc_wlan");
        std::fs::create_dir_all(&proc_dir).unwrap();
        std::fs::write(proc_dir.join("country"), "Current Country Code: 12336\n").unwrap();
        std::fs::write(proc_dir.join("autoPerfCfg"), "ForceEnable:0\n").unwrap();
        std::fs::write(proc_dir.join("cfg"), "Ap5gBw 2\n").unwrap();
        let driver_proc = proc_dir.join("driver");
        std::fs::write(&driver_proc, "").unwrap();

        let ac_dir = dir.path().join("sys/class/power_supply/ac");
        std::fs::create_dir_all(&ac_dir).unwrap();
        std::fs::write(ac_dir.join("online"), "1\n").unwrap();

        let hostapd_log = dir.path().join("hostapd.log");
        let hostapd = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nif echo \"$*\" | grep -q 'status'; then\n  printf 'state=ENABLED\\nchannel=161\\nfreq=5805\\nieee80211n=1\\nieee80211ac=0\\nieee80211ax=1\\nmax_txpower=20\\n'\nfi\nexit 0\n",
            hostapd_log.display()
        );
        let iw_log = dir.path().join("iw.log");
        let mgr = make_mgr(
            dir.path(),
            &[
                ("hostapd_cli", &hostapd),
                ("iw", &log_stub(&iw_log)),
                ("cmd", "#!/bin/sh\nexit 0\n"),
                ("getprop", "#!/bin/sh\nif [ \"$1\" = 'gsm.sim.operator.iso-country' ]; then echo ',hk'; fi\nexit 0\n"),
            ],
        )
        .with_wlan_proc_dir(proc_dir.clone())
        .with_wlan_driver_proc(driver_proc.clone(), Arc::new(std::sync::Mutex::new(())));

        let mut cfg = default_softap_config();
        cfg.enabled = true;
        cfg.tx_power = SoftApTxPower::Normal;
        *mgr.cached.lock().await = Some(cfg);

        assert!(mgr.ensure_started_once().await);
        assert_eq!(
            std::fs::read_to_string(proc_dir.join("country")).unwrap(),
            "HK\n"
        );
        assert_eq!(
            std::fs::read_to_string(proc_dir.join("autoPerfCfg")).unwrap(),
            "ForceEnable:1\n"
        );
        assert_eq!(
            std::fs::read_to_string(&driver_proc).unwrap(),
            "SET_PWR_CTRL _G_Scenario 1 [ALL,36]"
        );
        let hcalls = std::fs::read_to_string(&hostapd_log).unwrap();
        assert!(
            hcalls.contains(
                "chan_switch 5 5805 center_freq1=5775 bandwidth=80 sec_channel_offset=-1 ht vht"
            ),
            "expected VHT recovery CSA, got: {hcalls}"
        );
        assert!(std::fs::read_to_string(&iw_log)
            .unwrap()
            .contains("reg set HK"));

        // Switching to battery sets autoPerfCfg back to ForceEnable:0.
        std::fs::write(ac_dir.join("online"), "0\n").unwrap();
        mgr.sync_boot_radio().await;
        assert_eq!(
            std::fs::read_to_string(proc_dir.join("autoPerfCfg")).unwrap(),
            "ForceEnable:0\n"
        );

        // Simulate MT6635 resetting country back to "00" (12336) on SoftAP restart;
        // reapply_post_restart must restore country, AC perf mode, and TX power.
        std::fs::write(ac_dir.join("online"), "1\n").unwrap();
        std::fs::write(proc_dir.join("country"), "Current Country Code: 12336\n").unwrap();
        std::fs::write(proc_dir.join("autoPerfCfg"), "ForceEnable:0\n").unwrap();
        std::fs::write(&driver_proc, "").unwrap();
        mgr.reapply_post_restart(true, false, false).await;
        assert_eq!(
            std::fs::read_to_string(proc_dir.join("country")).unwrap(),
            "HK\n"
        );
        assert_eq!(
            std::fs::read_to_string(proc_dir.join("autoPerfCfg")).unwrap(),
            "ForceEnable:1\n"
        );
        assert_eq!(
            std::fs::read_to_string(&driver_proc).unwrap(),
            "SET_PWR_CTRL _G_Scenario 1 [ALL,36]"
        );
    }
}
