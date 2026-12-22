use std::collections::BTreeMap;

use crate::types::{PowerThermalsStatus, ThermalZoneKey, THERMAL_HOT_C};

use super::OtelExporter;

const CPU_ALERT_HYSTERESIS_C: f64 = 6.0;
const BATTERY_TEMP_ALERT_ENTER_C: f64 = 45.0;
const BATTERY_ALERT_HYSTERESIS_C: f64 = 4.0;
const LOW_BATTERY_ALERT_ENTER_PCT: u8 = 15;
const LOW_BATTERY_ALERT_EXIT_PCT: u8 = 20;
const POOR_RSRP_ALERT_ENTER_DBM: f64 = -115.0;
const POOR_RSRP_ALERT_EXIT_DBM: f64 = -108.0;

pub(super) fn cpu_temp_c(thermals: Option<&PowerThermalsStatus>) -> Option<f64> {
    thermals
        .and_then(|t| t.zones.iter().find(|z| z.key == ThermalZoneKey::MtktsCpu))
        .map(|z| z.temp_c)
}

fn cpu_hot_threshold_c(thermals: Option<&PowerThermalsStatus>) -> f64 {
    thermals
        .and_then(|t| {
            t.zones
                .iter()
                .find(|z| z.key == ThermalZoneKey::MtktsCpu)
                .map(|z| z.hot_c)
                .or(Some(t.thresholds.hot_c))
        })
        .filter(|t| t.is_finite() && *t > 0.0)
        .unwrap_or(THERMAL_HOT_C)
}

pub(super) fn battery_hot_threshold_c(thermals: Option<&PowerThermalsStatus>) -> f64 {
    thermals
        .and_then(|t| {
            t.zones
                .iter()
                .find(|z| z.key == ThermalZoneKey::MtktsBattery)
                .map(|z| z.hot_c)
        })
        .filter(|t| t.is_finite() && *t > 0.0)
        .unwrap_or(BATTERY_TEMP_ALERT_ENTER_C)
}

#[derive(Default)]
pub struct MetricAlertTracker {
    carrier: Option<String>,
    network_mode: Option<String>,
    thermal_alert: bool,
    low_battery_alert: bool,
    poor_rsrp_alert: bool,
}

impl MetricAlertTracker {
    #[allow(clippy::too_many_arguments)]
    pub fn observe(
        &mut self,
        otel: &OtelExporter,
        carrier: &str,
        network_mode: &str,
        rsrp_dbm: f64,
        battery_pct: Option<u8>,
        battery_temp_c: f64,
        thermals: Option<&PowerThermalsStatus>,
    ) {
        let cpu_temp_c = cpu_temp_c(thermals).unwrap_or(0.0);
        let cpu_enter_c = cpu_hot_threshold_c(thermals);
        let cpu_exit_c = cpu_enter_c - CPU_ALERT_HYSTERESIS_C;
        let battery_enter_c = battery_hot_threshold_c(thermals);
        let battery_exit_c = battery_enter_c - BATTERY_ALERT_HYSTERESIS_C;

        if let Some(prev) = &self.carrier {
            if prev != carrier && (!prev.is_empty() || !carrier.is_empty()) {
                let msg = format!("carrier changed: {} -> {}", label(prev), label(carrier));
                emit_event(otel, "INFO", "carrier_change", &msg);
            }
        }
        self.carrier = Some(carrier.to_string());

        if let Some(prev) = &self.network_mode {
            if prev != network_mode && (!prev.is_empty() || !network_mode.is_empty()) {
                let msg = format!(
                    "network mode changed: {} -> {}",
                    label(prev),
                    label(network_mode)
                );
                emit_event(otel, "INFO", "network_mode_change", &msg);
            }
        }
        self.network_mode = Some(network_mode.to_string());

        if !self.thermal_alert && (cpu_temp_c >= cpu_enter_c || battery_temp_c >= battery_enter_c) {
            self.thermal_alert = true;
            emit_event(
                otel,
                "WARN",
                "thermal_alert",
                &format!("thermal alert active: cpu={cpu_temp_c:.1}C battery={battery_temp_c:.1}C"),
            );
        } else if self.thermal_alert && cpu_temp_c <= cpu_exit_c && battery_temp_c <= battery_exit_c
        {
            self.thermal_alert = false;
            emit_event(
                otel,
                "INFO",
                "thermal_clear",
                &format!(
                    "thermal alert cleared: cpu={cpu_temp_c:.1}C battery={battery_temp_c:.1}C"
                ),
            );
        }

        if let Some(pct) = battery_pct {
            if !self.low_battery_alert && pct <= LOW_BATTERY_ALERT_ENTER_PCT {
                self.low_battery_alert = true;
                emit_event(
                    otel,
                    "WARN",
                    "low_battery",
                    &format!("low battery alert: {pct}%"),
                );
            } else if self.low_battery_alert && pct >= LOW_BATTERY_ALERT_EXIT_PCT {
                self.low_battery_alert = false;
                emit_event(
                    otel,
                    "INFO",
                    "low_battery_clear",
                    &format!("low battery alert cleared: {pct}%"),
                );
            }
        }

        if rsrp_dbm.is_finite() && rsrp_dbm < 0.0 {
            if !self.poor_rsrp_alert && rsrp_dbm <= POOR_RSRP_ALERT_ENTER_DBM {
                self.poor_rsrp_alert = true;
                emit_event(
                    otel,
                    "WARN",
                    "poor_rsrp",
                    &format!("poor signal alert: rsrp={rsrp_dbm:.1} dBm"),
                );
            } else if self.poor_rsrp_alert && rsrp_dbm >= POOR_RSRP_ALERT_EXIT_DBM {
                self.poor_rsrp_alert = false;
                emit_event(
                    otel,
                    "INFO",
                    "poor_rsrp_clear",
                    &format!("poor signal alert cleared: rsrp={rsrp_dbm:.1} dBm"),
                );
            }
        }
    }
}

fn label(s: &str) -> &str {
    if s.is_empty() {
        "none"
    } else {
        s
    }
}

fn emit_event(otel: &OtelExporter, level: &str, kind: &str, msg: &str) {
    let mut attrs = BTreeMap::new();
    attrs.insert("event.kind".to_string(), kind.to_string());
    otel.record_agent_log_with_attrs(level, "metrics", msg, attrs);
}
