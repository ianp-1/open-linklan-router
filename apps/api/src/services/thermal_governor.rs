use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::modem::read_clmutt_thermal_sync;
use crate::sysfs::battery::{SmartChargeCache, SC_FULL_DAY_END_SECS, SC_TUISOC_MIN};
use crate::sysfs::read_trimmed;
use crate::types::ModemThermalThrottle;
pub use crate::types::{CooldownStage, CpuClusterTelemetry, CpuFreqCaps, PowerProfile};

pub const BIG_BALANCED_CAP_KHZ: u32 = 1_800_000;
pub const BIG_ECO_CAP_KHZ: u32 = 1_540_000;
pub const LITTLE_ECO_CAP_KHZ: u32 = 1_500_000;
pub const BIG_STAGE2_CAP_KHZ: u32 = 1_540_000;
pub const BIG_STAGE3_CAP_KHZ: u32 = 1_140_000;
pub const LITTLE_STAGE3_CAP_KHZ: u32 = 1_310_000;

pub const LOW_BATTERY_ECO_ENTER_PCT: u8 = 20;
pub const LOW_BATTERY_ECO_EXIT_PCT: u8 = 25;

pub const STAGE1_NR_PA_ENTER_C: f64 = 60.0;
pub const STAGE1_BAT_ENTER_C: f64 = 40.0;
pub const STAGE1_NR_PA_EXIT_C: f64 = 50.0;
pub const STAGE1_BAT_EXIT_C: f64 = 32.0;

pub const STAGE2_NR_PA_ENTER_C: f64 = 65.0;
pub const STAGE2_NR_PA_EXIT_C: f64 = 55.0;
pub const STAGE2_CLMUTT_COOLER_ENTER: u8 = 2;

pub const STAGE3_CPU_ENTER_C: f64 = 70.0;
pub const STAGE3_NR_PA_ENTER_C: f64 = 75.0;
pub const STAGE3_CPU_EXIT_C: f64 = 60.0;
pub const STAGE3_NR_PA_EXIT_C: f64 = 64.0;

pub const CLMUTT_ESCALATE_DWELL_S: u64 = 30;
pub const COOLDOWN_EXIT_DWELL_S: u64 = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GovernorAction {
    /// Pause charging via safe MT6360 Smart Charging (`enable_sc=1, sc_tuisoc=50, sc_etime=86400`).
    /// Never writes `current_cmd 0 1` or `chg1_current=0`.
    PauseChargingSafe { sc_tuisoc: u8, sc_etime: u32 },
    /// Resume previous charging configuration after Stage 1 clears.
    ResumeCharging,
    /// Emit hitless NR SCG deactivation (`AT+EGMC=1,"endc_deactivation",1,0`) via Wave 1 arbitrator.
    ShedNrScg,
    /// Re-enable NR SCG (`AT+EGMC=1,"endc_deactivation",0,0`) via Wave 1 arbitrator.
    RestoreNrScg,
    /// Apply CPU cluster max frequency limits via PPM userlimit / cpufreq (`None` = unlimited).
    SetCpuFreqCaps {
        little_max_khz: Option<u32>,
        big_max_khz: Option<u32>,
    },
    /// Dim or restore on-device LCD backlight during Stage 3 thermal protection.
    SetLcdDim { dimmed: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThermalGovernorInput {
    pub now_boot_s: u64,
    pub ac_online: bool,
    pub battery_pct: u8,
    pub cpu_temp_c: f64,
    pub nr_pa_temp_c: f64,
    pub battery_temp_c: f64,
    /// Max active MTK clmutt TX power backoff in dB (`max(lte, nr)`).
    pub clmutt_tx_pwr_db: u8,
    /// Max active MTK clmutt cooler level (`max(lte, nr)`).
    pub clmutt_cooler_lv: u8,
}

impl ThermalGovernorInput {
    pub fn from_modem_throttle(
        now_boot_s: u64,
        ac_online: bool,
        battery_pct: u8,
        cpu_temp_c: f64,
        nr_pa_temp_c: f64,
        battery_temp_c: f64,
        modem_thermal: &ModemThermalThrottle,
    ) -> Self {
        Self {
            now_boot_s,
            ac_online,
            battery_pct,
            cpu_temp_c,
            nr_pa_temp_c,
            battery_temp_c,
            clmutt_tx_pwr_db: modem_thermal
                .tx_backoff_lte_db
                .max(modem_thermal.tx_backoff_nr_db),
            clmutt_cooler_lv: modem_thermal
                .cooler_level_lte
                .max(modem_thermal.cooler_level_nr),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThermalGovernorStatus {
    pub configured_profile: PowerProfile,
    pub effective_profile: PowerProfile,
    pub stage: CooldownStage,
    pub charging_paused: bool,
    pub nr_scg_shed: bool,
    pub lcd_dimmed: bool,
    pub cpu_caps: CpuFreqCaps,
    pub cooldown_dwell_elapsed_s: u64,
    pub cooldown_dwell_required_s: u64,
    pub trigger_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThermalGovernorDecision {
    pub status: ThermalGovernorStatus,
    pub actions: Vec<GovernorAction>,
}

/// Pure, deterministic RAM-only thermal & power governor state machine.
/// Reverts cleanly on reboot or `reset()`.
#[derive(Debug, Clone)]
pub struct ThermalGovernor {
    configured_profile: PowerProfile,
    effective_profile: PowerProfile,
    stage: CooldownStage,
    auto_low_battery_eco: bool,
    clmutt_tx_pwr_since: Option<u64>,
    clmutt_cooler_since: Option<u64>,
    cooldown_clear_since: Option<u64>,
    trigger_reason: Option<String>,
    applied_charging_paused: bool,
    applied_nr_scg_shed: bool,
    applied_lcd_dimmed: bool,
    applied_cpu_caps: CpuFreqCaps,
}

impl Default for ThermalGovernor {
    fn default() -> Self {
        Self::new(PowerProfile::Auto)
    }
}

impl ThermalGovernor {
    pub fn new(profile: PowerProfile) -> Self {
        let effective = match profile {
            PowerProfile::Auto => PowerProfile::Performance,
            other => other,
        };
        Self {
            configured_profile: profile,
            effective_profile: effective,
            stage: CooldownStage::Normal,
            auto_low_battery_eco: false,
            clmutt_tx_pwr_since: None,
            clmutt_cooler_since: None,
            cooldown_clear_since: None,
            trigger_reason: None,
            applied_charging_paused: false,
            applied_nr_scg_shed: false,
            applied_lcd_dimmed: false,
            applied_cpu_caps: CpuFreqCaps::unlimited(),
        }
    }

    pub fn set_profile(&mut self, profile: PowerProfile) -> ThermalGovernorDecision {
        self.configured_profile = profile;
        if profile != PowerProfile::Auto {
            self.effective_profile = profile;
            self.auto_low_battery_eco = false;
        }
        let actions = self.reconcile_actions();
        ThermalGovernorDecision {
            status: self.status(0),
            actions,
        }
    }

    /// Resets all RAM-only thermal governor overrides and emits actions to restore
    /// hardware defaults (unlimited CPU caps, charging resumed, NR SCG restored, LCD undimmed).
    pub fn reset(&mut self) -> ThermalGovernorDecision {
        self.configured_profile = PowerProfile::Auto;
        self.effective_profile = PowerProfile::Performance;
        self.stage = CooldownStage::Normal;
        self.auto_low_battery_eco = false;
        self.clmutt_tx_pwr_since = None;
        self.clmutt_cooler_since = None;
        self.cooldown_clear_since = None;
        self.trigger_reason = None;
        let actions = self.reconcile_actions();
        ThermalGovernorDecision {
            status: self.status(0),
            actions,
        }
    }

    pub fn evaluate(&mut self, input: &ThermalGovernorInput) -> ThermalGovernorDecision {
        // 1. Update effective profile for Auto mode.
        self.effective_profile = match self.configured_profile {
            PowerProfile::Auto => {
                if input.ac_online {
                    self.auto_low_battery_eco = false;
                    PowerProfile::Performance
                } else {
                    if input.battery_pct <= LOW_BATTERY_ECO_ENTER_PCT {
                        self.auto_low_battery_eco = true;
                    } else if input.battery_pct >= LOW_BATTERY_ECO_EXIT_PCT {
                        self.auto_low_battery_eco = false;
                    }
                    if self.auto_low_battery_eco {
                        PowerProfile::Eco
                    } else {
                        PowerProfile::Balanced
                    }
                }
            }
            manual => manual,
        };

        // 2. Track 30s dwell timers for kernel clmutt signals.
        let tx_pwr_sustained = update_dwell(
            &mut self.clmutt_tx_pwr_since,
            input.clmutt_tx_pwr_db > 0,
            input.now_boot_s,
            CLMUTT_ESCALATE_DWELL_S,
        );
        let cooler_sustained = update_dwell(
            &mut self.clmutt_cooler_since,
            input.clmutt_cooler_lv >= STAGE2_CLMUTT_COOLER_ENTER,
            input.now_boot_s,
            CLMUTT_ESCALATE_DWELL_S,
        );

        // 3. Determine highest triggered escalation stage.
        let (target_escalate, reason) =
            highest_escalation_trigger(input, tx_pwr_sustained, cooler_sustained);

        // 4. Escalate immediately if triggered above current stage; otherwise apply
        // wide hysteresis + 120s continuous dwell step-down.
        if target_escalate > self.stage {
            self.stage = target_escalate;
            self.cooldown_clear_since = None;
            self.trigger_reason = reason;
        } else if target_escalate == self.stage && self.stage != CooldownStage::Normal {
            // Still actively triggered at current stage -> reset cool-down dwell.
            self.cooldown_clear_since = None;
            if reason.is_some() {
                self.trigger_reason = reason;
            }
        } else if self.stage != CooldownStage::Normal {
            let can_step_down = match self.stage {
                CooldownStage::Normal => false,
                CooldownStage::Stage1 => {
                    input.nr_pa_temp_c <= STAGE1_NR_PA_EXIT_C
                        && input.battery_temp_c <= STAGE1_BAT_EXIT_C
                        && input.clmutt_tx_pwr_db == 0
                }
                CooldownStage::Stage2 => {
                    input.nr_pa_temp_c <= STAGE2_NR_PA_EXIT_C && input.clmutt_cooler_lv == 0
                }
                CooldownStage::Stage3 => {
                    input.cpu_temp_c <= STAGE3_CPU_EXIT_C
                        && input.nr_pa_temp_c <= STAGE3_NR_PA_EXIT_C
                }
            };

            if update_dwell(
                &mut self.cooldown_clear_since,
                can_step_down,
                input.now_boot_s,
                COOLDOWN_EXIT_DWELL_S,
            ) {
                self.stage = match self.stage {
                    CooldownStage::Stage3 => CooldownStage::Stage2,
                    CooldownStage::Stage2 => CooldownStage::Stage1,
                    CooldownStage::Stage1 | CooldownStage::Normal => CooldownStage::Normal,
                };
                self.cooldown_clear_since = None;
                if self.stage == CooldownStage::Normal {
                    self.trigger_reason = None;
                }
            }
        }

        let actions = self.reconcile_actions();
        ThermalGovernorDecision {
            status: self.status(input.now_boot_s),
            actions,
        }
    }

    pub fn revert_failed_charging_action(&mut self, failed_want_pause: bool) {
        if self.applied_charging_paused == failed_want_pause {
            self.applied_charging_paused = !failed_want_pause;
        }
    }

    pub fn status(&self, now_boot_s: u64) -> ThermalGovernorStatus {
        let elapsed = self
            .cooldown_clear_since
            .map(|since| now_boot_s.saturating_sub(since))
            .unwrap_or(0);
        ThermalGovernorStatus {
            configured_profile: self.configured_profile,
            effective_profile: self.effective_profile,
            stage: self.stage,
            charging_paused: self.applied_charging_paused,
            nr_scg_shed: self.applied_nr_scg_shed,
            lcd_dimmed: self.applied_lcd_dimmed,
            cpu_caps: self.applied_cpu_caps,
            cooldown_dwell_elapsed_s: elapsed,
            cooldown_dwell_required_s: COOLDOWN_EXIT_DWELL_S,
            trigger_reason: self.trigger_reason.clone(),
        }
    }

    fn desired_cpu_caps(&self) -> CpuFreqCaps {
        let profile_caps = match self.effective_profile {
            PowerProfile::Auto | PowerProfile::Performance => CpuFreqCaps::unlimited(),
            PowerProfile::Balanced => CpuFreqCaps::new(None, Some(BIG_BALANCED_CAP_KHZ)),
            PowerProfile::Eco => CpuFreqCaps::new(Some(LITTLE_ECO_CAP_KHZ), Some(BIG_ECO_CAP_KHZ)),
        };
        let thermal_caps = match self.stage {
            CooldownStage::Normal | CooldownStage::Stage1 => CpuFreqCaps::unlimited(),
            CooldownStage::Stage2 => CpuFreqCaps::new(None, Some(BIG_STAGE2_CAP_KHZ)),
            CooldownStage::Stage3 => {
                CpuFreqCaps::new(Some(LITTLE_STAGE3_CAP_KHZ), Some(BIG_STAGE3_CAP_KHZ))
            }
        };
        profile_caps.intersect(thermal_caps)
    }

    fn reconcile_actions(&mut self) -> Vec<GovernorAction> {
        let mut actions = Vec::new();

        let (want_pause, want_shed) = (
            self.stage >= CooldownStage::Stage1,
            self.stage >= CooldownStage::Stage2,
        );
        if want_pause != self.applied_charging_paused {
            self.applied_charging_paused = want_pause;
            actions.push(if want_pause {
                GovernorAction::PauseChargingSafe {
                    sc_tuisoc: SC_TUISOC_MIN,
                    sc_etime: SC_FULL_DAY_END_SECS,
                }
            } else {
                GovernorAction::ResumeCharging
            });
        }
        if want_shed != self.applied_nr_scg_shed {
            self.applied_nr_scg_shed = want_shed;
            actions.push(if want_shed {
                GovernorAction::ShedNrScg
            } else {
                GovernorAction::RestoreNrScg
            });
        }

        let want_caps = self.desired_cpu_caps();
        if want_caps != self.applied_cpu_caps {
            self.applied_cpu_caps = want_caps;
            actions.push(GovernorAction::SetCpuFreqCaps {
                little_max_khz: want_caps.little_max_khz,
                big_max_khz: want_caps.big_max_khz,
            });
        }

        let want_lcd_dim = self.stage >= CooldownStage::Stage3;
        if want_lcd_dim != self.applied_lcd_dimmed {
            self.applied_lcd_dimmed = want_lcd_dim;
            actions.push(GovernorAction::SetLcdDim {
                dimmed: want_lcd_dim,
            });
        }

        actions
    }
}

fn highest_escalation_trigger(
    inp: &ThermalGovernorInput,
    tx_pwr_sustained: bool,
    cooler_sustained: bool,
) -> (CooldownStage, Option<String>) {
    use CooldownStage::*;
    let hit = if inp.cpu_temp_c >= STAGE3_CPU_ENTER_C {
        (
            Stage3,
            format!("CPU {:.1}C >= {STAGE3_CPU_ENTER_C:.0}C", inp.cpu_temp_c),
        )
    } else if inp.nr_pa_temp_c >= STAGE3_NR_PA_ENTER_C {
        (
            Stage3,
            format!(
                "NR PA {:.1}C >= {STAGE3_NR_PA_ENTER_C:.0}C",
                inp.nr_pa_temp_c
            ),
        )
    } else if inp.nr_pa_temp_c >= STAGE2_NR_PA_ENTER_C {
        (
            Stage2,
            format!(
                "NR PA {:.1}C >= {STAGE2_NR_PA_ENTER_C:.0}C",
                inp.nr_pa_temp_c
            ),
        )
    } else if cooler_sustained {
        (
            Stage2,
            format!(
                "clmutt_cooler_lv={} >= {CLMUTT_ESCALATE_DWELL_S}s",
                inp.clmutt_cooler_lv
            ),
        )
    } else if inp.nr_pa_temp_c >= STAGE1_NR_PA_ENTER_C {
        (
            Stage1,
            format!(
                "NR PA {:.1}C >= {STAGE1_NR_PA_ENTER_C:.0}C",
                inp.nr_pa_temp_c
            ),
        )
    } else if inp.battery_temp_c >= STAGE1_BAT_ENTER_C {
        (
            Stage1,
            format!("Bat {:.1}C >= {STAGE1_BAT_ENTER_C:.0}C", inp.battery_temp_c),
        )
    } else if tx_pwr_sustained {
        (
            Stage1,
            format!(
                "clmutt_tx_pwr={}dB >= {CLMUTT_ESCALATE_DWELL_S}s",
                inp.clmutt_tx_pwr_db
            ),
        )
    } else {
        return (Normal, None);
    };
    (hit.0, Some(hit.1))
}

fn update_dwell(since: &mut Option<u64>, cond: bool, now_boot_s: u64, required_s: u64) -> bool {
    if !cond {
        *since = None;
        return false;
    }
    let start = *since.get_or_insert(now_boot_s);
    now_boot_s.saturating_sub(start) >= required_s
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ThermalGovernorHwSnapshot {
    pub clmutt: ModemThermalThrottle,
    pub ppm_thermal_cur_power_mw: Option<u32>,
    pub little_cluster: CpuClusterTelemetry,
    pub big_cluster: CpuClusterTelemetry,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ThermalExecutionReport {
    pub applied_ppm_caps: bool,
    pub applied_cpufreq_caps: bool,
    pub charging_action_applied: bool,
    /// `Some(pause)` when a sysfs charging pause/resume write failed so `ThermalGovernor`
    /// reverts `applied_charging_paused` and retries on the next tick.
    pub charging_action_failed: Option<bool>,
    /// `Some(true)` -> caller should invoke Wave 1 arbitrator `AT+EGMC=1,"endc_deactivation",1,0`.
    /// `Some(false)` -> caller should invoke `AT+EGMC=1,"endc_deactivation",0,0`.
    pub nr_scg_shed_request: Option<bool>,
    /// `Some(true)` -> caller should dim LCD; `Some(false)` -> restore LCD brightness.
    pub lcd_dim_request: Option<bool>,
    pub errors: Vec<String>,
}

/// Executes RAM-only `ThermalGovernor` hardware actions against MT6877 PPM,
/// `cpufreq`, and MT6360 Smart Charging sysfs nodes.
#[derive(Clone)]
pub struct ThermalGovernorExecutor {
    sysfs_root: PathBuf,
    proc_root: PathBuf,
    smart_charge_cache: Arc<SmartChargeCache>,
    desk_charge: Arc<crate::sysfs::battery::DeskChargeController>,
}

impl ThermalGovernorExecutor {
    pub fn new(
        sysfs_root: impl Into<PathBuf>,
        proc_root: impl Into<PathBuf>,
        smart_charge_cache: Arc<SmartChargeCache>,
    ) -> Self {
        Self::new_with_controller(
            sysfs_root,
            proc_root,
            smart_charge_cache,
            Arc::new(crate::sysfs::battery::DeskChargeController::new()),
        )
    }

    pub fn new_with_controller(
        sysfs_root: impl Into<PathBuf>,
        proc_root: impl Into<PathBuf>,
        smart_charge_cache: Arc<SmartChargeCache>,
        desk_charge: Arc<crate::sysfs::battery::DeskChargeController>,
    ) -> Self {
        Self {
            sysfs_root: sysfs_root.into(),
            proc_root: proc_root.into(),
            smart_charge_cache,
            desk_charge,
        }
    }

    pub fn read_hardware_snapshot(&self) -> ThermalGovernorHwSnapshot {
        let clmutt = read_clmutt_thermal_sync(&self.proc_root.join("driver/thermal"));

        let ppm_thermal_cur_power_mw = read_trimmed(&self.proc_root.join("ppm/thermal_cur_power"))
            .and_then(|s| {
                s.split(|c: char| !c.is_ascii_digit())
                    .find(|tok| !tok.is_empty())
                    .and_then(|tok| tok.parse::<u32>().ok())
            });

        let little_cluster = read_cluster_cpufreq(&self.sysfs_root, 0);
        let big_cluster = read_cluster_cpufreq(&self.sysfs_root, 6);

        ThermalGovernorHwSnapshot {
            clmutt,
            ppm_thermal_cur_power_mw,
            little_cluster,
            big_cluster,
        }
    }

    pub fn execute_actions(&self, actions: &[GovernorAction]) -> ThermalExecutionReport {
        let mut report = ThermalExecutionReport::default();

        for action in actions {
            match action {
                GovernorAction::PauseChargingSafe { .. } => {
                    self.apply_charge_pause(true, &mut report);
                }
                GovernorAction::ResumeCharging => {
                    self.apply_charge_pause(false, &mut report);
                }
                GovernorAction::ShedNrScg => report.nr_scg_shed_request = Some(true),
                GovernorAction::RestoreNrScg => report.nr_scg_shed_request = Some(false),
                GovernorAction::SetCpuFreqCaps {
                    little_max_khz,
                    big_max_khz,
                } => self.apply_cpu_caps(*little_max_khz, *big_max_khz, &mut report),
                GovernorAction::SetLcdDim { dimmed } => report.lcd_dim_request = Some(*dimmed),
            }
        }

        report
    }

    fn apply_charge_pause(&self, pause: bool, report: &mut ThermalExecutionReport) {
        match self
            .desk_charge
            .set_thermal_pause(&self.sysfs_root, pause, &self.smart_charge_cache)
        {
            Ok(_) => report.charging_action_applied = true,
            Err(e) => {
                report.charging_action_failed = Some(pause);
                report
                    .errors
                    .push(format!("charging pause={pause} failed: {e}"));
            }
        }
    }

    fn apply_cpu_caps(
        &self,
        little_max_khz: Option<u32>,
        big_max_khz: Option<u32>,
        report: &mut ThermalExecutionReport,
    ) {
        let ppm_path = self.proc_root.join("ppm/policy/userlimit_max_cpu_freq");
        if ppm_path.exists() {
            let fmt_cap = |v: Option<u32>| v.map(|n| n.to_string()).unwrap_or_else(|| "-1".into());
            let r0 = fs::write(&ppm_path, format!("0 {}\n", fmt_cap(little_max_khz)));
            let r1 = fs::write(&ppm_path, format!("1 {}\n", fmt_cap(big_max_khz)));
            match (r0, r1) {
                (Ok(()), Ok(())) => report.applied_ppm_caps = true,
                (Err(e), _) | (_, Err(e)) => report.errors.push(format!("ppm write failed: {e}")),
            }
        }

        let mut any_cpufreq = false;
        for (policy, cap_khz) in [(0u32, little_max_khz), (6u32, big_max_khz)] {
            let dir = self
                .sysfs_root
                .join(format!("devices/system/cpu/cpufreq/policy{policy}"));
            let max_path = dir.join("scaling_max_freq");
            if !max_path.exists() {
                continue;
            }
            let target = match cap_khz {
                Some(cap) => snap_available_freq(&dir, cap),
                None => read_trimmed(&dir.join("cpuinfo_max_freq"))
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(if policy == 6 { 2_400_000 } else { 2_000_000 }),
            };
            match fs::write(&max_path, format!("{target}\n")) {
                Ok(()) => any_cpufreq = true,
                Err(e) => report.errors.push(format!("policy{policy} failed: {e}")),
            }
        }
        report.applied_cpufreq_caps = any_cpufreq;
    }
}

fn read_cluster_cpufreq(sysfs_root: &Path, policy: u32) -> CpuClusterTelemetry {
    let dir = sysfs_root.join(format!("devices/system/cpu/cpufreq/policy{policy}"));
    CpuClusterTelemetry {
        cur_khz: read_trimmed(&dir.join("scaling_cur_freq")).and_then(|s| s.parse().ok()),
        scaling_max_khz: read_trimmed(&dir.join("scaling_max_freq")).and_then(|s| s.parse().ok()),
        cpuinfo_max_khz: read_trimmed(&dir.join("cpuinfo_max_freq")).and_then(|s| s.parse().ok()),
    }
}

fn snap_available_freq(policy_dir: &Path, requested_khz: u32) -> u32 {
    let Some(raw) = read_trimmed(&policy_dir.join("scaling_available_frequencies")) else {
        return requested_khz;
    };
    let mut freqs: Vec<u32> = raw
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect();
    freqs.sort_unstable();
    freqs
        .iter()
        .copied()
        .rfind(|&f| f <= requested_khz)
        .or_else(|| freqs.first().copied())
        .unwrap_or(requested_khz)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cool_input(now_boot_s: u64, ac_online: bool, battery_pct: u8) -> ThermalGovernorInput {
        ThermalGovernorInput {
            now_boot_s,
            ac_online,
            battery_pct,
            cpu_temp_c: 42.0,
            nr_pa_temp_c: 40.0,
            battery_temp_c: 30.0,
            clmutt_tx_pwr_db: 0,
            clmutt_cooler_lv: 0,
        }
    }

    fn cap_action(little_max_khz: Option<u32>, big_max_khz: Option<u32>) -> GovernorAction {
        GovernorAction::SetCpuFreqCaps {
            little_max_khz,
            big_max_khz,
        }
    }

    fn write_node(root: &Path, rel: &str, val: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{val}\n")).unwrap();
    }

    fn assert_node(root: &Path, rel: &str, expected: &str) {
        assert_eq!(read_trimmed(&root.join(rel)).as_deref(), Some(expected));
    }

    #[test]
    fn auto_profile_switches_performance_balanced_and_eco_with_battery_hysteresis() {
        let mut gov = ThermalGovernor::new(PowerProfile::Auto);

        let d1 = gov.evaluate(&cool_input(10, true, 80));
        assert_eq!(d1.status.effective_profile, PowerProfile::Performance);
        assert_eq!(d1.status.cpu_caps, CpuFreqCaps::unlimited());
        assert!(d1.actions.is_empty());

        let d2 = gov.evaluate(&cool_input(20, false, 65));
        assert_eq!(d2.status.effective_profile, PowerProfile::Balanced);
        assert_eq!(
            d2.actions,
            vec![cap_action(None, Some(BIG_BALANCED_CAP_KHZ))]
        );

        let d3 = gov.evaluate(&cool_input(30, false, 20));
        assert_eq!(d3.status.effective_profile, PowerProfile::Eco);
        assert_eq!(d3.status.cpu_caps.big_max_khz, Some(BIG_ECO_CAP_KHZ));
        assert_eq!(d3.status.cpu_caps.little_max_khz, Some(LITTLE_ECO_CAP_KHZ));

        // 23% stays Eco until >= 25% hysteresis threshold.
        let d4 = gov.evaluate(&cool_input(40, false, 23));
        assert_eq!(d4.status.effective_profile, PowerProfile::Eco);
        assert!(d4.actions.is_empty());

        // AC re-attached returns to Performance.
        let d5 = gov.evaluate(&cool_input(50, true, 23));
        assert_eq!(d5.status.effective_profile, PowerProfile::Performance);
        assert_eq!(d5.status.cpu_caps, CpuFreqCaps::unlimited());
    }

    #[test]
    fn three_stage_cooldown_escalates_and_requires_wide_hysteresis_120s_dwell() {
        let mut gov = ThermalGovernor::new(PowerProfile::Auto);
        let pause = GovernorAction::PauseChargingSafe {
            sc_tuisoc: 50,
            sc_etime: 86_400,
        };

        let mut inp = cool_input(100, true, 65);
        inp.nr_pa_temp_c = 60.5;
        let s1 = gov.evaluate(&inp);
        assert_eq!(s1.status.stage, CooldownStage::Stage1);
        assert_eq!(s1.actions, vec![pause]);

        // Inside hysteresis band (54C > 50C exit) -> stays Stage 1 even after 200s.
        inp.now_boot_s = 300;
        inp.nr_pa_temp_c = 54.0;
        let hold = gov.evaluate(&inp);
        assert_eq!(hold.status.stage, CooldownStage::Stage1);
        assert!(hold.actions.is_empty());

        // Stage 2: NR PA >= 65C -> ShedNrScg + BIG 1.54 GHz.
        inp.now_boot_s = 310;
        inp.nr_pa_temp_c = 65.5;
        let s2 = gov.evaluate(&inp);
        assert_eq!(s2.status.stage, CooldownStage::Stage2);
        assert_eq!(
            s2.actions,
            vec![
                GovernorAction::ShedNrScg,
                cap_action(None, Some(BIG_STAGE2_CAP_KHZ))
            ]
        );

        // Stage 3: CPU >= 70C -> BIG 1.14 GHz, LITTLE 1.31 GHz, LCD dim.
        inp.now_boot_s = 320;
        inp.cpu_temp_c = 71.0;
        let s3 = gov.evaluate(&inp);
        assert_eq!(s3.status.stage, CooldownStage::Stage3);
        assert_eq!(
            s3.actions,
            vec![
                cap_action(Some(LITTLE_STAGE3_CAP_KHZ), Some(BIG_STAGE3_CAP_KHZ)),
                GovernorAction::SetLcdDim { dimmed: true },
            ]
        );

        // Cool below exit thresholds for 119s -> still Stage 3; at 120s -> Stage 2.
        let mut cool = cool_input(400, true, 65);
        cool.cpu_temp_c = 58.0;
        cool.nr_pa_temp_c = 48.0;
        assert_eq!(gov.evaluate(&cool).status.stage, CooldownStage::Stage3);
        cool.now_boot_s = 519;
        assert_eq!(gov.evaluate(&cool).status.stage, CooldownStage::Stage3);
        cool.now_boot_s = 520;
        let down2 = gov.evaluate(&cool);
        assert_eq!(down2.status.stage, CooldownStage::Stage2);
        assert_eq!(
            down2.actions,
            vec![
                cap_action(None, Some(BIG_STAGE2_CAP_KHZ)),
                GovernorAction::SetLcdDim { dimmed: false },
            ]
        );

        // Next 120s dwell -> Stage 1 (restores NR SCG + CPU caps).
        cool.now_boot_s = 521;
        assert_eq!(gov.evaluate(&cool).status.stage, CooldownStage::Stage2);
        cool.now_boot_s = 641;
        let down1 = gov.evaluate(&cool);
        assert_eq!(down1.status.stage, CooldownStage::Stage1);
        assert_eq!(
            down1.actions,
            vec![GovernorAction::RestoreNrScg, cap_action(None, None)]
        );

        // Next 120s dwell -> Normal only once BOTH NR PA and battery cool below exit thresholds.
        // Hold battery hot (> STAGE1_BAT_EXIT_C) while NR PA is cool -> must stay in Stage 1 (M24).
        cool.battery_temp_c = STAGE1_BAT_EXIT_C + 1.0;
        cool.now_boot_s = 642;
        assert_eq!(gov.evaluate(&cool).status.stage, CooldownStage::Stage1);
        cool.now_boot_s = 800;
        assert_eq!(gov.evaluate(&cool).status.stage, CooldownStage::Stage1);

        // Once battery also cools <= STAGE1_BAT_EXIT_C for 120s -> Normal (resumes charging).
        cool.battery_temp_c = STAGE1_BAT_EXIT_C;
        cool.now_boot_s = 801;
        assert_eq!(gov.evaluate(&cool).status.stage, CooldownStage::Stage1);
        cool.now_boot_s = 921;
        let down0 = gov.evaluate(&cool);
        assert_eq!(down0.status.stage, CooldownStage::Normal);
        assert_eq!(down0.actions, vec![GovernorAction::ResumeCharging]);
    }

    #[test]
    fn clmutt_triggers_require_30s_dwell_and_reset_on_glitch() {
        let mut gov = ThermalGovernor::new(PowerProfile::Auto);
        let mut inp = cool_input(100, true, 70);
        inp.clmutt_tx_pwr_db = 3;
        assert_eq!(gov.evaluate(&inp).status.stage, CooldownStage::Normal);
        inp.now_boot_s = 120;
        inp.clmutt_tx_pwr_db = 0;
        assert_eq!(gov.evaluate(&inp).status.stage, CooldownStage::Normal);

        inp.now_boot_s = 130;
        inp.clmutt_tx_pwr_db = 3;
        assert_eq!(gov.evaluate(&inp).status.stage, CooldownStage::Normal);
        inp.now_boot_s = 159;
        assert_eq!(gov.evaluate(&inp).status.stage, CooldownStage::Normal);
        inp.now_boot_s = 160;
        assert_eq!(gov.evaluate(&inp).status.stage, CooldownStage::Stage1);

        inp.now_boot_s = 200;
        inp.clmutt_cooler_lv = 2;
        assert_eq!(gov.evaluate(&inp).status.stage, CooldownStage::Stage1);
        inp.now_boot_s = 230;
        let d = gov.evaluate(&inp);
        assert_eq!(d.status.stage, CooldownStage::Stage2);
        assert!(d.actions.contains(&GovernorAction::ShedNrScg));

        let reset = gov.reset();
        assert_eq!(reset.status.stage, CooldownStage::Normal);
        assert!(reset.actions.contains(&GovernorAction::ResumeCharging));
        assert!(reset.actions.contains(&GovernorAction::RestoreNrScg));
        assert!(reset.actions.contains(&cap_action(None, None)));
    }

    #[test]
    fn executor_reads_clmutt_ppm_cpufreq_and_applies_safe_limits() {
        let tmp = tempfile::tempdir().unwrap();
        let (sysfs, procfs) = (tmp.path().join("sys"), tmp.path().join("proc"));
        for (rel, val) in [
            ("devices/platform/charger/enable_sc", "1"),
            ("devices/platform/charger/sc_tuisoc", "60"),
            ("devices/platform/charger/sc_ibat_limit", "2000"),
            ("devices/platform/charger/sc_stime", "0"),
            ("devices/platform/charger/sc_etime", "86400"),
            ("devices/platform/charger/chg1_current", "4294967295"),
            (
                "devices/system/cpu/cpufreq/policy0/scaling_available_frequencies",
                "500000 1310000 1500000 2000000",
            ),
            (
                "devices/system/cpu/cpufreq/policy0/cpuinfo_max_freq",
                "2000000",
            ),
            (
                "devices/system/cpu/cpufreq/policy0/scaling_max_freq",
                "2000000",
            ),
            (
                "devices/system/cpu/cpufreq/policy0/scaling_cur_freq",
                "1500000",
            ),
            (
                "devices/system/cpu/cpufreq/policy6/scaling_available_frequencies",
                "900000 1140000 1540000 1800000 2400000",
            ),
            (
                "devices/system/cpu/cpufreq/policy6/cpuinfo_max_freq",
                "2400000",
            ),
            (
                "devices/system/cpu/cpufreq/policy6/scaling_max_freq",
                "2400000",
            ),
            (
                "devices/system/cpu/cpufreq/policy6/scaling_cur_freq",
                "1800000",
            ),
        ] {
            write_node(&sysfs, rel, val);
        }
        for (rel, val) in [
            ("driver/thermal/clmutt_cooler_lv", "0,2"),
            ("driver/thermal/clmutt_tx_pwr", "0,3"),
            ("driver/thermal/clmutt_scg_off", "0"),
            ("driver/thermal/clmutt_ca_ctrl", "0"),
            ("driver/thermal/clmutt_pa_ctrl", "0"),
            ("ppm/thermal_cur_power", "2850"),
            ("ppm/policy/userlimit_max_cpu_freq", "0 -1"),
        ] {
            write_node(&procfs, rel, val);
        }

        let exec = ThermalGovernorExecutor::new(&sysfs, &procfs, Arc::new(SmartChargeCache::new()));
        let snap = exec.read_hardware_snapshot();
        assert_eq!(
            (snap.clmutt.cooler_level_nr, snap.clmutt.tx_backoff_nr_db),
            (2, 3)
        );
        assert_eq!(snap.ppm_thermal_cur_power_mw, Some(2850));
        assert_eq!(snap.big_cluster.cpuinfo_max_khz, Some(2_400_000));

        let rep = exec.execute_actions(&[
            GovernorAction::PauseChargingSafe {
                sc_tuisoc: 50,
                sc_etime: 86_400,
            },
            GovernorAction::ShedNrScg,
            cap_action(Some(LITTLE_STAGE3_CAP_KHZ), Some(BIG_STAGE3_CAP_KHZ)),
            GovernorAction::SetLcdDim { dimmed: true },
        ]);
        assert!(
            rep.errors.is_empty()
                && rep.applied_ppm_caps
                && rep.applied_cpufreq_caps
                && rep.charging_action_applied
        );
        assert_eq!(
            (rep.nr_scg_shed_request, rep.lcd_dim_request),
            (Some(true), Some(true))
        );
        assert_node(&sysfs, "devices/platform/charger/sc_tuisoc", "50");
        assert_node(&sysfs, "devices/platform/charger/sc_etime", "86400");
        assert!(!sysfs.join("devices/platform/charger/current_cmd").exists());
        assert_node(
            &sysfs,
            "devices/platform/charger/chg1_current",
            "4294967295",
        );
        assert_node(
            &sysfs,
            "devices/system/cpu/cpufreq/policy0/scaling_max_freq",
            "1310000",
        );
        assert_node(
            &sysfs,
            "devices/system/cpu/cpufreq/policy6/scaling_max_freq",
            "1140000",
        );

        let rep2 = exec.execute_actions(&[
            GovernorAction::ResumeCharging,
            GovernorAction::RestoreNrScg,
            cap_action(None, None),
            GovernorAction::SetLcdDim { dimmed: false },
        ]);
        assert!(rep2.errors.is_empty());
        assert_eq!(
            (rep2.nr_scg_shed_request, rep2.lcd_dim_request),
            (Some(false), Some(false))
        );
        assert_node(&sysfs, "devices/platform/charger/sc_tuisoc", "60");
        assert_node(
            &sysfs,
            "devices/system/cpu/cpufreq/policy6/scaling_max_freq",
            "2400000",
        );
    }
}
