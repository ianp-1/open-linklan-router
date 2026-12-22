use clap::Subcommand;
use linklan_types::{
    CaptivePortalAssistRequest, EthernetIpConfig, EthernetIpMode, EthernetRole,
    EthernetRoleUpdateRequest, WanMacSource, WanMacUpdateRequest, WanMode, WanPolicyUpdateRequest,
    WanSource, WanStatus, WifiSecurity, WifiWanConnectRequest, WifiWanProfilesResponse,
    WifiWanScanResponse,
};
use reqwest::Method;

use super::{cli_enum, OnOff};
use crate::client::Client;
use crate::error::{CliError, CliResult};
use crate::output::{render_kv_card, render_table, OutputConfig};

cli_enum! {
    pub enum CliWanMode => WanMode {
        AutoFailover,
        CellularOnly,
        WifiOnly,
        EthernetOnly,
    }
}

cli_enum! {
    pub enum CliWanSource => WanSource {
        Ethernet,
        Wifi,
        Cellular,
    }
}

cli_enum! {
    pub enum CliEthRole => EthernetRole {
        Wan,
        LanTether,
    }
}

#[derive(Debug, Subcommand)]
pub enum WanCommand {
    /// Show Multi-WAN active uplink, sources, Wi-Fi STA, Ethernet, and captive portal status
    Status,
    /// Update Multi-WAN mode and priority order
    Policy {
        #[arg(long)]
        mode: CliWanMode,
        #[arg(long, value_delimiter = ',')]
        priority: Vec<CliWanSource>,
        #[arg(long)]
        auto_join_saved_wifi: Option<bool>,
    },
    /// Manage Wi-Fi STA WAN repeater
    Wifi {
        #[command(subcommand)]
        command: WanWifiCommand,
    },
    /// Configure USB-C Ethernet role or IP
    Eth {
        #[command(subcommand)]
        command: WanEthCommand,
    },
    /// Clone or restore MAC on wifi or ethernet
    Mac {
        #[arg(long)]
        source: String,
        #[arg(long)]
        mac: Option<String>,
    },
    /// Temporarily pause or restore DoH redirect for captive portal login
    CaptivePortal {
        state: OnOff,
        #[arg(long)]
        ttl_s: Option<u32>,
    },
}

#[derive(Debug, Subcommand)]
pub enum WanWifiCommand {
    Scan {
        /// Wake wlan0 and run active scan (POST /api/wan/wifi/scan)
        #[arg(long)]
        active: bool,
    },
    Profiles,
    Connect {
        #[arg(long)]
        profile_id: Option<String>,
        #[arg(long)]
        ssid: Option<String>,
        #[arg(long)]
        passphrase: Option<String>,
        #[arg(long)]
        security: Option<String>,
        #[arg(long)]
        save: Option<bool>,
    },
    Disconnect,
    Forget {
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum WanEthCommand {
    Role {
        role: CliEthRole,
        #[arg(long)]
        quiet_ap: Option<bool>,
    },
    Ip {
        #[arg(long)]
        mode: String,
        #[arg(long)]
        ipv4_cidr: Option<String>,
        #[arg(long)]
        gateway: Option<String>,
        #[arg(long, value_delimiter = ',')]
        dns: Vec<String>,
    },
}

pub async fn run_wan(client: &Client, out: &OutputConfig, command: WanCommand) -> CliResult<()> {
    match command {
        WanCommand::Status => {
            client
                .get_and_emit::<WanStatus>(out, "/api/wan", |w| {
                    render_kv_card(
                        "Multi-WAN Status",
                        &[
                            (
                                "Active WAN",
                                format!(
                                    "{:?} (iface={})",
                                    w.active_wan,
                                    w.active_iface.as_deref().unwrap_or("-")
                                ),
                            ),
                            (
                                "Mode",
                                format!("{:?} (failover={})", w.mode, w.failover_active),
                            ),
                            (
                                "Priority",
                                w.priority
                                    .iter()
                                    .map(|s| format!("{s:?}"))
                                    .collect::<Vec<_>>()
                                    .join(" > "),
                            ),
                            (
                                "Cellular",
                                format!(
                                    "{:?} ip={}",
                                    w.sources.cellular.health,
                                    w.sources.cellular.ip.as_deref().unwrap_or("-")
                                ),
                            ),
                            (
                                "Wi-Fi STA",
                                format!(
                                    "{:?} ssid={}",
                                    w.sources.wifi.health,
                                    w.wifi.connected_ssid.as_deref().unwrap_or("-")
                                ),
                            ),
                            (
                                "Ethernet",
                                format!(
                                    "{:?} role={:?} ip={}",
                                    w.sources.ethernet.health,
                                    w.ethernet.role,
                                    w.sources.ethernet.ip.as_deref().unwrap_or("-")
                                ),
                            ),
                            (
                                "Captive Portal",
                                format!(
                                    "{:?} ({}s)",
                                    w.captive_portal.state, w.captive_portal.assist_remaining_s
                                ),
                            ),
                        ],
                        out.no_color,
                    )
                })
                .await
        }
        WanCommand::Policy {
            mode,
            priority,
            auto_join_saved_wifi,
        } => {
            let cur: WanStatus = client.get_json("/api/wan").await?;
            let prio = if priority.is_empty() {
                cur.priority
            } else {
                priority.into_iter().map(Into::into).collect()
            };
            let req = WanPolicyUpdateRequest {
                mode: mode.into(),
                priority: prio,
                auto_join_saved_wifi,
                probe: None,
            };
            client
                .mutate_and_emit(
                    out,
                    Method::PUT,
                    "/api/wan/policy",
                    Some(&req),
                    None,
                    Some("Changes Multi-WAN failover policy"),
                    None,
                    |w: &WanStatus| {
                        format!(
                            "WAN policy updated: mode={:?} active={:?}",
                            w.mode, w.active_wan
                        )
                    },
                )
                .await
        }
        WanCommand::Wifi { command } => match command {
            WanWifiCommand::Scan { active } => {
                let res: WifiWanScanResponse = if active {
                    client.post_json("/api/wan/wifi/scan", None::<&()>).await?
                } else {
                    client.get_json("/api/wan/wifi/scan").await?
                };
                out.emit_data(&res, |s| {
                    let rows: Vec<Vec<String>> = s
                        .networks
                        .iter()
                        .map(|n| {
                            vec![
                                n.ssid.clone(),
                                n.bssid_masked.clone(),
                                format!("{:?}", n.band),
                                format!("{} dBm", n.rssi_dbm),
                                format!("{:?}", n.security),
                            ]
                        })
                        .collect();
                    render_table(
                        &["SSID", "BSSID", "BAND", "RSSI", "SEC"],
                        &rows,
                        out.no_color,
                    )
                })
            }
            WanWifiCommand::Profiles => {
                client
                    .get_and_emit::<WifiWanProfilesResponse>(out, "/api/wan/wifi/profiles", |p| {
                        let rows: Vec<Vec<String>> = p
                            .profiles
                            .iter()
                            .map(|x| {
                                vec![
                                    x.id.clone(),
                                    x.ssid.clone(),
                                    format!("{:?}", x.security),
                                    x.auto_join.to_string(),
                                ]
                            })
                            .collect();
                        render_table(
                            &["ID", "SSID", "SECURITY", "AUTO-JOIN"],
                            &rows,
                            out.no_color,
                        )
                    })
                    .await
            }
            WanWifiCommand::Connect {
                profile_id,
                ssid,
                passphrase,
                security,
                save,
            } => {
                let parsed_sec = match security.as_deref() {
                    Some("open") => Some(WifiSecurity::Open),
                    Some("wpa2") => Some(WifiSecurity::Wpa2),
                    Some("wpa3") => Some(WifiSecurity::Wpa3),
                    Some("wpa2_wpa3") => Some(WifiSecurity::Wpa2Wpa3),
                    Some(other) => {
                        return Err(CliError::Usage(format!("unsupported security '{other}'")))
                    }
                    None => None,
                };
                let req = WifiWanConnectRequest {
                    profile_id,
                    ssid,
                    security: parsed_sec,
                    passphrase,
                    save_profile: save,
                    ..Default::default()
                };
                let st: WanStatus = client
                    .post_json("/api/wan/wifi/connect", Some(&req))
                    .await?;
                out.emit_data(&st, |w| {
                    format!("Wi-Fi WAN connected: {:?}", w.wifi.connected_ssid)
                })
            }
            WanWifiCommand::Disconnect => {
                let st: WanStatus = client
                    .post_json("/api/wan/wifi/disconnect", None::<&()>)
                    .await?;
                out.emit_data(&st, |w| {
                    format!("Wi-Fi WAN disconnected (active={:?})", w.active_wan)
                })
            }
            WanWifiCommand::Forget { id } => {
                let res: WifiWanProfilesResponse = client
                    .delete_json(&format!("/api/wan/wifi/profiles/{id}"), None)
                    .await?;
                out.emit_data(&res, |p| {
                    format!("Forgot Wi-Fi profile {id} ({} remaining)", p.profiles.len())
                })
            }
        },
        WanCommand::Eth { command } => match command {
            WanEthCommand::Role { role, quiet_ap } => {
                let req = EthernetRoleUpdateRequest {
                    role: role.into(),
                    quiet_ap,
                };
                let guard = (quiet_ap == Some(true)).then(|| {
                    (
                        "enable quiet_ap on Ethernet role".into(),
                        "Disables Wi-Fi SoftAP ap0 and disconnects Wi-Fi clients",
                    )
                });
                client
                    .mutate_and_emit(
                        out,
                        Method::PUT,
                        "/api/wan/ethernet/role",
                        Some(&req),
                        None,
                        Some("Changes Ethernet role (quiet_ap=true disables Wi-Fi SoftAP)"),
                        guard,
                        |w: &WanStatus| {
                            format!(
                                "Ethernet role={:?} quiet_ap={}",
                                w.ethernet.role, w.ethernet.quiet_ap
                            )
                        },
                    )
                    .await
            }
            WanEthCommand::Ip {
                mode,
                ipv4_cidr,
                gateway,
                dns,
            } => {
                let ip_mode = match mode.to_ascii_lowercase().as_str() {
                    "dhcp" => EthernetIpMode::Dhcp,
                    "static" => EthernetIpMode::Static,
                    _ => return Err(CliError::Usage("mode must be dhcp or static".into())),
                };
                let req = EthernetIpConfig {
                    mode: ip_mode,
                    ipv4_cidr,
                    gateway,
                    dns_servers: dns,
                    domains: None,
                };
                let st: WanStatus = client.put_json("/api/wan/ethernet/ip", &req).await?;
                out.emit_data(&st, |w| {
                    format!("Ethernet IP mode={:?}", w.ethernet.ip_config.mode)
                })
            }
        },
        WanCommand::Mac { source, mac } => {
            let src = match source.to_ascii_lowercase().as_str() {
                "wifi" => WanMacSource::Wifi,
                "ethernet" | "eth" => WanMacSource::Ethernet,
                _ => return Err(CliError::Usage("source must be wifi or ethernet".into())),
            };
            let st: WanStatus = client
                .put_json("/api/wan/mac", &WanMacUpdateRequest { source: src, mac })
                .await?;
            out.emit_data(&st, |_| "Updated WAN MAC configuration".into())
        }
        WanCommand::CaptivePortal { state, ttl_s } => {
            let req = CaptivePortalAssistRequest {
                enabled: matches!(state, OnOff::On),
                ttl_s,
            };
            let st: WanStatus = client
                .post_json("/api/wan/captive-portal/assist", Some(&req))
                .await?;
            out.emit_data(&st, |w| {
                format!("Captive portal assist: {:?}", w.captive_portal.state)
            })
        }
    }
}
