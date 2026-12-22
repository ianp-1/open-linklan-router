use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::power::{ChargingState, PowerChargingStatus, PowerThermalsStatus};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub details: Option<String>,
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionAcceptedResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay_s: Option<u64>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToggleRequest {
    pub enabled: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

impl std::fmt::Debug for ChangePasswordRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChangePasswordRequest")
            .field("current_password", &"[REDACTED]")
            .field("new_password", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangePasswordResponse {
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateDeviceRequest {
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateDeviceResponse {
    pub device_name: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalQuality {
    Strong,
    Good,
    Fair,
    Weak,
}

impl SignalQuality {
    pub fn from_rsrp(rsrp: f64) -> Self {
        if !rsrp.is_finite() || rsrp >= 0.0 {
            Self::Weak
        } else if rsrp >= -85.0 {
            Self::Strong
        } else if rsrp >= -95.0 {
            Self::Good
        } else if rsrp >= -105.0 {
            Self::Fair
        } else {
            Self::Weak
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockLcdMode {
    AppsLcd,
    CnKteMifi,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthRuntimeState {
    Ok,
    Degraded,
    Restarting,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthStatus {
    pub status: HealthRuntimeState,
    pub rss_bytes: u64,
    pub fd_count: u64,
    pub uptime_s: u64,
    pub active_slot: String,
    pub version: String,
    pub build_seq: u64,
    pub trial_active: bool,
    pub trial_seconds_remaining: u64,
    pub rild_connected: bool,
    pub last_panic_summary: Option<String>,
    pub last_rollback_reason: Option<String>,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticsBundle {
    pub generated_at: String,
    pub router_model: String,
    pub firmware_version: String,
    pub active_slot: String,
    pub health: HealthStatus,
    pub last_panic_summary: Option<String>,
    pub last_rollback_reason: Option<String>,
    pub rild_error_counts: BTreeMap<String, u64>,
    pub iptables_diff: Vec<String>,
    pub ip_rules: Vec<String>,
    pub debloat_disabled_packages: Vec<String>,
    pub recent_logs: Vec<String>,
    pub redacted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NrMode {
    SaNsa,
    SaOnly,
    NsaOnly,
    LteOnly,
    LteUmts,
    UmtsOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouterStatus {
    pub device_name: String,
    pub version: String,
    pub active_slot: String,
    pub stock_lcd_mode: StockLcdMode,
    pub sim_slot: u8,
    pub carrier_name: String,
    pub network_mode: String,
    pub ca_summary: String,
    pub primary_band: String,
    pub rsrp: f64,
    pub sinr: f64,
    pub rsrq: f64,
    pub rssi: f64,
    pub signal_quality: SignalQuality,
    pub dl_mbps: f64,
    pub ul_mbps: f64,
    pub nr_mode: NrMode,
    pub airplane_mode: bool,
    pub mobile_data_enabled: bool,
    pub data_roaming_enabled: bool,
    pub lan_ip: String,
    pub usb_ip: String,
    pub wan_ip: Option<String>,
    pub tailscale_ip: Option<String>,
    pub tailscale_connected: bool,
    pub doh_enabled: bool,
    pub clients_count: u64,
    pub battery_pct: u8,
    pub charging_state: ChargingState,
    pub enable_sc: bool,
    pub sc_tuisoc: u8,
    pub uptime_s: u64,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_wan: Option<super::WanActiveSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wan_failover_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captive_portal_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ethernet_role: Option<super::EthernetRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wifi_wan_ssid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_vpn_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_plugin_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rf_score: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_bandwidth_mhz: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rf_auto_state: Option<super::RfAutoState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endc_deactivated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serving_pci: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serving_arfcn: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serving_rat: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lte_rsrp: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lte_sinr: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nr_rsrp: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nr_sinr: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router_watts: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_stage: Option<super::CooldownStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_profile: Option<super::PowerProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_port: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetrySample {
    pub timestamp: String,
    pub dl_mbps: f64,
    pub ul_mbps: f64,
    pub rsrp: f64,
    pub sinr: f64,
    pub signal_quality: SignalQuality,
    pub ca_summary: String,
    pub primary_band: String,
    pub event_marker: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryHistory {
    pub capacity: u32,
    pub samples: Vec<TelemetrySample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buckets: Option<Vec<super::tier3::TelemetryHistoryBucket>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebloatTarget {
    pub id: String,
    pub kind: String,
    pub tier: u8,
    pub title: String,
    pub pss_mb: f64,
    pub disabled: bool,
    pub reversible: bool,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebloatPreset {
    pub tier: u8,
    pub name: String,
    pub description: String,
    pub estimated_pss_mb: f64,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebloatStatus {
    pub tier1_enabled: bool,
    pub tier2_enabled: bool,
    pub reclaimed_pss_mb: f64,
    pub presets: Vec<DebloatPreset>,
    pub targets: Vec<DebloatTarget>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DebloatUpdateRequest {
    pub tier1_enabled: Option<bool>,
    pub tier2_enabled: Option<bool>,
    pub target_id: Option<String>,
    pub disabled: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtaChannel {
    Stable,
    Beta,
}

impl OtaChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtaTrialStatus {
    Idle,
    Running,
    Verified,
    RolledBack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtaProgressPhase {
    Checking,
    Downloading,
    Verifying,
    Restarting,
    VerifyingBoot,
    Complete,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtaProgress {
    pub phase: OtaProgressPhase,
    pub percent: u8,
    pub bytes_downloaded: u64,
    pub total_bytes: u64,
    #[serde(default)]
    pub target_version: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaManifest {
    pub schema: u32,
    pub channel: OtaChannel,
    pub version: String,
    pub build_seq: u64,
    pub min_compatible_version: String,
    pub min_boot_stub_version: u32,
    pub binary_sha256: String,
    pub binary_size: usize,
    pub download_url: String,
    pub key_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OtaCheckRequest {
    pub channel: Option<OtaChannel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaCheckResponse {
    pub update_available: bool,
    pub current_version: String,
    pub current_build_seq: u64,
    pub latest_manifest: Option<OtaManifest>,
    pub boot_stub_compatible: bool,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OtaApplyRequest {
    pub channel: Option<OtaChannel>,
    pub version: Option<String>,
    pub build_seq: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaStatus {
    pub active_slot: String,
    pub trial_slot: Option<String>,
    pub channel: OtaChannel,
    pub current_version: String,
    pub current_build_seq: u64,
    pub slot_a_version: String,
    pub slot_b_version: String,
    pub pending_version: Option<String>,
    pub trial_active: bool,
    pub trial_attempts: u32,
    pub trial_seconds_remaining: u64,
    pub trial_status: OtaTrialStatus,
    pub boot_stub_version: u32,
    pub min_boot_stub_version: u32,
    pub boot_stub_update_required: bool,
    pub last_rollback_reason: Option<String>,
    #[serde(default)]
    pub progress: Option<OtaProgress>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LcdSettings {
    pub otp_overlay_enabled: bool,
    pub stealth: bool,
    pub brightness: u8,
    pub screen_timeout_s: u16,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LcdSettingsUpdateRequest {
    pub otp_overlay_enabled: Option<bool>,
    pub stealth: Option<bool>,
    pub brightness: Option<u8>,
    pub screen_timeout_s: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapSnapshot {
    pub status: RouterStatus,
    pub history: TelemetryHistory,
    pub clients: super::ClientsResponse,
    pub charging: PowerChargingStatus,
    pub thermals: PowerThermalsStatus,
    pub ota: OtaStatus,
    pub lcd: LcdSettings,
    pub observability: super::ObservabilityStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugins: Option<Vec<super::plugins::PluginSummary>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tunnels: Option<Vec<super::net_plane::VpnStatus>>,
}

#[cfg(test)]
mod tests {
    use super::SignalQuality;

    #[test]
    fn from_rsrp_treats_no_service_zero_and_non_finite_as_weak() {
        for rsrp in [0.0, 1.0, f64::NAN, f64::NEG_INFINITY, f64::INFINITY, -120.0] {
            assert_eq!(SignalQuality::from_rsrp(rsrp), SignalQuality::Weak);
        }
        assert_eq!(SignalQuality::from_rsrp(-84.0), SignalQuality::Strong);
        assert_eq!(SignalQuality::from_rsrp(-90.0), SignalQuality::Good);
        assert_eq!(SignalQuality::from_rsrp(-100.0), SignalQuality::Fair);
    }
}
