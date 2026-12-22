use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginsListResponse {
    pub plugins: Vec<super::plugins::PluginDetail>,
    pub total_rss_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginInstallRequest {
    pub manifest_toml: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLogsResponse {
    pub id: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginConfigUpdateRequest {
    pub values: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VpnListResponse {
    pub backends: Vec<super::net_plane::VpnStatus>,
    pub client_routes: Vec<super::net_plane::ClientRouteEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kill_switch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_policies: Option<Vec<super::dataplane::ClientVpnPolicyEntry>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireGuardConfigStatus {
    pub enabled: bool,
    pub auto_start: bool,
    pub endpoint: String,
    pub interface_address: String,
    pub peer_public_key: String,
    pub allowed_ips: Vec<String>,
    pub mtu: Option<u16>,
    pub persistent_keepalive: Option<u16>,
    pub private_key_configured: bool,
    pub preshared_key_configured: bool,
    pub status: super::net_plane::VpnStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kill_switch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct WireGuardUpdateRequest {
    pub endpoint: String,
    pub interface_address: String,
    pub peer_public_key: String,
    #[serde(default)]
    pub private_key: Option<String>,
    #[serde(default)]
    pub preshared_key: Option<String>,
    pub allowed_ips: Vec<String>,
    #[serde(default)]
    pub mtu: Option<u16>,
    #[serde(default)]
    pub persistent_keepalive: Option<u16>,
    pub enabled: bool,
    pub auto_start: bool,
    #[serde(default)]
    pub kill_switch: Option<bool>,
}

impl fmt::Debug for WireGuardUpdateRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireGuardUpdateRequest")
            .field("endpoint", &self.endpoint)
            .field("interface_address", &self.interface_address)
            .field("peer_public_key", &self.peer_public_key)
            .field(
                "private_key",
                &self.private_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "preshared_key",
                &self.preshared_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("allowed_ips", &self.allowed_ips)
            .field("mtu", &self.mtu)
            .field("persistent_keepalive", &self.persistent_keepalive)
            .field("enabled", &self.enabled)
            .field("auto_start", &self.auto_start)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientRouteRequest {
    pub ip: String,
    pub table: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandAuditEntry {
    pub timestamp: String,
    pub tool: String,
    pub args_redacted: Vec<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandAuditEntryDto {
    pub timestamp: String,
    pub tool: String,
    pub args_redacted: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
}

impl From<CommandAuditEntry> for CommandAuditEntryDto {
    fn from(entry: CommandAuditEntry) -> Self {
        Self {
            timestamp: entry.timestamp,
            tool: entry.tool,
            args_redacted: entry.args_redacted.join(" "),
            exit_code: entry.exit_code,
            duration_ms: entry.duration_ms,
        }
    }
}

impl From<&CommandAuditEntry> for CommandAuditEntryDto {
    fn from(entry: &CommandAuditEntry) -> Self {
        Self {
            timestamp: entry.timestamp.clone(),
            tool: entry.tool.clone(),
            args_redacted: entry.args_redacted.join(" "),
            exit_code: entry.exit_code,
            duration_ms: entry.duration_ms,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetDiagnosticsResponse {
    pub net_plane: super::net_plane::NetPlaneSnapshot,
    pub dns: super::net_plane::DnsCoordSnapshot,
    pub recent_commands: Vec<CommandAuditEntryDto>,
    pub plugins: Vec<super::plugins::PluginSummary>,
    pub timestamp: String,
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::net_plane::{DnsCoordSnapshot, DnsOwner, NetPlaneSnapshot, VpnStatus};
    use crate::plugins::{PluginCapability, PluginState, PluginSummary};
    use crate::{BootstrapSnapshot, RouterStatus};

    fn fixture_dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/fixtures")
    }

    #[test]
    fn additive_platform_fields_default_none_and_omit_when_serialized() {
        let dir = fixture_dir();
        let status: RouterStatus =
            serde_json::from_str(&fs::read_to_string(dir.join("status.json")).unwrap()).unwrap();
        assert!(status.active_vpn_count.is_none());
        assert!(status.active_plugin_count.is_none());
        let status_json = serde_json::to_value(&status).unwrap();
        for key in ["active_vpn_count", "active_plugin_count"] {
            assert!(status_json.get(key).is_none(), "expected {key} omitted");
        }

        let bootstrap: BootstrapSnapshot =
            serde_json::from_str(&fs::read_to_string(dir.join("bootstrap.json")).unwrap()).unwrap();
        assert!(bootstrap.capabilities.is_none());
        assert!(bootstrap.plugins.is_none());
        assert!(bootstrap.tunnels.is_none());
        let boot_json = serde_json::to_value(&bootstrap).unwrap();
        for key in ["capabilities", "plugins", "tunnels"] {
            assert!(boot_json.get(key).is_none(), "expected {key} omitted");
        }
    }

    #[test]
    fn command_audit_dto_and_wireguard_request_redact_cleanly() {
        let audit = CommandAuditEntry {
            timestamp: "2026-12-19T12:00:00Z".into(),
            tool: "wg".into(),
            args_redacted: vec!["set".into(), "wg0".into(), "private-key".into()],
            exit_code: Some(0),
            duration_ms: 42,
        };
        let dto = CommandAuditEntryDto::from(&audit);
        assert_eq!(dto.args_redacted, "set wg0 private-key");
        let owned = CommandAuditEntryDto::from(audit);
        assert_eq!(owned, dto);

        let req = WireGuardUpdateRequest {
            endpoint: "vpn.example.invalid:51820".into(),
            interface_address: "10.9.0.2/32".into(),
            peer_public_key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
            private_key: Some("secret-priv-key".into()),
            preshared_key: Some("secret-psk-key".into()),
            allowed_ips: vec!["0.0.0.0/0".into()],
            mtu: Some(1420),
            persistent_keepalive: Some(25),
            enabled: true,
            auto_start: false,
            kill_switch: None,
        };
        let dbg = format!("{req:?}");
        assert!(!dbg.contains("secret-priv-key"));
        assert!(!dbg.contains("secret-psk-key"));
        assert!(dbg.contains("[REDACTED]"));

        let decoded: WireGuardUpdateRequest =
            serde_json::from_value(serde_json::to_value(&req).unwrap()).unwrap();
        assert_eq!(decoded.endpoint, req.endpoint);
        assert_eq!(decoded.mtu, Some(1420));
    }

    #[test]
    fn platform_dto_roundtrip_smoke() {
        let vpn = VpnStatus {
            id: "wg-main".into(),
            kind: "wireguard".into(),
            running: true,
            connected: true,
            tunnel_iface: "wg0".into(),
            bypass_pref: 5241,
            bypass_fwmark: "0x40000".into(),
            endpoint: Some("198.51.100.1:51820".into()),
            last_error: None,
        };
        let plugin = PluginSummary {
            id: "demo".into(),
            name: "Demo".into(),
            version: "1.0.0".into(),
            capabilities: vec![PluginCapability::Background],
            state: PluginState::Running,
            ui_enabled: false,
            ui_port: None,
            autostart: false,
            over_rss_limit: false,
        };
        let diag = NetDiagnosticsResponse {
            net_plane: NetPlaneSnapshot {
                ipv4_wan_table: Some("rmnet_data0".into()),
                ipv6_wan_table: None,
                offload_disabled: false,
                offload_owners: vec![],
                v6_leak_owners: vec![],
                lan_interfaces: vec!["ap0".into()],
                registered_vpns: vec![],
                client_routes: vec![],
                chain_counters: vec![],
            },
            dns: DnsCoordSnapshot {
                desired_owner: DnsOwner::Stock,
                effective_owner: DnsOwner::Stock,
                captive_bypass: false,
                lan_interfaces: vec!["ap0".into()],
            },
            recent_commands: vec![],
            plugins: vec![plugin],
            timestamp: "2026-12-19T12:00:00Z".into(),
        };
        let encoded = serde_json::to_value(&diag).unwrap();
        let _: NetDiagnosticsResponse = serde_json::from_value(encoded).unwrap();

        let wg_status = WireGuardConfigStatus {
            enabled: true,
            auto_start: true,
            endpoint: "198.51.100.1:51820".into(),
            interface_address: "10.9.0.2/32".into(),
            peer_public_key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
            allowed_ips: vec!["0.0.0.0/0".into()],
            mtu: Some(1420),
            persistent_keepalive: Some(25),
            private_key_configured: true,
            preshared_key_configured: false,
            status: vpn.clone(),
            kill_switch: None,
            active_profile_id: None,
        };
        let _: WireGuardConfigStatus =
            serde_json::from_value(serde_json::to_value(&wg_status).unwrap()).unwrap();
        let _: VpnListResponse = serde_json::from_value(
            serde_json::to_value(&VpnListResponse {
                backends: vec![vpn],
                client_routes: vec![],
                kill_switch: None,
                client_policies: None,
            })
            .unwrap(),
        )
        .unwrap();
        let _: ClientRouteRequest = serde_json::from_value(
            serde_json::to_value(&ClientRouteRequest {
                ip: "192.168.43.10".into(),
                table: "wg0".into(),
            })
            .unwrap(),
        )
        .unwrap();
        let _: PluginInstallRequest = serde_json::from_value(
            serde_json::to_value(&PluginInstallRequest {
                manifest_toml: "id = \"demo\"".into(),
            })
            .unwrap(),
        )
        .unwrap();
        let _: PluginLogsResponse = serde_json::from_value(
            serde_json::to_value(&PluginLogsResponse {
                id: "demo".into(),
                lines: vec!["started".into()],
            })
            .unwrap(),
        )
        .unwrap();
        let _: PluginConfigUpdateRequest = serde_json::from_value(
            serde_json::to_value(PluginConfigUpdateRequest::default()).unwrap(),
        )
        .unwrap();
        let _: PluginsListResponse = serde_json::from_value(
            serde_json::to_value(&PluginsListResponse {
                plugins: vec![],
                total_rss_bytes: 0,
            })
            .unwrap(),
        )
        .unwrap();
    }
}
