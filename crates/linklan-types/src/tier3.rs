use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// 1. Autonomous Multi-SIM / Multi-eSIM Intelligence
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EsimProfileMetadata {
    pub profile_key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carrier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country_mcc: Option<String>,
    #[serde(default)]
    pub roaming_allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_quota_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_day: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default = "default_profile_priority")]
    pub priority: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_apn: Option<String>,
    #[serde(default = "default_esim_slot")]
    pub slot: u8,
    #[serde(default)]
    pub used_mb: u64,
    pub updated_at: String,
}

fn default_profile_priority() -> u32 {
    100
}

fn default_esim_slot() -> u8 {
    1
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EsimProfileMetadataUpdateRequest {
    pub label: String,
    pub carrier: Option<String>,
    pub country_mcc: Option<String>,
    pub roaming_allowed: Option<bool>,
    pub monthly_quota_mb: Option<u64>,
    pub billing_day: Option<u8>,
    pub expires_at: Option<String>,
    pub priority: Option<u32>,
    pub bound_apn: Option<String>,
    pub slot: Option<u8>,
    pub used_mb: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EsimMetadataListResponse {
    pub profiles: Vec<EsimProfileMetadata>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoSimPolicyConfig {
    pub enabled: bool,
    pub failover_on_dead_wan: bool,
    pub failover_on_quota_pct: Option<u8>,
    pub failover_on_poor_rf: bool,
    pub poor_rf_rsrp_dbm: f64,
    pub poor_rf_sinr_db: f64,
    pub poor_rf_dwell_s: u64,
    pub country_mcc_auto_switch: bool,
    pub country_mcc_dwell_s: u64,
    pub roaming_guard_enabled: bool,
    pub dwell_s: u64,
    pub max_switches_per_hour: u8,
}

impl Default for AutoSimPolicyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            failover_on_dead_wan: true,
            failover_on_quota_pct: Some(95),
            failover_on_poor_rf: false,
            poor_rf_rsrp_dbm: -118.0,
            poor_rf_sinr_db: -3.0,
            poor_rf_dwell_s: 300,
            country_mcc_auto_switch: false,
            country_mcc_dwell_s: 600,
            roaming_guard_enabled: true,
            dwell_s: 1800,
            max_switches_per_hour: 2,
        }
    }
}

impl AutoSimPolicyConfig {
    pub fn sanitized(mut self) -> Self {
        self.failover_on_quota_pct = self.failover_on_quota_pct.map(|p| p.clamp(50, 100));
        self.poor_rf_rsrp_dbm = if self.poor_rf_rsrp_dbm.is_finite() {
            self.poor_rf_rsrp_dbm.clamp(-135.0, -95.0)
        } else {
            -118.0
        };
        self.poor_rf_sinr_db = if self.poor_rf_sinr_db.is_finite() {
            self.poor_rf_sinr_db.clamp(-15.0, 5.0)
        } else {
            -3.0
        };
        self.poor_rf_dwell_s = self.poor_rf_dwell_s.clamp(60, 3600);
        self.country_mcc_dwell_s = self.country_mcc_dwell_s.clamp(600, 1800);
        self.dwell_s = self.dwell_s.clamp(300, 7200);
        self.max_switches_per_hour = self.max_switches_per_hour.clamp(1, 2);
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoSimPolicyStatus {
    pub active_slot: u8,
    pub active_profile_key: Option<String>,
    pub serving_mcc: Option<String>,
    pub switches_last_hour: u8,
    pub dwell_remaining_s: u64,
    pub last_switch_at: Option<String>,
    pub last_switch_reason: Option<String>,
    pub paused_by_esim_lock: bool,
    pub self_heal_exhausted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoSimPolicyResponse {
    pub config: AutoSimPolicyConfig,
    pub status: AutoSimPolicyStatus,
}

// ---------------------------------------------------------------------------
// 2. Multi-Rule Scheduler + Smart Wi-Fi Repeater
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleRuleAction {
    Reboot,
    ModemReset,
    ToggleAp,
    ToggleVpn,
    DeskCap,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRule {
    pub id: String,
    pub name: String,
    #[serde(default = "crate::default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub days_of_week: Vec<u8>,
    pub hour: u8,
    pub minute: u8,
    pub action: ScheduleRuleAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_state: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desk_cap_soc: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiCloneClientMacRequest {
    pub client_id: String,
}

// ---------------------------------------------------------------------------
// 3. Unified Router Alert Bus
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouterAlertKind {
    WanFailover,
    SimAutoSwitch,
    QuotaWarn,
    QuotaCap,
    ThermalThrottle,
    LowBattery,
    CaptivePortal,
    UnknownClient,
}

impl RouterAlertKind {
    pub const ALL: [Self; 8] = [
        Self::WanFailover,
        Self::SimAutoSwitch,
        Self::QuotaWarn,
        Self::QuotaCap,
        Self::ThermalThrottle,
        Self::LowBattery,
        Self::CaptivePortal,
        Self::UnknownClient,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::WanFailover => "wan_failover",
            Self::SimAutoSwitch => "sim_auto_switch",
            Self::QuotaWarn => "quota_warn",
            Self::QuotaCap => "quota_cap",
            Self::ThermalThrottle => "thermal_throttle",
            Self::LowBattery => "low_battery",
            Self::CaptivePortal => "captive_portal",
            Self::UnknownClient => "unknown_client",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RouterAlertConfig {
    pub enabled: bool,
    pub cooldown_s: u64,
    pub low_battery_pct: u8,
    pub quota_warn_pct: u8,
    pub enabled_events: Vec<RouterAlertKind>,
    pub sinks: Vec<String>,
}

impl Default for RouterAlertConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cooldown_s: 300,
            low_battery_pct: 15,
            quota_warn_pct: 80,
            enabled_events: RouterAlertKind::ALL.to_vec(),
            sinks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterAlertEvent {
    pub id: String,
    pub kind: RouterAlertKind,
    pub severity: String,
    pub title: String,
    pub message: String,
    pub timestamp: String,
    pub dispatched_sinks: Vec<String>,
    pub queued_retries: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterAlertsResponse {
    pub config: RouterAlertConfig,
    pub recent_alerts: Vec<RouterAlertEvent>,
    pub retry_queue_depth: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RouterAlertTestRequest {
    pub kind: Option<RouterAlertKind>,
    pub sink: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterAlertTestResponse {
    pub ok: bool,
    pub kind: RouterAlertKind,
    pub dispatched_sinks: Vec<String>,
    pub message: String,
}

// ---------------------------------------------------------------------------
// 4. 24h / 7d Telemetry History & On-Demand Speedtest / Bufferbloat
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetryHistoryBucket {
    pub timestamp: String,
    pub bucket_seconds: u32,
    pub sample_count: u32,
    pub rsrp: f64,
    pub sinr: f64,
    pub rf_score: u8,
    pub ca_bandwidth_mhz: f64,
    pub rtt_ms: Option<f64>,
    pub loss_pct: Option<f64>,
    pub dl_mbps: f64,
    pub ul_mbps: f64,
    pub event_marker: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BufferbloatGrade {
    #[serde(rename = "A+")]
    APlus,
    #[serde(rename = "A")]
    A,
    #[serde(rename = "B")]
    B,
    #[serde(rename = "C")]
    C,
    #[serde(rename = "D")]
    D,
    #[serde(rename = "F")]
    F,
}

impl BufferbloatGrade {
    pub fn from_bloat_ms(bloat_ms: f64) -> Self {
        if !bloat_ms.is_finite() || bloat_ms >= 400.0 {
            Self::F
        } else if bloat_ms < 5.0 {
            Self::APlus
        } else if bloat_ms < 30.0 {
            Self::A
        } else if bloat_ms < 60.0 {
            Self::B
        } else if bloat_ms < 200.0 {
            Self::C
        } else {
            Self::D
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeedtestRequest {
    pub target_url: Option<String>,
    pub duration_s: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedtestResponse {
    pub ok: bool,
    pub target: String,
    pub dl_mbps: f64,
    pub ul_mbps: f64,
    pub idle_rtt_ms: f64,
    pub loaded_rtt_ms: f64,
    pub bloat_ms: f64,
    pub grade: BufferbloatGrade,
    pub bytes_downloaded: u64,
    pub bytes_uploaded: u64,
    pub duration_ms: u64,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
