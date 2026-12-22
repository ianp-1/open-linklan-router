#[path = "wan_policy_eval.rs"]
mod eval;

use std::collections::VecDeque;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use linklan_types::{
    CaptivePortalPhase, DomainError, DomainResult, EthernetRole, WanActiveSource, WanConfig,
    WanHealth, WanMode, WanPolicyUpdateRequest, WanProbeConfig, WanSource,
};

use eval::is_allowed_by_mode;
pub use eval::{is_healthy_usable, reduce};

pub const FAIL_THRESHOLD: u32 = 3;
pub const RECOVER_THRESHOLD: u32 = 2;
pub const COOLDOWN_S: u64 = 30;
pub const DEFAULT_CAPTIVE_ASSIST_TTL_S: u32 = 180;
pub const MIN_CAPTIVE_ASSIST_TTL_S: u32 = 30;
pub const MAX_CAPTIVE_ASSIST_TTL_S: u32 = 600;
pub const WIFI_SCORE_DEMOTE: u8 = 40;
pub const WIFI_SCORE_PROMOTE: u8 = 60;
pub const PROBE_WINDOW_LEN: usize = 10;
pub const ALL_SOURCES: [WanSource; 3] = [WanSource::Ethernet, WanSource::Wifi, WanSource::Cellular];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptivePortalState {
    Clear,
    Detected,
    AssistActive { expires_boot_s: u64 },
}

impl CaptivePortalState {
    pub fn phase(self) -> CaptivePortalPhase {
        match self {
            Self::Clear => CaptivePortalPhase::Clear,
            Self::Detected => CaptivePortalPhase::Detected,
            Self::AssistActive { .. } => CaptivePortalPhase::AssistActive,
        }
    }

    pub fn remaining_s(self, now_boot_s: u64) -> u32 {
        match self {
            Self::AssistActive { expires_boot_s } => expires_boot_s
                .saturating_sub(now_boot_s)
                .min(u32::MAX as u64) as u32,
            Self::Clear | Self::Detected => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveWanSnapshot {
    pub generation: u64,
    pub mode: WanMode,
    pub active_source: Option<WanSource>,
    pub active_iface: Option<String>,
    pub ethernet_role: EthernetRole,
    pub captive: CaptivePortalState,
    pub dns_servers: Vec<IpAddr>,
    pub has_http_proxy: bool,
    pub ap_quiet: bool,
    pub failover_active: bool,
    pub lan_ifaces: Vec<String>,
}

impl ActiveWanSnapshot {
    pub fn from_state(state: &WanPolicyState) -> Self {
        let (active_iface, dns_servers, has_http_proxy) = match state.active_wan {
            Some(src) => {
                let st = state.source(src);
                (
                    Some(st.iface.clone()),
                    st.dns_servers.clone(),
                    st.has_http_proxy,
                )
            }
            None => (None, Vec::new(), false),
        };
        Self {
            generation: state.generation,
            mode: state.mode,
            active_source: state.active_wan,
            active_iface,
            ethernet_role: state.ethernet_role,
            captive: state.captive_state(),
            dns_servers,
            has_http_proxy,
            ap_quiet: state.ap_quiet,
            failover_active: state.failover_active(),
            lan_ifaces: lan_ifaces_for_role(state.ethernet_role),
        }
    }

    fn matches_fields(&self, o: &Self) -> bool {
        self.mode == o.mode
            && self.active_source == o.active_source
            && self.active_iface == o.active_iface
            && self.ethernet_role == o.ethernet_role
            && self.captive == o.captive
            && self.dns_servers == o.dns_servers
            && self.has_http_proxy == o.has_http_proxy
            && self.ap_quiet == o.ap_quiet
            && self.failover_active == o.failover_active
            && self.lan_ifaces == o.lan_ifaces
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceState {
    pub iface: String,
    pub link_up: bool,
    pub captive: bool,
    pub health: WanHealth,
    pub fail_streak: u32,
    pub ok_streak: u32,
    pub ip: Option<String>,
    pub dns_servers: Vec<IpAddr>,
    pub has_http_proxy: bool,
    pub portal_url: Option<String>,
    pub last_probe_at: Option<String>,
    pub probe_rtt_ms: Option<u32>,
    pub probe_window: VecDeque<Option<u32>>,
    pub quality_fail_streak: u32,
    pub quality_ok_streak: u32,
    pub quality_degraded: bool,
}

impl SourceState {
    fn new(iface: &str, health: WanHealth) -> Self {
        Self {
            iface: iface.to_string(),
            link_up: false,
            captive: false,
            health,
            fail_streak: 0,
            ok_streak: 0,
            ip: None,
            dns_servers: Vec::new(),
            has_http_proxy: false,
            portal_url: None,
            last_probe_at: None,
            probe_rtt_ms: None,
            probe_window: VecDeque::with_capacity(PROBE_WINDOW_LEN),
            quality_fail_streak: 0,
            quality_ok_streak: 0,
            quality_degraded: false,
        }
    }

    pub fn record_probe_sample(&mut self, rtt_ms: Option<u32>) {
        if self.probe_window.len() >= PROBE_WINDOW_LEN {
            self.probe_window.pop_front();
        }
        self.probe_window.push_back(rtt_ms);
    }

    pub fn rolling_rtt_ms(&self) -> Option<u32> {
        let mut sum: u64 = 0;
        let mut count: u64 = 0;
        for s in self.probe_window.iter().flatten() {
            sum = sum.saturating_add(u64::from(*s));
            count += 1;
        }
        sum.checked_div(count)
            .map(|avg| avg.min(u64::from(u32::MAX)) as u32)
            .or(self.probe_rtt_ms)
    }

    pub fn probe_loss_pct(&self) -> Option<f64> {
        let total = self.probe_window.len();
        if total == 0 {
            return None;
        }
        let lost = self.probe_window.iter().filter(|s| s.is_none()).count();
        Some((((lost as f64) / (total as f64)) * 1000.0).round() / 10.0)
    }

    fn clear_link(&mut self, health: WanHealth) {
        self.link_up = false;
        self.captive = false;
        self.health = health;
        self.fail_streak = 0;
        self.ok_streak = 0;
        self.ip = None;
        self.dns_servers.clear();
        self.has_http_proxy = false;
        self.portal_url = None;
        self.probe_rtt_ms = None;
        self.probe_window.clear();
        self.quality_fail_streak = 0;
        self.quality_ok_streak = 0;
        self.quality_degraded = false;
    }

    fn reset_health(&mut self, captive: bool, health: WanHealth, portal_url: Option<String>) {
        self.captive = captive;
        self.health = health;
        self.fail_streak = 0;
        self.ok_streak = 0;
        if portal_url.is_some() || !captive {
            self.portal_url = portal_url;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WanPolicyState {
    pub mode: WanMode,
    pub priority: [WanSource; 3],
    pub auto_join_saved_wifi: bool,
    pub ethernet_role: EthernetRole,
    pub quiet_ap_on_rndis: bool,
    pub captive_assist_default_ttl_s: u32,
    pub fail_threshold: u32,
    pub recover_threshold: u32,
    pub max_rtt_ms: u32,
    pub max_loss_pct: u8,
    pub quality_degrade_enabled: bool,
    pub eth_plugged: bool,
    pub rndis_up: bool,
    pub ap_quiet: bool,
    pub auto_quieted_by_rndis: bool,
    pub wifi_saved: bool,
    pub wlan0_enabled: bool,
    pub manual_scan: bool,
    pub wifi_score: Option<u8>,
    pub ethernet: SourceState,
    pub wifi: SourceState,
    pub cellular: SourceState,
    pub active_wan: Option<WanSource>,
    pub cooldown_until_boot_s: Option<u64>,
    pub assist_expires_boot_s: Option<u64>,
    pub doh_captive_bypass: bool,
    pub generation: u64,
}

impl WanPolicyState {
    pub fn from_config(cfg: &WanConfig) -> Self {
        let ethernet_role = if cfg.mode == WanMode::EthernetOnly {
            EthernetRole::Wan
        } else {
            cfg.ethernet_role
        };
        let mut s = Self {
            mode: cfg.mode,
            priority: normalize_priority(&cfg.priority),
            auto_join_saved_wifi: cfg.auto_join_saved_wifi,
            ethernet_role,
            quiet_ap_on_rndis: cfg.quiet_ap_on_rndis,
            captive_assist_default_ttl_s: clamp_assist_ttl(cfg.captive_assist_ttl_s),
            fail_threshold: cfg.probe.fail_threshold.max(1),
            recover_threshold: cfg.probe.recover_threshold.max(1),
            max_rtt_ms: cfg.probe.max_rtt_ms.clamp(
                WanProbeConfig::MIN_MAX_RTT_MS,
                WanProbeConfig::MAX_MAX_RTT_MS,
            ),
            max_loss_pct: cfg.probe.max_loss_pct.clamp(
                WanProbeConfig::MIN_MAX_LOSS_PCT,
                WanProbeConfig::MAX_MAX_LOSS_PCT,
            ),
            quality_degrade_enabled: cfg.probe.quality_degrade_enabled,
            eth_plugged: false,
            rndis_up: false,
            ap_quiet: false,
            auto_quieted_by_rndis: false,
            wifi_saved: false,
            wlan0_enabled: false,
            manual_scan: false,
            wifi_score: None,
            ethernet: SourceState::new("eth0", WanHealth::LinkDown),
            wifi: SourceState::new("wlan0", WanHealth::Disabled),
            cellular: SourceState::new("ccmni0", WanHealth::LinkDown),
            active_wan: None,
            cooldown_until_boot_s: None,
            assist_expires_boot_s: None,
            doh_captive_bypass: false,
            generation: 0,
        };
        if s.ethernet_role == EthernetRole::LanTether {
            s.ethernet.clear_link(WanHealth::Disabled);
        }
        s
    }

    pub fn source(&self, src: WanSource) -> &SourceState {
        match src {
            WanSource::Ethernet => &self.ethernet,
            WanSource::Wifi => &self.wifi,
            WanSource::Cellular => &self.cellular,
        }
    }

    pub fn source_mut(&mut self, src: WanSource) -> &mut SourceState {
        match src {
            WanSource::Ethernet => &mut self.ethernet,
            WanSource::Wifi => &mut self.wifi,
            WanSource::Cellular => &mut self.cellular,
        }
    }

    pub fn is_source_allowed(&self, src: WanSource) -> bool {
        is_allowed_by_mode(src, self.mode, self.ethernet_role)
    }

    pub fn is_active_captive(&self) -> bool {
        self.active_wan.is_some_and(|src| {
            let st = self.source(src);
            st.captive || st.health == WanHealth::CaptivePortal
        })
    }

    pub fn captive_state(&self) -> CaptivePortalState {
        if !self.is_active_captive() {
            CaptivePortalState::Clear
        } else if let Some(expires_boot_s) = self.assist_expires_boot_s {
            CaptivePortalState::AssistActive { expires_boot_s }
        } else {
            CaptivePortalState::Detected
        }
    }

    pub fn failover_active(&self) -> bool {
        self.mode == WanMode::AutoFailover && self.active_wan.is_some_and(|a| a != self.priority[0])
    }

    pub fn active_portal_url(&self) -> Option<String> {
        self.active_wan
            .filter(|_| self.is_active_captive())
            .and_then(|s| self.source(s).portal_url.clone())
    }

    pub fn wifi_needed(&self) -> bool {
        self.manual_scan
            || self.mode == WanMode::WifiOnly
            || (self.mode == WanMode::AutoFailover
                && self.auto_join_saved_wifi
                && self.wifi_saved
                && (self.active_wan == Some(WanSource::Wifi)
                    || !eval::higher_healthy_than_wifi(self)))
    }

    pub fn cooldown_remaining_s(&self, now_boot_s: u64) -> u64 {
        self.cooldown_until_boot_s
            .map_or(0, |u| u.saturating_sub(now_boot_s))
    }

    pub fn active_source_enum(&self) -> WanActiveSource {
        WanActiveSource::from(self.active_wan)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkUpInfo {
    pub iface: Option<String>,
    pub ip: Option<String>,
    pub dns_servers: Vec<IpAddr>,
    pub has_http_proxy: bool,
    pub validated: bool,
    pub captive_portal: bool,
    pub portal_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcomeKind {
    Reachable { rtt_ms: u32 },
    CaptivePortal { url: Option<String> },
    NoInternet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WanEvent {
    SetPolicy {
        mode: WanMode,
        priority: [WanSource; 3],
        auto_join_saved_wifi: Option<bool>,
        fail_threshold: Option<u32>,
        recover_threshold: Option<u32>,
        now_boot_s: u64,
    },
    SetQualityThresholds {
        max_rtt_ms: u32,
        max_loss_pct: u8,
        quality_degrade_enabled: bool,
        now_boot_s: u64,
    },
    SetEthernetRole {
        role: EthernetRole,
        quiet_ap: Option<bool>,
        now_boot_s: u64,
    },
    SetWifiSaved {
        saved: bool,
        now_boot_s: u64,
    },
    SetManualScan {
        active: bool,
        now_boot_s: u64,
    },
    EthPlugged {
        plugged: bool,
        now_boot_s: u64,
    },
    RndisChanged {
        up: bool,
        now_boot_s: u64,
    },
    LinkUp {
        source: WanSource,
        info: LinkUpInfo,
        now_boot_s: u64,
    },
    LinkDown {
        source: WanSource,
        now_boot_s: u64,
    },
    ProbeResult {
        source: WanSource,
        outcome: ProbeOutcomeKind,
        at_rfc3339: String,
        now_boot_s: u64,
    },
    SetCaptiveAssist {
        enabled: bool,
        ttl_s: Option<u32>,
        now_boot_s: u64,
    },
    Tick {
        now_boot_s: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WanEffect {
    SetWifiEnabled(bool),
    SetWifiScore(u8),
    TriggerWifiScan { post_wake_wait: bool },
    SetEthernetRole(EthernetRole),
    SetDohCaptiveBypass(bool),
    NotifyWanChanged(ActiveWanSnapshot),
    SetSoftApEnabled(bool),
    PersistPolicy,
}

pub fn lan_ifaces_for_role(role: EthernetRole) -> Vec<String> {
    match role {
        EthernetRole::Wan => vec!["ap0".into(), "rndis0".into()],
        EthernetRole::LanTether => vec!["ap0".into(), "rndis0".into(), "eth0".into()],
    }
}

pub fn table_for_source(src: WanSource, cellular_iface: &str) -> &str {
    match src {
        WanSource::Ethernet => "eth0",
        WanSource::Wifi => "wlan0",
        WanSource::Cellular => cellular_iface,
    }
}

pub fn clamp_assist_ttl(ttl_s: u32) -> u32 {
    ttl_s.clamp(MIN_CAPTIVE_ASSIST_TTL_S, MAX_CAPTIVE_ASSIST_TTL_S)
}

pub fn validate_policy_request(
    req: &WanPolicyUpdateRequest,
    current_eth_role: EthernetRole,
) -> DomainResult<([WanSource; 3], Option<WanProbeConfig>)> {
    if req.priority.len() != 3 {
        return Err(DomainError::bad_request(
            "priority must list ethernet, wifi, and cellular exactly once",
        ));
    }
    let prio = [req.priority[0], req.priority[1], req.priority[2]];
    if !eval::is_valid_permutation(prio) {
        return Err(DomainError::bad_request(
            "priority must not contain duplicate sources",
        ));
    }
    if req.mode == WanMode::EthernetOnly && current_eth_role == EthernetRole::LanTether {
        return Err(DomainError::conflict(
            "cannot lock mode to ethernet_only while ethernet role is lan_tether",
        ));
    }
    let probe = match &req.probe {
        Some(p) => Some(p.validate()?),
        None => None,
    };
    Ok((prio, probe))
}

fn normalize_priority(input: &[WanSource]) -> [WanSource; 3] {
    let mut out = Vec::with_capacity(3);
    for &s in input {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    for s in [WanSource::Cellular, WanSource::Ethernet, WanSource::Wifi] {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    [out[0], out[1], out[2]]
}

#[cfg(test)]
#[path = "wan_policy_tests.rs"]
mod tests;
