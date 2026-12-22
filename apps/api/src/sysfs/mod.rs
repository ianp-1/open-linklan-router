pub mod adc_pd;
pub mod battery;
pub mod leds_boot;
pub(crate) mod thermals;
pub mod usb_inventory;

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::cache::TtlCache;
use crate::clock::{boottime_duration, boottime_secs};
use crate::error::{AppError, AppResult};
use crate::types::{PowerChargingStatus, PowerChargingUpdateRequest, PowerThermalsStatus};

pub use self::adc_pd::{
    Mt6360AdcTelemetry, PowerHardwareTelemetry, UsbPdPdo, UsbPdPdoType, UsbPdStatus,
};
pub use self::battery::{
    DeskChargeConfig, DeskChargeController, DeskChargePreset, DeskChargeState, SmartChargeCache,
    SmartChargeSettings, TopUpRestoreReason, TopUpState, SMART_CHARGE_CACHE_TTL,
};
pub use self::leds_boot::{HiddenLedZeroReport, HIDDEN_CHASSIS_LEDS};
pub use self::usb_inventory::{UsbDeviceEntry, UsbInventoryStatus};

const WAN_INTERFACES_WITH_ETH: &[&str] = &["ccmni0", "ccmni1", "wlan0", "eth0"];
const WAN_INTERFACES_NO_ETH: &[&str] = &["ccmni0", "ccmni1", "wlan0"];
const MIN_RATE_SAMPLE_SECS: f64 = 0.05;
const SYSFS_CACHE_TTL: Duration = Duration::from_millis(900);

#[derive(Debug, Clone, Default)]
struct NetRateSample {
    boottime: Option<Duration>,
    cached_at: Option<Instant>,
    cached_ifaces: Vec<String>,
    counters: Vec<(String, u64, u64)>,
    last_rates: (f64, f64),
}

#[derive(Clone)]
pub struct SysfsAdapter {
    sysfs_root: PathBuf,
    eth_is_lan: Arc<AtomicBool>,
    net_sample: Arc<Mutex<NetRateSample>>,
    net_rate_ttl: Duration,
    thermal_descs: Arc<Mutex<Option<Vec<thermals::ThermalZoneDesc>>>>,
    smart_charge_cache: Arc<SmartChargeCache>,
    smart_charge_ttl: Duration,
    desk_charge: Arc<DeskChargeController>,
    charging_cache: Arc<TtlCache<PowerChargingStatus>>,
    thermals_cache: Arc<TtlCache<PowerThermalsStatus>>,
    hw_telemetry_cache: Arc<TtlCache<PowerHardwareTelemetry>>,
}

impl SysfsAdapter {
    pub fn new(sysfs_root: impl Into<PathBuf>) -> Self {
        Self {
            sysfs_root: sysfs_root.into(),
            eth_is_lan: Arc::new(AtomicBool::new(false)),
            net_sample: Arc::new(Mutex::new(NetRateSample::default())),
            net_rate_ttl: SYSFS_CACHE_TTL,
            thermal_descs: Arc::new(Mutex::new(None)),
            smart_charge_cache: Arc::new(SmartChargeCache::new()),
            smart_charge_ttl: SMART_CHARGE_CACHE_TTL,
            desk_charge: Arc::new(DeskChargeController::new()),
            charging_cache: Arc::new(TtlCache::new()),
            thermals_cache: Arc::new(TtlCache::new()),
            hw_telemetry_cache: Arc::new(TtlCache::new()),
        }
    }

    pub fn smart_charge_cache(&self) -> Arc<SmartChargeCache> {
        Arc::clone(&self.smart_charge_cache)
    }

    pub fn desk_charge(&self) -> Arc<DeskChargeController> {
        Arc::clone(&self.desk_charge)
    }

    pub fn desired_user_cap(&self) -> Option<SmartChargeSettings> {
        self.desk_charge.desired_user_cap()
    }

    pub fn is_thermal_paused(&self) -> bool {
        self.desk_charge.is_thermal_paused()
    }

    pub fn invalidate_smart_charge_cache(&self) {
        self.smart_charge_cache.invalidate();
        self.charging_cache.invalidate();
    }

    pub fn invalidate_charging_cache(&self) {
        self.charging_cache.invalidate();
    }

    #[cfg(test)]
    pub(crate) fn set_net_rate_ttl_for_test(&mut self, ttl: Duration) {
        self.net_rate_ttl = ttl;
    }

    pub fn set_eth_is_lan(&self, is_lan: bool) {
        let prev = self.eth_is_lan.swap(is_lan, Ordering::AcqRel);
        if prev != is_lan {
            self.net_sample
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .cached_at = None;
        }
    }

    pub async fn get_charging(&self) -> AppResult<PowerChargingStatus> {
        let root = self.sysfs_root.clone();
        let sc_cache = Arc::clone(&self.smart_charge_cache);
        let sc_ttl = self.smart_charge_ttl;
        let ctrl = Arc::clone(&self.desk_charge);
        self.charging_cache
            .get_or_try_load(SYSFS_CACHE_TTL, || async move {
                tokio::task::spawn_blocking(move || ctrl.read_charging(&root, &sc_cache, sc_ttl))
                    .await
                    .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))?
            })
            .await
    }

    pub async fn get_enriched_charging(&self) -> AppResult<PowerChargingStatus> {
        let mut status = self.get_charging().await?;
        let top_up = self.desk_charge.top_up_state(boottime_secs());
        status.desk_preset = Some(DeskChargePreset::from_settings(
            status.enable_sc,
            status.sc_tuisoc,
        ));
        status.top_up_active = Some(top_up.active);
        status.top_up_remaining_s = Some(top_up.remaining_s);
        if let Ok(hw) = self.get_power_hardware_telemetry().await {
            if hw.adc.available {
                status.vbus_mv = Some(hw.adc.vbus_mv);
                status.vsys_mv = Some(hw.adc.vsys_mv);
                status.ibus_ma = Some(hw.adc.ibus_ma);
                status.router_watts = Some(hw.adc.router_watts);
            }
            if hw.usb_pd.available {
                status.underpowered_hub = Some(hw.usb_pd.underpowered_hub);
                status.underpowered_hub_reason = hw.usb_pd.underpowered_hub_reason;
                status.pd_ready = Some(hw.usb_pd.pe_ready);
            }
        }
        Ok(status)
    }

    pub async fn update_charging(
        &self,
        req: PowerChargingUpdateRequest,
    ) -> AppResult<PowerChargingStatus> {
        let root = self.sysfs_root.clone();
        let sc_cache = Arc::clone(&self.smart_charge_cache);
        let ctrl = Arc::clone(&self.desk_charge);
        let updated =
            tokio::task::spawn_blocking(move || ctrl.update_charging(&root, req, &sc_cache))
                .await
                .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))??;
        self.charging_cache.set(updated);
        self.get_enriched_charging().await
    }

    pub async fn get_desk_charge_state(&self) -> AppResult<DeskChargeState> {
        let root = self.sysfs_root.clone();
        let sc_cache = Arc::clone(&self.smart_charge_cache);
        let sc_ttl = self.smart_charge_ttl;
        let ctrl = Arc::clone(&self.desk_charge);
        tokio::task::spawn_blocking(move || {
            let sc = battery::read_smart_charge_cached(&root, &sc_cache, sc_ttl);
            ctrl.build_state(sc, boottime_secs())
        })
        .await
        .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))
    }

    pub async fn apply_desk_charge(&self, cfg: DeskChargeConfig) -> AppResult<DeskChargeState> {
        let root = self.sysfs_root.clone();
        let sc_cache = Arc::clone(&self.smart_charge_cache);
        let ctrl = Arc::clone(&self.desk_charge);
        let state =
            tokio::task::spawn_blocking(move || ctrl.apply_desk_config(&root, &cfg, &sc_cache))
                .await
                .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))??;
        self.charging_cache.invalidate();
        Ok(state)
    }

    pub async fn reconcile_desk_charge_on_boot(
        &self,
        cfg: &DeskChargeConfig,
    ) -> AppResult<DeskChargeState> {
        let root = self.sysfs_root.clone();
        let cfg = cfg.clone();
        let sc_cache = Arc::clone(&self.smart_charge_cache);
        let ctrl = Arc::clone(&self.desk_charge);
        let state = tokio::task::spawn_blocking(move || {
            battery::reconcile_desk_charge_on_boot(&root, &cfg, &ctrl, &sc_cache)
        })
        .await
        .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))??;
        self.charging_cache.invalidate();
        Ok(state)
    }

    pub async fn start_top_up(&self, timeout_s: Option<u64>) -> AppResult<DeskChargeState> {
        let root = self.sysfs_root.clone();
        let sc_cache = Arc::clone(&self.smart_charge_cache);
        let ctrl = Arc::clone(&self.desk_charge);
        let state = tokio::task::spawn_blocking(move || {
            ctrl.start_top_up(&root, timeout_s, boottime_secs(), &sc_cache)
        })
        .await
        .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))??;
        self.charging_cache.invalidate();
        Ok(state)
    }

    pub async fn cancel_top_up(&self) -> AppResult<DeskChargeState> {
        let root = self.sysfs_root.clone();
        let sc_cache = Arc::clone(&self.smart_charge_cache);
        let ctrl = Arc::clone(&self.desk_charge);
        let state = tokio::task::spawn_blocking(move || {
            ctrl.cancel_top_up(&root, boottime_secs(), &sc_cache)
        })
        .await
        .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))??;
        self.charging_cache.invalidate();
        Ok(state)
    }

    pub async fn reconcile_top_up(&self) -> AppResult<Option<TopUpRestoreReason>> {
        let charging = self.get_charging().await?;
        let root = self.sysfs_root.clone();
        let sc_cache = Arc::clone(&self.smart_charge_cache);
        let ctrl = Arc::clone(&self.desk_charge);
        let restored = tokio::task::spawn_blocking(move || {
            ctrl.tick_top_up(&root, charging.battery_pct, boottime_secs(), &sc_cache)
        })
        .await
        .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))??;
        if restored.is_some() {
            self.charging_cache.invalidate();
        }
        Ok(restored)
    }

    pub async fn get_power_hardware_telemetry(&self) -> AppResult<PowerHardwareTelemetry> {
        let root = self.sysfs_root.clone();
        self.hw_telemetry_cache
            .get_or_try_load(SYSFS_CACHE_TTL, || async move {
                tokio::task::spawn_blocking(move || {
                    Ok(adc_pd::read_power_hardware_telemetry(&root))
                })
                .await
                .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))?
            })
            .await
    }

    pub async fn get_usb_inventory(&self) -> AppResult<UsbInventoryStatus> {
        let root = self.sysfs_root.clone();
        tokio::task::spawn_blocking(move || usb_inventory::read_usb_inventory(&root))
            .await
            .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))
    }

    pub async fn zero_hidden_chassis_leds(&self) -> AppResult<HiddenLedZeroReport> {
        let root = self.sysfs_root.clone();
        tokio::task::spawn_blocking(move || leds_boot::zero_hidden_chassis_leds(&root))
            .await
            .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))
    }

    pub async fn get_thermals(&self) -> AppResult<PowerThermalsStatus> {
        let root = self.sysfs_root.clone();
        let desc_lock = Arc::clone(&self.thermal_descs);
        self.thermals_cache
            .get_or_try_load(SYSFS_CACHE_TTL, || async move {
                tokio::task::spawn_blocking(move || {
                    let cached = desc_lock.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    if let Some(descs) = cached {
                        if let Some(status) = thermals::read_thermals_with_descs(&descs) {
                            return Ok(status);
                        }
                    }
                    let (descs, status) = thermals::read_thermals_uncached(&root)?;
                    if !descs.is_empty() {
                        *desc_lock.lock().unwrap_or_else(|e| e.into_inner()) = Some(descs);
                    }
                    Ok(status)
                })
                .await
                .map_err(|e| AppError::internal(format!("sysfs blocking task failed: {e}")))?
            })
            .await
    }

    pub fn sysfs_root(&self) -> &Path {
        &self.sysfs_root
    }

    pub async fn read_cellular_rx_tx_bytes(&self) -> Option<(u64, u64)> {
        let root = self.sysfs_root.clone();
        tokio::task::spawn_blocking(move || {
            let (mut total_rx, mut total_tx, mut found) = (0u64, 0u64, false);
            let mut path = root.join("class/net");
            for iface in ["ccmni0", "ccmni1"] {
                path.push(iface);
                path.push("statistics");
                path.push("rx_bytes");
                let rx_opt = read_u64_stack(&path);
                path.set_file_name("tx_bytes");
                let tx_opt = read_u64_stack(&path);
                path.pop();
                path.pop();
                path.pop();
                if let (Some(rx), Some(tx)) = (rx_opt, tx_opt) {
                    total_rx = total_rx.saturating_add(rx);
                    total_tx = total_tx.saturating_add(tx);
                    found = true;
                }
            }
            found.then_some((total_rx, total_tx))
        })
        .await
        .ok()
        .flatten()
    }

    pub async fn read_net_rates(&self) -> (f64, f64) {
        let ifaces = if self.eth_is_lan.load(Ordering::Acquire) {
            WAN_INTERFACES_NO_ETH
        } else {
            WAN_INTERFACES_WITH_ETH
        };
        self.read_net_rates_for(ifaces).await
    }

    pub async fn read_net_rates_for(&self, ifaces: &[&str]) -> (f64, f64) {
        {
            let guard = self.net_sample.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(at) = guard.cached_at {
                if at.elapsed() < self.net_rate_ttl
                    && guard.cached_ifaces.len() == ifaces.len()
                    && guard
                        .cached_ifaces
                        .iter()
                        .zip(ifaces.iter())
                        .all(|(a, b)| a == b)
                {
                    return guard.last_rates;
                }
            }
        }
        let root = self.sysfs_root.clone();
        let sample_lock = Arc::clone(&self.net_sample);
        let target_ifaces: Vec<String> = ifaces.iter().map(|s| (*s).to_string()).collect();
        tokio::task::spawn_blocking(move || {
            let mut current = Vec::with_capacity(target_ifaces.len());
            let mut path = root.join("class/net");
            for iface in &target_ifaces {
                path.push(iface);
                path.push("statistics");
                path.push("rx_bytes");
                let rx_opt = read_u64_stack(&path);
                path.set_file_name("tx_bytes");
                let tx_opt = read_u64_stack(&path);
                path.pop();
                path.pop();
                path.pop();
                if let (Some(rx), Some(tx)) = (rx_opt, tx_opt) {
                    current.push((iface.clone(), rx, tx));
                }
            }
            if current.is_empty() {
                return (0.0, 0.0);
            }
            let now = boottime_duration();
            let mut guard = sample_lock.lock().unwrap_or_else(|e| e.into_inner());
            let rates = match guard.boottime {
                Some(prev_at) => {
                    let dt = now.saturating_sub(prev_at).as_secs_f64();
                    if dt < MIN_RATE_SAMPLE_SECS {
                        return guard.last_rates;
                    }
                    let (mut drx, mut dtx) = (0u64, 0u64);
                    for (iface, rx, tx) in &current {
                        if let Some((_, prx, ptx)) =
                            guard.counters.iter().find(|(name, _, _)| name == iface)
                        {
                            drx = drx.saturating_add(rx.saturating_sub(*prx));
                            dtx = dtx.saturating_add(tx.saturating_sub(*ptx));
                        }
                    }
                    (
                        (drx as f64 * 8.0) / (dt * 1_000_000.0),
                        (dtx as f64 * 8.0) / (dt * 1_000_000.0),
                    )
                }
                None => (0.0, 0.0),
            };
            guard.boottime = Some(now);
            guard.cached_at = Some(Instant::now());
            guard.cached_ifaces = target_ifaces;
            guard.counters = current;
            guard.last_rates = rates;
            rates
        })
        .await
        .unwrap_or((0.0, 0.0))
    }
}

/// Reads a small sysfs text node directly into a stack buffer with zero heap
/// allocations and returns the trimmed UTF-8 slice.
#[inline]
pub(crate) fn read_stack_trimmed<'a>(path: &Path, buf: &'a mut [u8; 64]) -> Option<&'a str> {
    let mut f = File::open(path).ok()?;
    let n = f.read(buf).ok()?;
    std::str::from_utf8(&buf[..n]).ok().map(str::trim)
}

#[inline]
pub(crate) fn read_u8_stack(path: &Path) -> Option<u8> {
    let mut buf = [0u8; 64];
    read_stack_trimmed(path, &mut buf)?.parse::<u8>().ok()
}

#[inline]
pub(crate) fn read_u32_stack(path: &Path) -> Option<u32> {
    let mut buf = [0u8; 64];
    read_stack_trimmed(path, &mut buf)?.parse::<u32>().ok()
}

#[inline]
pub(crate) fn read_u64_stack(path: &Path) -> Option<u64> {
    let mut buf = [0u8; 64];
    read_stack_trimmed(path, &mut buf)?.parse::<u64>().ok()
}

#[inline]
pub(crate) fn read_i32_stack(path: &Path) -> Option<i32> {
    let mut buf = [0u8; 64];
    read_stack_trimmed(path, &mut buf)?.parse::<i32>().ok()
}

#[inline]
pub(crate) fn read_i64_stack(path: &Path) -> Option<i64> {
    let mut buf = [0u8; 64];
    read_stack_trimmed(path, &mut buf)?.parse::<i64>().ok()
}

pub(crate) fn read_trimmed(path: &Path) -> Option<String> {
    let mut buf = [0u8; 64];
    let mut f = File::open(path).ok()?;
    let n = f.read(&mut buf).ok()?;
    if n < buf.len() {
        return std::str::from_utf8(&buf[..n])
            .ok()
            .map(|s| s.trim().to_string());
    }
    let mut rest = Vec::with_capacity(256);
    rest.extend_from_slice(&buf[..n]);
    f.read_to_end(&mut rest).ok()?;
    String::from_utf8(rest).ok().map(|s| s.trim().to_string())
}

pub(crate) fn read_u32_sentinel_zero(path: &Path) -> Option<u32> {
    let raw = read_u32_stack(path)?;
    Some(if raw == u32::MAX { 0 } else { raw })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ThermalSeverity, ThermalZoneKey};
    use std::fs;

    fn write_node(root: &Path, rel: &str, val: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{val}\n")).unwrap();
    }

    #[tokio::test]
    async fn sysfs_handles_sentinels_anomaly_thermals_and_net_rates() {
        let tmp = tempfile::tempdir().unwrap();
        let sysfs_root = tmp.path().join("sys");

        for (rel, val) in [
            ("class/power_supply/battery/capacity", "80"),
            ("class/power_supply/battery/status", "Not charging"),
            ("class/power_supply/battery/voltage_now", "4300000"),
            ("class/power_supply/battery/current_now", "0"),
            ("class/power_supply/battery/temp", "322"),
            ("class/power_supply/battery/cycle_count", "7"),
            ("class/power_supply/battery/health", "Good"),
            ("class/power_supply/battery/charge_full", "2946000"),
            ("class/power_supply/battery/charge_full_design", "294000"),
            ("devices/platform/charger/enable_sc", "1"),
            ("devices/platform/charger/sc_tuisoc", "80"),
            ("devices/platform/charger/sc_ibat_limit", "2000"),
            ("devices/platform/charger/chg1_current", "4294967295"),
            ("devices/platform/charger/input_current", "4294967295"),
            ("devices/platform/charger/pdc_max_watt", "13113000"),
            ("class/net/ccmni1/statistics/rx_bytes", "1000000"),
            ("class/net/ccmni1/statistics/tx_bytes", "200000"),
        ] {
            write_node(&sysfs_root, rel, val);
        }

        for (id, ty, temp) in [
            (0, "mtktsbattery", "32000"),
            (1, "mtktsAP", "35343"),
            (2, "mtktsbtsmdpa", "32780"),
            (3, "mtktsbtsnrpa", "68000"),
            (4, "mtktscpu", "37872"),
            (5, "mtktspa", "-127000"),
            (6, "mtktspmic", "35707"),
            (7, "mtktswmt", "38000"),
            (21, "battery", "32200"),
            (22, "mtktscharger", "33000"),
        ] {
            write_node(
                &sysfs_root,
                &format!("class/thermal/thermal_zone{id}/type"),
                ty,
            );
            write_node(
                &sysfs_root,
                &format!("class/thermal/thermal_zone{id}/temp"),
                temp,
            );
        }

        let adapter = SysfsAdapter::new(&sysfs_root);
        let chg = adapter.get_charging().await.unwrap();
        assert_eq!(chg.current_ma, 0);
        assert!(chg.charge_full_design_anomaly);
        assert_eq!(chg.design_ratio_pct, None);

        let err = adapter
            .update_charging(PowerChargingUpdateRequest {
                enable_sc: Some(true),
                sc_tuisoc: Some(77),
                sc_ibat_limit: None,
                desk_preset: None,
            })
            .await
            .unwrap_err();
        assert_eq!(err.status_and_code().0, axum::http::StatusCode::BAD_REQUEST);

        let updated = adapter
            .update_charging(PowerChargingUpdateRequest {
                enable_sc: Some(true),
                sc_tuisoc: Some(85),
                sc_ibat_limit: Some(1500),
                desk_preset: None,
            })
            .await
            .unwrap();
        assert_eq!(updated.sc_tuisoc, 85);
        assert_eq!(updated.sc_ibat_limit, 1500);

        let thermals = adapter.get_thermals().await.unwrap();
        assert_eq!(thermals.zones.len(), 8);
        assert_eq!(thermals.overall_severity, ThermalSeverity::Elevated);
        let hottest = thermals.zones.iter().find(|z| z.highlight).unwrap();
        assert_eq!(hottest.key, ThermalZoneKey::MtktsBtsNrPa);

        assert_eq!(adapter.read_net_rates().await, (0.0, 0.0));
        // Default 900ms TTL serves cached (0.0, 0.0) without re-reading sysfs.
        tokio::time::sleep(Duration::from_millis(75)).await;
        write_node(
            &sysfs_root,
            "class/net/ccmni1/statistics/rx_bytes",
            "2000000",
        );
        write_node(
            &sysfs_root,
            "class/net/ccmni1/statistics/tx_bytes",
            "450000",
        );
        assert_eq!(adapter.read_net_rates().await, (0.0, 0.0));
        let mut fast = adapter.clone();
        fast.set_net_rate_ttl_for_test(Duration::from_millis(50));
        let (dl1, ul1) = fast.read_net_rates().await;
        assert!(dl1 > 0.0 && ul1 > 0.0);
    }

    #[tokio::test]
    async fn net_rates_track_ccmni0_when_ccmni1_is_idle_and_preserve_baseline_on_fast_calls() {
        let tmp = tempfile::tempdir().unwrap();
        let sysfs_root = tmp.path().join("sys");

        for (rel, val) in [
            ("class/net/ccmni0/statistics/rx_bytes", "100000"),
            ("class/net/ccmni0/statistics/tx_bytes", "50000"),
            ("class/net/ccmni1/statistics/rx_bytes", "616"),
            ("class/net/ccmni1/statistics/tx_bytes", "56"),
        ] {
            write_node(&sysfs_root, rel, val);
        }

        let mut adapter = SysfsAdapter::new(&sysfs_root);
        adapter.set_net_rate_ttl_for_test(Duration::from_millis(50));
        assert_eq!(adapter.read_net_rates().await, (0.0, 0.0));

        tokio::time::sleep(Duration::from_millis(75)).await;
        write_node(
            &sysfs_root,
            "class/net/ccmni0/statistics/rx_bytes",
            "600000",
        );
        write_node(
            &sysfs_root,
            "class/net/ccmni0/statistics/tx_bytes",
            "175000",
        );
        let (dl, ul) = adapter.read_net_rates().await;
        assert!(
            dl > 1.0 && ul > 0.5,
            "expected live ccmni0 rates, got ({dl}, {ul})"
        );
        assert_eq!(adapter.read_net_rates().await, (dl, ul));
    }

    #[tokio::test]
    async fn net_rates_track_wlan0_and_exclude_eth0_when_lan_tether() {
        let tmp = tempfile::tempdir().unwrap();
        let sysfs_root = tmp.path().join("sys");

        for (rel, val) in [
            ("class/net/wlan0/statistics/rx_bytes", "1000"),
            ("class/net/wlan0/statistics/tx_bytes", "1000"),
            ("class/net/eth0/statistics/rx_bytes", "2000"),
            ("class/net/eth0/statistics/tx_bytes", "2000"),
        ] {
            write_node(&sysfs_root, rel, val);
        }

        let mut adapter = SysfsAdapter::new(&sysfs_root);
        adapter.set_net_rate_ttl_for_test(Duration::from_millis(50));
        assert_eq!(adapter.read_net_rates().await, (0.0, 0.0));

        tokio::time::sleep(Duration::from_millis(75)).await;
        write_node(&sysfs_root, "class/net/wlan0/statistics/rx_bytes", "501000");
        write_node(&sysfs_root, "class/net/eth0/statistics/rx_bytes", "502000");
        let (dl_both, _) = adapter.read_net_rates().await;
        assert!(dl_both > 1.0, "expected wlan0+eth0 rate, got {dl_both}");

        adapter.set_eth_is_lan(true);
        tokio::time::sleep(Duration::from_millis(75)).await;
        write_node(&sysfs_root, "class/net/eth0/statistics/rx_bytes", "5502000");
        let (dl_no_eth, _) = adapter.read_net_rates().await;
        assert_eq!(dl_no_eth, 0.0, "eth0 LAN traffic must not count as WAN");
    }

    #[tokio::test]
    async fn adapter_wires_desk_charge_top_up_adc_pd_usb_and_hidden_leds() {
        let tmp = tempfile::tempdir().unwrap();
        let sysfs_root = tmp.path().join("sys");

        for (rel, val) in [
            ("class/power_supply/battery/capacity", "60"),
            ("class/power_supply/battery/status", "Not charging"),
            ("class/power_supply/battery/voltage_now", "3980000"),
            ("class/power_supply/battery/current_now", "0"),
            ("class/power_supply/battery/temp", "310"),
            ("devices/platform/charger/enable_sc", "0"),
            ("devices/platform/charger/sc_tuisoc", "80"),
            ("devices/platform/charger/sc_ibat_limit", "2000"),
            ("devices/platform/charger/sc_stime", "0"),
            ("devices/platform/charger/sc_etime", "80000"),
            ("bus/iio/devices/iio:device2/in_voltage1_input", "9000000"),
            ("bus/iio/devices/iio:device2/in_current5_input", "350000"),
            ("class/tcpc/type_c_port0/pe_ready", "1"),
            ("bus/usb/devices/1-1/idVendor", "0bda"),
            ("bus/usb/devices/1-1/idProduct", "8153"),
            ("bus/usb/devices/1-1:1.0/driver", "r8152"),
            ("class/leds/mled/brightness", "12"),
            ("class/leds/mt6360_5G/brightness", "12"),
            ("class/leds/mt6360_green/brightness", "30"),
            ("class/leds/mt6360_red/brightness", "12"),
            ("class/leds/lcd-backlight/brightness", "102"),
        ] {
            write_node(&sysfs_root, rel, val);
        }

        let adapter = SysfsAdapter::new(&sysfs_root);
        let desk = adapter
            .reconcile_desk_charge_on_boot(&DeskChargeConfig::desk_60())
            .await
            .unwrap();
        assert!(desk.desk_mode_active && desk.full_day_window_active);
        assert_eq!(desk.sc_tuisoc, 60);
        assert_eq!(desk.sc_etime, 86_400);

        let top_up = adapter.start_top_up(Some(1800)).await.unwrap();
        assert!(top_up.top_up.active && !top_up.enable_sc && top_up.sc_tuisoc == 100);

        write_node(&sysfs_root, "class/power_supply/battery/capacity", "100");
        adapter.invalidate_smart_charge_cache();
        let reason = adapter.reconcile_top_up().await.unwrap();
        assert_eq!(reason, Some(TopUpRestoreReason::ReachedFull));
        let after = adapter.get_desk_charge_state().await.unwrap();
        assert!(after.enable_sc && after.sc_tuisoc == 60 && !after.top_up.active);

        let hw = adapter.get_power_hardware_telemetry().await.unwrap();
        assert!(hw.adc.available && hw.usb_pd.pe_ready);
        assert_eq!(hw.adc.router_watts, 3.15);

        let usb = adapter.get_usb_inventory().await.unwrap();
        assert_eq!(usb.external_device_count, 1);

        let leds = adapter.zero_hidden_chassis_leds().await.unwrap();
        assert_eq!(leds.zeroed.len(), 4);
        assert_eq!(
            read_trimmed(&sysfs_root.join("class/leds/lcd-backlight/brightness")).as_deref(),
            Some("102")
        );
    }
}
