use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientConnection {
    #[serde(rename = "usb-rndis")]
    UsbRndis,
    #[serde(rename = "wifi-5g")]
    Wifi5g,
    #[serde(rename = "wifi-2g4")]
    Wifi2g4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientCategory {
    Laptop,
    Phone,
    Tablet,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectedClient {
    pub id: String,
    pub name: String,
    pub category: ClientCategory,
    pub connection: ClientConnection,
    pub interface: String,
    pub ip: String,
    pub mac_masked: String,
    pub channel: Option<String>,
    pub signal_dbm: Option<f64>,
    pub rx_mbps: Option<f64>,
    pub tx_mbps: Option<f64>,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub connected_s: u64,
    pub blocked: bool,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub vendor: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub mac_randomized: Option<bool>,
    #[serde(default)]
    pub custom_name: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_mbps: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateClientRequest {
    pub name: Option<String>,
    pub category: Option<ClientCategory>,
    pub icon: Option<String>,
    pub reset: bool,
    pub rate_limit_mbps: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientsResponse {
    pub total_count: usize,
    pub blocked_count: usize,
    pub clients: Vec<ConnectedClient>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockClientRequest {
    pub blocked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SoftApBand {
    #[serde(rename = "5ghz")]
    FiveGhz,
    #[serde(rename = "2.4ghz")]
    TwoFourGhz,
    #[serde(rename = "dual")]
    Dual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoftApSecurityType {
    Open,
    Wpa2,
    Wpa3,
    Wpa2Wpa3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoftApTxPower {
    Low,
    Normal,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SoftApChannelWidth {
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "20mhz")]
    Mhz20,
    #[serde(rename = "40mhz")]
    Mhz40,
    #[serde(rename = "80mhz")]
    Mhz80,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SoftApHwMode {
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "11n")]
    Mode11n,
    #[serde(rename = "11ac")]
    Mode11ac,
    #[serde(rename = "11ax")]
    Mode11ax,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftApConfig {
    pub enabled: bool,
    pub ssid: String,
    pub passphrase: String,
    pub passphrase_masked: String,
    pub band: SoftApBand,
    pub channel: u16,
    pub hidden: bool,
    pub max_clients: u8,
    pub security_type: SoftApSecurityType,
    pub ap_isolate: bool,
    pub auto_shutdown_minutes: u16,
    pub tx_power: SoftApTxPower,
    pub tx_power_supported: bool,
    pub tx_power_dbm: Option<i32>,
    pub channel_width: SoftApChannelWidth,
    pub hw_mode: SoftApHwMode,
    pub country_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_80mhz: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_country: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftApUpdateRequest {
    #[serde(default)]
    pub enabled: Option<bool>,
    pub ssid: String,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default)]
    pub security_type: Option<SoftApSecurityType>,
    pub band: SoftApBand,
    pub channel: u16,
    pub hidden: bool,
    pub max_clients: u8,
    #[serde(default)]
    pub ap_isolate: Option<bool>,
    #[serde(default)]
    pub auto_shutdown_minutes: Option<u16>,
    #[serde(default)]
    pub tx_power: Option<SoftApTxPower>,
    #[serde(default)]
    pub channel_width: Option<SoftApChannelWidth>,
    #[serde(default)]
    pub hw_mode: Option<SoftApHwMode>,
    #[serde(default)]
    pub country_code: Option<String>,
    #[serde(default)]
    pub bandwidth_80mhz: Option<bool>,
    #[serde(default)]
    pub auto_country: Option<bool>,
}
