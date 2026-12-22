use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::RwLock;

use crate::clock::boottime_secs;
use crate::config::{AgentConfig, CliArgs};
use crate::error::{AppError, AppResult};
use crate::modem::rf_auto::arbitrator::ArbitratorOwner;
use crate::modem::{ModemService, PriorityLane};
use crate::redact::LogRing;
use crate::services::lcd::LcdManager;
use crate::services::thermal_governor::{
    GovernorAction, ThermalGovernor, ThermalGovernorDecision, ThermalGovernorExecutor,
    ThermalGovernorInput,
};
use crate::sysfs::SysfsAdapter;
use crate::types::{
    ChargingState, CooldownStage, ModemThermalThrottle, PowerProfile, ThermalGovernorResponse,
    ThermalZoneKey,
};

const MODEM_AT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct ThermalGovernorManager {
    governor: Arc<Mutex<ThermalGovernor>>,
    executor: ThermalGovernorExecutor,
    sysfs: Arc<SysfsAdapter>,
    lcd: LcdManager,
    logs: LogRing,
    pending_nr_scg_shed: Arc<Mutex<Option<bool>>>,
}

impl ThermalGovernorManager {
    pub fn new(
        args: &CliArgs,
        config: Arc<RwLock<AgentConfig>>,
        sysfs: Arc<SysfsAdapter>,
        lcd: LcdManager,
        logs: LogRing,
    ) -> Self {
        let initial_profile = config
            .try_read()
            .map(|c| c.power.power_profile)
            .unwrap_or_default();
        let proc_root = if args.sysfs_root == Path::new("/sys") {
            PathBuf::from("/proc")
        } else {
            args.sysfs_root.join("proc")
        };
        let executor = ThermalGovernorExecutor::new_with_controller(
            &args.sysfs_root,
            proc_root,
            sysfs.smart_charge_cache(),
            sysfs.desk_charge(),
        );
        Self {
            governor: Arc::new(Mutex::new(ThermalGovernor::new(initial_profile))),
            executor,
            sysfs,
            lcd,
            logs,
            pending_nr_scg_shed: Arc::new(Mutex::new(None)),
        }
    }

    fn lock_gov(&self) -> std::sync::MutexGuard<'_, ThermalGovernor> {
        self.governor.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_pending(&self) -> std::sync::MutexGuard<'_, Option<bool>> {
        self.pending_nr_scg_shed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    pub fn status_summary(&self) -> (CooldownStage, PowerProfile) {
        let st = self.lock_gov().status(boottime_secs());
        (st.stage, st.effective_profile)
    }

    pub async fn get_response(&self, modem: &ModemService) -> AppResult<ThermalGovernorResponse> {
        let st = self.lock_gov().status(boottime_secs());
        let exec = self.executor.clone();
        let hw = tokio::task::spawn_blocking(move || exec.read_hardware_snapshot())
            .await
            .map_err(|e| AppError::internal(format!("thermal hw read failed: {e}")))?;
        let modem_clmutt = modem.snapshot().await.thermal_throttle;
        let clmutt = merge_clmutt(&hw.clmutt, &modem_clmutt);
        let charging = self.sysfs.get_charging().await.ok();
        let thermal_paused = self.sysfs.is_thermal_paused();
        let charging_paused = st.charging_paused
            && charging.as_ref().is_none_or(|c| {
                (thermal_paused || c.enable_sc) && c.charging_state == ChargingState::Capped
            });

        Ok(ThermalGovernorResponse {
            configured_profile: st.configured_profile,
            effective_profile: st.effective_profile,
            stage: st.stage,
            charging_paused,
            nr_scg_shed: st.nr_scg_shed,
            lcd_dimmed: st.lcd_dimmed,
            cpu_caps: st.cpu_caps,
            cooldown_dwell_elapsed_s: st.cooldown_dwell_elapsed_s,
            cooldown_dwell_required_s: st.cooldown_dwell_required_s,
            trigger_reason: st.trigger_reason,
            clmutt,
            ppm_thermal_cur_power_mw: hw.ppm_thermal_cur_power_mw,
            little_cluster: hw.little_cluster,
            big_cluster: hw.big_cluster,
        })
    }

    pub async fn set_profile(
        &self,
        profile: PowerProfile,
        modem: &ModemService,
    ) -> AppResult<ThermalGovernorResponse> {
        let decision = self.lock_gov().set_profile(profile);
        self.apply_decision(&decision, modem).await;
        if profile == PowerProfile::Auto {
            // Re-evaluate immediately against live AC/battery state so Auto selects
            // Performance vs Balanced/Eco without waiting 10s.
            self.tick(modem).await;
        }
        self.logs.push(
            "INFO",
            "power::thermal",
            &format!(
                "power profile updated configured={:?} effective={:?} stage={:?}",
                decision.status.configured_profile,
                decision.status.effective_profile,
                decision.status.stage
            ),
        );
        self.get_response(modem).await
    }

    /// Evaluates the thermal governor against live sysfs thermals, `clmutt_*`, and
    /// AC/battery state, then executes any emitted RAM-only actions safely.
    pub async fn tick(&self, modem: &ModemService) {
        let Ok(charging) = self.sysfs.get_charging().await else {
            return;
        };
        let Ok(thermals) = self.sysfs.get_thermals().await else {
            return;
        };
        let hw_adc = self.sysfs.get_power_hardware_telemetry().await.ok();
        let ac_online = hw_adc
            .as_ref()
            .filter(|h| h.adc.available)
            .map(|h| h.adc.vbus_mv >= 3000)
            .unwrap_or_else(|| charging.charging_state != ChargingState::Discharging);

        let zone_temp = |key: ThermalZoneKey| -> Option<f64> {
            thermals
                .zones
                .iter()
                .find(|z| z.key == key)
                .map(|z| z.temp_c)
        };
        let cpu_temp_c = zone_temp(ThermalZoneKey::MtktsCpu).unwrap_or(0.0);
        let nr_pa_temp_c = zone_temp(ThermalZoneKey::MtktsBtsNrPa).unwrap_or(0.0);
        let battery_temp_c = zone_temp(ThermalZoneKey::MtktsBattery).unwrap_or(charging.temp_c);

        let exec = self.executor.clone();
        let hw_snap = tokio::task::spawn_blocking(move || exec.read_hardware_snapshot())
            .await
            .unwrap_or_default();
        let modem_clmutt = modem.snapshot().await.thermal_throttle;
        let clmutt = merge_clmutt(&hw_snap.clmutt, &modem_clmutt);

        let input = ThermalGovernorInput::from_modem_throttle(
            boottime_secs(),
            ac_online,
            charging.battery_pct,
            cpu_temp_c,
            nr_pa_temp_c,
            battery_temp_c,
            &clmutt,
        );
        let decision = self.lock_gov().evaluate(&input);
        self.apply_decision(&decision, modem).await;
    }

    async fn apply_decision(&self, decision: &ThermalGovernorDecision, modem: &ModemService) {
        if !decision.actions.is_empty() {
            let actions: Vec<GovernorAction> = decision.actions.clone();
            let exec = self.executor.clone();
            let report = tokio::task::spawn_blocking(move || exec.execute_actions(&actions))
                .await
                .unwrap_or_default();

            if report.charging_action_applied {
                self.sysfs.invalidate_charging_cache();
            }
            if let Some(failed_pause) = report.charging_action_failed {
                self.lock_gov().revert_failed_charging_action(failed_pause);
            }
            if let Some(shed) = report.nr_scg_shed_request {
                *self.lock_pending() = Some(shed);
            }
            if let Some(dimmed) = report.lcd_dim_request {
                self.lcd.set_thermal_dim(dimmed).await;
            }
            for err in report.errors {
                self.logs.push("WARN", "power::thermal", &err);
            }
        }

        self.flush_pending_nr_scg(modem).await;
    }

    async fn flush_pending_nr_scg(&self, modem: &ModemService) {
        let Some(shed) = *self.lock_pending() else {
            return;
        };

        let _permit = match modem
            .rf_auto()
            .arbitrator()
            .try_acquire(ArbitratorOwner::ThermalGovernor)
        {
            Ok(p) => p,
            Err(e) => {
                self.logs.push(
                    "INFO",
                    "power::thermal",
                    &format!("deferring thermal NR SCG shed={shed}: {e}"),
                );
                return;
            }
        };

        let cmd = if shed {
            "AT+EGMC=1,\"endc_deactivation\",1,0"
        } else {
            "AT+EGMC=1,\"endc_deactivation\",0,0"
        };
        match modem
            .send_at(PriorityLane::User, cmd, MODEM_AT_TIMEOUT)
            .await
        {
            Ok(_) => {
                modem.set_endc_deactivated_cached(shed).await;
                let mut slot = self.lock_pending();
                if *slot == Some(shed) {
                    *slot = None;
                }
                self.logs.push(
                    "INFO",
                    "power::thermal",
                    &format!("applied thermal NR SCG shed={shed}"),
                );
            }
            Err(e) => {
                self.logs.push(
                    "WARN",
                    "power::thermal",
                    &format!("thermal NR SCG shed={shed} AT failed (will retry): {e}"),
                );
            }
        }
    }
}

fn merge_clmutt(a: &ModemThermalThrottle, b: &ModemThermalThrottle) -> ModemThermalThrottle {
    ModemThermalThrottle {
        tx_backoff_lte_db: a.tx_backoff_lte_db.max(b.tx_backoff_lte_db),
        tx_backoff_nr_db: a.tx_backoff_nr_db.max(b.tx_backoff_nr_db),
        ca_throttled: a.ca_throttled || b.ca_throttled,
        scg_off: a.scg_off || b.scg_off,
        cooler_level_lte: a.cooler_level_lte.max(b.cooler_level_lte),
        cooler_level_nr: a.cooler_level_nr.max(b.cooler_level_nr),
        pa_throttled: a.pa_throttled || b.pa_throttled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sysfs::read_trimmed;
    use crate::test_support::test_app_state;
    use std::fs;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixListener;

    fn write_node(root: &Path, rel: &str, val: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{val}\n")).unwrap();
    }

    fn seed_hot_stage2_sysfs(sysfs_root: &Path) {
        for (rel, val) in [
            ("class/power_supply/battery/capacity", "75"),
            ("class/power_supply/battery/status", "Charging"),
            ("class/power_supply/battery/voltage_now", "4150000"),
            ("class/power_supply/battery/current_now", "1200000"),
            ("class/power_supply/battery/temp", "340"),
            ("class/power_supply/battery/cycle_count", "5"),
            ("class/power_supply/battery/health", "Good"),
            ("class/power_supply/battery/charge_full", "2946000"),
            ("class/power_supply/battery/charge_full_design", "2940000"),
            ("devices/platform/charger/enable_sc", "0"),
            ("devices/platform/charger/sc_tuisoc", "80"),
            ("devices/platform/charger/sc_ibat_limit", "2000"),
            ("devices/platform/charger/sc_stime", "0"),
            ("devices/platform/charger/sc_etime", "80000"),
            ("devices/platform/charger/chg1_current", "1500"),
            ("devices/platform/charger/input_current", "1500"),
            ("devices/platform/charger/pdc_max_watt", "15000000"),
            ("class/thermal/thermal_zone3/type", "mtktsbtsnrpa"),
            ("class/thermal/thermal_zone3/temp", "67000"),
            ("class/thermal/thermal_zone4/type", "mtktscpu"),
            ("class/thermal/thermal_zone4/temp", "52000"),
            ("class/thermal/thermal_zone0/type", "mtktsbattery"),
            ("class/thermal/thermal_zone0/temp", "35000"),
            (
                "devices/system/cpu/cpufreq/policy6/scaling_available_frequencies",
                "1140000 1540000 1800000 2400000",
            ),
            (
                "devices/system/cpu/cpufreq/policy6/scaling_max_freq",
                "2400000",
            ),
            (
                "devices/system/cpu/cpufreq/policy6/cpuinfo_max_freq",
                "2400000",
            ),
            ("proc/ppm/policy/userlimit_max_cpu_freq", "0 -1\n1 -1"),
        ] {
            write_node(sysfs_root, rel, val);
        }
    }

    #[tokio::test]
    async fn stage2_sheds_nr_scg_via_arbitrator_yielding_to_esim_lock_and_pauses_charging_safely() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _tokens) = test_app_state(tmp.path());
        seed_hot_stage2_sysfs(&state.args.sysfs_root);

        // Spawn a lightweight mock rild socket that records AT commands and replies OK.
        let listener = UnixListener::bind(&state.args.rild_socket).unwrap();
        let recorded = Arc::new(Mutex::new(Vec::<String>::new()));
        let rec_clone = Arc::clone(&recorded);
        let srv = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let rec = Arc::clone(&rec_clone);
                tokio::spawn(async move {
                    let mut len_buf = [0u8; 4];
                    while stream.read_exact(&mut len_buf).await.is_ok() {
                        let len = u32::from_be_bytes(len_buf) as usize;
                        let mut body = vec![0u8; len];
                        if stream.read_exact(&mut body).await.is_err() {
                            break;
                        }
                        let cmd = String::from_utf8_lossy(&body).trim().to_string();
                        rec.lock().unwrap().push(cmd);
                        let reply = b"\r\nOK\r\n";
                        let _ = stream.write_all(reply).await;
                    }
                });
            }
        });

        // Hold EsimLockGuard while Stage 2 triggers: NR SCG shed MUST yield to eSIM lock!
        let esim_guard = state.modem.rild_client().acquire_esim_lock().await.unwrap();
        state.services.thermal.tick(&state.modem).await;

        let resp = state
            .services
            .thermal
            .get_response(&state.modem)
            .await
            .unwrap();
        assert_eq!(resp.stage, CooldownStage::Stage2);
        assert!(resp.charging_paused);
        assert!(resp.nr_scg_shed);
        assert_eq!(resp.cpu_caps.big_max_khz, Some(1_540_000));
        // Safe MT6360 pause applied without touching current_cmd or chg1_current.
        assert_eq!(
            read_trimmed(
                &state
                    .args
                    .sysfs_root
                    .join("devices/platform/charger/enable_sc")
            )
            .as_deref(),
            Some("1")
        );
        assert_eq!(
            read_trimmed(
                &state
                    .args
                    .sysfs_root
                    .join("devices/platform/charger/sc_tuisoc")
            )
            .as_deref(),
            Some("50")
        );
        assert!(!state
            .args
            .sysfs_root
            .join("devices/platform/charger/current_cmd")
            .exists());
        assert_eq!(
            read_trimmed(
                &state
                    .args
                    .sysfs_root
                    .join("devices/platform/charger/chg1_current")
            )
            .as_deref(),
            Some("1500")
        );
        // AT+EGMC was NOT sent while eSIM lock was held!
        assert!(
            recorded.lock().unwrap().is_empty(),
            "thermal governor must yield to EsimLockGuard"
        );

        // Release eSIM lock; next tick flushes deferred NR SCG shed via arbitrator!
        drop(esim_guard);
        state.services.thermal.tick(&state.modem).await;
        let cmds = recorded.lock().unwrap().clone();
        assert!(
            cmds.iter()
                .any(|c| c.contains("AT+EGMC=1,\"endc_deactivation\",1,0")),
            "expected deferred endc_deactivation=1 after eSIM lock release, got {cmds:?}"
        );
        assert!(state.modem.snapshot().await.endc_deactivated);

        srv.abort();
    }

    #[tokio::test]
    async fn stage1_reports_charging_paused_false_when_below_cap_or_discharging() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _tokens) = test_app_state(tmp.path());
        seed_hot_stage2_sysfs(&state.args.sysfs_root);
        // Set Stage 1 trigger (battery temp 42C) with capacity 35% and Charging status.
        write_node(
            &state.args.sysfs_root,
            "class/thermal/thermal_zone3/temp",
            "45000",
        );
        write_node(
            &state.args.sysfs_root,
            "class/thermal/thermal_zone0/temp",
            "42000",
        );
        write_node(
            &state.args.sysfs_root,
            "class/power_supply/battery/capacity",
            "35",
        );
        write_node(
            &state.args.sysfs_root,
            "class/power_supply/battery/status",
            "Charging",
        );

        state.services.thermal.tick(&state.modem).await;
        let resp = state
            .services
            .thermal
            .get_response(&state.modem)
            .await
            .unwrap();
        assert_eq!(resp.stage, CooldownStage::Stage1);
        assert_eq!(
            read_trimmed(
                &state
                    .args
                    .sysfs_root
                    .join("devices/platform/charger/enable_sc")
            )
            .as_deref(),
            Some("1")
        );
        assert_eq!(
            read_trimmed(
                &state
                    .args
                    .sysfs_root
                    .join("devices/platform/charger/sc_tuisoc")
            )
            .as_deref(),
            Some("50")
        );
        assert!(!resp.charging_paused);

        // Now unplug (Discharging) at 75%: charging_paused must still be false.
        write_node(
            &state.args.sysfs_root,
            "class/power_supply/battery/capacity",
            "75",
        );
        write_node(
            &state.args.sysfs_root,
            "class/power_supply/battery/status",
            "Discharging",
        );
        let resp2 = state
            .services
            .thermal
            .get_response(&state.modem)
            .await
            .unwrap();
        assert_eq!(resp2.stage, CooldownStage::Stage1);
        assert!(!resp2.charging_paused);
    }

    #[tokio::test]
    async fn stage1_reports_charging_paused_true_when_user_policy_is_off_and_plugged_in() {
        use crate::types::{DeskChargePreset, PowerChargingUpdateRequest};

        let tmp = tempfile::tempdir().unwrap();
        let (state, _tokens) = test_app_state(tmp.path());
        seed_hot_stage2_sysfs(&state.args.sysfs_root);
        write_node(
            &state.args.sysfs_root,
            "class/thermal/thermal_zone3/temp",
            "45000",
        );
        write_node(
            &state.args.sysfs_root,
            "class/thermal/thermal_zone0/temp",
            "42000",
        );

        state.services.thermal.tick(&state.modem).await;
        let updated = state
            .sysfs
            .update_charging(PowerChargingUpdateRequest {
                enable_sc: Some(false),
                sc_tuisoc: None,
                sc_ibat_limit: None,
                desk_preset: Some(DeskChargePreset::Off),
            })
            .await
            .unwrap();
        assert!(!updated.enable_sc);
        assert_eq!(
            read_trimmed(
                &state
                    .args
                    .sysfs_root
                    .join("devices/platform/charger/enable_sc")
            )
            .as_deref(),
            Some("1")
        );
        assert_eq!(
            read_trimmed(
                &state
                    .args
                    .sysfs_root
                    .join("devices/platform/charger/sc_tuisoc")
            )
            .as_deref(),
            Some("50")
        );

        let resp_plugged = state
            .services
            .thermal
            .get_response(&state.modem)
            .await
            .unwrap();
        assert_eq!(resp_plugged.stage, CooldownStage::Stage1);
        assert!(resp_plugged.charging_paused);

        write_node(
            &state.args.sysfs_root,
            "class/power_supply/battery/status",
            "Discharging",
        );
        state.sysfs.invalidate_charging_cache();
        let resp_batt = state
            .services
            .thermal
            .get_response(&state.modem)
            .await
            .unwrap();
        assert!(!resp_batt.charging_paused);
    }
}
