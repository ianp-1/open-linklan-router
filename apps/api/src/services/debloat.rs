use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};

use super::save_agent_config;
use crate::config::{write_atomic_bytes, AgentConfig};
use crate::error::{AppError, AppResult};
use crate::net::firewall::{ensure_rule, remove_rule};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{DebloatPreset, DebloatStatus, DebloatTarget, DebloatUpdateRequest};

#[derive(Clone, Copy)]
pub(super) struct TargetDef {
    pub(super) id: &'static str,
    pub(super) kind: &'static str,
    pub(super) tier: u8,
    pub(super) title: &'static str,
    pub(super) pss_mb: f64,
    pub(super) warning: Option<&'static str>,
}

// Keep explicit `TargetDef { id, kind, tier, title, pss_mb, warning }` literals so
// `scripts/verify-rc-debloat.py` can statically cross-check every entry against the OEM init graph.
#[rustfmt::skip]
pub(super) const DEBLOAT_CATALOG: &[TargetDef] = &[
    TargetDef { id: "com.android.launcher3", kind: "apk", tier: 1, title: "Stock Quickstep Launcher", pss_mb: 59.0, warning: None },
    TargetDef { id: "com.android.inputmethod.latin", kind: "apk", tier: 1, title: "AOSP LatinIME Keyboard", pss_mb: 28.4, warning: None },
    TargetDef { id: "com.android.cellbroadcastreceiver.module", kind: "apk", tier: 1, title: "Cell Broadcast Receiver", pss_mb: 15.9, warning: None },
    TargetDef { id: "com.android.provision", kind: "apk", tier: 1, title: "First-Boot Provisioning", pss_mb: 12.6, warning: None },
    TargetDef { id: "com.android.quicksearchbox", kind: "apk", tier: 1, title: "Quick Search Box", pss_mb: 12.1, warning: None },
    TargetDef { id: "vendor.drm-clearkey-hal-1-3", kind: "init_service", tier: 1, title: "ClearKey DRM HAL", pss_mb: 1.3, warning: None },
    TargetDef { id: "vendor.drm-widevine-hal-1-3", kind: "init_service", tier: 1, title: "Widevine DRM HAL", pss_mb: 1.2, warning: None },
    TargetDef { id: "vendor.cas-hal-1-2", kind: "init_service", tier: 1, title: "CAS HAL", pss_mb: 0.9, warning: None },
    TargetDef { id: "neuralnetworks_hal_service_mtk_neuron", kind: "init_service", tier: 1, title: "MTK Neuron NN HAL", pss_mb: 14.0, warning: None },
    TargetDef { id: "camerahalserver", kind: "init_service", tier: 1, title: "Camera HAL", pss_mb: 8.5, warning: None },
    TargetDef { id: "emsvr_user", kind: "init_service", tier: 1, title: "MTK Engineer Mode Daemon", pss_mb: 5.4, warning: None },
    TargetDef { id: "vtservice", kind: "init_service", tier: 1, title: "Video Telephony Service", pss_mb: 4.4, warning: None },
    TargetDef { id: "cameraserver", kind: "init_service", tier: 1, title: "Camera Server", pss_mb: 3.6, warning: None },
    TargetDef { id: "getgameserver", kind: "init_service", tier: 1, title: "MTK Game Server", pss_mb: 2.8, warning: None },
    TargetDef { id: "gbe", kind: "init_service", tier: 1, title: "GBE Daemon", pss_mb: 1.2, warning: None },
    TargetDef { id: "mtk_hal_vpu", kind: "init_service", tier: 1, title: "MTK VPU HAL", pss_mb: 1.0, warning: None },
    TargetDef { id: "vpud", kind: "init_service", tier: 1, title: "VPU Daemon", pss_mb: 1.0, warning: None },
    TargetDef { id: "vtservice_hidl", kind: "init_service", tier: 1, title: "VT HIDL Service", pss_mb: 1.0, warning: None },
    TargetDef { id: "eara-io", kind: "init_service", tier: 1, title: "EARA IO Daemon", pss_mb: 0.9, warning: None },
    TargetDef { id: "agpsd", kind: "init_service", tier: 1, title: "AGPS Daemon", pss_mb: 2.7, warning: None },
    TargetDef { id: "mnld", kind: "init_service", tier: 1, title: "MTK Navigation Daemon", pss_mb: 1.7, warning: None },
    TargetDef { id: "lbs_dbg", kind: "init_service", tier: 1, title: "LBS Debug Daemon", pss_mb: 1.0, warning: None },
    TargetDef { id: "emdlogger1", kind: "init_service", tier: 1, title: "Modem Debug Logger", pss_mb: 0.9, warning: None },
    TargetDef { id: "traced", kind: "init_service", tier: 1, title: "Perfetto Traced", pss_mb: 0.8, warning: None },
    TargetDef { id: "traced_probes", kind: "init_service", tier: 1, title: "Perfetto Probes", pss_mb: 0.8, warning: None },
    TargetDef { id: "mobile_log_d", kind: "init_service", tier: 1, title: "MTK Mobile Log Daemon", pss_mb: 0.8, warning: None },
    TargetDef { id: "bt_dump", kind: "init_service", tier: 1, title: "Bluetooth Dump Daemon", pss_mb: 0.7, warning: None },
    TargetDef { id: "wifi_dump", kind: "init_service", tier: 1, title: "Wi-Fi Dump Daemon", pss_mb: 0.7, warning: None },
    TargetDef { id: "connsyslogger", kind: "init_service", tier: 1, title: "Connsys Logger", pss_mb: 0.6, warning: None },
    TargetDef { id: "cn.kte.mifi", kind: "apk", tier: 2, title: "Stock Front LCD & :8882 API", pss_mb: 67.0, warning: Some("Replaced by apps/lcd (<= 25 MB PSS). Re-enabling restores stock LCD and :8882 firewalled on LAN.") },
    TargetDef { id: "com.linksfield.android.euicc", kind: "apk", tier: 2, title: "LinksField BLE eSIM Stack", pss_mb: 14.4, warning: Some("Suspends stock Bluetooth GATT eSIM service; apps/api native SGP.22 remains active.") },
    TargetDef { id: "com.android.bluetooth", kind: "apk", tier: 2, title: "Android Bluetooth Stack", pss_mb: 35.2, warning: Some("Suspends Bluetooth radio alongside LinksField BLE.") },
    TargetDef { id: "bluetooth-1-0", kind: "init_service", tier: 2, title: "Bluetooth HAL", pss_mb: 1.4, warning: Some("RAM-only ctl.stop; automatically restored on reboot.") },
    TargetDef { id: "boa", kind: "init_service", tier: 2, title: "Stock :80 Web Server", pss_mb: 0.72, warning: Some("RAM-only ctl.stop; automatically restored on reboot.") },
    TargetDef { id: "vendor.vibrator-default", kind: "init_service", tier: 2, title: "MediaTek Vibrator HAL (android.hardware.vibrator-service.mediatek)", pss_mb: 4.8, warning: Some("Confirmed no physical vibrator on LA7-5G (~4.8 MB RSS). RAM-only ctl.stop; automatically restored on reboot.") },
    TargetDef { id: "zygote_secondary", kind: "init_service", tier: 3, title: "32-bit Secondary Zygote", pss_mb: 46.7, warning: Some("Tier 3 opt-in (HIL-verified 0 child processes; all router apps are 64-bit). Strictly ctl.stop only (never kill due to onrestart restart zygote); restored on reboot.") },
    TargetDef { id: "com.android.providers.media.module", kind: "apk", tier: 3, title: "MediaProvider FUSE Storage", pss_mb: 44.0, warning: Some("Tier 3 HIL-gated: system_server holds BIND_AUTO_CREATE FUSE mount on /storage/emulated.") },
    TargetDef { id: "com.android.systemui", kind: "apk", tier: 3, title: "Android System UI", pss_mb: 84.8, warning: Some("Tier 3 opt-in (PERSISTENT; system_server binds KeyguardService/ImageWallpaper). Verify wake/sleep and apps/lcd stay healthy; reversible via pm enable or uninstall.sh.") },
    TargetDef { id: "com.mediatek.ims", kind: "apk", tier: 3, title: "MediaTek IMS Service", pss_mb: 24.0, warning: Some("Tier 3 opt-in (com.android.phone holds PER binding to MtkDynamicImsService). Keep enabled if carrier uses SMS-over-IMS on LTE/5G SA; reversible via pm enable or uninstall.sh.") },
    TargetDef { id: "com.android.se", kind: "apk", tier: 3, title: "Android Secure Element Service", pss_mb: 10.8, warning: Some("Tier 3 opt-in (0 open SE channels on LA7-5G). Verify SIM/eSIM carrier applet access stays healthy; reversible via pm enable or uninstall.sh.") },
    TargetDef { id: "mtk_secure_element_hal_service", kind: "init_service", tier: 3, title: "MediaTek Secure Element HAL", pss_mb: 2.4, warning: Some("Tier 3 opt-in (no init onrestart rules; 0 open SE channels on LA7-5G). RAM-only ctl.stop; automatically restored on reboot or uninstall.sh.") },
];

/// Init services that define `onrestart restart zygote` (or similar fatal init
/// triggers) and MUST only ever be stopped via `setprop ctl.stop <svc>` (which
/// sets `SVC_DISABLED` without triggering `onrestart`), NEVER `kill`.
pub const CTL_STOP_ONLY_SERVICES: &[&str] = &["zygote_secondary"];

pub fn requires_ctl_stop_only(svc: &str) -> bool {
    CTL_STOP_ONLY_SERVICES.contains(&svc)
}

/// Resolves canonical debloat target IDs, mapping known binary/service aliases
/// (e.g. `android.hardware.vibrator-service.mediatek` -> `vendor.vibrator-default`).
pub fn canonical_target_id(target_id: &str) -> &str {
    match target_id {
        "android.hardware.vibrator-service.mediatek" => "vendor.vibrator-default",
        other => other,
    }
}

#[derive(Default)]
struct DebloatInner {
    disabled_packages: BTreeSet<String>,
    stopped_services: BTreeSet<String>,
}

#[derive(Clone)]
pub struct DebloatManager {
    runner: BinRunner,
    config: Arc<RwLock<AgentConfig>>,
    config_path: PathBuf,
    data_dir: PathBuf,
    logs: LogRing,
    inner: Arc<Mutex<DebloatInner>>,
    apply_lock: Arc<Mutex<()>>,
}

impl DebloatManager {
    pub fn new(
        runner: BinRunner,
        config: Arc<RwLock<AgentConfig>>,
        data_dir: PathBuf,
        logs: LogRing,
    ) -> Self {
        let inner = DebloatInner {
            disabled_packages: load_lines_set(&data_dir.join("state/disabled_packages.list")),
            stopped_services: load_lines_set(&data_dir.join("state/stopped_services.list")),
        };
        Self {
            runner,
            config,
            config_path: data_dir.join("config.toml"),
            data_dir,
            logs,
            inner: Arc::new(Mutex::new(inner)),
            apply_lock: Arc::new(Mutex::new(())),
        }
    }

    pub async fn disabled_packages(&self) -> Vec<String> {
        self.inner
            .lock()
            .await
            .disabled_packages
            .iter()
            .cloned()
            .collect()
    }

    pub async fn get_status(&self) -> AppResult<DebloatStatus> {
        let cfg = self.config.read().await.clone();
        let inner = self.inner.lock().await;
        Ok(build_status(&cfg, &inner))
    }

    pub async fn update(&self, req: DebloatUpdateRequest) -> AppResult<DebloatStatus> {
        let _apply_guard = self.apply_lock.lock().await;
        if let Some(ref target_id) = req.target_id {
            let canonical = canonical_target_id(target_id);
            if is_protected_package(canonical) || is_protected_daemon(canonical) {
                return Err(AppError::forbidden(format!(
                    "refusing to modify protected target: {target_id}"
                )));
            }
        }

        let mut tier1_enabled = self.config.read().await.debloat_tier1_enabled;
        let mut tier2_enabled = self.config.read().await.debloat_tier2_enabled;

        let apply_res: AppResult<()> = async {
            if let Some(t1) = req.tier1_enabled {
                tier1_enabled = t1;
                self.apply_tier(1, t1).await?;
            }
            if let Some(t2) = req.tier2_enabled {
                tier2_enabled = t2;
                self.apply_tier(2, t2).await?;
            }
            if let (Some(target_id), Some(disable)) = (req.target_id.as_deref(), req.disabled) {
                let canonical = canonical_target_id(target_id);
                let def = DEBLOAT_CATALOG
                    .iter()
                    .find(|d| d.id == canonical)
                    .ok_or_else(|| {
                        AppError::bad_request(format!("unknown debloat target: {target_id}"))
                    })?;
                self.apply_target(def, disable).await?;
            }
            Ok(())
        }
        .await;
        if let Err(e) = apply_res {
            let _ = self.persist_disabled_list().await;
            let kte_disabled = self
                .inner
                .lock()
                .await
                .disabled_packages
                .contains("cn.kte.mifi");
            self.sync_kte_8882_firewall(!kte_disabled).await;
            return Err(e);
        }

        let stopped_list: Vec<String> = {
            let guard = self.inner.lock().await;
            guard.stopped_services.iter().cloned().collect()
        };

        let kte_disabled = self
            .inner
            .lock()
            .await
            .disabled_packages
            .contains("cn.kte.mifi");
        // Always reconcile :8882 LAN firewall before returning even if config/WAL persist fails.
        self.sync_kte_8882_firewall(!kte_disabled).await;

        save_agent_config(&self.config, &self.config_path, |cfg| {
            cfg.debloat_tier1_enabled = tier1_enabled;
            cfg.debloat_tier2_enabled = tier2_enabled;
            cfg.debloat_stopped_services = stopped_list;
        })
        .await?;

        self.persist_disabled_list().await?;

        self.logs.push(
            "INFO",
            "services::debloat",
            &format!("debloat updated tier1={tier1_enabled} tier2={tier2_enabled}"),
        );
        self.get_status().await
    }

    pub async fn reconcile_startup(&self) {
        let _apply_guard = self.apply_lock.lock().await;
        let (tier1, tier2, extra_stopped) = {
            let cfg = self.config.read().await;
            (
                cfg.debloat_tier1_enabled,
                cfg.debloat_tier2_enabled,
                cfg.debloat_stopped_services.clone(),
            )
        };

        let already_disabled = {
            let mut set = BTreeSet::new();
            match self.runner.run_ok("pm", ["list", "packages", "-d"]).await {
                Ok(out) => {
                    for line in out.lines() {
                        if let Some(pkg) = line.trim().strip_prefix("package:").map(str::trim) {
                            if !pkg.is_empty() {
                                set.insert(pkg.to_string());
                            }
                        }
                    }
                    // Reconcile WAL against authoritative `pm list packages -d` so a crash
                    // between WAL write and `pm disable-user` never leaves ghost disabled_packages
                    // (which would falsely drop the :8882 LAN firewall rule while cn.kte.mifi runs).
                    let mut guard = self.inner.lock().await;
                    guard.disabled_packages.clear();
                    for def in DEBLOAT_CATALOG
                        .iter()
                        .filter(|d| d.kind == "apk" && set.contains(d.id))
                    {
                        guard.disabled_packages.insert(def.id.to_string());
                    }
                }
                Err(_) => {
                    // If `pm` failed, never assume cn.kte.mifi is disabled from stale WAL alone.
                    let mut guard = self.inner.lock().await;
                    guard.disabled_packages.remove("cn.kte.mifi");
                }
            }
            set
        };

        // Restore any newly protected targets left disabled/stopped by older builds.
        for pkg in &already_disabled {
            if is_protected_package(pkg) {
                match self
                    .runner
                    .run_ok("pm", ["enable", "--user", "0", pkg])
                    .await
                {
                    Ok(_) => self.logs.push(
                        "INFO",
                        "services::debloat",
                        &format!("startup debloat restored protected package {pkg}"),
                    ),
                    Err(e) => self.logs.push(
                        "WARN",
                        "services::debloat",
                        &format!("startup debloat failed restoring protected package {pkg}: {e}"),
                    ),
                }
            }
        }
        let protected_svcs: BTreeSet<String> = {
            let guard = self.inner.lock().await;
            guard
                .stopped_services
                .iter()
                .chain(extra_stopped.iter())
                .filter(|s| is_protected_daemon(s))
                .cloned()
                .collect()
        };
        for svc in &protected_svcs {
            if let Err(e) = self.runner.setprop("ctl.start", svc).await {
                self.logs.push(
                    "WARN",
                    "services::debloat",
                    &format!("startup debloat failed starting protected daemon {svc}: {e}"),
                );
            }
        }
        {
            let mut guard = self.inner.lock().await;
            guard.disabled_packages.retain(|p| !is_protected_package(p));
            // Scrub protected daemons immediately, but keep prior non-protected
            // stopped_services entries in the WAL until the reconcile loop finishes
            // so a same-boot restart/uninstall killed mid-reconcile never sees a
            // truncated stopped_services.list.
            guard.stopped_services.retain(|s| !is_protected_daemon(s));
        }

        let mut scrubbed = false;
        let scrub_res = save_agent_config(&self.config, &self.config_path, |cfg| {
            let before = cfg.debloat_stopped_services.len();
            cfg.debloat_stopped_services
                .retain(|s| !is_protected_daemon(s));
            scrubbed = cfg.debloat_stopped_services.len() != before;
        });
        if self
            .config
            .read()
            .await
            .debloat_stopped_services
            .iter()
            .any(|s| is_protected_daemon(s))
        {
            match scrub_res.await {
                Ok(()) if scrubbed => self.logs.push(
                    "INFO",
                    "services::debloat",
                    "startup debloat scrubbed protected daemons from config.toml",
                ),
                Ok(()) => {}
                Err(e) => self.logs.push(
                    "WARN",
                    "services::debloat",
                    &format!("startup debloat config scrub save failed: {e}"),
                ),
            }
        }

        let mut reconciled_stopped = BTreeSet::new();
        for def in DEBLOAT_CATALOG {
            let should_disable = (def.tier == 1 && tier1)
                || (def.tier == 2 && tier2)
                || (def.kind == "init_service" && extra_stopped.iter().any(|s| s == def.id));
            if !should_disable || (def.kind == "apk" && already_disabled.contains(def.id)) {
                continue;
            }
            match self.apply_target(def, true).await {
                Ok(()) => {
                    if def.kind == "init_service" {
                        reconciled_stopped.insert(def.id.to_string());
                    }
                }
                Err(e) => self.logs.push(
                    "WARN",
                    "services::debloat",
                    &format!("startup debloat skipped {}: {e}", def.id),
                ),
            }
        }

        {
            // init_service `ctl.stop` is RAM-only across reboots; replace with the
            // exact set verified stopped in this boot once reconciliation completes.
            let mut guard = self.inner.lock().await;
            guard.stopped_services = reconciled_stopped;
        }

        if let Err(e) = self.persist_disabled_list().await {
            self.logs.push(
                "WARN",
                "services::debloat",
                &format!("startup debloat persist failed: {e}"),
            );
        }

        let (pkg_count, svc_count, kte_disabled) = {
            let guard = self.inner.lock().await;
            (
                guard.disabled_packages.len(),
                guard.stopped_services.len(),
                guard.disabled_packages.contains("cn.kte.mifi"),
            )
        };
        self.sync_kte_8882_firewall(!kte_disabled).await;
        self.logs.push(
            "INFO",
            "services::debloat",
            &format!(
                "startup debloat reconciled tier1={tier1} tier2={tier2} disabled_pkgs={pkg_count} stopped_svcs={svc_count}"
            ),
        );
    }

    async fn apply_tier(&self, tier: u8, disable: bool) -> AppResult<()> {
        for def in DEBLOAT_CATALOG.iter().filter(|d| d.tier == tier) {
            self.apply_target(def, disable).await?;
        }
        Ok(())
    }

    async fn apply_target(&self, def: &TargetDef, disable: bool) -> AppResult<()> {
        if is_protected_package(def.id) || is_protected_daemon(def.id) {
            return Err(AppError::forbidden(format!(
                "protected target cannot be disabled: {}",
                def.id
            )));
        }
        if requires_ctl_stop_only(def.id) && def.kind != "init_service" {
            return Err(AppError::forbidden(format!(
                "ctl.stop-only service {} must use init_service dispatch, never kill",
                def.id
            )));
        }
        if disable {
            // Write-ahead so uninstall.sh restores the target even if killed mid-command.
            self.persist_disabled_list_with(Some((def.kind, def.id)))
                .await?;
        }
        let cmd_res = match def.kind {
            "apk" => {
                let op = if disable { "disable-user" } else { "enable" };
                self.runner
                    .run_ok("pm", [op, "--user", "0", def.id])
                    .await
                    .map(|_| ())
            }
            "init_service" => {
                let prop = if disable { "ctl.stop" } else { "ctl.start" };
                self.runner.setprop(prop, def.id).await
            }
            _ => Ok(()),
        };
        if let Err(e) = cmd_res {
            if disable {
                let _ = self.persist_disabled_list().await;
            }
            return Err(e);
        }
        let mut guard = self.inner.lock().await;
        let target_set = match def.kind {
            "apk" => Some(&mut guard.disabled_packages),
            "init_service" => Some(&mut guard.stopped_services),
            _ => None,
        };
        if let Some(set) = target_set {
            if disable {
                set.insert(def.id.to_string());
            } else {
                set.remove(def.id);
            }
        }
        Ok(())
    }

    async fn persist_disabled_list(&self) -> AppResult<()> {
        self.persist_disabled_list_with(None).await
    }

    async fn persist_disabled_list_with(&self, pending: Option<(&str, &str)>) -> AppResult<()> {
        let format_set = |base: &BTreeSet<String>, kind: &str| {
            pending.is_none_or(|(k, _)| k == kind).then(|| {
                let mut set = base.clone();
                if let Some((k, id)) = pending.filter(|(k, _)| *k == kind) {
                    let _ = k;
                    set.insert(id.to_string());
                }
                set.into_iter()
                    .map(|s| format!("{s}\n"))
                    .collect::<String>()
            })
        };
        let (pkgs, svcs) = {
            let guard = self.inner.lock().await;
            (
                format_set(&guard.disabled_packages, "apk"),
                format_set(&guard.stopped_services, "init_service"),
            )
        };
        let pkg_path = self.data_dir.join("state/disabled_packages.list");
        let svc_path = self.data_dir.join("state/stopped_services.list");
        tokio::task::spawn_blocking(move || -> AppResult<()> {
            if let Some(bytes) = pkgs {
                write_atomic_bytes(&pkg_path, bytes.as_bytes(), 0o600)?;
            }
            if let Some(bytes) = svcs {
                write_atomic_bytes(&svc_path, bytes.as_bytes(), 0o600)?;
            }
            Ok(())
        })
        .await
        .map_err(|e| AppError::internal(format!("disabled_packages join: {e}")))?
    }

    async fn sync_kte_8882_firewall(&self, kte_enabled: bool) {
        for iface in ["ap0", "rndis0"] {
            let rule = [
                "INPUT", "-i", iface, "-p", "tcp", "--dport", "8882", "-j", "DROP",
            ];
            if kte_enabled {
                let _ = ensure_rule(&self.runner, "iptables", None, &rule, false).await;
            } else {
                remove_rule(&self.runner, "iptables", None, &rule).await;
            }
        }
    }
}

fn load_lines_set(path: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(path)
        .map(|raw| {
            raw.lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn tier_estimated_pss_mb(tier: u8) -> f64 {
    let sum: f64 = DEBLOAT_CATALOG
        .iter()
        .filter(|d| d.tier == tier)
        .map(|d| d.pss_mb)
        .sum();
    (sum * 100.0).round() / 100.0
}

fn build_status(cfg: &AgentConfig, inner: &DebloatInner) -> DebloatStatus {
    let mut reclaimed = 0.0f64;
    let mut targets = Vec::with_capacity(DEBLOAT_CATALOG.len());
    for def in DEBLOAT_CATALOG {
        let disabled = match def.kind {
            "apk" => inner.disabled_packages.contains(def.id),
            "init_service" => inner.stopped_services.contains(def.id),
            _ => false,
        };
        if disabled {
            reclaimed += def.pss_mb;
        }
        targets.push(DebloatTarget {
            id: def.id.to_string(),
            kind: def.kind.to_string(),
            tier: def.tier,
            title: def.title.to_string(),
            pss_mb: def.pss_mb,
            disabled,
            reversible: true,
            warning: def.warning.map(str::to_string),
        });
    }

    let presets = vec![
        DebloatPreset {
            tier: 1,
            name: "Tier 1 Safe Router Cleanup".to_string(),
            description: "Disables unused launcher, IME, cell-broadcast, search, and non-critical logger/camera daemons.".to_string(),
            estimated_pss_mb: tier_estimated_pss_mb(1),
            enabled: cfg.debloat_tier1_enabled,
        },
        DebloatPreset {
            tier: 2,
            name: "Tier 2 Stock UI & BLE Replacement".to_string(),
            description: "Suspends stock cn.kte.mifi (replaced by apps/lcd), LinksField BLE eSIM, boa :80, and unused vibrator HAL.".to_string(),
            estimated_pss_mb: tier_estimated_pss_mb(2),
            enabled: cfg.debloat_tier2_enabled,
        },
    ];

    DebloatStatus {
        tier1_enabled: cfg.debloat_tier1_enabled,
        tier2_enabled: cfg.debloat_tier2_enabled,
        reclaimed_pss_mb: (reclaimed * 100.0).round() / 100.0,
        presets,
        targets,
    }
}

pub fn is_protected_package(pkg: &str) -> bool {
    matches!(
        pkg,
        "adbd"
            | "com.android.wifi"
            | "com.android.phone"
            | "com.android.networkstack"
            | "com.android.networkstack.tethering"
            | "com.openlinklan.bootstub"
            | "com.openlinklan.lcd"
            | "com.jintaiyi.update"
    )
}

pub fn is_protected_daemon(svc: &str) -> bool {
    matches!(
        svc,
        "surfaceflinger"
            | "vendor.hwcomposer-2-1"
            | "vendor.gralloc-4-0"
            | "smartcharging"
            | "kted"
            | "kteexeccmd"
            | "kteexeccmd1"
            | "nvram_daemon"
            | "adbd"
            | "mtkfusionrild"
            | "gsm0710muxd"
            | "gnss_service"
            | "lbs_hidl_service"
            | "netd"
            | "hostapd"
            | "wpa_supplicant"
            | "dnsmasq"
            | "fuelgauged"
            | "lmkd"
            | "servicemanager"
            | "hwservicemanager"
            | "vold"
            | "zygote"
            | "zygote64"
            | "audioserver"
            | "vendor.audio-hal"
            | "media"
            | "media.swcodec"
            | "mediaextractor"
            | "mediacodec"
            | "mediametrics"
            | "drm"
    ) || svc.starts_with("ccci_")
        || svc.starts_with("thermal")
        || svc.starts_with("vendor.thermal")
}

#[cfg(test)]
pub(super) fn build_status_for_test(cfg: &AgentConfig) -> DebloatStatus {
    build_status(cfg, &DebloatInner::default())
}

#[cfg(test)]
#[path = "debloat_tests.rs"]
mod tests;
