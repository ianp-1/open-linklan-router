use std::fmt;

use serde::{Deserialize, Serialize};

use super::clients::SoftApBand;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BpfOffloadStatus {
    pub active_filters: Vec<String>,
    pub setting_disabled: bool,
    pub effectively_bypassed: bool,
    pub bypass_owners: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunerStatus {
    pub applied: bool,
    pub tcp_congestion: String,
    pub ipv6_tcpmss_clamped: bool,
    pub rps_ifaces: Vec<String>,
    pub irq_distributed: bool,
    pub tailscale_gomemlimit: String,
    pub tailscale_gogc: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_applied_at: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl Default for TunerStatus {
    fn default() -> Self {
        Self {
            applied: false,
            tcp_congestion: "cubic".to_string(),
            ipv6_tcpmss_clamped: false,
            rps_ifaces: Vec::new(),
            irq_distributed: false,
            tailscale_gomemlimit: "32MiB".to_string(),
            tailscale_gogc: 50,
            last_applied_at: None,
            warnings: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QosClientCap {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_mbps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_mbps: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QosConfig {
    pub enabled: bool,
    pub upload_mbps: u32,
    pub download_mbps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wan_iface: Option<String>,
    #[serde(default)]
    pub client_caps: Vec<QosClientCap>,
}

impl Default for QosConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            upload_mbps: 50,
            download_mbps: 200,
            wan_iface: None,
            client_caps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TtlConfig {
    pub enabled: bool,
    pub ipv4_ttl: u8,
    pub ipv6_hl: u8,
}

impl Default for TtlConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            ipv4_ttl: 65,
            ipv6_hl: 65,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataplaneStatus {
    pub tuner: TunerStatus,
    pub bpf_offload: BpfOffloadStatus,
    pub qos: QosConfig,
    pub ttl: TtlConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataplaneUpdateRequest {
    pub reapply_tuner: bool,
    pub qos: Option<QosConfig>,
    pub ttl: Option<TtlConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiAcsChannelScore {
    pub channel: u16,
    pub freq_mhz: u32,
    pub band: String,
    pub bss_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rssi_dbm: Option<i32>,
    pub score: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WifiAcsRequest {
    pub apply: bool,
    pub band: Option<SoftApBand>,
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiAcsResponse {
    pub suppressed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppression_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_channel: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_channel: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_freq_mhz: Option<u32>,
    pub switched: bool,
    pub scanned_at: String,
    pub candidates: Vec<WifiAcsChannelScore>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdblockStatus {
    pub enabled: bool,
    pub local_lan_dns: bool,
    pub blocklist_entries: usize,
    pub estimated_rss_bytes: usize,
    pub max_rss_bytes: usize,
    pub queries_blocked: u64,
    pub custom_deny: Vec<String>,
    pub custom_allow: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_updated_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdblockUpdateRequest {
    pub enabled: bool,
    pub local_lan_dns: Option<bool>,
    pub custom_deny: Option<Vec<String>>,
    pub custom_allow: Option<Vec<String>>,
    pub blocklist_domains: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireGuardProfileSummary {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub endpoint: String,
    pub interface_address: String,
    pub peer_public_key: String,
    pub allowed_ips: Vec<String>,
    #[serde(default)]
    pub dns: Vec<String>,
    pub mtu: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistent_keepalive: Option<u16>,
    pub private_key_configured: bool,
    pub preshared_key_configured: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireGuardProfilesResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile_id: Option<String>,
    pub kill_switch: bool,
    pub profiles: Vec<WireGuardProfileSummary>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct WireGuardProfileUpsertRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub endpoint: String,
    pub interface_address: String,
    pub peer_public_key: String,
    #[serde(default)]
    pub private_key: Option<String>,
    #[serde(default)]
    pub preshared_key: Option<String>,
    pub allowed_ips: Vec<String>,
    #[serde(default)]
    pub dns: Vec<String>,
    #[serde(default)]
    pub mtu: Option<u16>,
    #[serde(default)]
    pub persistent_keepalive: Option<u16>,
    #[serde(default)]
    pub activate: bool,
}

impl fmt::Debug for WireGuardProfileUpsertRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireGuardProfileUpsertRequest")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("endpoint", &self.endpoint)
            .field("interface_address", &self.interface_address)
            .field("peer_public_key", &self.peer_public_key)
            .field(
                "private_key",
                &self.private_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "preshared_key",
                &self.preshared_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("allowed_ips", &self.allowed_ips)
            .field("dns", &self.dns)
            .field("mtu", &self.mtu)
            .field("persistent_keepalive", &self.persistent_keepalive)
            .field("activate", &self.activate)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct WireGuardImportConfRequest {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    pub conf: String,
    #[serde(default)]
    pub activate: bool,
}

impl fmt::Debug for WireGuardImportConfRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireGuardImportConfRequest")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("conf", &"[REDACTED]")
            .field("activate", &self.activate)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VpnPolicyTarget {
    Default,
    Wireguard,
    Tailscale,
    Direct,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientVpnPolicyEntry {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip: Option<String>,
    pub policy: VpnPolicyTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pref: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientVpnPolicyRequest {
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub mac: Option<String>,
    #[serde(default)]
    pub ip: Option<String>,
    pub policy: VpnPolicyTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VpnKillSwitchRequest {
    pub enabled: bool,
}
