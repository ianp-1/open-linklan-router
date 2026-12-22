use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Result, SimError};

const BUNDLED_RILD: &str = include_str!("../fixtures/rild-atci.json");
const BUNDLED_SYSFS: &str = include_str!("../fixtures/sysfs-snapshot.json");
const BUNDLED_NETWORK: &str = include_str!("../fixtures/network-snapshot.json");
const BUNDLED_ANDROID: &str = include_str!("../fixtures/android-env.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fixtures {
    pub rild: RildFixture,
    pub sysfs: SysfsFixture,
    pub network: NetworkFixture,
    pub android: AndroidEnvFixture,
}

impl Fixtures {
    pub fn bundled() -> Result<Self> {
        Ok(Self {
            rild: serde_json::from_str(BUNDLED_RILD)?,
            sysfs: serde_json::from_str(BUNDLED_SYSFS)?,
            network: serde_json::from_str(BUNDLED_NETWORK)?,
            android: serde_json::from_str(BUNDLED_ANDROID)?,
        })
    }

    pub fn load_from_dir(dir: &Path) -> Result<Self> {
        let read_json = |name: &str| -> Result<String> {
            let path = dir.join(name);
            std::fs::read_to_string(&path)
                .map_err(|e| SimError::Fixture(format!("failed to read {}: {e}", path.display())))
        };
        Ok(Self {
            rild: serde_json::from_str(&read_json("rild-atci.json")?)?,
            sysfs: serde_json::from_str(&read_json("sysfs-snapshot.json")?)?,
            network: serde_json::from_str(&read_json("network-snapshot.json")?)?,
            android: serde_json::from_str(&read_json("android-env.json")?)?,
        })
    }

    pub fn load_optional_dir(dir: Option<&Path>) -> Result<Self> {
        match dir {
            Some(d) => Self::load_from_dir(d),
            None => Self::bundled(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RildFixture {
    pub framing: RildFraming,
    pub slot_0_empty: SlotCommands,
    pub slot_1_active_sanitized: SlotCommands,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RildFraming {
    pub active_slot_index: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlotCommands {
    pub commands: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SysfsFixture {
    pub power_supply_battery: SysfsEntryGroup,
    pub platform_charger: SysfsEntryGroup,
    pub platform_battery: SysfsFlatGroup,
    pub thermal_zones: Vec<ThermalZoneFixture>,
    pub net_statistics_interfaces: Vec<String>,
    pub net_statistics_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SysfsEntryGroup {
    pub entries: BTreeMap<String, SysfsEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SysfsEntry {
    pub sample: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SysfsFlatGroup {
    pub entries: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThermalZoneFixture {
    pub zone: u32,
    #[serde(rename = "type")]
    pub zone_type: String,
    pub temp_millic: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkFixture {
    pub kernel: KernelNetworkFixture,
    pub iptables_chains: IptablesChainsFixture,
    pub ip_rules_v4_and_v6_identical_priorities: Vec<String>,
    pub sanitized_routes: SanitizedRoutesFixture,
    pub softap_sanitized: SoftApFixture,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KernelNetworkFixture {
    pub ip6tables_nat_error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IptablesChainsFixture {
    pub filter_custom: Vec<String>,
    pub nat_highlights: Vec<String>,
    pub mangle_highlights: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SanitizedRoutesFixture {
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftApFixture {
    pub hostapd_cli_status_sample: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AndroidEnvFixture {
    pub key_packages: Vec<String>,
}
