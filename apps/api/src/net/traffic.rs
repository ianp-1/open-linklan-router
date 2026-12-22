use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time};
use tokio::sync::{Mutex, RwLock};

use crate::clock::{boottime_duration, format_rfc3339_millis, now_rfc3339};
use crate::config::{write_json_atomic, AgentConfig};
use crate::error::{AppError, AppResult};
use crate::types::{
    CellularQuota, InterfaceTrafficCounter, TrafficQuotaUpdateRequest, TrafficResetScope,
    TrafficSummary,
};

use super::clients_parse::{compute_rate_mbps, PrevSample};
use super::util::{block_io, load_json_or_default, read_u64_file};

const TRACKED_INTERFACES: &[(&str, &str)] = &[
    ("ccmni1", "wan"),
    ("ccmni0", "wan"),
    ("wlan0", "wan_wifi"),
    ("eth0", "wan_ethernet"),
    ("ap0", "lan_wifi"),
    ("rndis0", "lan_usb"),
    ("tailscale0", "vpn"),
    ("wg0", "vpn_wireguard"),
];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct QuotaState {
    day_key: String,
    cycle_key: String,
    daily_used_bytes: u64,
    monthly_used_bytes: u64,
    last_wan_bytes: HashMap<String, u64>,
    #[serde(default)]
    daily_limit_bytes: Option<u64>,
    #[serde(default)]
    monthly_limit_bytes: Option<u64>,
    #[serde(default)]
    billing_day: Option<u8>,
    #[serde(default)]
    enforce_cap: bool,
    #[serde(default)]
    cap_enforced_active: bool,
}

#[derive(Debug, Default)]
struct TrafficInner {
    prev_samples: HashMap<String, PrevSample>,
    quota: QuotaState,
}

#[derive(Clone)]
pub struct TrafficMonitor {
    sysfs_root: PathBuf,
    data_dir: PathBuf,
    config: Arc<RwLock<AgentConfig>>,
    inner: Arc<Mutex<TrafficInner>>,
}

impl TrafficMonitor {
    pub fn new(sysfs_root: PathBuf, data_dir: PathBuf, config: Arc<RwLock<AgentConfig>>) -> Self {
        let quota = load_json_or_default(&data_dir.join("state/traffic_quota.json"));
        Self {
            sysfs_root,
            data_dir,
            config,
            inner: Arc::new(Mutex::new(TrafficInner {
                prev_samples: HashMap::new(),
                quota,
            })),
        }
    }

    async fn persist_quota(&self, quota: &QuotaState) -> AppResult<()> {
        write_json_atomic(self.data_dir.join("state/traffic_quota.json"), quota, 0o600).await
    }

    pub async fn get_summary(&self) -> AppResult<TrafficSummary> {
        self.get_summary_checked().await.map(|(s, _)| s)
    }

    pub async fn get_summary_checked(&self) -> AppResult<(TrafficSummary, bool)> {
        let cfg = self.config.read().await.clone();
        let (now_dt, now_boot) = (OffsetDateTime::now_utc(), boottime_duration());
        let root = self.sysfs_root.clone();
        let raw_stats = block_io(move || read_all_sysfs_stats(&root)).await?;

        let mut guard = self.inner.lock().await;
        let mut interfaces = Vec::with_capacity(raw_stats.len());
        let mut wan_totals: Vec<(String, u64)> = Vec::new();

        for (iface, role, rx_bytes, tx_bytes, rx_packets, tx_packets) in raw_stats {
            let (rx_mbps, tx_mbps) =
                compute_rate_mbps(guard.prev_samples.get(&iface), now_boot, rx_bytes, tx_bytes);
            guard.prev_samples.insert(
                iface.clone(),
                PrevSample {
                    at: now_boot,
                    rx_bytes,
                    tx_bytes,
                },
            );
            if iface == "ccmni1" || iface == "ccmni0" {
                wan_totals.push((iface.clone(), rx_bytes.saturating_add(tx_bytes)));
            }
            interfaces.push(InterfaceTrafficCounter {
                interface: iface,
                role,
                rx_bytes,
                tx_bytes,
                rx_packets,
                tx_packets,
                rx_mbps,
                tx_mbps,
            });
        }

        let billing_day = guard
            .quota
            .billing_day
            .unwrap_or(cfg.billing_day)
            .clamp(1, 31);
        let daily_limit = guard
            .quota
            .daily_limit_bytes
            .or(cfg.daily_quota_limit_bytes);
        let monthly_limit = guard
            .quota
            .monthly_limit_bytes
            .or(cfg.monthly_quota_limit_bytes);
        let day_key = format_day_key(now_dt);
        let cycle_key = billing_cycle_key(now_dt.date(), billing_day);

        if guard.quota.day_key != day_key {
            guard.quota.day_key = day_key;
            guard.quota.daily_used_bytes = 0;
            guard.quota.cap_enforced_active = false;
        }
        if guard.quota.cycle_key != cycle_key {
            guard.quota.cycle_key = cycle_key;
            guard.quota.monthly_used_bytes = 0;
            guard.quota.cap_enforced_active = false;
        }

        let mut delta_sum: u64 = 0;
        for (iface, total) in wan_totals {
            let delta = match guard.quota.last_wan_bytes.get(&iface).copied() {
                Some(p) if total >= p => total - p,
                _ => total,
            };
            delta_sum = delta_sum.saturating_add(delta);
            guard.quota.last_wan_bytes.insert(iface, total);
        }
        guard.quota.daily_used_bytes = guard.quota.daily_used_bytes.saturating_add(delta_sum);
        guard.quota.monthly_used_bytes = guard.quota.monthly_used_bytes.saturating_add(delta_sum);

        let should_enforce = evaluate_cap_transition(&mut guard.quota, daily_limit, monthly_limit);
        let quota_snapshot = guard.quota.clone();
        drop(guard);

        self.persist_quota(&quota_snapshot).await?;

        Ok((
            TrafficSummary {
                updated_at: now_rfc3339(),
                interfaces,
                cellular_quota: CellularQuota {
                    daily_used_bytes: quota_snapshot.daily_used_bytes,
                    daily_limit_bytes: daily_limit,
                    monthly_used_bytes: quota_snapshot.monthly_used_bytes,
                    monthly_limit_bytes: monthly_limit,
                    billing_day,
                    reset_at: next_billing_reset_rfc3339(now_dt.date(), billing_day),
                    enforce_cap: Some(quota_snapshot.enforce_cap),
                    cap_enforced_active: Some(quota_snapshot.cap_enforced_active),
                },
            },
            should_enforce,
        ))
    }

    pub async fn update_quota(
        &self,
        req: TrafficQuotaUpdateRequest,
    ) -> AppResult<(TrafficSummary, bool)> {
        if let Some(day) = req.billing_day {
            if !(1..=28).contains(&day) {
                return Err(AppError::bad_request(
                    "billing_day must be between 1 and 28",
                ));
            }
        }
        let quota_snapshot = {
            let mut guard = self.inner.lock().await;
            if let Some(limit) = req.daily_limit_bytes {
                guard.quota.daily_limit_bytes = (limit > 0).then_some(limit);
            }
            if let Some(limit) = req.monthly_limit_bytes {
                guard.quota.monthly_limit_bytes = (limit > 0).then_some(limit);
            }
            if let Some(day) = req.billing_day {
                guard.quota.billing_day = Some(day);
            }
            if let Some(enforce) = req.enforce_cap {
                guard.quota.enforce_cap = enforce;
                if !enforce {
                    guard.quota.cap_enforced_active = false;
                }
            }
            guard.quota.clone()
        };
        self.persist_quota(&quota_snapshot).await?;
        {
            let mut cfg = self.config.write().await;
            if let Some(limit) = req.daily_limit_bytes {
                cfg.daily_quota_limit_bytes = (limit > 0).then_some(limit);
            }
            if let Some(limit) = req.monthly_limit_bytes {
                cfg.monthly_quota_limit_bytes = (limit > 0).then_some(limit);
            }
            if let Some(day) = req.billing_day {
                cfg.billing_day = day;
            }
        }
        self.get_summary_checked().await
    }

    pub async fn reset_counters(&self, scope: TrafficResetScope) -> AppResult<TrafficSummary> {
        let root = self.sysfs_root.clone();
        let raw_stats = block_io(move || read_all_sysfs_stats(&root)).await?;
        let now_dt = OffsetDateTime::now_utc();
        let cfg_billing_day = self.config.read().await.billing_day;
        let quota_snapshot = {
            let mut guard = self.inner.lock().await;
            let billing_day = guard
                .quota
                .billing_day
                .unwrap_or(cfg_billing_day)
                .clamp(1, 31);
            guard.quota.day_key = format_day_key(now_dt);
            guard.quota.cycle_key = billing_cycle_key(now_dt.date(), billing_day);
            for (iface, _, rx, tx, _, _) in raw_stats {
                if iface == "ccmni1" || iface == "ccmni0" {
                    guard
                        .quota
                        .last_wan_bytes
                        .insert(iface, rx.saturating_add(tx));
                }
            }
            if matches!(scope, TrafficResetScope::Daily | TrafficResetScope::All) {
                guard.quota.daily_used_bytes = 0;
            }
            if matches!(scope, TrafficResetScope::Monthly | TrafficResetScope::All) {
                guard.quota.monthly_used_bytes = 0;
            }
            guard.quota.cap_enforced_active = false;
            guard.quota.clone()
        };
        self.persist_quota(&quota_snapshot).await?;
        self.get_summary().await
    }
}

fn format_day_key(dt: OffsetDateTime) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        dt.year(),
        u8::from(dt.month()),
        dt.day()
    )
}

fn evaluate_cap_transition(
    quota: &mut QuotaState,
    daily_limit: Option<u64>,
    monthly_limit: Option<u64>,
) -> bool {
    let over_daily = daily_limit.is_some_and(|l| l > 0 && quota.daily_used_bytes >= l);
    let over_monthly = monthly_limit.is_some_and(|l| l > 0 && quota.monthly_used_bytes >= l);
    let exceeded = over_daily || over_monthly;
    if !quota.enforce_cap || !exceeded {
        quota.cap_enforced_active = false;
        return false;
    }
    if !quota.cap_enforced_active {
        quota.cap_enforced_active = true;
        return true;
    }
    false
}

fn read_all_sysfs_stats(root: &Path) -> Vec<(String, String, u64, u64, u64, u64)> {
    let mut out = Vec::new();
    for (iface, role) in TRACKED_INTERFACES {
        let dir = root.join(format!("class/net/{iface}/statistics"));
        if !dir.is_dir() {
            continue;
        }
        let rx_bytes = read_u64_file(&dir.join("rx_bytes"));
        let tx_bytes = read_u64_file(&dir.join("tx_bytes"));
        let rx_packets = read_u64_file(&dir.join("rx_packets"));
        let tx_packets = read_u64_file(&dir.join("tx_packets"));
        out.push((
            (*iface).to_string(),
            (*role).to_string(),
            rx_bytes,
            tx_bytes,
            rx_packets,
            tx_packets,
        ));
    }
    out
}

fn billing_cycle_key(today: Date, billing_day: u8) -> String {
    if today.day() >= billing_day {
        format!("{:04}-{:02}", today.year(), u8::from(today.month()))
    } else {
        let (y, m) = if today.month() == Month::January {
            (today.year() - 1, Month::December)
        } else {
            (today.year(), today.month().previous())
        };
        format!("{y:04}-{:02}", u8::from(m))
    }
}

fn next_billing_reset_rfc3339(today: Date, billing_day: u8) -> String {
    let (year, month) = if today.day() < billing_day {
        (today.year(), today.month())
    } else if today.month() == Month::December {
        (today.year() + 1, Month::January)
    } else {
        (today.year(), today.month().next())
    };
    let day = billing_day.min(month.length(year));
    let date = Date::from_calendar_date(year, month, day).unwrap_or(today);
    let dt = PrimitiveDateTime::new(date, Time::MIDNIGHT).assume_utc();
    format_rfc3339_millis(dt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn billing_cycle_and_reset_date_roll_cleanly() {
        let d1 = Date::from_calendar_date(2026, Month::December, 17).unwrap();
        assert_eq!(billing_cycle_key(d1, 1), "2026-12");
        assert_eq!(
            next_billing_reset_rfc3339(d1, 1),
            "2027-01-01T00:00:00.000Z"
        );

        let d2 = Date::from_calendar_date(2026, Month::February, 10).unwrap();
        assert_eq!(billing_cycle_key(d2, 15), "2026-01");
        assert_eq!(
            next_billing_reset_rfc3339(d2, 15),
            "2026-02-15T00:00:00.000Z"
        );
    }

    #[tokio::test]
    async fn wifi_and_ethernet_counters_reported_without_charging_cellular_quota() {
        let dir = tempfile::tempdir().unwrap();
        let sysfs = dir.path().join("sys");
        for (iface, rx, tx) in [
            ("ccmni0", "1000", "500"),
            ("wlan0", "50000", "25000"),
            ("eth0", "90000", "45000"),
            ("wg0", "12000", "8000"),
        ] {
            let stats = sysfs.join(format!("class/net/{iface}/statistics"));
            std::fs::create_dir_all(&stats).unwrap();
            std::fs::write(stats.join("rx_bytes"), format!("{rx}\n")).unwrap();
            std::fs::write(stats.join("tx_bytes"), format!("{tx}\n")).unwrap();
            std::fs::write(stats.join("rx_packets"), "10\n").unwrap();
            std::fs::write(stats.join("tx_packets"), "5\n").unwrap();
        }
        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let monitor = TrafficMonitor::new(sysfs, dir.path().to_path_buf(), cfg);
        let summary = monitor.get_summary().await.unwrap();

        let wlan = summary
            .interfaces
            .iter()
            .find(|i| i.interface == "wlan0")
            .unwrap();
        assert_eq!(wlan.role, "wan_wifi");
        assert_eq!(wlan.rx_bytes, 50_000);
        assert_eq!(wlan.tx_bytes, 25_000);

        let eth = summary
            .interfaces
            .iter()
            .find(|i| i.interface == "eth0")
            .unwrap();
        assert_eq!(eth.role, "wan_ethernet");
        assert_eq!(eth.rx_bytes, 90_000);
        assert_eq!(eth.tx_bytes, 45_000);

        let wg = summary
            .interfaces
            .iter()
            .find(|i| i.interface == "wg0")
            .unwrap();
        assert_eq!(wg.role, "vpn_wireguard");
        assert_eq!(wg.rx_bytes, 12_000);
        assert_eq!(wg.tx_bytes, 8_000);

        assert_eq!(summary.cellular_quota.daily_used_bytes, 1_500);
        assert_eq!(summary.cellular_quota.monthly_used_bytes, 1_500);
    }

    #[tokio::test]
    async fn update_quota_persists_triggers_cap_once_and_reset_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let sysfs = dir.path().join("sys");
        let stats = sysfs.join("class/net/ccmni1/statistics");
        std::fs::create_dir_all(&stats).unwrap();
        std::fs::write(stats.join("rx_bytes"), "5000\n").unwrap();
        std::fs::write(stats.join("tx_bytes"), "5000\n").unwrap();
        std::fs::write(stats.join("rx_packets"), "10\n").unwrap();
        std::fs::write(stats.join("tx_packets"), "10\n").unwrap();

        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let monitor = TrafficMonitor::new(sysfs.clone(), dir.path().to_path_buf(), cfg.clone());
        let initial = monitor.get_summary().await.unwrap();
        assert_eq!(initial.cellular_quota.daily_used_bytes, 10_000);

        assert!(monitor
            .update_quota(TrafficQuotaUpdateRequest {
                daily_limit_bytes: None,
                monthly_limit_bytes: None,
                billing_day: Some(29),
                enforce_cap: None,
            })
            .await
            .is_err());

        let (capped, fire1) = monitor
            .update_quota(TrafficQuotaUpdateRequest {
                daily_limit_bytes: Some(8_000),
                monthly_limit_bytes: Some(50_000),
                billing_day: Some(15),
                enforce_cap: Some(true),
            })
            .await
            .unwrap();
        assert!(fire1);
        assert_eq!(capped.cellular_quota.billing_day, 15);
        assert_eq!(capped.cellular_quota.enforce_cap, Some(true));
        assert_eq!(capped.cellular_quota.cap_enforced_active, Some(true));

        let (_still, fire2) = monitor.get_summary_checked().await.unwrap();
        assert!(!fire2);

        let after_daily_reset = monitor
            .reset_counters(TrafficResetScope::Daily)
            .await
            .unwrap();
        assert_eq!(after_daily_reset.cellular_quota.daily_used_bytes, 0);
        assert_eq!(after_daily_reset.cellular_quota.monthly_used_bytes, 10_000);
        assert_eq!(
            after_daily_reset.cellular_quota.cap_enforced_active,
            Some(false)
        );

        let restarted = TrafficMonitor::new(sysfs, dir.path().to_path_buf(), cfg);
        let reloaded = restarted.get_summary().await.unwrap();
        assert_eq!(reloaded.cellular_quota.daily_used_bytes, 0);
        assert_eq!(reloaded.cellular_quota.monthly_used_bytes, 10_000);
        assert_eq!(reloaded.cellular_quota.billing_day, 15);
        assert_eq!(reloaded.cellular_quota.enforce_cap, Some(true));

        let after_all = restarted
            .reset_counters(TrafficResetScope::All)
            .await
            .unwrap();
        assert_eq!(after_all.cellular_quota.daily_used_bytes, 0);
        assert_eq!(after_all.cellular_quota.monthly_used_bytes, 0);
    }
}
