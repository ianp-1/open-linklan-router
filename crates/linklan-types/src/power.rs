use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChargingState {
    Charging,
    Capped,
    Discharging,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeskChargePreset {
    #[default]
    Off,
    #[serde(rename = "desk_50")]
    Desk50,
    #[serde(rename = "desk_60")]
    Desk60,
    #[serde(rename = "daily_80")]
    Daily80,
    Custom,
}

impl DeskChargePreset {
    pub fn default_soc(self) -> Option<u8> {
        match self {
            Self::Desk50 => Some(50),
            Self::Desk60 => Some(60),
            Self::Daily80 => Some(80),
            Self::Off | Self::Custom => None,
        }
    }

    pub fn from_settings(enable_sc: bool, sc_tuisoc: u8) -> Self {
        if !enable_sc {
            Self::Off
        } else {
            match sc_tuisoc {
                50 => Self::Desk50,
                60 => Self::Desk60,
                80 => Self::Daily80,
                _ => Self::Custom,
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerChargingStatus {
    pub enable_sc: bool,
    pub sc_tuisoc: u8,
    pub sc_ibat_limit: u32,
    pub battery_pct: u8,
    pub charging_state: ChargingState,
    pub voltage_mv: u32,
    pub current_ma: i32,
    pub charging_watts: f64,
    pub pdc_max_watts: f64,
    pub temp_c: f64,
    pub cycle_count: u32,
    pub health: String,
    pub charge_full_uah: u64,
    pub charge_full_design: u64,
    pub charge_full_design_anomaly: bool,
    pub design_ratio_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desk_preset: Option<DeskChargePreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_up_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_up_remaining_s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vbus_mv: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vsys_mv: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ibus_ma: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub router_watts: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underpowered_hub: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underpowered_hub_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pd_ready: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_cap_active: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PowerChargingUpdateRequest {
    pub enable_sc: Option<bool>,
    pub sc_tuisoc: Option<u8>,
    pub sc_ibat_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desk_preset: Option<DeskChargePreset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerTopUpRequest {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
}

/// Live MT6360 PMIC ADC telemetry from `/sys/bus/iio/devices/iio:device2/`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mt6360AdcTelemetry {
    pub available: bool,
    pub vbus_mv: u32,
    pub vsys_mv: u32,
    pub vbat_mv: u32,
    pub ibus_ma: i32,
    pub ibat_ma: i32,
    /// Total USB-C input draw in Watts (`VBUS * IBUS`).
    pub vbus_watts: f64,
    /// Battery charge (+) / discharge (-) power in Watts (`VBAT * IBAT`).
    pub battery_watts: f64,
    /// True total router power draw in Watts even when battery is full or capped.
    pub router_watts: f64,
    /// PMIC junction temperature (`in_temp8_input`) in Celsius.
    pub temp_jc_c: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsbPdPdoType {
    Fixed,
    Pps,
    Variable,
    Battery,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsbPdPdo {
    pub index: u8,
    pub pdo_type: UsbPdPdoType,
    pub min_mv: u32,
    pub max_mv: u32,
    pub max_ma: u32,
    pub max_watts: f64,
}

/// Live USB-C PD telemetry from `/sys/class/tcpc/type_c_port0/`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsbPdStatus {
    pub available: bool,
    pub pe_ready: bool,
    pub power_role: String,
    pub data_role: String,
    pub mode: String,
    /// Active charger input current limit (AICR) in mA, if bounded.
    pub aicr_ma: Option<u32>,
    pub remote_src_pdos: Vec<UsbPdPdo>,
    pub local_pdos: Vec<UsbPdPdo>,
    pub max_remote_src_ma: u32,
    pub max_remote_src_watts: f64,
    /// True when router is attached to an underpowered 500 mA USB hub/port.
    pub underpowered_hub: bool,
    pub underpowered_hub_reason: Option<String>,
}

impl Default for UsbPdStatus {
    fn default() -> Self {
        Self {
            available: false,
            pe_ready: false,
            power_role: "unknown".to_string(),
            data_role: "unknown".to_string(),
            mode: "unknown".to_string(),
            aicr_ma: None,
            remote_src_pdos: Vec::new(),
            local_pdos: Vec::new(),
            max_remote_src_ma: 0,
            max_remote_src_watts: 0.0,
            underpowered_hub: false,
            underpowered_hub_reason: None,
        }
    }
}

/// Sanitized USB device descriptor from `/sys/bus/usb/devices/*`.
/// Intentionally NEVER exposes hardware `serial` or subscriber PII.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbDeviceEntry {
    pub bus_path: String,
    pub vendor_id: String,
    pub product_id: String,
    pub product: Option<String>,
    pub manufacturer: Option<String>,
    pub speed_mbps: Option<String>,
    pub device_class: Option<String>,
    pub max_power_ma: Option<u32>,
    pub driver: Option<String>,
    pub drivers: Vec<String>,
    pub is_hub: bool,
    pub is_root_hub: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UsbInventoryStatus {
    pub devices: Vec<UsbDeviceEntry>,
    pub external_device_count: usize,
    pub hub_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PowerHardwareResponse {
    pub adc: Mt6360AdcTelemetry,
    pub usb_pd: UsbPdStatus,
    pub usb_inventory: UsbInventoryStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerProfile {
    #[default]
    Auto,
    Performance,
    Balanced,
    Eco,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CooldownStage {
    #[default]
    Normal = 0,
    Stage1 = 1,
    Stage2 = 2,
    Stage3 = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CpuFreqCaps {
    pub little_max_khz: Option<u32>,
    pub big_max_khz: Option<u32>,
}

impl CpuFreqCaps {
    pub const fn new(little_max_khz: Option<u32>, big_max_khz: Option<u32>) -> Self {
        Self {
            little_max_khz,
            big_max_khz,
        }
    }

    pub const fn unlimited() -> Self {
        Self::new(None, None)
    }

    pub fn intersect(self, other: Self) -> Self {
        Self::new(
            min_opt(self.little_max_khz, other.little_max_khz),
            min_opt(self.big_max_khz, other.big_max_khz),
        )
    }
}

fn min_opt(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CpuClusterTelemetry {
    pub cur_khz: Option<u32>,
    pub scaling_max_khz: Option<u32>,
    pub cpuinfo_max_khz: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThermalGovernorUpdateRequest {
    pub profile: PowerProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThermalGovernorResponse {
    pub configured_profile: PowerProfile,
    pub effective_profile: PowerProfile,
    pub stage: CooldownStage,
    pub charging_paused: bool,
    pub nr_scg_shed: bool,
    pub lcd_dimmed: bool,
    pub cpu_caps: CpuFreqCaps,
    pub cooldown_dwell_elapsed_s: u64,
    pub cooldown_dwell_required_s: u64,
    pub trigger_reason: Option<String>,
    pub clmutt: super::ModemThermalThrottle,
    pub ppm_thermal_cur_power_mw: Option<u32>,
    pub little_cluster: CpuClusterTelemetry,
    pub big_cluster: CpuClusterTelemetry,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedChannelState {
    pub name: String,
    pub sysfs_path: String,
    pub brightness: u32,
    pub max_brightness: u32,
    pub trigger: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerLedsStatus {
    pub stealth_mode: bool,
    pub leds: Vec<LedChannelState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThermalZoneKey {
    #[serde(rename = "mtktscpu")]
    MtktsCpu,
    #[serde(rename = "mtktsAP")]
    MtktsAp,
    #[serde(rename = "mtktsbtsnrpa")]
    MtktsBtsNrPa,
    #[serde(rename = "mtktsbtsmdpa")]
    MtktsBtsMdPa,
    #[serde(rename = "mtktswmt")]
    MtktsWmt,
    #[serde(rename = "mtktspmic")]
    MtktsPmic,
    #[serde(rename = "mtktscharger")]
    MtktsCharger,
    #[serde(rename = "mtktsbattery")]
    MtktsBattery,
}

impl ThermalZoneKey {
    pub fn from_raw(raw: &str) -> Option<Self> {
        match raw.trim() {
            "mtktscpu" => Some(Self::MtktsCpu),
            "mtktsAP" => Some(Self::MtktsAp),
            "mtktsbtsnrpa" => Some(Self::MtktsBtsNrPa),
            "mtktsbtsmdpa" => Some(Self::MtktsBtsMdPa),
            "mtktswmt" => Some(Self::MtktsWmt),
            "mtktspmic" => Some(Self::MtktsPmic),
            "mtktscharger" => Some(Self::MtktsCharger),
            "mtktsbattery" | "battery" => Some(Self::MtktsBattery),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MtktsCpu => "CPU",
            Self::MtktsAp => "AP SoC",
            Self::MtktsBtsNrPa => "5G NR PA",
            Self::MtktsBtsMdPa => "Modem PA",
            Self::MtktsWmt => "Wi-Fi / BT",
            Self::MtktsPmic => "PMIC",
            Self::MtktsCharger => "Charger IC",
            Self::MtktsBattery => "Battery",
        }
    }

    pub const ALL: [Self; 8] = [
        Self::MtktsBtsNrPa,
        Self::MtktsCpu,
        Self::MtktsBtsMdPa,
        Self::MtktsWmt,
        Self::MtktsAp,
        Self::MtktsPmic,
        Self::MtktsCharger,
        Self::MtktsBattery,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalSeverity {
    Normal,
    Elevated,
    Hot,
}

pub const THERMAL_ELEVATED_C: f64 = 65.0;
pub const THERMAL_HOT_C: f64 = 80.0;

impl ThermalSeverity {
    pub fn from_temp_c(temp_c: f64) -> Self {
        if temp_c >= THERMAL_HOT_C {
            Self::Hot
        } else if temp_c >= THERMAL_ELEVATED_C {
            Self::Elevated
        } else {
            Self::Normal
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThermalThresholds {
    pub elevated_c: f64,
    pub hot_c: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThermalZone {
    pub zone_id: u32,
    pub key: ThermalZoneKey,
    pub label: String,
    pub temp_c: f64,
    pub elevated_c: f64,
    pub hot_c: f64,
    pub severity: ThermalSeverity,
    pub highlight: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerThermalsStatus {
    pub thresholds: ThermalThresholds,
    pub highest_temp_c: f64,
    pub overall_severity: ThermalSeverity,
    pub zones: Vec<ThermalZone>,
}
