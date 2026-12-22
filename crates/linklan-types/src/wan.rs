use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WanMode {
    AutoFailover,
    CellularOnly,
    WifiOnly,
    EthernetOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WanSource {
    Ethernet,
    Wifi,
    Cellular,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WanActiveSource {
    Ethernet,
    Wifi,
    Cellular,
    None,
}

impl WanActiveSource {
    pub fn as_option(self) -> Option<WanSource> {
        match self {
            Self::Ethernet => Some(WanSource::Ethernet),
            Self::Wifi => Some(WanSource::Wifi),
            Self::Cellular => Some(WanSource::Cellular),
            Self::None => None,
        }
    }
}

impl From<Option<WanSource>> for WanActiveSource {
    fn from(value: Option<WanSource>) -> Self {
        match value {
            Some(WanSource::Ethernet) => Self::Ethernet,
            Some(WanSource::Wifi) => Self::Wifi,
            Some(WanSource::Cellular) => Self::Cellular,
            None => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WanHealth {
    Unknown,
    Disabled,
    LinkDown,
    NoInternet,
    CaptivePortal,
    Healthy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EthernetRole {
    Wan,
    LanTether,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EthernetIpMode {
    #[default]
    Dhcp,
    Static,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EthernetIpConfig {
    pub mode: EthernetIpMode,
    pub ipv4_cidr: Option<String>,
    pub gateway: Option<String>,
    pub dns_servers: Vec<String>,
    pub domains: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WanMacSource {
    Wifi,
    Ethernet,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WanMacUpdateRequest {
    pub source: WanMacSource,
    #[serde(default)]
    pub mac: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsbRole {
    Ufp,
    Dfp,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WifiConcurrencyMode {
    Idle,
    Dbdc,
    Scc,
    Mcc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WifiBand {
    #[serde(rename = "2.4ghz")]
    TwoFourGhz,
    #[serde(rename = "5ghz")]
    FiveGhz,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WifiSecurity {
    Open,
    Wep,
    Wpa2,
    Wpa3,
    Wpa2Wpa3,
    Enterprise,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptivePortalPhase {
    Clear,
    Detected,
    AssistActive,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WanSourceStatus {
    pub source: WanSource,
    pub iface: Option<String>,
    pub health: WanHealth,
    pub enabled: bool,
    pub link_up: bool,
    pub ip: Option<String>,
    pub dns_count: u32,
    pub has_http_proxy: bool,
    pub consecutive_fails: u32,
    pub last_probe_at: Option<String>,
    pub probe_rtt_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolling_rtt_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_loss_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_degraded: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WanSources {
    pub ethernet: WanSourceStatus,
    pub wifi: WanSourceStatus,
    pub cellular: WanSourceStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiWanStatus {
    pub radio_enabled: bool,
    pub connected_ssid: Option<String>,
    pub band: Option<WifiBand>,
    pub freq_mhz: Option<u32>,
    pub rssi_dbm: Option<i32>,
    pub link_speed_mbps: Option<u32>,
    pub score: Option<u8>,
    pub concurrency: WifiConcurrencyMode,
    pub ap_channel: Option<u16>,
    pub ap_drifted: bool,
    #[serde(default)]
    pub mac_clone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EthernetWanStatus {
    pub usb_role: UsbRole,
    pub role: EthernetRole,
    pub carrier: bool,
    pub speed_mbps: Option<u32>,
    pub duplex: Option<String>,
    pub rndis_up: bool,
    pub quiet_ap: bool,
    #[serde(default)]
    pub ip_config: EthernetIpConfig,
    #[serde(default)]
    pub mac_clone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptivePortalStatus {
    pub state: CaptivePortalPhase,
    pub assist_remaining_s: u32,
    pub portal_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WanStatus {
    pub mode: WanMode,
    pub priority: Vec<WanSource>,
    pub active_wan: WanActiveSource,
    pub active_iface: Option<String>,
    pub failover_active: bool,
    pub auto_join_saved_wifi: bool,
    pub sources: WanSources,
    pub wifi: WifiWanStatus,
    pub ethernet: EthernetWanStatus,
    pub captive_portal: CaptivePortalStatus,
    #[serde(default)]
    pub probe: WanProbeConfig,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WanProbeConfig {
    pub targets: Vec<String>,
    pub interval_s: u32,
    pub timeout_ms: u32,
    pub fail_threshold: u32,
    pub recover_threshold: u32,
    pub max_rtt_ms: u32,
    pub max_loss_pct: u8,
    pub quality_degrade_enabled: bool,
}

impl WanProbeConfig {
    pub const DEFAULT_TARGETS: [&'static str; 2] = ["1.1.1.1:443", "9.9.9.9:443"];
    pub const MAX_TARGETS: usize = 5;
    pub const MIN_INTERVAL_S: u32 = 5;
    pub const MAX_INTERVAL_S: u32 = 300;
    pub const DEFAULT_INTERVAL_S: u32 = 15;
    pub const MIN_TIMEOUT_MS: u32 = 500;
    pub const MAX_TIMEOUT_MS: u32 = 10_000;
    pub const DEFAULT_TIMEOUT_MS: u32 = 3_000;
    pub const MIN_THRESHOLD: u32 = 1;
    pub const MAX_THRESHOLD: u32 = 10;
    pub const DEFAULT_FAIL_THRESHOLD: u32 = 3;
    pub const DEFAULT_RECOVER_THRESHOLD: u32 = 2;
    pub const MIN_MAX_RTT_MS: u32 = 50;
    pub const MAX_MAX_RTT_MS: u32 = 5_000;
    pub const DEFAULT_MAX_RTT_MS: u32 = 300;
    pub const MIN_MAX_LOSS_PCT: u8 = 1;
    pub const MAX_MAX_LOSS_PCT: u8 = 100;
    pub const DEFAULT_MAX_LOSS_PCT: u8 = 15;

    pub fn validate(&self) -> crate::DomainResult<Self> {
        if self.targets.is_empty() || self.targets.len() > Self::MAX_TARGETS {
            return Err(crate::DomainError::bad_request(format!(
                "probe.targets must contain 1..={} IPv4 ip:port entries",
                Self::MAX_TARGETS
            )));
        }
        let mut normalized = Vec::with_capacity(self.targets.len());
        for raw in &self.targets {
            let trimmed = raw.trim();
            let addr: std::net::SocketAddrV4 = trimmed.parse().map_err(|_| {
                crate::DomainError::bad_request(format!(
                    "invalid IPv4 probe target '{trimmed}'; expected ip:port"
                ))
            })?;
            if addr.port() == 0 {
                return Err(crate::DomainError::bad_request(format!(
                    "probe target '{trimmed}' must specify a non-zero port"
                )));
            }
            normalized.push(addr.to_string());
        }
        check_range(
            "probe.interval_s",
            self.interval_s,
            Self::MIN_INTERVAL_S,
            Self::MAX_INTERVAL_S,
        )?;
        check_range(
            "probe.timeout_ms",
            self.timeout_ms,
            Self::MIN_TIMEOUT_MS,
            Self::MAX_TIMEOUT_MS,
        )?;
        check_range(
            "probe.fail_threshold",
            self.fail_threshold,
            Self::MIN_THRESHOLD,
            Self::MAX_THRESHOLD,
        )?;
        check_range(
            "probe.recover_threshold",
            self.recover_threshold,
            Self::MIN_THRESHOLD,
            Self::MAX_THRESHOLD,
        )?;
        check_range(
            "probe.max_rtt_ms",
            self.max_rtt_ms,
            Self::MIN_MAX_RTT_MS,
            Self::MAX_MAX_RTT_MS,
        )?;
        check_range(
            "probe.max_loss_pct",
            self.max_loss_pct,
            Self::MIN_MAX_LOSS_PCT,
            Self::MAX_MAX_LOSS_PCT,
        )?;
        Ok(Self {
            targets: normalized,
            ..*self
        })
    }
}

fn check_range<T: Copy + PartialOrd + std::fmt::Display>(
    field: &str,
    val: T,
    min: T,
    max: T,
) -> crate::DomainResult<()> {
    if !(min..=max).contains(&val) {
        return Err(crate::DomainError::bad_request(format!(
            "{field} must be {min}..={max}"
        )));
    }
    Ok(())
}

impl Default for WanProbeConfig {
    fn default() -> Self {
        Self {
            targets: Self::DEFAULT_TARGETS.iter().map(|s| (*s).into()).collect(),
            interval_s: Self::DEFAULT_INTERVAL_S,
            timeout_ms: Self::DEFAULT_TIMEOUT_MS,
            fail_threshold: Self::DEFAULT_FAIL_THRESHOLD,
            recover_threshold: Self::DEFAULT_RECOVER_THRESHOLD,
            max_rtt_ms: Self::DEFAULT_MAX_RTT_MS,
            max_loss_pct: Self::DEFAULT_MAX_LOSS_PCT,
            quality_degrade_enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WanPolicyUpdateRequest {
    pub mode: WanMode,
    pub priority: Vec<WanSource>,
    #[serde(default)]
    pub auto_join_saved_wifi: Option<bool>,
    #[serde(default)]
    pub probe: Option<WanProbeConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiScanNetwork {
    pub ssid: String,
    pub bssid_masked: String,
    pub band: WifiBand,
    pub freq_mhz: u32,
    pub rssi_dbm: i32,
    pub security: WifiSecurity,
    pub saved: bool,
    pub dbdc_preferred: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiWanScanResponse {
    pub radio_enabled: bool,
    pub scanned_at: Option<String>,
    pub stale: bool,
    pub networks: Vec<WifiScanNetwork>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiWanProfile {
    pub id: String,
    pub ssid: String,
    pub security: WifiSecurity,
    pub auto_join: bool,
    pub priority: u32,
    pub prefer_opposite_band: bool,
    pub psk_saved: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub auto_randomize_mac: bool,
    pub last_connected_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiWanProfilesResponse {
    pub profiles: Vec<WifiWanProfile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WifiWanConnectRequest {
    pub profile_id: Option<String>,
    pub ssid: Option<String>,
    pub security: Option<WifiSecurity>,
    pub passphrase: Option<String>,
    pub save_profile: Option<bool>,
    pub prefer_opposite_band: Option<bool>,
    pub bssid: Option<String>,
    #[serde(default)]
    pub hidden: Option<bool>,
    #[serde(default)]
    pub auto_randomize_mac: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EthernetRoleUpdateRequest {
    pub role: EthernetRole,
    #[serde(default)]
    pub quiet_ap: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptivePortalAssistRequest {
    pub enabled: bool,
    #[serde(default)]
    pub ttl_s: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseWanStateData {
    pub timestamp: String,
    pub active_wan: WanActiveSource,
    pub active_iface: Option<String>,
    pub mode: WanMode,
    pub failover_active: bool,
    pub ethernet_role: EthernetRole,
    pub captive_state: CaptivePortalPhase,
    pub assist_remaining_s: u32,
    pub wifi_radio_enabled: bool,
    pub wifi_wan_ssid: Option<String>,
    pub wifi_concurrency: WifiConcurrencyMode,
    pub quiet_ap: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WanConfig {
    pub mode: WanMode,
    pub priority: Vec<WanSource>,
    pub ethernet_role: EthernetRole,
    pub quiet_ap_on_rndis: bool,
    pub auto_rndis_tether: bool,
    pub captive_assist_ttl_s: u32,
    pub auto_join_saved_wifi: bool,
    #[serde(default)]
    pub probe: WanProbeConfig,
    #[serde(default)]
    pub ethernet_ip: EthernetIpConfig,
    #[serde(default)]
    pub wifi_mac_clone: Option<String>,
    #[serde(default)]
    pub eth_mac_clone: Option<String>,
}

impl Default for WanConfig {
    fn default() -> Self {
        Self {
            mode: WanMode::AutoFailover,
            priority: vec![WanSource::Cellular, WanSource::Ethernet, WanSource::Wifi],
            ethernet_role: EthernetRole::Wan,
            quiet_ap_on_rndis: true,
            auto_rndis_tether: true,
            captive_assist_ttl_s: 180,
            auto_join_saved_wifi: true,
            probe: WanProbeConfig::default(),
            ethernet_ip: EthernetIpConfig::default(),
            wifi_mac_clone: None,
            eth_mac_clone: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::{RouterStatus, SseEvent};

    fn fixture_dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/fixtures")
    }

    #[test]
    fn wan_contract_fixtures_deserialize_and_roundtrip() {
        let dir = fixture_dir();

        let wan_raw = fs::read_to_string(dir.join("wan.json")).unwrap();
        let wan: WanStatus = serde_json::from_str(&wan_raw).unwrap();
        assert_eq!(wan.active_wan, WanActiveSource::Wifi);
        assert!(wan.failover_active);
        let wan_enc: WanStatus =
            serde_json::from_value(serde_json::to_value(&wan).unwrap()).unwrap();
        assert_eq!(wan_enc, wan);

        let scan_raw = fs::read_to_string(dir.join("wan-wifi-scan.json")).unwrap();
        let scan: WifiWanScanResponse = serde_json::from_str(&scan_raw).unwrap();
        assert!(!scan.networks.is_empty());
        let scan_enc: WifiWanScanResponse =
            serde_json::from_value(serde_json::to_value(&scan).unwrap()).unwrap();
        assert_eq!(scan_enc, scan);

        let prof_raw = fs::read_to_string(dir.join("wan-wifi-profiles.json")).unwrap();
        assert!(!prof_raw.contains("passphrase"));
        assert!(!prof_raw.contains("\"psk\""));
        let prof: WifiWanProfilesResponse = serde_json::from_str(&prof_raw).unwrap();
        assert!(prof.profiles.iter().all(|p| p.psk_saved));
        let prof_enc: WifiWanProfilesResponse =
            serde_json::from_value(serde_json::to_value(&prof).unwrap()).unwrap();
        assert_eq!(prof_enc, prof);
    }

    #[test]
    fn router_status_wan_fields_are_optional_and_skipped_when_none() {
        let status_raw = fs::read_to_string(fixture_dir().join("status.json")).unwrap();
        let status: RouterStatus = serde_json::from_str(&status_raw).unwrap();
        assert!(status.active_wan.is_none());
        assert!(status.wan_failover_active.is_none());
        assert!(status.captive_portal_active.is_none());
        assert!(status.ethernet_role.is_none());
        assert!(status.wifi_wan_ssid.is_none());
        let encoded = serde_json::to_value(&status).unwrap();
        for key in [
            "active_wan",
            "wan_failover_active",
            "captive_portal_active",
            "ethernet_role",
            "wifi_wan_ssid",
        ] {
            assert!(
                encoded.get(key).is_none(),
                "expected {key} omitted when None"
            );
        }
    }

    #[test]
    fn sse_wan_state_fixture_frame_decodes_cleanly() {
        let sse_raw = fs::read_to_string(fixture_dir().join("sse/sms-otp-and-ota.txt")).unwrap();
        let mut saw_wan = false;
        let mut prev_event = None;
        for line in sse_raw.lines() {
            if let Some(ev) = line.strip_prefix("event: ") {
                prev_event = Some(ev.trim());
            } else if let Some(data) = line.strip_prefix("data: ") {
                if prev_event.take() == Some("WanState") {
                    let parsed: SseEvent = serde_json::from_str(data).unwrap();
                    assert_eq!(parsed.event_name(), "WanState");
                    saw_wan = true;
                }
            }
        }
        assert!(saw_wan, "expected WanState frame in sms-otp-and-ota.txt");
    }

    #[test]
    fn wan_active_source_converts_bidirectionally() {
        for src in [
            None,
            Some(WanSource::Ethernet),
            Some(WanSource::Wifi),
            Some(WanSource::Cellular),
        ] {
            let active = WanActiveSource::from(src);
            assert_eq!(active.as_option(), src);
        }
    }

    #[test]
    fn wan_probe_config_validates_bounds_and_defaults() {
        let def = WanProbeConfig::default();
        assert_eq!(def.validate().unwrap(), def);

        let trimmed = WanProbeConfig {
            targets: vec![" 8.8.8.8:443 ".into(), "1.0.0.1:53".into()],
            interval_s: 30,
            timeout_ms: 1500,
            fail_threshold: 1,
            recover_threshold: 10,
            ..WanProbeConfig::default()
        };
        let norm = trimmed.validate().unwrap();
        assert_eq!(norm.targets, vec!["8.8.8.8:443", "1.0.0.1:53"]);

        let bad_cases = [
            WanProbeConfig {
                targets: vec![],
                ..def.clone()
            },
            WanProbeConfig {
                targets: (1..=6).map(|i| format!("1.1.1.{i}:443")).collect(),
                ..def.clone()
            },
            WanProbeConfig {
                targets: vec!["1.1.1.1:0".into()],
                ..def.clone()
            },
            WanProbeConfig {
                targets: vec!["[2606:4700:4700::1111]:443".into()],
                ..def.clone()
            },
            WanProbeConfig {
                targets: vec!["example.com:443".into()],
                ..def.clone()
            },
            WanProbeConfig {
                targets: vec!["1.1.1.1".into()],
                ..def.clone()
            },
            WanProbeConfig {
                interval_s: 4,
                ..def.clone()
            },
            WanProbeConfig {
                interval_s: 301,
                ..def.clone()
            },
            WanProbeConfig {
                timeout_ms: 499,
                ..def.clone()
            },
            WanProbeConfig {
                timeout_ms: 10_001,
                ..def.clone()
            },
            WanProbeConfig {
                fail_threshold: 0,
                ..def.clone()
            },
            WanProbeConfig {
                fail_threshold: 11,
                ..def.clone()
            },
            WanProbeConfig {
                recover_threshold: 0,
                ..def.clone()
            },
            WanProbeConfig {
                recover_threshold: 11,
                ..def.clone()
            },
        ];
        for bad in bad_cases {
            assert!(
                bad.validate().is_err(),
                "expected validation error for {bad:?}"
            );
        }

        let legacy_json = r#"{"profiles":[{"id":"wp_1","ssid":"Old","security":"wpa2","auto_join":true,"priority":10,"prefer_opposite_band":true,"psk_saved":true,"last_connected_at":null}]}"#;
        let legacy: WifiWanProfilesResponse = serde_json::from_str(legacy_json).unwrap();
        assert!(!legacy.profiles[0].hidden);
    }

    #[test]
    fn ethernet_ip_and_mac_clone_default_on_legacy_json() {
        let legacy_cfg: WanConfig = serde_json::from_str(r#"{"mode":"auto_failover"}"#).unwrap();
        assert_eq!(legacy_cfg.ethernet_ip.mode, EthernetIpMode::Dhcp);
        assert!(legacy_cfg.quiet_ap_on_rndis);
        assert!(legacy_cfg.auto_rndis_tether);
        assert!(legacy_cfg.ethernet_ip.ipv4_cidr.is_none());
        assert!(legacy_cfg.ethernet_ip.dns_servers.is_empty());
        assert!(legacy_cfg.wifi_mac_clone.is_none());
        assert!(legacy_cfg.eth_mac_clone.is_none());

        let legacy_wifi: WifiWanStatus = serde_json::from_str(
            r#"{"radio_enabled":false,"connected_ssid":null,"band":null,"freq_mhz":null,"rssi_dbm":null,"link_speed_mbps":null,"score":null,"concurrency":"idle","ap_channel":null,"ap_drifted":false}"#,
        )
        .unwrap();
        assert!(legacy_wifi.mac_clone.is_none());

        let legacy_eth: EthernetWanStatus = serde_json::from_str(
            r#"{"usb_role":"none","role":"wan","carrier":false,"speed_mbps":null,"duplex":null,"rndis_up":false,"quiet_ap":false}"#,
        )
        .unwrap();
        assert_eq!(legacy_eth.ip_config, EthernetIpConfig::default());
        assert!(legacy_eth.mac_clone.is_none());

        let req: WanMacUpdateRequest =
            serde_json::from_str(r#"{"source":"ethernet","mac":"02:00:00:00:00:ab"}"#).unwrap();
        assert_eq!(req.source, WanMacSource::Ethernet);
        assert_eq!(req.mac.as_deref(), Some("02:00:00:00:00:ab"));

        let restore_req: WanMacUpdateRequest =
            serde_json::from_str(r#"{"source":"wifi"}"#).unwrap();
        assert_eq!(restore_req.source, WanMacSource::Wifi);
        assert!(restore_req.mac.is_none());
    }
}
