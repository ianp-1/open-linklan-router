use std::collections::BTreeMap;
use std::fs;

use clap::Subcommand;
use linklan_types::{
    PluginConfigUpdateRequest, PluginConfigView, PluginDetail, PluginInstallRequest,
    PluginLogsResponse, PluginsListResponse, PowerChargingStatus, PowerChargingUpdateRequest,
    PowerThermalsStatus, ThermalSeverity,
};
use reqwest::Method;
use serde_json::{json, Value};

use crate::client::Client;
use crate::error::{CliError, CliResult};
use crate::output::{format_bytes, render_kv_card, render_table, OutputConfig};

#[derive(Debug, Subcommand)]
pub enum PowerCommand {
    /// Inspect or configure Smart Charging (50..=100 step 5)
    Charging {
        #[command(subcommand)]
        command: Option<ChargingCommand>,
    },
    /// Show 8-zone thermal telemetry with elevated/hot highlights
    Thermals,
}

#[derive(Debug, Subcommand)]
pub enum ChargingCommand {
    Show,
    Set {
        #[arg(long)]
        enable: Option<bool>,
        /// Battery charge cap percentage (50..=100 step 5)
        #[arg(long)]
        cap: Option<u8>,
        /// Charging current limit in mA
        #[arg(long)]
        ibat_limit: Option<u32>,
    },
}

#[derive(Debug, Subcommand)]
pub enum PluginsCommand {
    List,
    Show {
        id: String,
    },
    Start {
        id: String,
    },
    Stop {
        id: String,
    },
    Restart {
        id: String,
    },
    Logs {
        id: String,
    },
    Config {
        id: String,
        #[command(subcommand)]
        command: Option<PluginConfigCommand>,
    },
    Install {
        /// Path to plugin manifest TOML file
        toml_file: String,
    },
    Rm {
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum PluginConfigCommand {
    Show,
    Set {
        /// Key=value pairs (JSON parsed when valid)
        #[arg(short = 'f', long = "set", required = true)]
        pairs: Vec<String>,
    },
}

pub fn validate_charge_cap(cap: Option<u8>) -> CliResult<()> {
    if let Some(c) = cap {
        if !(50..=100).contains(&c) || c % 5 != 0 {
            return Err(CliError::Usage(
                "Smart Charging --cap must be 50..=100 in steps of 5".into(),
            ));
        }
    }
    Ok(())
}

pub async fn run_power(
    client: &Client,
    out: &OutputConfig,
    command: PowerCommand,
) -> CliResult<()> {
    match command {
        PowerCommand::Charging { command } => match command.unwrap_or(ChargingCommand::Show) {
            ChargingCommand::Show => {
                client
                    .get_and_emit::<PowerChargingStatus>(out, "/api/power/charging", |p| {
                        render_kv_card(
                            "Power & Smart Charging",
                            &[
                                (
                                    "Battery",
                                    format!(
                                        "{}% ({:?}, {:.1}W, {:.1}C)",
                                        p.battery_pct, p.charging_state, p.charging_watts, p.temp_c
                                    ),
                                ),
                                (
                                    "Smart Cap",
                                    format!(
                                        "enabled={} cap={}% ibat_limit={}mA",
                                        p.enable_sc, p.sc_tuisoc, p.sc_ibat_limit
                                    ),
                                ),
                                (
                                    "Voltage/Current",
                                    format!("{} mV / {} mA", p.voltage_mv, p.current_ma),
                                ),
                                (
                                    "Health",
                                    format!(
                                        "{} (cycles={}, anomaly={})",
                                        p.health, p.cycle_count, p.charge_full_design_anomaly
                                    ),
                                ),
                            ],
                            out.no_color,
                        )
                    })
                    .await
            }
            ChargingCommand::Set {
                enable,
                cap,
                ibat_limit,
            } => {
                validate_charge_cap(cap)?;
                let req = PowerChargingUpdateRequest {
                    enable_sc: enable,
                    sc_tuisoc: cap,
                    sc_ibat_limit: ibat_limit,
                    desk_preset: None,
                };
                client
                    .mutate_and_emit(
                        out,
                        Method::PUT,
                        "/api/power/charging",
                        Some(&req),
                        None,
                        None,
                        None,
                        |p: &PowerChargingStatus| {
                            format!(
                                "Smart Charging updated: enabled={} cap={}%",
                                p.enable_sc, p.sc_tuisoc
                            )
                        },
                    )
                    .await
            }
        },
        PowerCommand::Thermals => {
            client
                .get_and_emit::<PowerThermalsStatus>(out, "/api/power/thermals", |t| {
                    let rows: Vec<Vec<String>> = t
                        .zones
                        .iter()
                        .map(|z| {
                            let sev = match z.severity {
                                ThermalSeverity::Hot => out.paint("1;31", "HOT"),
                                ThermalSeverity::Elevated => out.paint("33", "ELEVATED"),
                                ThermalSeverity::Normal => out.paint("32", "normal"),
                            };
                            vec![
                                z.label.clone(),
                                format!("{:.1} C", z.temp_c),
                                sev,
                                format!("{:.0}/{:.0} C", z.elevated_c, z.hot_c),
                            ]
                        })
                        .collect();
                    format!(
                        "Highest: {:.1} C ({:?})\n{}",
                        t.highest_temp_c,
                        t.overall_severity,
                        render_table(
                            &["ZONE", "TEMP", "SEVERITY", "WARN/HOT"],
                            &rows,
                            out.no_color
                        )
                    )
                })
                .await
        }
    }
}

pub async fn run_plugins(
    client: &Client,
    out: &OutputConfig,
    command: PluginsCommand,
) -> CliResult<()> {
    match command {
        PluginsCommand::List => {
            client
                .get_and_emit::<PluginsListResponse>(out, "/api/plugins", |r| {
                    let rows: Vec<Vec<String>> = r
                        .plugins
                        .iter()
                        .map(|p| {
                            vec![
                                p.manifest.id.clone(),
                                p.manifest.version.clone(),
                                format!("{:?}", p.status.state),
                                p.status.rss_bytes.map_or_else(|| "-".into(), format_bytes),
                                p.manifest.autostart.to_string(),
                            ]
                        })
                        .collect();
                    format!(
                        "{}\nTotal RSS: {}",
                        render_table(
                            &["ID", "VERSION", "STATE", "RSS", "AUTOSTART"],
                            &rows,
                            out.no_color
                        ),
                        format_bytes(r.total_rss_bytes)
                    )
                })
                .await
        }
        PluginsCommand::Show { id } => {
            client
                .get_and_emit::<PluginDetail>(out, &format!("/api/plugins/{id}"), |d| {
                    render_kv_card(
                        &format!("Plugin {}", d.manifest.id),
                        &[
                            (
                                "Name",
                                format!("{} v{}", d.manifest.name, d.manifest.version),
                            ),
                            (
                                "State",
                                format!(
                                    "{:?} (pid={:?}, restarts={})",
                                    d.status.state, d.status.pid, d.status.restart_count
                                ),
                            ),
                            (
                                "RSS",
                                d.status.rss_bytes.map_or_else(|| "-".into(), format_bytes),
                            ),
                            (
                                "Last Error",
                                d.status.last_error.clone().unwrap_or_else(|| "-".into()),
                            ),
                        ],
                        out.no_color,
                    )
                })
                .await
        }
        PluginsCommand::Start { ref id }
        | PluginsCommand::Stop { ref id }
        | PluginsCommand::Restart { ref id } => {
            let action = match command {
                PluginsCommand::Start { .. } => "start",
                PluginsCommand::Stop { .. } => "stop",
                _ => "restart",
            };
            let d: PluginDetail = client
                .post_json(&format!("/api/plugins/{id}/{action}"), None::<&()>)
                .await?;
            out.emit_data(&d, |x| {
                format!("Plugin {} -> {:?}", x.manifest.id, x.status.state)
            })
        }
        PluginsCommand::Logs { id } => {
            client
                .get_and_emit::<PluginLogsResponse>(out, &format!("/api/plugins/{id}/logs"), |l| {
                    l.lines.join("\n")
                })
                .await
        }
        PluginsCommand::Config { id, command } => {
            match command.unwrap_or(PluginConfigCommand::Show) {
                PluginConfigCommand::Show => {
                    client
                        .get_and_emit::<PluginConfigView>(
                            out,
                            &format!("/api/plugins/{id}/config"),
                            |c| {
                                let rows: Vec<Vec<String>> = c
                                    .entries
                                    .iter()
                                    .map(|e| {
                                        vec![
                                            e.key.clone(),
                                            format!("{:?}", e.field_type),
                                            e.is_set.to_string(),
                                            e.value
                                                .as_ref()
                                                .map_or_else(|| "-".into(), ToString::to_string),
                                        ]
                                    })
                                    .collect();
                                render_table(&["KEY", "TYPE", "SET", "VALUE"], &rows, out.no_color)
                            },
                        )
                        .await
                }
                PluginConfigCommand::Set { pairs } => {
                    let mut values = BTreeMap::new();
                    for pair in pairs {
                        let (k, v) = pair.split_once('=').ok_or_else(|| {
                            CliError::Usage(format!("expected key=value, got '{pair}'"))
                        })?;
                        values.insert(
                            k.trim().to_string(),
                            serde_json::from_str::<Value>(v)
                                .unwrap_or_else(|_| Value::String(v.to_string())),
                        );
                    }
                    let cfg: PluginConfigView = client
                        .put_json(
                            &format!("/api/plugins/{id}/config"),
                            &PluginConfigUpdateRequest { values },
                        )
                        .await?;
                    out.emit_data(&cfg, |c| {
                        format!("Updated config for plugin {}", c.plugin_id)
                    })
                }
            }
        }
        PluginsCommand::Install { toml_file } => {
            let manifest_toml = fs::read_to_string(&toml_file)
                .map_err(|e| CliError::Usage(format!("failed to read '{toml_file}': {e}")))?;
            if client.dry_run_if(
                out,
                "POST",
                "/api/plugins",
                Some(json!({ "manifest_file": toml_file })),
                Some("Installs a sidecar plugin manifest onto router"),
            )? {
                return Ok(());
            }
            client.guard_destructive(
                out,
                format!("install plugin manifest '{toml_file}'"),
                "Registers a sidecar executable on the router",
            )?;
            let detail: PluginDetail = client
                .post_json(
                    "/api/plugins",
                    Some(&PluginInstallRequest { manifest_toml }),
                )
                .await?;
            out.emit_data(&detail, |d| {
                format!("Installed plugin {} v{}", d.manifest.id, d.manifest.version)
            })
        }
        PluginsCommand::Rm { id } => {
            let path = format!("/api/plugins/{id}");
            if client.dry_run_if(
                out,
                "DELETE",
                &path,
                None,
                Some("Stops and removes plugin directory"),
            )? {
                return Ok(());
            }
            client.guard_destructive(
                out,
                format!("uninstall plugin {id}"),
                "Stops and deletes plugin files and config",
            )?;
            client.delete_no_content(&path).await?;
            out.emit_data(&json!({ "removed": true, "id": id }), |_| {
                format!("Uninstalled plugin {id}")
            })
        }
    }
}
