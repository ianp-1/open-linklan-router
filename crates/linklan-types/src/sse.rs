use serde::{Deserialize, Serialize};

use super::clients::ConnectedClient;
use super::controls::SseControlsEventData;
use super::core::{OtaChannel, OtaProgress, OtaTrialStatus, SignalQuality};
use super::power::{ChargingState, ThermalZone};
use super::radio::EsimDownloadPhase;
use super::sms::SmsMessage;
use super::tier3::RouterAlertEvent;
use super::wan::SseWanStateData;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SseTelemetryData {
    pub timestamp: String,
    pub dl_mbps: f64,
    pub ul_mbps: f64,
    pub rsrp: f64,
    pub sinr: f64,
    pub rsrq: f64,
    pub rssi: f64,
    pub signal_quality: SignalQuality,
    pub ca_summary: String,
    pub primary_band: String,
    pub carrier_name: String,
    pub network_mode: String,
    pub event_marker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rf_score: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_bandwidth_mhz: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serving_pci: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serving_arfcn: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serving_rat: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lte_rsrp: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lte_sinr: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nr_rsrp: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nr_sinr: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SsePowerData {
    pub timestamp: String,
    pub battery_pct: u8,
    pub charging_state: ChargingState,
    pub charging_watts: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router_watts: Option<f64>,
    pub enable_sc: bool,
    pub sc_tuisoc: u8,
    pub charge_full_design_anomaly: bool,
    pub highest_temp_c: f64,
    pub thermals: Vec<ThermalZone>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SseClientsData {
    pub timestamp: String,
    pub total_count: usize,
    pub wifi_count: usize,
    pub usb_count: usize,
    pub clients: Vec<ConnectedClient>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SseEsimProgressData {
    pub timestamp: String,
    pub session_id: String,
    pub active: bool,
    pub phase: EsimDownloadPhase,
    pub step: u32,
    pub total_steps: u32,
    pub phase_label: String,
    pub iccid_masked: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SseSmsReceivedData {
    pub timestamp: String,
    pub otp_code: Option<String>,
    pub unread_count: u32,
    pub message: SmsMessage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SseOtaStateData {
    pub timestamp: String,
    pub active_slot: String,
    pub trial_slot: Option<String>,
    pub channel: OtaChannel,
    pub trial_active: bool,
    pub trial_attempts: u32,
    pub trial_seconds_remaining: u64,
    pub trial_status: OtaTrialStatus,
    pub pending_version: Option<String>,
    pub last_rollback_reason: Option<String>,
    #[serde(default)]
    pub progress: Option<OtaProgress>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SseLcdSettingsData {
    pub timestamp: String,
    pub otp_overlay_enabled: bool,
    pub stealth: bool,
    pub brightness: u8,
    pub screen_timeout_s: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SseRouterAlertData {
    pub timestamp: String,
    pub alert: RouterAlertEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum SseEvent {
    Telemetry(SseTelemetryData),
    Power(SsePowerData),
    Clients(SseClientsData),
    EsimProgress(SseEsimProgressData),
    SmsReceived(SseSmsReceivedData),
    OtaState(SseOtaStateData),
    LcdSettings(SseLcdSettingsData),
    WanState(SseWanStateData),
    ControlsEvent(SseControlsEventData),
    RouterAlert(SseRouterAlertData),
}

impl SseEvent {
    pub fn event_name(&self) -> &'static str {
        match self {
            Self::Telemetry(_) => "Telemetry",
            Self::Power(_) => "Power",
            Self::Clients(_) => "Clients",
            Self::EsimProgress(_) => "EsimProgress",
            Self::SmsReceived(_) => "SmsReceived",
            Self::OtaState(_) => "OtaState",
            Self::LcdSettings(_) => "LcdSettings",
            Self::WanState(_) => "WanState",
            Self::ControlsEvent(_) => "ControlsEvent",
            Self::RouterAlert(_) => "RouterAlert",
        }
    }
}
