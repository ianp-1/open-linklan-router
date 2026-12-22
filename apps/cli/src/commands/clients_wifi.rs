use clap::Subcommand;
use linklan_types::{
    BlockClientRequest, ClientsResponse, ConnectedClient, SoftApBand, SoftApConfig,
    SoftApSecurityType, SoftApTxPower, SoftApUpdateRequest, UpdateClientRequest,
};
use reqwest::Method;
use serde_json::json;

use super::cli_enum;
use crate::client::Client;
use crate::error::CliResult;
use crate::output::{render_kv_card, render_qr_utf8, render_table, OutputConfig, OutputMode};

#[derive(Debug, Subcommand)]
pub enum ClientsCommand {
    /// List connected Wi-Fi and USB RNDIS clients
    List,
    /// Rename a connected client
    Rename { id: String, name: String },
    /// Block a client via iptables FORWARD drop + hostapd disassociate
    Block { id: String },
    /// Unblock a previously blocked client
    Unblock { id: String },
}

cli_enum! {
    pub enum CliSoftApBand => SoftApBand {
        #[value(name = "5ghz")] FiveGhz,
        #[value(name = "2.4ghz")] TwoFourGhz,
        Dual,
    }
}

cli_enum! {
    pub enum CliSoftApTxPower => SoftApTxPower {
        Low,
        Normal,
        Max,
    }
}

#[derive(Debug, Subcommand)]
pub enum WifiCommand {
    /// Show SoftAP configuration (passphrase masked unless --reveal)
    Show,
    /// Update SoftAP SSID/passphrase/band/channel/TX power
    Set {
        #[arg(long)]
        ssid: Option<String>,
        #[arg(long)]
        passphrase: Option<String>,
        #[arg(long)]
        band: Option<CliSoftApBand>,
        #[arg(long)]
        channel: Option<u16>,
        #[arg(long)]
        hidden: Option<bool>,
        #[arg(long)]
        max_clients: Option<u8>,
        #[arg(long)]
        tx_power: Option<CliSoftApTxPower>,
    },
    /// Render UTF-8 Wi-Fi QR code in terminal
    Qr,
}

pub async fn run_clients(
    client: &Client,
    out: &OutputConfig,
    command: ClientsCommand,
) -> CliResult<()> {
    match command {
        ClientsCommand::List => {
            client
                .get_and_emit::<ClientsResponse>(out, "/api/clients", |r| {
                    let rows: Vec<Vec<String>> = r
                        .clients
                        .iter()
                        .map(|c| {
                            vec![
                                c.id.clone(),
                                c.name.clone(),
                                c.ip.clone(),
                                c.mac_masked.clone(),
                                format!("{:?}", c.connection),
                                if c.blocked { "blocked" } else { "active" }.into(),
                            ]
                        })
                        .collect();
                    render_table(
                        &["ID", "NAME", "IP", "MAC", "CONN", "STATE"],
                        &rows,
                        out.no_color,
                    )
                })
                .await
        }
        ClientsCommand::Rename { id, name } => {
            let req = UpdateClientRequest {
                name: Some(name),
                ..Default::default()
            };
            let updated: ConnectedClient = client
                .patch_json(&format!("/api/clients/{id}"), &req)
                .await?;
            out.emit_data(&updated, |c| format!("Renamed {} -> {}", c.id, c.name))
        }
        ClientsCommand::Block { id } => {
            let path = format!("/api/clients/{id}/block");
            let req = BlockClientRequest { blocked: true };
            client
                .mutate_and_emit(
                    out,
                    Method::POST,
                    &path,
                    Some(&req),
                    None,
                    Some("Drops client forwarding and disassociates Wi-Fi (may block CLI host)"),
                    Some((
                        format!("block client {id}"),
                        "Blocks client traffic; can disconnect this CLI host if targeting yourself",
                    )),
                    |c: &ConnectedClient| format!("Blocked client {} ({})", c.id, c.name),
                )
                .await
        }
        ClientsCommand::Unblock { id } => {
            let updated: ConnectedClient = client
                .post_json(
                    &format!("/api/clients/{id}/block"),
                    Some(&BlockClientRequest { blocked: false }),
                )
                .await?;
            out.emit_data(&updated, |c| {
                format!("Unblocked client {} ({})", c.id, c.name)
            })
        }
    }
}

pub async fn run_wifi(client: &Client, out: &OutputConfig, command: WifiCommand) -> CliResult<()> {
    match command {
        WifiCommand::Show => {
            let mut cfg: SoftApConfig = client.get_json("/api/wifi/softap").await?;
            if !out.reveal {
                cfg.passphrase = cfg.passphrase_masked.clone();
            }
            out.emit_data(&cfg, |c| {
                render_kv_card(
                    "Wi-Fi SoftAP",
                    &[
                        ("Enabled", c.enabled.to_string()),
                        ("SSID", c.ssid.clone()),
                        ("Passphrase", c.passphrase.clone()),
                        ("Band / Channel", format!("{:?} / ch {}", c.band, c.channel)),
                        ("Security", format!("{:?}", c.security_type)),
                        (
                            "TX Power",
                            match (c.tx_power_supported, c.tx_power_dbm) {
                                (true, Some(dbm)) => format!("{:?} ({dbm} dBm)", c.tx_power),
                                (true, None) => format!("{:?}", c.tx_power),
                                (false, Some(dbm)) => format!("Fixed ({dbm} dBm)"),
                                (false, None) => "Fixed (unsupported)".into(),
                            },
                        ),
                        ("Hidden", c.hidden.to_string()),
                        ("Max Clients", c.max_clients.to_string()),
                    ],
                    out.no_color,
                )
            })
        }
        WifiCommand::Set {
            ssid,
            passphrase,
            band,
            channel,
            hidden,
            max_clients,
            tx_power,
        } => {
            let cur: SoftApConfig = client.get_json("/api/wifi/softap").await?;
            let req = SoftApUpdateRequest {
                enabled: Some(cur.enabled),
                ssid: ssid.unwrap_or(cur.ssid),
                passphrase: Some(passphrase.unwrap_or(cur.passphrase)),
                security_type: Some(cur.security_type),
                band: band.map_or(cur.band, Into::into),
                channel: channel.unwrap_or(cur.channel),
                hidden: hidden.unwrap_or(cur.hidden),
                max_clients: max_clients.unwrap_or(cur.max_clients),
                ap_isolate: Some(cur.ap_isolate),
                auto_shutdown_minutes: Some(cur.auto_shutdown_minutes),
                tx_power: Some(tx_power.map_or(cur.tx_power, Into::into)),
                channel_width: Some(cur.channel_width),
                hw_mode: Some(cur.hw_mode),
                country_code: cur.country_code,
                bandwidth_80mhz: cur.bandwidth_80mhz,
                auto_country: cur.auto_country,
            };
            if client.dry_run_if(
                out,
                "PUT",
                "/api/wifi/softap",
                serde_json::to_value(&req).ok(),
                Some("Restarts SoftAP ap0 50ms after flush (disconnects Wi-Fi clients)"),
            )? {
                return Ok(());
            }
            client.guard_destructive(
                out,
                "update Wi-Fi SoftAP settings",
                "Restarts ap0 and disconnects Wi-Fi clients immediately",
            )?;
            let mut updated: SoftApConfig = client.put_json("/api/wifi/softap", &req).await?;
            if !out.reveal {
                updated.passphrase = updated.passphrase_masked.clone();
            }
            out.emit_data(&updated, |c| {
                format!(
                    "SoftAP updated: SSID={} band={:?} ch={}",
                    c.ssid, c.band, c.channel
                )
            })
        }
        WifiCommand::Qr => {
            let cfg: SoftApConfig = client.get_json("/api/wifi/softap").await?;
            let qr_auth = if matches!(cfg.security_type, SoftApSecurityType::Open) {
                "nopass"
            } else {
                "WPA"
            };
            let payload = format!(
                "WIFI:T:{qr_auth};S:{};P:{};H:{};;",
                escape_wifi_qr(&cfg.ssid),
                escape_wifi_qr(&cfg.passphrase),
                if cfg.hidden { "true" } else { "false" }
            );
            if out.mode == OutputMode::Json {
                let shown = if out.reveal {
                    payload
                } else {
                    "[masked; pass --reveal]".into()
                };
                return out.emit_value(&json!({ "ssid": cfg.ssid, "qr_payload": shown }));
            }
            println!("SSID: {}", cfg.ssid);
            println!("{}", render_qr_utf8(&payload)?);
            Ok(())
        }
    }
}

fn escape_wifi_qr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\\' | ';' | ',' | ':' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}
