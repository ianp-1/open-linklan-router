use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginCapability {
    UiProxy,
    Dns,
    Tun,
    Vpn,
    Background,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginState {
    #[default]
    Stopped,
    Starting,
    Running,
    Stopping,
    Backoff,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginConfigFieldType {
    String,
    Secret,
    Integer,
    Boolean,
    Select,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginConfigField {
    pub key: String,
    pub label: String,
    pub field_type: PluginConfigFieldType,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    pub binary: String,
    pub sha256: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<PluginCapability>,
    #[serde(default)]
    pub ui_port: Option<u16>,
    #[serde(default)]
    pub dns_port: Option<u16>,
    #[serde(default)]
    pub max_rss_mb: Option<u32>,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub config_fields: Vec<PluginConfigField>,
}

impl PluginManifest {
    pub fn has_capability(&self, cap: PluginCapability) -> bool {
        self.capabilities.contains(&cap)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRuntimeStatus {
    pub id: String,
    pub state: PluginState,
    pub pid: Option<u32>,
    pub rss_bytes: Option<u64>,
    pub max_rss_mb: Option<u32>,
    pub over_rss_limit: bool,
    pub restart_count: u32,
    pub backoff_secs: Option<u64>,
    pub last_exit_code: Option<i32>,
    pub last_error: Option<String>,
    pub started_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub capabilities: Vec<PluginCapability>,
    pub state: PluginState,
    pub ui_enabled: bool,
    pub ui_port: Option<u16>,
    pub autostart: bool,
    pub over_rss_limit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginDetail {
    pub manifest: PluginManifest,
    pub status: PluginRuntimeStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginConfigEntry {
    pub key: String,
    pub label: String,
    pub field_type: PluginConfigFieldType,
    pub required: bool,
    pub description: String,
    pub options: Vec<String>,
    pub value: Option<serde_json::Value>,
    pub is_set: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginConfigView {
    pub plugin_id: String,
    pub entries: Vec<PluginConfigEntry>,
    pub values: BTreeMap<String, serde_json::Value>,
    pub secret_present: BTreeMap<String, bool>,
}
