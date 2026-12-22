use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeighborCell {
    pub rat: String,
    pub band: Option<String>,
    pub pci: u32,
    pub arfcn: u32,
    pub rsrp: f64,
    pub rsrq: f64,
    pub sinr: f64,
    pub serving: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LteAnchorMetrics {
    pub rsrp: f64,
    pub rsrq: f64,
    pub sinr: f64,
    pub rssi: f64,
    pub band: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NrLegMetrics {
    pub rsrp: f64,
    pub rsrq: f64,
    pub sinr: f64,
    pub rssi: f64,
    pub band: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModemThermalThrottle {
    pub tx_backoff_lte_db: u8,
    pub tx_backoff_nr_db: u8,
    pub ca_throttled: bool,
    pub scg_off: bool,
    pub cooler_level_lte: u8,
    pub cooler_level_nr: u8,
    pub pa_throttled: bool,
}

impl ModemThermalThrottle {
    pub fn is_throttled(&self) -> bool {
        self.tx_backoff_lte_db > 0
            || self.tx_backoff_nr_db > 0
            || self.ca_throttled
            || self.scg_off
            || self.cooler_level_lte > 0
            || self.cooler_level_nr > 0
            || self.pa_throttled
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RfDiagnosticsResponse {
    pub timestamp: String,
    pub network_mode: String,
    pub primary_band: String,
    pub ca_summary: String,
    pub serving_pci: Option<u32>,
    pub serving_arfcn: Option<u32>,
    pub lte_anchor: Option<LteAnchorMetrics>,
    pub nr_leg: Option<NrLegMetrics>,
    pub ca_bandwidth_mhz: f64,
    pub ca_active: bool,
    pub ca_carriers_mhz: Vec<f64>,
    pub ca_switch_enabled: Option<bool>,
    pub lce_kbps: Option<u32>,
    pub nr_restricted: bool,
    pub endc_deactivated: bool,
    pub rf_score: u8,
    pub rtt_ms: Option<u32>,
    pub thermal_throttle: ModemThermalThrottle,
    pub cells: Vec<NeighborCell>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RfPreset {
    #[default]
    Auto,
    #[serde(rename = "5g_midband")]
    FiveGMidband,
    LongRange,
    CoolLte,
}

impl RfPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::FiveGMidband => "5g_midband",
            Self::LongRange => "long_range",
            Self::CoolLte => "cool_lte",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RfMobilityState {
    #[default]
    Stationary,
    Mobile,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RfAutoState {
    Disabled,
    #[default]
    Monitoring,
    Healing,
    Sweeping,
    RollbackPending,
    PausedMobile,
    PausedEsim,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RfAutoEvent {
    pub timestamp: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RfAutoConfig {
    pub enabled: bool,
    pub mode: RfPreset,
    pub auto_band_sweep: bool,
    pub auto_self_heal: bool,
    pub auto_ca_verify: bool,
    pub rf_map_enabled: bool,
    pub dead_man_rollback_s: u64,
    pub idle_threshold_kbps: u64,
}

impl Default for RfAutoConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: RfPreset::Auto,
            auto_band_sweep: true,
            auto_self_heal: true,
            auto_ca_verify: true,
            rf_map_enabled: true,
            dead_man_rollback_s: 90,
            idle_threshold_kbps: 100,
        }
    }
}

impl RfAutoConfig {
    pub const MIN_ROLLBACK_S: u64 = 30;
    pub const MAX_ROLLBACK_S: u64 = 300;
    pub const MIN_IDLE_KBPS: u64 = 10;
    pub const MAX_IDLE_KBPS: u64 = 5_000;

    pub fn sanitized(mut self) -> Self {
        self.dead_man_rollback_s = self
            .dead_man_rollback_s
            .clamp(Self::MIN_ROLLBACK_S, Self::MAX_ROLLBACK_S);
        self.idle_threshold_kbps = self
            .idle_threshold_kbps
            .clamp(Self::MIN_IDLE_KBPS, Self::MAX_IDLE_KBPS);
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RfAutoStatus {
    pub state: RfAutoState,
    pub arbitrator_owner: Option<String>,
    pub active_preset: RfPreset,
    pub rollback_armed: bool,
    pub rollback_deadline_s: Option<u64>,
    pub last_action: Option<String>,
    pub self_heal_stage: u8,
    pub cfun_resets_1h: u8,
    pub mobility_state: RfMobilityState,
    pub rf_map_entries: usize,
    pub current_tower_hash_prefix: Option<String>,
    pub signal_finder_active: bool,
    pub signal_finder_expires_s: Option<u64>,
    pub recent_events: Vec<RfAutoEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RfAutoResponse {
    pub config: RfAutoConfig,
    pub status: RfAutoStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RfPresetRequest {
    pub preset: RfPreset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RfSweepResponse {
    pub ok: bool,
    pub message: String,
    pub status: RfAutoStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignalFinderRequest {
    pub enabled: bool,
    #[serde(default)]
    pub duration_s: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignalFinderResponse {
    pub active: bool,
    pub expires_s: u64,
    pub cadence_hz: u8,
}
