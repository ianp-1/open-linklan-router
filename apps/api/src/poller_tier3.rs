use std::collections::HashSet;
use std::time::Duration;

use linklan_agent::clock::now_unix_secs;
use linklan_agent::esim::EsimService;
use linklan_agent::modem::ModemService;
use linklan_agent::net::NetManager;
use linklan_agent::redact::LogRing;
use linklan_agent::services::ServicesManager;
use linklan_agent::sysfs::SysfsAdapter;
use linklan_agent::telemetry_history::{
    HistoryIngestSample, TelemetryHistoryStore, BUCKET_5M_SECS,
};
use linklan_agent::types::{
    ChargingState, CooldownStage, MobileDataRequest, RouterAlertKind, WanHealth,
};

pub const RF_FAST_SIGNAL_FINDER_INTERVAL: Duration = Duration::from_millis(500);
pub const RF_FAST_ACTIVE_INTERVAL: Duration = Duration::from_secs(1);
pub const RF_FAST_THERMAL_INTERVAL: Duration = Duration::from_secs(10);
pub const RF_SLOW_ACTIVE_INTERVAL: Duration = Duration::from_secs(10);
pub const RF_IDLE_AC_INTERVAL: Duration = Duration::from_secs(60);
pub const RF_IDLE_BATTERY_INTERVAL: Duration = Duration::from_secs(BUCKET_5M_SECS);
const TIER3_PERIODIC_CHECK_FLOOR: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollCadenceInput {
    pub sse_subscribers: usize,
    pub signal_finder_active: bool,
    pub thermal_stage: CooldownStage,
    pub charging_state: Option<ChargingState>,
}

/// Fast RF poller cadence:
/// - 500ms while Signal Finder is active
/// - 1s while SSE subscribers are connected
/// - 10s when thermal governor is above `Normal`
/// - 60s on AC/USB or 300s on battery discharging when completely idle
pub fn rf_fast_poll_interval(input: PollCadenceInput) -> Duration {
    if input.signal_finder_active {
        RF_FAST_SIGNAL_FINDER_INTERVAL
    } else if input.sse_subscribers > 0 {
        RF_FAST_ACTIVE_INTERVAL
    } else if input.thermal_stage != CooldownStage::Normal {
        RF_FAST_THERMAL_INTERVAL
    } else if input.charging_state == Some(ChargingState::Discharging) {
        RF_IDLE_BATTERY_INTERVAL
    } else {
        RF_IDLE_AC_INTERVAL
    }
}

/// Slow RF/telemetry/thermal poller cadence:
/// - 10s while SSE subscribers are connected, Signal Finder is active, or thermal stage != `Normal`
/// - 60s on AC/USB or 300s on battery discharging (preserving 5-minute `rf_history` buckets)
pub fn rf_slow_poll_interval(input: PollCadenceInput) -> Duration {
    if input.sse_subscribers > 0
        || input.signal_finder_active
        || input.thermal_stage != CooldownStage::Normal
    {
        RF_SLOW_ACTIVE_INTERVAL
    } else if input.charging_state == Some(ChargingState::Discharging) {
        RF_IDLE_BATTERY_INTERVAL
    } else {
        RF_IDLE_AC_INTERVAL
    }
}

/// Compensates sleep duration for tick execution time so 300s battery-idle ticks never drift
/// across a 5-minute `rf_history` bucket boundary.
pub fn compute_next_sleep(period: Duration, last_tick_elapsed: Duration) -> Duration {
    period.saturating_sub(last_tick_elapsed)
}

/// Runs background quota flush & unknown-client checks every ~30s when active (every 3rd 10s tick)
/// and on every tick once backed off to >=30s idle cadence.
pub fn should_run_periodic_tier3_checks(slow_count: u64, slow_interval: Duration) -> bool {
    slow_interval >= TIER3_PERIODIC_CHECK_FLOOR || slow_count.is_multiple_of(3)
}

#[allow(clippy::too_many_arguments)]
pub async fn run_tier3_slow_tick(
    slow_count: u64,
    slow_interval: Duration,
    modem: &ModemService,
    esim: &EsimService,
    sysfs: &SysfsAdapter,
    net: &NetManager,
    services: &ServicesManager,
    rf_history: &TelemetryHistoryStore,
    logs: &LogRing,
    dl_mbps: f64,
    ul_mbps: f64,
    known_clients: &mut Option<HashSet<String>>,
    last_monthly_bytes: &mut u64,
    last_discharging: &mut Option<bool>,
) {
    let snap = modem.snapshot().await;
    let wan_status = net.wan.get_status().await.ok();
    let (rtt_ms, loss_pct, wan_healthy) = match wan_status.as_ref() {
        Some(ws) => (
            ws.sources
                .cellular
                .rolling_rtt_ms
                .or(ws.sources.cellular.probe_rtt_ms)
                .map(f64::from)
                .or_else(|| modem.rf_auto().last_rtt_ms().map(f64::from)),
            ws.sources.cellular.probe_loss_pct,
            ws.sources.cellular.health == WanHealth::Healthy,
        ),
        None => (modem.rf_auto().last_rtt_ms().map(f64::from), None, true),
    };

    let rtt_u32 = rtt_ms
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v.round() as u32);
    let elce_dl_mbps = snap.lce_kbps.filter(|&k| k > 0).map(|k| k as f64 / 1000.0);
    if let Err(e) = net
        .qos
        .reconcile_autorate(rtt_u32, elce_dl_mbps, None)
        .await
    {
        logs.push("WARN", "net::qos", &format!("qos autorate failed: {e}"));
    }

    rf_history
        .record_and_maybe_persist(&HistoryIngestSample {
            unix_secs: now_unix_secs(),
            rsrp: snap.rsrp,
            sinr: snap.sinr,
            rf_score: snap.rf_score,
            ca_bandwidth_mhz: snap.ca_bandwidth_mhz,
            rtt_ms,
            loss_pct,
            dl_mbps,
            ul_mbps,
            primary_band: snap.primary_band.clone(),
            ca_summary: snap.ca_summary.clone(),
            event_marker: None,
        })
        .await;

    let alert_cfg = services.alerts.get_config().await;
    let (thermal_stage, _) = services.thermal.status_summary();
    if snap.thermal_throttle.is_throttled() || thermal_stage != CooldownStage::Normal {
        services
            .alerts
            .emit(
                RouterAlertKind::ThermalThrottle,
                "warn",
                "Thermal Throttling Active",
                &format!("Thermal stage={thermal_stage:?}"),
            )
            .await;
    }
    if let Ok(chg) = sysfs.get_charging().await {
        let discharging = chg.charging_state == ChargingState::Discharging;
        if *last_discharging != Some(discharging) {
            *last_discharging = Some(discharging);
            let _ = services.lcd.set_battery_timeout_saver(discharging).await;
            let ts_pid = net.tailscale.pid_path();
            let _ = net
                .tuner
                .apply_power_aware_affinity(!discharging, Some(&ts_pid))
                .await;
            let _ = net.softap.apply_power_perf_mode(!discharging).await;
        }
        if discharging && chg.battery_pct <= alert_cfg.low_battery_pct {
            services
                .alerts
                .emit(
                    RouterAlertKind::LowBattery,
                    "warn",
                    "Low Battery",
                    &format!("Battery at {}% while discharging", chg.battery_pct),
                )
                .await;
        }
    }

    // Background quota flush & unknown client check every ~30s active, or each idle tick (>=30s).
    if should_run_periodic_tier3_checks(slow_count, slow_interval) {
        if let Ok((traffic, should_enforce)) = net.traffic.get_summary_checked().await {
            let q = &traffic.cellular_quota;
            if q.monthly_used_bytes > *last_monthly_bytes {
                let delta_mb = (q.monthly_used_bytes - *last_monthly_bytes) / (1024 * 1024);
                if delta_mb > 0 {
                    esim.auto_sim
                        .metadata()
                        .add_usage_mb(snap.sim_slot, delta_mb)
                        .await;
                    *last_monthly_bytes = q.monthly_used_bytes;
                }
            } else {
                *last_monthly_bytes = q.monthly_used_bytes;
            }
            let warn_pct = u64::from(alert_cfg.quota_warn_pct);
            let daily_warn = q.daily_limit_bytes.is_some_and(|l| {
                l > 0 && q.daily_used_bytes.saturating_mul(100) >= l.saturating_mul(warn_pct)
            });
            let monthly_warn = q.monthly_limit_bytes.is_some_and(|l| {
                l > 0 && q.monthly_used_bytes.saturating_mul(100) >= l.saturating_mul(warn_pct)
            });
            if daily_warn || monthly_warn {
                services
                    .alerts
                    .emit(
                        RouterAlertKind::QuotaWarn,
                        "warn",
                        "Cellular Quota Warning",
                        &format!("Cellular usage reached >={warn_pct}% of configured quota"),
                    )
                    .await;
            }
            if should_enforce {
                let _ = modem
                    .set_mobile_data(MobileDataRequest {
                        mobile_data_enabled: false,
                        data_roaming_enabled: snap.data_roaming_enabled,
                    })
                    .await;
                logs.push(
                    "WARN",
                    "net::traffic",
                    "background quota flush enforced cellular data cap",
                );
                services
                    .alerts
                    .emit(
                        RouterAlertKind::QuotaCap,
                        "critical",
                        "Cellular Data Cap Reached",
                        "Mobile data disabled after reaching configured quota cap.",
                    )
                    .await;
            }
        }
        if let Ok(cli) = net.clients.list_clients().await {
            let current: HashSet<String> = cli.clients.iter().map(|c| c.id.clone()).collect();
            if let Some(ref mut seen) = known_clients {
                let newcomers = current.difference(seen).count();
                if newcomers > 0 {
                    services
                        .alerts
                        .emit(
                            RouterAlertKind::UnknownClient,
                            "info",
                            "New Client Connected",
                            &format!("{newcomers} newly connected LAN client(s) detected"),
                        )
                        .await;
                }
                seen.extend(current);
            } else {
                *known_clients = Some(current);
            }
        }
    }

    let monthly_mb = *last_monthly_bytes / (1024 * 1024);
    if let Some((from_slot, to_slot, reason)) =
        esim.auto_sim.tick(modem, wan_healthy, monthly_mb).await
    {
        esim.invalidate_hardware_cache();
        services
            .alerts
            .emit(
                RouterAlertKind::SimAutoSwitch,
                "warn",
                "Auto-SIM Switch Executed",
                &format!("Switched SIM slot {from_slot} -> {to_slot} ({reason})"),
            )
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_backoff_scales_by_subscribers_signal_finder_thermal_and_power_state() {
        let sf = PollCadenceInput {
            sse_subscribers: 0,
            signal_finder_active: true,
            thermal_stage: CooldownStage::Normal,
            charging_state: Some(ChargingState::Discharging),
        };
        assert_eq!(rf_fast_poll_interval(sf), Duration::from_millis(500));
        assert_eq!(rf_slow_poll_interval(sf), Duration::from_secs(10));

        let subscribed_battery = PollCadenceInput {
            sse_subscribers: 1,
            signal_finder_active: false,
            thermal_stage: CooldownStage::Normal,
            charging_state: Some(ChargingState::Discharging),
        };
        assert_eq!(
            rf_fast_poll_interval(subscribed_battery),
            Duration::from_secs(1)
        );
        assert_eq!(
            rf_slow_poll_interval(subscribed_battery),
            Duration::from_secs(10)
        );

        for stage in [
            CooldownStage::Stage1,
            CooldownStage::Stage2,
            CooldownStage::Stage3,
        ] {
            let hot_battery = PollCadenceInput {
                sse_subscribers: 0,
                signal_finder_active: false,
                thermal_stage: stage,
                charging_state: Some(ChargingState::Discharging),
            };
            assert_eq!(rf_fast_poll_interval(hot_battery), Duration::from_secs(10));
            assert_eq!(rf_slow_poll_interval(hot_battery), Duration::from_secs(10));
        }

        for ac_state in [
            Some(ChargingState::Charging),
            Some(ChargingState::Capped),
            Some(ChargingState::Full),
            None,
        ] {
            let idle_ac = PollCadenceInput {
                sse_subscribers: 0,
                signal_finder_active: false,
                thermal_stage: CooldownStage::Normal,
                charging_state: ac_state,
            };
            assert_eq!(rf_fast_poll_interval(idle_ac), Duration::from_secs(60));
            assert_eq!(rf_slow_poll_interval(idle_ac), Duration::from_secs(60));
        }

        let idle_battery = PollCadenceInput {
            sse_subscribers: 0,
            signal_finder_active: false,
            thermal_stage: CooldownStage::Normal,
            charging_state: Some(ChargingState::Discharging),
        };
        assert_eq!(
            rf_fast_poll_interval(idle_battery),
            Duration::from_secs(300)
        );
        assert_eq!(
            rf_slow_poll_interval(idle_battery),
            Duration::from_secs(BUCKET_5M_SECS)
        );
    }

    #[test]
    fn sleep_compensation_and_periodic_tier3_check_cadence_preserve_5m_buckets() {
        assert_eq!(
            compute_next_sleep(Duration::from_secs(300), Duration::from_millis(1200)),
            Duration::from_millis(298_800)
        );
        assert_eq!(
            compute_next_sleep(Duration::from_secs(10), Duration::from_secs(15)),
            Duration::ZERO
        );

        assert!(!should_run_periodic_tier3_checks(
            1,
            Duration::from_secs(10)
        ));
        assert!(!should_run_periodic_tier3_checks(
            2,
            Duration::from_secs(10)
        ));
        assert!(should_run_periodic_tier3_checks(3, Duration::from_secs(10)));
        assert!(should_run_periodic_tier3_checks(1, Duration::from_secs(60)));
        assert!(should_run_periodic_tier3_checks(
            1,
            Duration::from_secs(300)
        ));
    }
}
