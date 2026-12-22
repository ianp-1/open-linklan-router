use clap::Subcommand;
use linklan_types::{
    ClientRouteEntry, ClientRouteRequest, DohProvider, DohStatus, DohUpdateRequest,
    TailscaleLoginRequest, TailscaleLoginResponse, TailscaleStatus, TailscaleUpdateRequest,
    TrafficSummary, VpnListResponse, WireGuardConfigStatus, WireGuardUpdateRequest,
};
use serde_json::json;

use crate::client::Client;
use crate::config::TransportKind;
use crate::error::{CliError, CliResult};
use crate::output::{format_bytes, render_kv_card, render_table, OutputConfig};

#[derive(Debug, Subcommand)]
pub enum VpnCommand {
    /// List VPN backends and per-client policy routes
    Status,
    /// Manage Tailscale sidecar
    Tailscale {
        #[command(subcommand)]
        command: TailscaleCommand,
    },
    /// Manage WireGuard backend
    Wg {
        #[command(subcommand)]
        command: WireGuardCommand,
    },
    /// Manage per-client VPN policy routes
    Route {
        #[command(subcommand)]
        command: VpnRouteCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum TailscaleCommand {
    Status,
    Set {
        #[arg(long)]
        enabled: Option<bool>,
        #[arg(long)]
        exit_node: Option<bool>,
        #[arg(long)]
        exit_node_id: Option<String>,
        #[arg(long, value_delimiter = ',')]
        advertise_routes: Option<Vec<String>>,
        #[arg(long)]
        login_server: Option<String>,
    },
    Login {
        #[arg(long)]
        login_server: Option<String>,
    },
    Up,
    Down {
        /// Required when connected via Tailscale to acknowledge remote lockout
        #[arg(long)]
        i_understand_lockout: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum WireGuardCommand {
    Status,
    Set {
        #[arg(long)]
        endpoint: String,
        #[arg(long)]
        address: String,
        #[arg(long)]
        peer_public_key: String,
        #[arg(long)]
        private_key_file: Option<String>,
        #[arg(long, value_delimiter = ',', default_value = "0.0.0.0/0")]
        allowed_ips: Vec<String>,
        #[arg(long)]
        mtu: Option<u16>,
        #[arg(long)]
        keepalive: Option<u16>,
        #[arg(long, default_value_t = true)]
        enabled: bool,
        #[arg(long, default_value_t = false)]
        auto_start: bool,
    },
    Up,
    Down,
}

#[derive(Debug, Subcommand)]
pub enum VpnRouteCommand {
    Set { ip: String, table: String },
    Rm { ip: String },
}

#[derive(Debug, Subcommand)]
pub enum NetCommand {
    /// Inspect or configure DoH DNS proxy (:5353)
    Dns {
        #[command(subcommand)]
        command: Option<DnsCommand>,
    },
    /// Interface byte/packet counters and cellular quota summary
    Traffic,
}

#[derive(Debug, Subcommand)]
pub enum DnsCommand {
    Show,
    Set {
        #[arg(long)]
        enabled: bool,
        #[arg(long, default_value = "cloudflare")]
        provider: String,
        #[arg(long)]
        custom_url: Option<String>,
        #[arg(long)]
        nextdns_profile_id: Option<String>,
    },
}

pub async fn run_vpn(client: &Client, out: &OutputConfig, command: VpnCommand) -> CliResult<()> {
    match command {
        VpnCommand::Status => {
            client
                .get_and_emit::<VpnListResponse>(out, "/api/vpn", |v| {
                    let rows: Vec<Vec<String>> = v
                        .backends
                        .iter()
                        .map(|b| {
                            vec![
                                b.id.clone(),
                                b.kind.clone(),
                                b.tunnel_iface.clone(),
                                if b.connected {
                                    "connected"
                                } else if b.running {
                                    "running"
                                } else {
                                    "stopped"
                                }
                                .into(),
                                b.endpoint.clone().unwrap_or_else(|| "-".into()),
                            ]
                        })
                        .collect();
                    render_table(
                        &["ID", "KIND", "IFACE", "STATE", "ENDPOINT"],
                        &rows,
                        out.no_color,
                    )
                })
                .await
        }
        VpnCommand::Tailscale { command } => match command {
            TailscaleCommand::Status => {
                client
                    .get_and_emit::<TailscaleStatus>(out, "/api/services/tailscale", |t| {
                        render_kv_card(
                            "Tailscale",
                            &[
                                (
                                    "State",
                                    format!(
                                        "{:?} (enabled={}, running={})",
                                        t.state, t.enabled, t.running
                                    ),
                                ),
                                (
                                    "Tailnet IP",
                                    t.tailnet_ip.clone().unwrap_or_else(|| "-".into()),
                                ),
                                (
                                    "MagicDNS",
                                    t.magic_dns_name.clone().unwrap_or_else(|| "-".into()),
                                ),
                                ("Peers Online", t.peers_online.to_string()),
                                (
                                    "Exit Node",
                                    format!(
                                        "enabled={} id={}",
                                        t.exit_node_enabled,
                                        t.exit_node_id.as_deref().unwrap_or("-")
                                    ),
                                ),
                                (
                                    "Login Server",
                                    t.login_server.clone().unwrap_or_else(|| "default".into()),
                                ),
                            ],
                            out.no_color,
                        )
                    })
                    .await
            }
            TailscaleCommand::Set {
                enabled,
                exit_node,
                exit_node_id,
                advertise_routes,
                login_server,
            } => {
                let cur: TailscaleStatus = client.get_json("/api/services/tailscale").await?;
                let req = TailscaleUpdateRequest {
                    enabled: enabled.unwrap_or(cur.enabled),
                    exit_node_enabled: exit_node.unwrap_or(cur.exit_node_enabled),
                    exit_node_id: exit_node_id.or(cur.exit_node_id),
                    advertise_routes: advertise_routes.unwrap_or(cur.advertise_routes),
                    ipv6_leak_protection: cur.ipv6_leak_protection,
                    login_server: login_server.or(cur.login_server),
                };
                let updated: TailscaleStatus =
                    client.put_json("/api/services/tailscale", &req).await?;
                out.emit_data(&updated, |t| format!("Tailscale updated: {:?}", t.state))
            }
            TailscaleCommand::Login { login_server } => {
                let res: TailscaleLoginResponse = client
                    .post_json(
                        "/api/services/tailscale/login",
                        Some(&TailscaleLoginRequest { login_server }),
                    )
                    .await?;
                out.emit_data(&res, |r| format!("Tailscale login URL: {}", r.auth_url))
            }
            TailscaleCommand::Up => {
                let ts: TailscaleStatus = client
                    .post_json("/api/services/tailscale/up", None::<&()>)
                    .await?;
                out.emit_data(&ts, |t| format!("Tailscale up: {:?}", t.state))
            }
            TailscaleCommand::Down {
                i_understand_lockout,
            } => {
                if client.dry_run_if(
                    out,
                    "POST",
                    "/api/services/tailscale/down",
                    None,
                    Some("Stops tailscaled immediately (remote lockout over Tailscale)"),
                )? {
                    return Ok(());
                }
                if client.transport() == TransportKind::Tailscale {
                    client.guard_typed(
                        out,
                        "stop Tailscale while connected over Tailscale",
                        "Will immediately sever this Tailscale session!",
                        "LOCKOUT",
                        "--i-understand-lockout",
                        i_understand_lockout.then_some("LOCKOUT"),
                    )?;
                } else {
                    client.guard_destructive(
                        out,
                        "stop Tailscale tunnel",
                        "Stops tailscaled and disables remote Tailnet access",
                    )?;
                }
                let ts: TailscaleStatus = client
                    .post_json("/api/services/tailscale/down", None::<&()>)
                    .await?;
                out.emit_data(&ts, |t| format!("Tailscale down: {:?}", t.state))
            }
        },
        VpnCommand::Wg { command } => match command {
            WireGuardCommand::Status => {
                client
                    .get_and_emit::<WireGuardConfigStatus>(out, "/api/vpn/wireguard", |w| {
                        render_kv_card(
                            "WireGuard",
                            &[
                                (
                                    "Enabled",
                                    format!("{} (auto_start={})", w.enabled, w.auto_start),
                                ),
                                ("Endpoint", w.endpoint.clone()),
                                ("Interface", w.interface_address.clone()),
                                (
                                    "State",
                                    format!(
                                        "running={} connected={}",
                                        w.status.running, w.status.connected
                                    ),
                                ),
                                (
                                    "Keys",
                                    format!(
                                        "private={} psk={}",
                                        w.private_key_configured, w.preshared_key_configured
                                    ),
                                ),
                            ],
                            out.no_color,
                        )
                    })
                    .await
            }
            WireGuardCommand::Set {
                endpoint,
                address,
                peer_public_key,
                private_key_file,
                allowed_ips,
                mtu,
                keepalive,
                enabled,
                auto_start,
            } => {
                let private_key = private_key_file
                    .map(|p| {
                        std::fs::read_to_string(&p)
                            .map(|s| s.trim().to_string())
                            .map_err(|e| CliError::Usage(format!("failed reading '{p}': {e}")))
                    })
                    .transpose()?;
                let req = WireGuardUpdateRequest {
                    endpoint,
                    interface_address: address,
                    peer_public_key,
                    private_key,
                    preshared_key: None,
                    allowed_ips,
                    mtu,
                    persistent_keepalive: keepalive,
                    enabled,
                    auto_start,
                    kill_switch: None,
                };
                let updated: WireGuardConfigStatus =
                    client.put_json("/api/vpn/wireguard", &req).await?;
                out.emit_data(&updated, |w| {
                    format!("WireGuard config updated (endpoint={})", w.endpoint)
                })
            }
            WireGuardCommand::Up => {
                let wg: WireGuardConfigStatus = client
                    .post_json("/api/vpn/wireguard/up", None::<&()>)
                    .await?;
                out.emit_data(&wg, |w| {
                    format!("WireGuard up: connected={}", w.status.connected)
                })
            }
            WireGuardCommand::Down => {
                let wg: WireGuardConfigStatus = client
                    .post_json("/api/vpn/wireguard/down", None::<&()>)
                    .await?;
                out.emit_data(&wg, |w| {
                    format!("WireGuard down: running={}", w.status.running)
                })
            }
        },
        VpnCommand::Route { command } => match command {
            VpnRouteCommand::Set { ip, table } => {
                let entry: ClientRouteEntry = client
                    .put_json("/api/vpn/client-routes", &ClientRouteRequest { ip, table })
                    .await?;
                out.emit_data(&entry, |e| {
                    format!("Route {} -> {} (pref {})", e.ip, e.table, e.pref)
                })
            }
            VpnRouteCommand::Rm { ip } => {
                client
                    .delete_no_content(&format!("/api/vpn/client-routes?ip={ip}"))
                    .await?;
                out.emit_data(&json!({ "deleted": true, "ip": ip }), |_| {
                    format!("Removed route for {ip}")
                })
            }
        },
    }
}

pub async fn run_net(client: &Client, out: &OutputConfig, command: NetCommand) -> CliResult<()> {
    match command {
        NetCommand::Dns { command } => match command.unwrap_or(DnsCommand::Show) {
            DnsCommand::Show => {
                client
                    .get_and_emit::<DohStatus>(out, "/api/services/doh", |d| {
                        render_kv_card(
                            "DoH DNS Proxy",
                            &[
                                ("Enabled", d.enabled.to_string()),
                                ("Provider", format!("{:?}", d.provider)),
                                ("Listen", d.listen_addr.clone()),
                                (
                                    "Queries / Hits",
                                    format!(
                                        "{} / {} (errors={})",
                                        d.queries_total, d.cache_hits, d.upstream_errors
                                    ),
                                ),
                                ("Cache", format!("{}/{}", d.cache_size, d.cache_capacity)),
                            ],
                            out.no_color,
                        )
                    })
                    .await
            }
            DnsCommand::Set {
                enabled,
                provider,
                custom_url,
                nextdns_profile_id,
            } => {
                let req = DohUpdateRequest {
                    enabled,
                    provider: parse_doh_provider(&provider)?,
                    custom_url,
                    nextdns_profile_id,
                };
                let doh: DohStatus = client.put_json("/api/services/doh", &req).await?;
                out.emit_data(&doh, |d| {
                    format!(
                        "DoH updated: enabled={} provider={:?}",
                        d.enabled, d.provider
                    )
                })
            }
        },
        NetCommand::Traffic => {
            client
                .get_and_emit::<TrafficSummary>(out, "/api/traffic", |t| {
                    let rows: Vec<Vec<String>> = t
                        .interfaces
                        .iter()
                        .map(|i| {
                            vec![
                                i.interface.clone(),
                                i.role.clone(),
                                format_bytes(i.rx_bytes),
                                format_bytes(i.tx_bytes),
                                format!("{:.2}/{:.2}", i.rx_mbps, i.tx_mbps),
                            ]
                        })
                        .collect();
                    format!(
                        "{}\n\nCellular quota: daily={} monthly={}",
                        render_table(
                            &["IFACE", "ROLE", "RX", "TX", "RX/TX Mbps"],
                            &rows,
                            out.no_color
                        ),
                        format_bytes(t.cellular_quota.daily_used_bytes),
                        format_bytes(t.cellular_quota.monthly_used_bytes),
                    )
                })
                .await
        }
    }
}

pub fn parse_doh_provider(raw: &str) -> CliResult<DohProvider> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cloudflare" => Ok(DohProvider::Cloudflare),
        "quad9" => Ok(DohProvider::Quad9),
        "nextdns" => Ok(DohProvider::Nextdns),
        "custom" => Ok(DohProvider::Custom),
        _ => Err(CliError::Usage(format!(
            "invalid DoH provider '{raw}' (expected cloudflare, quad9, nextdns, custom)"
        ))),
    }
}
