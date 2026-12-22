use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TailscaleState {
    Stopped,
    NeedsLogin,
    Starting,
    Running,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailscalePeer {
    pub id: String,
    pub hostname: String,
    pub dns_name: Option<String>,
    pub tailscale_ip: String,
    pub os: Option<String>,
    pub online: bool,
    pub active: bool,
    pub is_exit_node: bool,
    pub exit_node_option: bool,
    pub relay: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TailscaleStatus {
    pub enabled: bool,
    pub running: bool,
    pub state: TailscaleState,
    pub tailnet_ip: Option<String>,
    pub magic_dns_name: Option<String>,
    pub exit_node_enabled: bool,
    pub exit_node_id: Option<String>,
    pub advertise_routes: Vec<String>,
    pub ipv6_leak_protection: bool,
    pub tether_offload_disabled: bool,
    pub peers_online: u32,
    pub auth_url: Option<String>,
    #[serde(default)]
    pub login_server: Option<String>,
    #[serde(default)]
    pub tailnet_name: Option<String>,
    #[serde(default)]
    pub peers: Vec<TailscalePeer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TailscaleUpdateRequest {
    pub enabled: bool,
    pub exit_node_enabled: bool,
    #[serde(default)]
    pub exit_node_id: Option<String>,
    pub advertise_routes: Vec<String>,
    #[serde(default = "crate::default_true")]
    pub ipv6_leak_protection: bool,
    #[serde(default)]
    pub login_server: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TailscaleLoginRequest {
    #[serde(default)]
    pub login_server: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TailscaleLoginResponse {
    pub auth_url: String,
    pub qr_supported: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DohProvider {
    Cloudflare,
    Quad9,
    Nextdns,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DohStatus {
    pub enabled: bool,
    pub listen_addr: String,
    pub provider: DohProvider,
    pub custom_url: Option<String>,
    pub nextdns_profile_id: Option<String>,
    pub bootstrap_ips: Vec<String>,
    pub queries_total: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub cache_size: usize,
    pub cache_capacity: usize,
    pub upstream_errors: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DohUpdateRequest {
    pub enabled: bool,
    pub provider: DohProvider,
    #[serde(default)]
    pub custom_url: Option<String>,
    #[serde(default)]
    pub nextdns_profile_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InterfaceTrafficCounter {
    pub interface: String,
    pub role: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_packets: u64,
    pub tx_packets: u64,
    pub rx_mbps: f64,
    pub tx_mbps: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellularQuota {
    pub daily_used_bytes: u64,
    pub daily_limit_bytes: Option<u64>,
    pub monthly_used_bytes: u64,
    pub monthly_limit_bytes: Option<u64>,
    pub billing_day: u8,
    pub reset_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enforce_cap: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap_enforced_active: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrafficQuotaUpdateRequest {
    pub daily_limit_bytes: Option<u64>,
    pub monthly_limit_bytes: Option<u64>,
    pub billing_day: Option<u8>,
    pub enforce_cap: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficResetScope {
    Daily,
    Monthly,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficResetRequest {
    pub scope: TrafficResetScope,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrafficSummary {
    pub updated_at: String,
    pub interfaces: Vec<InterfaceTrafficCounter>,
    pub cellular_quota: CellularQuota,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerConfig {
    pub nightly_reboot_enabled: bool,
    pub nightly_reboot_time: String,
    pub timezone: String,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<super::tier3::ScheduleRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerUpdateRequest {
    pub nightly_reboot_enabled: bool,
    pub nightly_reboot_time: String,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub rules: Option<Vec<super::tier3::ScheduleRule>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelemetryClientSource {
    Web,
    Ios,
    Lcd,
}

impl TelemetryClientSource {
    pub fn default_service_name(self) -> &'static str {
        match self {
            Self::Web => "linklan-web",
            Self::Ios => "linklan-ios",
            Self::Lcd => "linklan-lcd",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservabilityLogLevel {
    Error,
    Warn,
    Info,
    #[default]
    Debug,
}

impl ObservabilityLogLevel {
    pub fn rank(self) -> u8 {
        match self {
            Self::Error => 4,
            Self::Warn => 3,
            Self::Info => 2,
            Self::Debug => 1,
        }
    }

    pub fn severity_number(self) -> u8 {
        match self {
            Self::Error => 17,
            Self::Warn => 13,
            Self::Info => 9,
            Self::Debug => 5,
        }
    }

    pub fn severity_text(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
        }
    }

    pub fn from_level_str(level: &str) -> Self {
        match level.trim().to_ascii_uppercase().as_str() {
            "ERROR" | "FATAL" | "CRITICAL" => Self::Error,
            "WARN" | "WARNING" => Self::Warn,
            "DEBUG" | "TRACE" => Self::Debug,
            _ => Self::Info,
        }
    }

    pub fn allows(self, level: &str) -> bool {
        Self::from_level_str(level).rank() >= self.rank()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservabilityStatus {
    pub enabled: bool,
    pub endpoint: String,
    pub service_name: String,
    pub traces_enabled: bool,
    pub logs_enabled: bool,
    pub metrics_enabled: bool,
    pub log_level: ObservabilityLogLevel,
    pub metrics_interval_s: u32,
    pub headers_configured: bool,
    pub header_keys: Vec<String>,
    pub last_export_ok_at: Option<String>,
    pub last_error: Option<String>,
    pub exported_spans: u64,
    pub exported_logs: u64,
    pub exported_metrics: u64,
    pub dropped_items: u64,
    pub env_override: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservabilityUpdateRequest {
    pub enabled: bool,
    pub endpoint: String,
    pub service_name: Option<String>,
    pub traces_enabled: bool,
    pub logs_enabled: bool,
    pub metrics_enabled: bool,
    pub log_level: ObservabilityLogLevel,
    pub metrics_interval_s: u32,
    pub headers: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservabilityTestResponse {
    pub ok: bool,
    pub duration_ms: u64,
    pub trace_id: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientSpanEvent {
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub name: String,
    pub kind: Option<String>,
    pub start_unix_ns: u64,
    pub end_unix_ns: u64,
    pub status_code: Option<String>,
    pub status_message: Option<String>,
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientLogEvent {
    pub timestamp_unix_ns: u64,
    pub severity: ObservabilityLogLevel,
    pub body: String,
    pub trace_id: Option<String>,
    pub span_id: Option<String>,
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientTelemetryBatch {
    pub source: TelemetryClientSource,
    pub app_version: Option<String>,
    #[serde(default)]
    pub spans: Vec<ClientSpanEvent>,
    #[serde(default)]
    pub logs: Vec<ClientLogEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientTelemetryIngestResponse {
    pub enabled: bool,
    pub accepted_spans: u32,
    pub accepted_logs: u32,
    pub dropped: u32,
}
