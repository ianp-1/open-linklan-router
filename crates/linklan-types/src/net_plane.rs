use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VpnStatus {
    pub id: String,
    pub kind: String,
    pub running: bool,
    pub connected: bool,
    pub tunnel_iface: String,
    pub bypass_pref: u16,
    pub bypass_fwmark: String,
    pub endpoint: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BypassOwnerInfo {
    pub owner: String,
    pub pref: u16,
    pub fwmark: String,
    pub tunnel_iface: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientRouteEntry {
    pub ip: String,
    pub table: String,
    pub pref: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetPlaneSnapshot {
    pub ipv4_wan_table: Option<String>,
    pub ipv6_wan_table: Option<String>,
    pub offload_disabled: bool,
    pub offload_owners: Vec<String>,
    pub v6_leak_owners: Vec<String>,
    pub lan_interfaces: Vec<String>,
    pub registered_vpns: Vec<BypassOwnerInfo>,
    pub client_routes: Vec<ClientRouteEntry>,
    pub chain_counters: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DnsOwner {
    Stock,
    Doh { port: u16 },
    VpnDns { backend: String, port: u16 },
    Plugin { id: String, port: u16 },
}

impl DnsOwner {
    pub fn redirect_port(&self) -> Option<u16> {
        match self {
            Self::Stock => None,
            Self::Doh { port } | Self::VpnDns { port, .. } | Self::Plugin { port, .. } => {
                Some(*port)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsCoordSnapshot {
    pub desired_owner: DnsOwner,
    pub effective_owner: DnsOwner,
    pub captive_bypass: bool,
    pub lan_interfaces: Vec<String>,
}
