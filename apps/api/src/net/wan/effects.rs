use std::sync::{Arc, RwLock as StdRwLock};

use crate::clock::boottime_secs;
use crate::error::AppResult;
use crate::net::util::save_agent_config;
use crate::types::{WanProbeConfig, WanStatus, WifiWanScanResponse};

use super::ethernet::{read_ethernet_sysfs, set_ethernet_role, EthernetHardwareState};
use super::overrides::{build_wan_status, WanRuntimeOverrides};
use super::policy::{self, WanEffect, WanPolicyState};
use super::wifi_sta::WifiLinkInfo;
use super::{WanHooks, WanInner};

pub(super) async fn execute_effects(
    inner: &Arc<WanInner>,
    state: &WanPolicyState,
    effects: Vec<WanEffect>,
) -> Option<AppResult<WifiWanScanResponse>> {
    let hooks = get_hooks(inner);
    let mut scan_result = None;
    for effect in effects {
        match effect {
            WanEffect::SetEthernetRole(role) => {
                if let Err(e) = set_ethernet_role(&inner.runner, role).await {
                    inner.logs.push(
                        "WARN",
                        "net::wan",
                        &format!("set_ethernet_role failed: {e}"),
                    );
                }
                if let Some(ref cb) = hooks.on_lan_ifaces_changed {
                    cb(policy::lan_ifaces_for_role(role)).await;
                }
            }
            WanEffect::SetWifiEnabled(en) => {
                if let Err(e) = inner.wifi.set_radio_enabled(en).await {
                    inner.logs.push(
                        "WARN",
                        "net::wan",
                        &format!("set_wifi_enabled({en}) failed: {e}"),
                    );
                }
            }
            WanEffect::TriggerWifiScan { post_wake_wait } => {
                scan_result = Some(inner.wifi.scan(post_wake_wait).await)
            }
            WanEffect::SetWifiScore(score) => {
                if let Err(e) = inner.wifi.set_score(score).await {
                    inner.logs.push(
                        "WARN",
                        "net::wan",
                        &format!("set_wifi_score({score}) failed: {e}"),
                    );
                }
            }
            WanEffect::SetDohCaptiveBypass(bypass) => {
                if let Some(ref cb) = hooks.on_doh_bypass {
                    cb(bypass).await;
                }
            }
            WanEffect::SetSoftApEnabled(en) => {
                if let Some(ref cb) = hooks.on_softap_enabled {
                    cb(en).await;
                }
            }
            WanEffect::NotifyWanChanged(snap) => {
                inner.snapshot_tx.send_replace(snap.clone());
                if let Some(ref cb) = hooks.on_wan_changed {
                    cb(snap).await;
                }
            }
            WanEffect::PersistPolicy => persist_policy_from_state(inner, state).await,
        }
    }
    scan_result
}

async fn persist_policy_from_state(inner: &Arc<WanInner>, state: &WanPolicyState) {
    let probe_cfg = read_probe_config(&inner.probe_config);
    let (mode, priority, role, auto_join) = (
        state.mode,
        state.priority.to_vec(),
        state.ethernet_role,
        state.auto_join_saved_wifi,
    );
    if save_agent_config(&inner.config, &inner.config_path, move |g| {
        g.wan.mode = mode;
        g.wan.priority = priority;
        g.wan.ethernet_role = role;
        g.wan.auto_join_saved_wifi = auto_join;
        g.wan.probe = probe_cfg;
    })
    .await
    .is_err()
    {
        inner
            .logs
            .push("WARN", "net::wan", "failed to persist wan policy");
    }
}

pub(super) fn read_probe_config(lock: &StdRwLock<WanProbeConfig>) -> WanProbeConfig {
    lock.read().map(|g| g.clone()).unwrap_or_default()
}

pub(super) fn get_hooks(inner: &WanInner) -> WanHooks {
    inner.hooks.read().map(|g| g.clone()).unwrap_or_default()
}

pub(super) async fn publish_status(inner: &Arc<WanInner>, state: &WanPolicyState) -> WanStatus {
    let hw = read_ethernet_sysfs(&inner.sysfs_root);
    let wifi_link = if state.wlan0_enabled {
        inner.wifi.read_status().await
    } else {
        WifiLinkInfo::default()
    };
    publish_status_with(inner, state, &hw, &wifi_link).await
}

pub(super) async fn publish_status_with(
    inner: &Arc<WanInner>,
    state: &WanPolicyState,
    hw: &EthernetHardwareState,
    wifi_link: &WifiLinkInfo,
) -> WanStatus {
    let ov = inner
        .overrides
        .read()
        .map(|g| g.clone())
        .unwrap_or_else(|_| WanRuntimeOverrides::from_config(&Default::default()));
    let wifi = inner
        .wifi
        .build_wifi_status(wifi_link, state.wlan0_enabled, ov.wifi_mac_clone.clone())
        .await;
    let status = build_wan_status(
        state,
        hw,
        wifi,
        read_probe_config(&inner.probe_config),
        &ov,
        boottime_secs(),
    );
    inner.status_tx.send_replace(status.clone());
    status
}
