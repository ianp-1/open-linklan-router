use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::clock::boottime_secs;
use crate::error::{AppError, AppResult};
pub use crate::types::DeskChargePreset;
use crate::types::{ChargingState, PowerChargingStatus, PowerChargingUpdateRequest};

use super::{
    read_i32_stack, read_i64_stack, read_stack_trimmed, read_trimmed, read_u32_sentinel_zero,
    read_u32_stack, read_u64_stack, read_u8_stack,
};

pub const SC_TUISOC_MIN: u8 = 50;
pub const SC_TUISOC_MAX: u8 = 100;
pub const SC_IBAT_MIN_MA: u32 = 500;
pub const SC_IBAT_MAX_MA: u32 = 5000;
pub const SC_FULL_DAY_START_SECS: u32 = 0;
pub const SC_FULL_DAY_END_SECS: u32 = 86_400;
pub const SMART_CHARGE_CACHE_TTL: Duration = Duration::from_secs(60);
pub const DEFAULT_TOP_UP_TIMEOUT_SECS: u64 = 4 * 3600;
pub const MIN_TOP_UP_TIMEOUT_SECS: u64 = 300;
pub const MAX_TOP_UP_TIMEOUT_SECS: u64 = 12 * 3600;

/// Cached snapshot of MediaTek Smart Charging control nodes under
/// `/sys/devices/platform/charger/`. Caching reads with a 60s TTL (invalidated on
/// every write) avoids the 3-line/10s MTK kernel `dmesg` spam triggered on each
/// `enable_sc`/`sc_tuisoc`/`sc_ibat_limit`/`sc_etime` read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartChargeSettings {
    pub enable_sc: bool,
    pub sc_tuisoc: u8,
    pub sc_ibat_limit: u32,
    pub sc_stime: u32,
    pub sc_etime: u32,
}

impl Default for SmartChargeSettings {
    fn default() -> Self {
        Self {
            enable_sc: false,
            sc_tuisoc: 80,
            sc_ibat_limit: 2000,
            sc_stime: SC_FULL_DAY_START_SECS,
            sc_etime: SC_FULL_DAY_END_SECS,
        }
    }
}

impl SmartChargeSettings {
    pub fn full_day_window_active(&self) -> bool {
        self.sc_stime == SC_FULL_DAY_START_SECS && self.sc_etime >= SC_FULL_DAY_END_SECS
    }
}

#[derive(Debug, Default)]
pub struct SmartChargeCache {
    inner: Mutex<Option<(Instant, SmartChargeSettings)>>,
}

impl SmartChargeCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_fresh(&self, ttl: Duration) -> Option<SmartChargeSettings> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (stored_at, val) = guard.as_ref()?;
        (stored_at.elapsed() < ttl).then_some(*val)
    }

    pub fn set(&self, val: SmartChargeSettings) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some((Instant::now(), val));
    }

    pub fn invalidate(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }

    #[cfg(test)]
    pub(crate) fn age_for_test(&self, age: Duration) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((stored_at, _)) = guard.as_mut() {
            if let Some(aged) = Instant::now().checked_sub(age) {
                *stored_at = aged;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeskChargeConfig {
    pub enabled: bool,
    pub preset: DeskChargePreset,
    pub target_soc: u8,
    pub ibat_limit_ma: u32,
    pub top_up_timeout_s: u64,
}

impl Default for DeskChargeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            preset: DeskChargePreset::Off,
            target_soc: 60,
            ibat_limit_ma: 2000,
            top_up_timeout_s: DEFAULT_TOP_UP_TIMEOUT_SECS,
        }
    }
}

impl DeskChargeConfig {
    pub fn desk_50() -> Self {
        Self {
            enabled: true,
            preset: DeskChargePreset::Desk50,
            target_soc: 50,
            ibat_limit_ma: 2000,
            top_up_timeout_s: DEFAULT_TOP_UP_TIMEOUT_SECS,
        }
    }

    pub fn desk_60() -> Self {
        Self {
            enabled: true,
            preset: DeskChargePreset::Desk60,
            target_soc: 60,
            ibat_limit_ma: 2000,
            top_up_timeout_s: DEFAULT_TOP_UP_TIMEOUT_SECS,
        }
    }

    pub fn effective_target_soc(&self) -> u8 {
        self.preset.default_soc().unwrap_or(self.target_soc)
    }

    pub fn validated(&self) -> AppResult<Self> {
        let mut out = self.clone();
        if let Some(preset_soc) = out.preset.default_soc() {
            out.target_soc = preset_soc;
        }
        validate_sc_tuisoc(out.target_soc)?;
        validate_sc_ibat_limit(out.ibat_limit_ma)?;
        out.top_up_timeout_s = out
            .top_up_timeout_s
            .clamp(MIN_TOP_UP_TIMEOUT_SECS, MAX_TOP_UP_TIMEOUT_SECS);
        if !out.enabled {
            out.preset = DeskChargePreset::Off;
        } else if out.preset == DeskChargePreset::Off {
            out.preset = DeskChargePreset::from_settings(true, out.target_soc);
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopUpRestoreReason {
    ReachedFull,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopUpState {
    pub active: bool,
    pub started_boot_s: Option<u64>,
    pub expires_boot_s: Option<u64>,
    pub remaining_s: u64,
    pub restore_enable_sc: bool,
    pub restore_sc_tuisoc: u8,
    pub restore_sc_ibat_limit: u32,
    pub last_restore_reason: Option<TopUpRestoreReason>,
}

impl Default for TopUpState {
    fn default() -> Self {
        Self {
            active: false,
            started_boot_s: None,
            expires_boot_s: None,
            remaining_s: 0,
            restore_enable_sc: false,
            restore_sc_tuisoc: 60,
            restore_sc_ibat_limit: 2000,
            last_restore_reason: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeskChargeState {
    pub desk_mode_active: bool,
    pub preset: DeskChargePreset,
    pub enable_sc: bool,
    pub sc_tuisoc: u8,
    pub sc_ibat_limit: u32,
    pub sc_stime: u32,
    pub sc_etime: u32,
    pub full_day_window_active: bool,
    pub top_up: TopUpState,
}

#[derive(Debug, Default)]
struct TopUpRuntime {
    active: bool,
    started_boot_s: Option<u64>,
    expires_boot_s: Option<u64>,
    restore: SmartChargeSettings,
    user_cap: Option<SmartChargeSettings>,
    thermal_pause_active: bool,
    last_restore_reason: Option<TopUpRestoreReason>,
}

/// Coordinates 24/7 Desk Battery Care, 1-tap "Top-Up 100% Before Travel", and
/// Thermal Stage 1+ charging pause strictly via the HIL-verified safe MT6360 Smart Charging nodes
/// (`enable_sc`, `sc_tuisoc=50..=100`, `sc_stime=0`, `sc_etime=86400`).
/// Never writes `current_cmd` or `chg1_current`.
///
/// Enforces `ThermalPauseHasPriority` and `UserCapPreservedAfterCooldownAndTopUp`:
/// all sysfs Smart Charging mutations are serialized under `self.runtime`.
#[derive(Debug, Default)]
pub struct DeskChargeController {
    runtime: Mutex<TopUpRuntime>,
}

fn ensure_user_cap(
    g: &mut TopUpRuntime,
    sysfs_root: &Path,
    sc_cache: &SmartChargeCache,
) -> SmartChargeSettings {
    *g.user_cap.get_or_insert_with(|| {
        if g.active {
            g.restore
        } else {
            read_smart_charge_cached(sysfs_root, sc_cache, SMART_CHARGE_CACHE_TTL)
        }
    })
}

fn effective_policy_settings(g: &TopUpRuntime, hw: SmartChargeSettings) -> SmartChargeSettings {
    if !g.thermal_pause_active {
        hw
    } else if g.active {
        SmartChargeSettings {
            enable_sc: false,
            sc_tuisoc: SC_TUISOC_MAX,
            ..g.user_cap.unwrap_or(hw)
        }
    } else {
        g.user_cap.unwrap_or(hw)
    }
}

impl DeskChargeController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read_charging(
        &self,
        sysfs_root: &Path,
        sc_cache: &SmartChargeCache,
        sc_ttl: Duration,
    ) -> AppResult<PowerChargingStatus> {
        let hw = read_smart_charge_cached(sysfs_root, sc_cache, sc_ttl);
        let (policy, thermal_cap_active) = {
            let g = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            (effective_policy_settings(&g, hw), g.thermal_pause_active)
        };
        read_charging_with_policy(sysfs_root, hw, policy, thermal_cap_active)
    }

    pub fn is_thermal_paused(&self) -> bool {
        self.runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .thermal_pause_active
    }

    pub fn desired_user_cap(&self) -> Option<SmartChargeSettings> {
        self.runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .user_cap
    }

    pub fn set_thermal_pause(
        &self,
        sysfs_root: &Path,
        pause: bool,
        sc_cache: &SmartChargeCache,
    ) -> AppResult<SmartChargeSettings> {
        let mut g = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        let user_cap = ensure_user_cap(&mut g, sysfs_root, sc_cache);
        let applied = if pause {
            write_smart_charge_nodes(
                sysfs_root,
                Some(true),
                Some(SC_TUISOC_MIN),
                None,
                true,
                sc_cache,
            )?
        } else if g.active {
            write_smart_charge_nodes(
                sysfs_root,
                Some(false),
                Some(SC_TUISOC_MAX),
                None,
                true,
                sc_cache,
            )?
        } else {
            write_smart_charge_nodes(
                sysfs_root,
                Some(user_cap.enable_sc),
                Some(user_cap.sc_tuisoc),
                Some(user_cap.sc_ibat_limit),
                true,
                sc_cache,
            )?
        };
        g.thermal_pause_active = pause;
        Ok(applied)
    }

    pub fn update_charging(
        &self,
        sysfs_root: &Path,
        req: PowerChargingUpdateRequest,
        sc_cache: &SmartChargeCache,
    ) -> AppResult<PowerChargingStatus> {
        let (enable_sc, sc_tuisoc) = match req.desk_preset {
            Some(DeskChargePreset::Off) => (Some(false), req.sc_tuisoc),
            Some(preset) if preset.default_soc().is_some() => (Some(true), preset.default_soc()),
            Some(DeskChargePreset::Custom) => (req.enable_sc.or(Some(true)), req.sc_tuisoc),
            Some(_) => (req.enable_sc, req.sc_tuisoc),
            None => (req.enable_sc, req.sc_tuisoc),
        };
        if let Some(tuisoc) = sc_tuisoc {
            validate_sc_tuisoc(tuisoc)?;
        }
        if let Some(ibat) = req.sc_ibat_limit {
            validate_sc_ibat_limit(ibat)?;
        }
        let supersedes_top_up =
            req.desk_preset.is_some() || req.enable_sc.is_some() || req.sc_tuisoc.is_some();

        let mut g = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        let base_user = ensure_user_cap(&mut g, sysfs_root, sc_cache);
        let next_user = SmartChargeSettings {
            enable_sc: enable_sc.unwrap_or(base_user.enable_sc),
            sc_tuisoc: sc_tuisoc.unwrap_or(base_user.sc_tuisoc),
            sc_ibat_limit: req.sc_ibat_limit.unwrap_or(base_user.sc_ibat_limit),
            sc_stime: SC_FULL_DAY_START_SECS,
            sc_etime: SC_FULL_DAY_END_SECS,
        };

        if g.thermal_pause_active {
            // ThermalPauseHasPriority: record user's authoritative cap for post-cooldown
            // restoration without ever weakening active Stage 1+ safe pause50 on sysfs.
            if let Some(ibat) = req.sc_ibat_limit {
                write_smart_charge_nodes(sysfs_root, None, None, Some(ibat), false, sc_cache)?;
            }
            g.user_cap = Some(next_user);
            g.restore = next_user;
            if supersedes_top_up && g.active {
                g.active = false;
                g.started_boot_s = None;
                g.expires_boot_s = None;
                g.last_restore_reason = Some(TopUpRestoreReason::Cancelled);
            }
            let live = read_smart_charge_cached(sysfs_root, sc_cache, SMART_CHARGE_CACHE_TTL);
            return read_charging_with_policy(
                sysfs_root,
                live,
                effective_policy_settings(&g, live),
                true,
            );
        }

        let enforce_full_day =
            enable_sc == Some(true) || sc_tuisoc.is_some() || req.desk_preset.is_some();
        let sc = write_smart_charge_nodes(
            sysfs_root,
            enable_sc,
            sc_tuisoc,
            req.sc_ibat_limit,
            enforce_full_day,
            sc_cache,
        )?;
        g.user_cap = Some(sc);
        g.restore = sc;
        if supersedes_top_up && g.active {
            g.active = false;
            g.started_boot_s = None;
            g.expires_boot_s = None;
            g.last_restore_reason = Some(TopUpRestoreReason::Cancelled);
        }
        read_charging_with_policy(sysfs_root, sc, sc, false)
    }

    pub fn top_up_state(&self, now_boot_s: u64) -> TopUpState {
        let g = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        let remaining_s = if g.active {
            g.expires_boot_s
                .map(|exp| exp.saturating_sub(now_boot_s))
                .unwrap_or(0)
        } else {
            0
        };
        TopUpState {
            active: g.active,
            started_boot_s: g.started_boot_s,
            expires_boot_s: g.expires_boot_s,
            remaining_s,
            restore_enable_sc: g.restore.enable_sc,
            restore_sc_tuisoc: g.restore.sc_tuisoc,
            restore_sc_ibat_limit: g.restore.sc_ibat_limit,
            last_restore_reason: g.last_restore_reason,
        }
    }

    pub fn build_state(&self, sc: SmartChargeSettings, now_boot_s: u64) -> DeskChargeState {
        let top_up = self.top_up_state(now_boot_s);
        let full_day_window_active = sc.full_day_window_active();
        let desk_mode_active = sc.enable_sc && sc.sc_tuisoc <= 80 && full_day_window_active;
        DeskChargeState {
            desk_mode_active,
            preset: DeskChargePreset::from_settings(sc.enable_sc, sc.sc_tuisoc),
            enable_sc: sc.enable_sc,
            sc_tuisoc: sc.sc_tuisoc,
            sc_ibat_limit: sc.sc_ibat_limit,
            sc_stime: sc.sc_stime,
            sc_etime: sc.sc_etime,
            full_day_window_active,
            top_up,
        }
    }

    pub fn mark_top_up_cancelled(&self) {
        let mut g = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        if g.active {
            g.active = false;
            g.started_boot_s = None;
            g.expires_boot_s = None;
            g.last_restore_reason = Some(TopUpRestoreReason::Cancelled);
        }
    }

    pub fn apply_desk_config(
        &self,
        sysfs_root: &Path,
        cfg: &DeskChargeConfig,
        sc_cache: &SmartChargeCache,
    ) -> AppResult<DeskChargeState> {
        let clean = cfg.validated()?;
        let target_soc = clean.effective_target_soc();
        let desired = SmartChargeSettings {
            enable_sc: clean.enabled,
            sc_tuisoc: target_soc,
            sc_ibat_limit: clean.ibat_limit_ma,
            sc_stime: SC_FULL_DAY_START_SECS,
            sc_etime: SC_FULL_DAY_END_SECS,
        };
        let sc = {
            let mut g = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            let applied = if g.thermal_pause_active {
                // Keep thermal pause50 active on sysfs; save authoritative user cap for cooldown.
                read_smart_charge_cached(sysfs_root, sc_cache, SMART_CHARGE_CACHE_TTL)
            } else {
                write_smart_charge_nodes(
                    sysfs_root,
                    Some(clean.enabled),
                    Some(target_soc),
                    Some(clean.ibat_limit_ma),
                    true,
                    sc_cache,
                )?
            };
            g.user_cap = Some(desired);
            g.restore = desired;
            if g.active {
                g.active = false;
                g.started_boot_s = None;
                g.expires_boot_s = None;
                g.last_restore_reason = Some(TopUpRestoreReason::Cancelled);
            }
            applied
        };
        Ok(self.build_state(sc, boottime_secs()))
    }

    pub fn start_top_up(
        &self,
        sysfs_root: &Path,
        timeout_s: Option<u64>,
        now_boot_s: u64,
        sc_cache: &SmartChargeCache,
    ) -> AppResult<DeskChargeState> {
        let dur_s = timeout_s
            .unwrap_or(DEFAULT_TOP_UP_TIMEOUT_SECS)
            .clamp(MIN_TOP_UP_TIMEOUT_SECS, MAX_TOP_UP_TIMEOUT_SECS);
        let sc = {
            let mut g = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            let user_cap = ensure_user_cap(&mut g, sysfs_root, sc_cache);
            let applied = if g.thermal_pause_active {
                // ThermalPauseHasPriority: do not lift pause50 while hot; defer 100% top-up
                // until thermal governor cools to Normal.
                read_smart_charge_cached(sysfs_root, sc_cache, SMART_CHARGE_CACHE_TTL)
            } else {
                write_smart_charge_nodes(
                    sysfs_root,
                    Some(false),
                    Some(SC_TUISOC_MAX),
                    None,
                    true,
                    sc_cache,
                )?
            };
            if !g.active {
                g.restore = user_cap;
            }
            g.active = true;
            g.started_boot_s = Some(now_boot_s);
            g.expires_boot_s = Some(now_boot_s.saturating_add(dur_s));
            g.last_restore_reason = None;
            applied
        };
        Ok(self.build_state(sc, now_boot_s))
    }

    pub fn cancel_top_up(
        &self,
        sysfs_root: &Path,
        now_boot_s: u64,
        sc_cache: &SmartChargeCache,
    ) -> AppResult<DeskChargeState> {
        let sc = {
            let mut g = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            if g.active {
                let prev = g.user_cap.unwrap_or(g.restore);
                let applied = if g.thermal_pause_active {
                    read_smart_charge_cached(sysfs_root, sc_cache, SMART_CHARGE_CACHE_TTL)
                } else {
                    write_smart_charge_nodes(
                        sysfs_root,
                        Some(prev.enable_sc),
                        Some(prev.sc_tuisoc),
                        Some(prev.sc_ibat_limit),
                        true,
                        sc_cache,
                    )?
                };
                g.active = false;
                g.started_boot_s = None;
                g.expires_boot_s = None;
                g.last_restore_reason = Some(TopUpRestoreReason::Cancelled);
                applied
            } else {
                read_smart_charge_cached(sysfs_root, sc_cache, SMART_CHARGE_CACHE_TTL)
            }
        };
        Ok(self.build_state(sc, now_boot_s))
    }

    pub fn tick_top_up(
        &self,
        sysfs_root: &Path,
        battery_pct: u8,
        now_boot_s: u64,
        sc_cache: &SmartChargeCache,
    ) -> AppResult<Option<TopUpRestoreReason>> {
        let mut g = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        let reason = if !g.active {
            return Ok(None);
        } else if battery_pct >= 100 {
            TopUpRestoreReason::ReachedFull
        } else if g.expires_boot_s.is_some_and(|exp| now_boot_s >= exp) {
            TopUpRestoreReason::TimedOut
        } else {
            return Ok(None);
        };
        if !g.thermal_pause_active {
            let prev = g.user_cap.unwrap_or(g.restore);
            write_smart_charge_nodes(
                sysfs_root,
                Some(prev.enable_sc),
                Some(prev.sc_tuisoc),
                Some(prev.sc_ibat_limit),
                true,
                sc_cache,
            )?;
        }
        g.active = false;
        g.started_boot_s = None;
        g.expires_boot_s = None;
        g.last_restore_reason = Some(reason);
        Ok(Some(reason))
    }
}

pub fn validate_sc_tuisoc(tuisoc: u8) -> AppResult<()> {
    if !(SC_TUISOC_MIN..=SC_TUISOC_MAX).contains(&tuisoc) || !tuisoc.is_multiple_of(5) {
        return Err(AppError::bad_request(
            "sc_tuisoc must be between 50 and 100 in steps of 5",
        ));
    }
    Ok(())
}

pub fn validate_sc_ibat_limit(ibat: u32) -> AppResult<()> {
    if !(SC_IBAT_MIN_MA..=SC_IBAT_MAX_MA).contains(&ibat) {
        return Err(AppError::bad_request(
            "sc_ibat_limit must be between 500 and 5000 mA",
        ));
    }
    Ok(())
}

pub fn read_smart_charge_uncached(sysfs_root: &Path) -> SmartChargeSettings {
    let mut p = sysfs_root.join("devices/platform/charger/enable_sc");
    let enable_sc = read_u8_stack(&p).unwrap_or(0) != 0;
    p.set_file_name("sc_tuisoc");
    let sc_tuisoc = read_u8_stack(&p)
        .unwrap_or(80)
        .clamp(SC_TUISOC_MIN, SC_TUISOC_MAX);
    p.set_file_name("sc_ibat_limit");
    let sc_ibat_limit = read_u32_stack(&p)
        .unwrap_or(2000)
        .clamp(SC_IBAT_MIN_MA, SC_IBAT_MAX_MA);
    p.set_file_name("sc_stime");
    let sc_stime = read_u32_stack(&p).unwrap_or(SC_FULL_DAY_START_SECS);
    p.set_file_name("sc_etime");
    let sc_etime = read_u32_stack(&p).unwrap_or(SC_FULL_DAY_END_SECS);
    SmartChargeSettings {
        enable_sc,
        sc_tuisoc,
        sc_ibat_limit,
        sc_stime,
        sc_etime,
    }
}

pub fn read_smart_charge_cached(
    sysfs_root: &Path,
    sc_cache: &SmartChargeCache,
    ttl: Duration,
) -> SmartChargeSettings {
    if let Some(hit) = sc_cache.get_fresh(ttl) {
        return hit;
    }
    let fresh = read_smart_charge_uncached(sysfs_root);
    sc_cache.set(fresh);
    fresh
}

/// Writes MT6360 Smart Charging control nodes safely (never touches `current_cmd`
/// or `chg1_current`) and invalidates + refreshes `sc_cache`.
pub fn write_smart_charge_nodes(
    sysfs_root: &Path,
    enable_sc: Option<bool>,
    sc_tuisoc: Option<u8>,
    sc_ibat_limit: Option<u32>,
    enforce_full_day_window: bool,
    sc_cache: &SmartChargeCache,
) -> AppResult<SmartChargeSettings> {
    if let Some(tuisoc) = sc_tuisoc {
        validate_sc_tuisoc(tuisoc)?;
    }
    if let Some(ibat) = sc_ibat_limit {
        validate_sc_ibat_limit(ibat)?;
    }
    let chg_dir = sysfs_root.join("devices/platform/charger");
    fs::create_dir_all(&chg_dir)?;
    if enforce_full_day_window {
        fs::write(
            chg_dir.join("sc_stime"),
            format!("{SC_FULL_DAY_START_SECS}\n"),
        )?;
        fs::write(
            chg_dir.join("sc_etime"),
            format!("{SC_FULL_DAY_END_SECS}\n"),
        )?;
    }
    if let Some(en) = enable_sc {
        fs::write(chg_dir.join("enable_sc"), if en { "1\n" } else { "0\n" })?;
    }
    if let Some(tuisoc) = sc_tuisoc {
        fs::write(chg_dir.join("sc_tuisoc"), format!("{tuisoc}\n"))?;
    }
    if let Some(ibat) = sc_ibat_limit {
        fs::write(chg_dir.join("sc_ibat_limit"), format!("{ibat}\n"))?;
    }
    sc_cache.invalidate();
    let fresh = read_smart_charge_uncached(sysfs_root);
    sc_cache.set(fresh);
    Ok(fresh)
}

/// Boot-time reconciliation helper for persisted 24/7 Desk Battery Care config.
pub fn reconcile_desk_charge_on_boot(
    sysfs_root: &Path,
    cfg: &DeskChargeConfig,
    controller: &DeskChargeController,
    sc_cache: &SmartChargeCache,
) -> AppResult<DeskChargeState> {
    controller.apply_desk_config(sysfs_root, cfg, sc_cache)
}

/// Safe thermal Stage 1 charging pause helper.
/// Uses `enable_sc=1`, `sc_tuisoc=50`, `sc_stime=0`, `sc_etime=86400` and NEVER
/// writes `current_cmd 0 1` or `chg1_current=0`.
pub fn apply_thermal_charge_pause(
    sysfs_root: &Path,
    pause: bool,
    restore_settings: Option<SmartChargeSettings>,
    sc_cache: &SmartChargeCache,
) -> AppResult<SmartChargeSettings> {
    if pause {
        write_smart_charge_nodes(
            sysfs_root,
            Some(true),
            Some(SC_TUISOC_MIN),
            None,
            true,
            sc_cache,
        )
    } else if let Some(prev) = restore_settings {
        write_smart_charge_nodes(
            sysfs_root,
            Some(prev.enable_sc),
            Some(prev.sc_tuisoc),
            Some(prev.sc_ibat_limit),
            true,
            sc_cache,
        )
    } else {
        write_smart_charge_nodes(sysfs_root, Some(false), None, None, true, sc_cache)
    }
}

pub fn read_charging(sysfs_root: &Path) -> AppResult<PowerChargingStatus> {
    let sc = read_smart_charge_uncached(sysfs_root);
    read_charging_with_settings(sysfs_root, sc)
}

#[cfg(test)]
pub(crate) fn read_charging_cached(
    sysfs_root: &Path,
    sc_cache: &SmartChargeCache,
    sc_ttl: Duration,
) -> AppResult<PowerChargingStatus> {
    let sc = read_smart_charge_cached(sysfs_root, sc_cache, sc_ttl);
    read_charging_with_settings(sysfs_root, sc)
}

fn read_charging_with_settings(
    sysfs_root: &Path,
    sc: SmartChargeSettings,
) -> AppResult<PowerChargingStatus> {
    read_charging_with_policy(sysfs_root, sc, sc, false)
}

fn read_charging_with_policy(
    sysfs_root: &Path,
    hw: SmartChargeSettings,
    policy: SmartChargeSettings,
    thermal_cap_active: bool,
) -> AppResult<PowerChargingStatus> {
    let mut bat = sysfs_root.join("class/power_supply/battery/capacity");
    let mut chg = sysfs_root.join("devices/platform/charger/chg1_current");

    let battery_pct = read_u8_stack(&bat).unwrap_or(0).min(100);
    bat.set_file_name("status");
    let mut status_buf = [0u8; 64];
    let raw_status = read_stack_trimmed(&bat, &mut status_buf).unwrap_or("Unknown");
    bat.set_file_name("voltage_now");
    let voltage_uv = read_u64_stack(&bat).unwrap_or(0);
    let voltage_mv = (voltage_uv / 1000) as u32;

    bat.set_file_name("current_now");
    let current_ua = read_i64_stack(&bat).unwrap_or(0);
    let current_ma = if current_ua != 0 {
        (current_ua / 1000) as i32
    } else {
        read_u32_sentinel_zero(&chg).unwrap_or(0) as i32
    };

    let charging_state = derive_charging_state(raw_status, hw.enable_sc, battery_pct, hw.sc_tuisoc);
    let charging_watts = match charging_state {
        ChargingState::Charging => ((voltage_mv as f64) * (current_ma.max(0) as f64)) / 1_000_000.0,
        ChargingState::Capped | ChargingState::Full | ChargingState::Discharging => 0.0,
    };

    chg.set_file_name("pdc_max_watt");
    let pdc_max_uw = read_u64_stack(&chg).unwrap_or(0);
    let pdc_max_watts = (pdc_max_uw as f64) / 1_000_000.0;

    bat.set_file_name("temp");
    let temp_tenths = read_i32_stack(&bat).unwrap_or(0);
    let temp_c = (temp_tenths as f64) / 10.0;

    bat.set_file_name("cycle_count");
    let cycle_count = read_u32_stack(&bat).unwrap_or(0);
    bat.set_file_name("health");
    let health = read_trimmed(&bat).unwrap_or_else(|| "Unknown".to_string());

    bat.set_file_name("charge_full");
    let charge_full_uah = read_u64_stack(&bat).unwrap_or(0);
    bat.set_file_name("charge_full_design");
    let charge_full_design = read_u64_stack(&bat).unwrap_or(0);

    let (charge_full_design_anomaly, design_ratio_pct) =
        compute_design_health(charge_full_uah, charge_full_design);

    Ok(PowerChargingStatus {
        enable_sc: policy.enable_sc,
        sc_tuisoc: policy.sc_tuisoc,
        sc_ibat_limit: policy.sc_ibat_limit,
        battery_pct,
        charging_state,
        voltage_mv,
        current_ma,
        charging_watts,
        pdc_max_watts,
        temp_c,
        cycle_count,
        health,
        charge_full_uah,
        charge_full_design,
        charge_full_design_anomaly,
        design_ratio_pct,
        desk_preset: Some(DeskChargePreset::from_settings(
            policy.enable_sc,
            policy.sc_tuisoc,
        )),
        top_up_active: None,
        top_up_remaining_s: None,
        vbus_mv: None,
        vsys_mv: None,
        ibus_ma: None,
        router_watts: None,
        underpowered_hub: None,
        underpowered_hub_reason: None,
        pd_ready: None,
        thermal_cap_active: Some(thermal_cap_active),
    })
}

#[cfg(test)]
pub(crate) fn write_charging_with_cache(
    sysfs_root: &Path,
    req: PowerChargingUpdateRequest,
    sc_cache: &SmartChargeCache,
) -> AppResult<PowerChargingStatus> {
    let (enable_sc, sc_tuisoc) = match req.desk_preset {
        Some(DeskChargePreset::Off) => (Some(false), req.sc_tuisoc),
        Some(preset) if preset.default_soc().is_some() => (Some(true), preset.default_soc()),
        Some(DeskChargePreset::Custom) => (req.enable_sc.or(Some(true)), req.sc_tuisoc),
        Some(_) => (req.enable_sc, req.sc_tuisoc),
        None => (req.enable_sc, req.sc_tuisoc),
    };
    let enforce_full_day =
        enable_sc == Some(true) || sc_tuisoc.is_some() || req.desk_preset.is_some();
    let sc = write_smart_charge_nodes(
        sysfs_root,
        enable_sc,
        sc_tuisoc,
        req.sc_ibat_limit,
        enforce_full_day,
        sc_cache,
    )?;
    read_charging_with_settings(sysfs_root, sc)
}

pub(crate) fn compute_design_health(
    charge_full_uah: u64,
    charge_full_design: u64,
) -> (bool, Option<f64>) {
    if charge_full_design == 0 {
        return (false, None);
    }
    let ratio = (charge_full_uah as f64 / charge_full_design as f64) * 100.0;
    if ratio > 200.0 {
        (true, None)
    } else {
        (false, Some((ratio * 10.0).round() / 10.0))
    }
}

fn derive_charging_state(
    raw_status: &str,
    enable_sc: bool,
    battery_pct: u8,
    sc_tuisoc: u8,
) -> ChargingState {
    if raw_status.trim() == "Discharging" {
        return ChargingState::Discharging;
    }
    if enable_sc && battery_pct >= sc_tuisoc {
        return ChargingState::Capped;
    }
    match raw_status.trim() {
        "Full" => ChargingState::Full,
        "Not charging" => {
            if enable_sc {
                ChargingState::Capped
            } else {
                ChargingState::Discharging
            }
        }
        _ => ChargingState::Charging,
    }
}

#[cfg(test)]
#[path = "battery_tests.rs"]
mod tests;
