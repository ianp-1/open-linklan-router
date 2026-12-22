use serde::{Deserialize, Serialize};

use crate::power::{DeskChargePreset, PowerProfile};
use crate::services::DohProvider;
use crate::tier3::RouterAlertConfig;
use crate::wan::{EthernetRole, WanMode, WanSource};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigProfileSnapshot {
    pub device_name: Option<String>,
    pub wan_mode: Option<WanMode>,
    pub wan_priority: Option<Vec<WanSource>>,
    pub ethernet_role: Option<EthernetRole>,
    pub quiet_ap_on_rndis: Option<bool>,
    pub auto_join_saved_wifi: Option<bool>,
    pub doh_enabled: Option<bool>,
    pub doh_provider: Option<DohProvider>,
    pub doh_custom_url: Option<String>,
    pub doh_nextdns_id: Option<String>,
    pub adblock_enabled: Option<bool>,
    pub tailscale_enabled: Option<bool>,
    pub tailscale_exit_node: Option<bool>,
    pub tailscale_ipv6_leak_protection: Option<bool>,
    pub vpn_kill_switch: Option<bool>,
    pub power_profile: Option<PowerProfile>,
    pub enable_sc: Option<bool>,
    pub sc_tuisoc: Option<u8>,
    pub sc_ibat_limit: Option<u32>,
    pub desk_preset: Option<DeskChargePreset>,
    pub lcd_otp_overlay: Option<bool>,
    pub lcd_stealth: Option<bool>,
    pub lcd_brightness: Option<u8>,
    pub lcd_screen_timeout_s: Option<u16>,
    pub nightly_reboot_enabled: Option<bool>,
    pub nightly_reboot_time: Option<String>,
    pub timezone: Option<String>,
    pub daily_quota_limit_bytes: Option<u64>,
    pub monthly_quota_limit_bytes: Option<u64>,
    pub billing_day: Option<u8>,
    pub debloat_tier1_enabled: Option<bool>,
    pub debloat_tier2_enabled: Option<bool>,
    pub alerts: Option<RouterAlertConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigProfile {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub snapshot: ConfigProfileSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigProfilesResponse {
    pub active_profile_id: Option<String>,
    pub last_restored_at: Option<String>,
    pub profiles: Vec<ConfigProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateConfigProfileRequest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<ConfigProfileSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigBackupDocument {
    pub schema_version: u32,
    pub exported_at: String,
    pub device_name: String,
    #[serde(default)]
    pub snapshot: ConfigProfileSnapshot,
    #[serde(default)]
    pub profiles: Vec<ConfigProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreConfigBackupRequest {
    pub backup: ConfigBackupDocument,
    #[serde(default = "crate::default_true")]
    pub restore_settings: bool,
    #[serde(default = "crate::default_true")]
    pub import_profiles: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreConfigProfileResponse {
    pub ok: bool,
    pub profile_id: Option<String>,
    pub applied_sections: Vec<String>,
    pub imported_profiles: usize,
    pub state: ConfigProfilesResponse,
}
