use std::sync::Arc;

use crate::clock::{boottime_secs, now_rfc3339};
use crate::error::{AppError, AppResult};
use crate::net::util::save_agent_config;
use crate::types::{
    CaptivePortalStatus, EthernetIpConfig, EthernetIpMode, EthernetRole, WanConfig, WanMacSource,
    WanMacUpdateRequest, WanProbeConfig, WanSource, WanSourceStatus, WanSources, WanStatus,
    WifiWanStatus,
};

use super::ethernet::{
    apply_ethernet_ip_config, enable_rndis_tether, validate_ethernet_ip_config,
    EthernetHardwareState,
};
use super::mac::{
    apply_iface_mac, iface_for_mac_source, load_factory_mac, parse_unicast_mac, read_iface_mac,
    snapshot_factory_mac,
};
use super::policy::{WanEvent, WanPolicyState};
use super::{step, WanInner};

#[derive(Debug, Clone)]
pub(super) struct WanRuntimeOverrides {
    pub ethernet_ip: EthernetIpConfig,
    pub wifi_mac_clone: Option<String>,
    pub eth_mac_clone: Option<String>,
    pub eth_reapply_done: bool,
    pub auto_rndis_tether: bool,
    pub rndis_auto_attempted: bool,
}

impl WanRuntimeOverrides {
    pub fn from_config(cfg: &WanConfig) -> Self {
        Self {
            ethernet_ip: cfg.ethernet_ip.clone(),
            wifi_mac_clone: cfg.wifi_mac_clone.clone(),
            eth_mac_clone: cfg.eth_mac_clone.clone(),
            eth_reapply_done: false,
            auto_rndis_tether: cfg.auto_rndis_tether,
            rndis_auto_attempted: false,
        }
    }

    pub fn sync_to_shared(&self, inner: &WanInner) {
        if let Ok(mut g) = inner.overrides.write() {
            g.ethernet_ip = self.ethernet_ip.clone();
            g.wifi_mac_clone = self.wifi_mac_clone.clone();
            g.eth_mac_clone = self.eth_mac_clone.clone();
        }
    }
}

pub(super) async fn persist_wan_overrides(inner: &Arc<WanInner>, ov: &WanRuntimeOverrides) {
    let (eth_ip, wifi_mac, eth_mac) = (
        ov.ethernet_ip.clone(),
        ov.wifi_mac_clone.clone(),
        ov.eth_mac_clone.clone(),
    );
    if save_agent_config(&inner.config, &inner.config_path, move |g| {
        g.wan.ethernet_ip = eth_ip;
        g.wan.wifi_mac_clone = wifi_mac;
        g.wan.eth_mac_clone = eth_mac;
    })
    .await
    .is_err()
    {
        inner
            .logs
            .push("WARN", "net::wan", "failed to persist wan overrides");
    }
}

async fn reapply_mac_clone(inner: &WanInner, iface: &str, mac: &str) {
    if let Err(e) = snapshot_factory_mac(&inner.data_dir, &inner.sysfs_root, iface) {
        inner.logs.push(
            "WARN",
            "net::wan",
            &format!("{iface} factory snapshot: {e}"),
        );
    }
    if let Err(e) = apply_iface_mac(&inner.runner, iface, mac, false, &inner.wifi).await {
        inner
            .logs
            .push("WARN", "net::wan", &format!("{iface} MAC re-apply: {e}"));
    }
}

pub(super) async fn apply_startup_overrides(
    inner: &Arc<WanInner>,
    ov: &mut WanRuntimeOverrides,
    ethernet_role: EthernetRole,
    hw: &EthernetHardwareState,
) {
    if let Some(ref mac) = ov.wifi_mac_clone {
        if read_iface_mac(&inner.sysfs_root, "wlan0").is_some() {
            reapply_mac_clone(inner, "wlan0", mac).await;
        }
    }
    maybe_reapply_eth_on_hotplug(inner, ov, ethernet_role, hw).await;
    maybe_auto_enable_rndis(inner, ov, hw).await;
}

/// Switches USB gadget functions to runtime RNDIS once per USB host attach when `rndis0` is absent.
pub(super) async fn maybe_auto_enable_rndis(
    inner: &Arc<WanInner>,
    ov: &mut WanRuntimeOverrides,
    hw: &EthernetHardwareState,
) {
    if !ov.auto_rndis_tether {
        return;
    }
    if !hw.usb_host_configured {
        ov.rndis_auto_attempted = false;
        return;
    }
    if hw.rndis_present || hw.rndis_up || ov.rndis_auto_attempted {
        return;
    }
    ov.rndis_auto_attempted = true;
    inner.logs.push(
        "INFO",
        "net::wan",
        "enabling runtime USB RNDIS tethering for connected host",
    );
    if let Err(e) = enable_rndis_tether(&inner.runner).await {
        inner.logs.push(
            "WARN",
            "net::wan",
            &format!("auto RNDIS enable failed: {e}"),
        );
    }
}

/// Applies persisted `eth_mac_clone` and static `ethernet_ip` once per `eth0` presence transition
/// so driver errors never trigger a flapping retry loop.
pub(super) async fn maybe_reapply_eth_on_hotplug(
    inner: &Arc<WanInner>,
    ov: &mut WanRuntimeOverrides,
    ethernet_role: EthernetRole,
    hw: &EthernetHardwareState,
) {
    if !hw.eth_present {
        ov.eth_reapply_done = false;
        return;
    }
    if ov.eth_reapply_done {
        return;
    }
    ov.eth_reapply_done = true;

    if let Some(ref mac) = ov.eth_mac_clone {
        reapply_mac_clone(inner, "eth0", mac).await;
    }
    if ethernet_role == EthernetRole::Wan && ov.ethernet_ip.mode == EthernetIpMode::Static {
        if let Err(e) =
            apply_ethernet_ip_config(&inner.runner, &inner.data_dir, &ov.ethernet_ip).await
        {
            inner
                .logs
                .push("WARN", "net::wan", &format!("eth0 IP re-apply: {e}"));
        }
    }
}

pub(super) async fn handle_set_ethernet_ip(
    inner: &Arc<WanInner>,
    state: &WanPolicyState,
    ov: &mut WanRuntimeOverrides,
    req: EthernetIpConfig,
) -> AppResult<()> {
    if state.ethernet_role == EthernetRole::LanTether {
        return Err(AppError::conflict(
            "cannot configure Ethernet IP while role is lan_tether",
        ));
    }
    let normalized = validate_ethernet_ip_config(&req)?;
    apply_ethernet_ip_config(&inner.runner, &inner.data_dir, &normalized).await?;
    ov.ethernet_ip = normalized;
    ov.eth_reapply_done = true;
    ov.sync_to_shared(inner);
    persist_wan_overrides(inner, ov).await;
    Ok(())
}

pub(super) async fn handle_set_wan_mac(
    inner: &Arc<WanInner>,
    state: &mut WanPolicyState,
    ov: &mut WanRuntimeOverrides,
    req: WanMacUpdateRequest,
) -> AppResult<()> {
    let iface = iface_for_mac_source(req.source);
    let requested = req.mac.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let (target_mac, next_clone) = match requested {
        Some(raw) => {
            let norm = parse_unicast_mac(raw)?;
            let _ = snapshot_factory_mac(&inner.data_dir, &inner.sysfs_root, iface)?;
            (norm.clone(), Some(norm))
        }
        None => {
            let existing_clone = match req.source {
                WanMacSource::Wifi => ov.wifi_mac_clone.as_deref(),
                WanMacSource::Ethernet => ov.eth_mac_clone.as_deref(),
            };
            let factory = load_factory_mac(&inner.data_dir, iface);
            match (existing_clone, factory) {
                (_, Some(orig)) => (orig, None),
                (None, None) => return Ok(()),
                (Some(_), None) => {
                    return Err(AppError::conflict(format!(
                        "factory MAC snapshot unavailable for {iface}"
                    )));
                }
            }
        }
    };

    let disconnect_wifi = req.source == WanMacSource::Wifi && state.wifi.link_up;
    apply_iface_mac(
        &inner.runner,
        iface,
        &target_mac,
        disconnect_wifi,
        &inner.wifi,
    )
    .await?;

    if disconnect_wifi {
        let _ = step(
            inner,
            state,
            WanEvent::LinkDown {
                source: WanSource::Wifi,
                now_boot_s: boottime_secs(),
            },
        )
        .await;
    }

    match req.source {
        WanMacSource::Wifi => ov.wifi_mac_clone = next_clone,
        WanMacSource::Ethernet => {
            ov.eth_mac_clone = next_clone;
            ov.eth_reapply_done = true;
        }
    }
    ov.sync_to_shared(inner);
    persist_wan_overrides(inner, ov).await;
    Ok(())
}

pub(super) fn build_wan_status(
    state: &WanPolicyState,
    hw: &EthernetHardwareState,
    wifi: WifiWanStatus,
    probe: WanProbeConfig,
    ov: &WanRuntimeOverrides,
    now_boot_s: u64,
) -> WanStatus {
    let mk = |src: WanSource, enabled: bool| -> WanSourceStatus {
        let st = state.source(src);
        WanSourceStatus {
            source: src,
            iface: Some(st.iface.clone()),
            health: st.health,
            enabled,
            link_up: st.link_up,
            ip: st.ip.clone(),
            dns_count: st.dns_servers.len() as u32,
            has_http_proxy: st.has_http_proxy,
            consecutive_fails: st.fail_streak,
            last_probe_at: st.last_probe_at.clone(),
            probe_rtt_ms: st.probe_rtt_ms,
            rolling_rtt_ms: st.rolling_rtt_ms(),
            probe_loss_pct: st.probe_loss_pct(),
            quality_degraded: Some(st.quality_degraded),
        }
    };
    let captive_state = state.captive_state();
    WanStatus {
        mode: state.mode,
        priority: state.priority.to_vec(),
        active_wan: state.active_source_enum(),
        active_iface: state.active_wan.map(|s| state.source(s).iface.clone()),
        failover_active: state.failover_active(),
        auto_join_saved_wifi: state.auto_join_saved_wifi,
        sources: WanSources {
            ethernet: mk(
                WanSource::Ethernet,
                state.ethernet_role == EthernetRole::Wan
                    && state.is_source_allowed(WanSource::Ethernet),
            ),
            wifi: mk(
                WanSource::Wifi,
                state.wlan0_enabled && state.is_source_allowed(WanSource::Wifi),
            ),
            cellular: mk(
                WanSource::Cellular,
                state.is_source_allowed(WanSource::Cellular),
            ),
        },
        wifi,
        ethernet: hw.to_status(
            state.ethernet_role,
            state.ap_quiet,
            ov.ethernet_ip.clone(),
            ov.eth_mac_clone.clone(),
        ),
        captive_portal: CaptivePortalStatus {
            state: captive_state.phase(),
            assist_remaining_s: captive_state.remaining_s(now_boot_s),
            portal_url: state.active_portal_url(),
        },
        probe,
        updated_at: now_rfc3339(),
    }
}
