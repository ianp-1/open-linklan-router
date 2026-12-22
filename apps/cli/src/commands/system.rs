use std::fs;
use std::io;
use std::ops::ControlFlow;
use std::time::Duration;

use clap::{Args, CommandFactory, Subcommand};
use clap_complete::{generate, Shell};
use linklan_types::{
    ActionAcceptedResponse, DebloatStatus, DebloatUpdateRequest, DiagnosticsBundle, HealthStatus,
    LcdSettings, LcdSettingsUpdateRequest, NetDiagnosticsResponse, OtaApplyRequest, OtaChannel,
    OtaCheckRequest, OtaCheckResponse, OtaStatus, OtaTrialStatus, SchedulerConfig,
    SchedulerUpdateRequest, SseEvent,
};
use reqwest::Method;
use serde_json::json;

use super::cli_enum;
use crate::client::Client;
use crate::commands::Cli;
use crate::error::{CliError, CliResult};
use crate::output::{format_bytes, format_uptime, render_kv_card, OutputConfig, OutputMode};
use crate::sse;

pub const DEFAULT_OTA_WATCH_TIMEOUT_S: u64 = 90;

cli_enum! {
    pub enum CliOtaChannel => OtaChannel {
        Stable,
        Beta,
    }
}

#[derive(Debug, Subcommand)]
pub enum OtaCommand {
    Status,
    Check {
        #[arg(long)]
        channel: Option<CliOtaChannel>,
    },
    Apply {
        #[arg(long)]
        channel: Option<CliOtaChannel>,
        #[arg(long)]
        version: Option<String>,
        #[arg(long)]
        build_seq: Option<u64>,
        #[arg(long)]
        idempotency_key: Option<String>,
        /// Skip watching 60s trial SSE updates after apply
        #[arg(long)]
        no_watch: bool,
        /// SSE watch timeout for trial events after apply (e.g. 90s, 3m)
        #[arg(long)]
        timeout: Option<String>,
    },
    Rollback,
}

#[derive(Debug, Subcommand)]
pub enum DiagCommand {
    Health,
    Net,
    Bundle {
        /// Write redacted bundle JSON to a file instead of stdout
        #[arg(short = 'o', long)]
        output: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum SystemCommand {
    Reboot,
    Debloat {
        #[command(subcommand)]
        command: Option<DebloatCommand>,
    },
    Lcd {
        #[command(subcommand)]
        command: Option<LcdCommand>,
    },
    Scheduler {
        #[command(subcommand)]
        command: Option<SchedulerCommand>,
    },
}

#[derive(Debug, Subcommand)]
pub enum DebloatCommand {
    Show,
    Set {
        #[arg(long)]
        tier1: Option<bool>,
        #[arg(long)]
        tier2: Option<bool>,
        #[arg(long)]
        target_id: Option<String>,
        #[arg(long)]
        disabled: Option<bool>,
    },
}

#[derive(Debug, Subcommand)]
pub enum LcdCommand {
    Show,
    Set {
        #[arg(long)]
        otp_overlay: Option<bool>,
        #[arg(long)]
        stealth: Option<bool>,
        #[arg(long)]
        brightness: Option<u8>,
        #[arg(long)]
        timeout_s: Option<u16>,
    },
}

#[derive(Debug, Subcommand)]
pub enum SchedulerCommand {
    Show,
    Set {
        #[arg(long)]
        enabled: bool,
        #[arg(long)]
        time: String,
        #[arg(long)]
        timezone: Option<String>,
    },
}

#[derive(Debug, Args)]
pub struct CompletionArgs {
    pub shell: Shell,
}

pub async fn run_ota(client: &Client, out: &OutputConfig, command: OtaCommand) -> CliResult<()> {
    match command {
        OtaCommand::Status => {
            client
                .get_and_emit::<OtaStatus>(out, "/api/ota/status", |o| {
                    render_kv_card(
                        "A/B OTA Status",
                        &[
                            (
                                "Active Slot",
                                format!(
                                    "{} (v{}, seq {})",
                                    o.active_slot, o.current_version, o.current_build_seq
                                ),
                            ),
                            (
                                "Slots",
                                format!("A={} | B={}", o.slot_a_version, o.slot_b_version),
                            ),
                            ("Channel", o.channel.as_str().into()),
                            (
                                "Trial",
                                format!(
                                    "{:?} (active={}, remaining={}s)",
                                    o.trial_status, o.trial_active, o.trial_seconds_remaining
                                ),
                            ),
                            (
                                "Last Rollback",
                                o.last_rollback_reason.clone().unwrap_or_else(|| "-".into()),
                            ),
                        ],
                        out.no_color,
                    )
                })
                .await
        }
        OtaCommand::Check { channel } => {
            let req = OtaCheckRequest {
                channel: channel.map(Into::into),
            };
            let res: OtaCheckResponse = client.post_json("/api/ota/check", Some(&req)).await?;
            out.emit_data(&res, |r| {
                format!(
                    "update_available={} current={} (seq {}) - {}",
                    r.update_available, r.current_version, r.current_build_seq, r.message
                )
            })
        }
        OtaCommand::Apply {
            channel,
            version,
            build_seq,
            idempotency_key,
            no_watch,
            timeout,
        } => {
            let watch_timeout = timeout
                .as_deref()
                .map(sse::parse_duration_arg)
                .transpose()?
                .unwrap_or(Duration::from_secs(DEFAULT_OTA_WATCH_TIMEOUT_S));
            let req = OtaApplyRequest {
                channel: channel.map(Into::into),
                version,
                build_seq,
            };
            if client.dry_run_if(
                out,
                "POST",
                "/api/ota/apply",
                serde_json::to_value(&req).ok(),
                Some("Stages inactive slot and restarts linklan-agent into 60s trial"),
            )? {
                return Ok(());
            }
            client.guard_destructive(
                out,
                "apply A/B OTA update",
                "Restarts linklan-agent to begin a 60s trial on inactive slot",
            )?;
            let st: OtaStatus = client
                .post_json_with_idempotency(
                    "/api/ota/apply",
                    Some(&req),
                    idempotency_key.as_deref(),
                )
                .await?;
            if no_watch || out.mode == OutputMode::Json {
                return out.emit_data(&st, |o| {
                    format!("OTA apply initiated: trial={:?}", o.trial_status)
                });
            }
            eprintln!("OTA apply started; watching OtaState trial events...");
            let _ = sse::watch_typed_events(client, "ota", watch_timeout, true, |ev| {
                if let SseEvent::OtaState(o) = ev {
                    eprintln!(
                        "[OTA] slot={} status={:?} remaining={}s",
                        o.active_slot, o.trial_status, o.trial_seconds_remaining
                    );
                    if matches!(
                        o.trial_status,
                        OtaTrialStatus::Verified | OtaTrialStatus::RolledBack
                    ) {
                        return ControlFlow::Break(());
                    }
                }
                ControlFlow::Continue(())
            })
            .await;
            out.emit_data(&st, |o| format!("OTA apply state: {:?}", o.trial_status))
        }
        OtaCommand::Rollback => {
            client
                .mutate_and_emit(
                    out,
                    Method::POST,
                    "/api/ota/rollback",
                    None::<&()>,
                    None,
                    Some("Reverts active slot and restarts linklan-agent"),
                    Some((
                        "rollback A/B OTA slot".into(),
                        "Switches active slot back and restarts linklan-agent",
                    )),
                    |o: &OtaStatus| format!("OTA rollback initiated (slot={})", o.active_slot),
                )
                .await
        }
    }
}

pub async fn run_diag(client: &Client, out: &OutputConfig, command: DiagCommand) -> CliResult<()> {
    match command {
        DiagCommand::Health => {
            client
                .get_and_emit::<HealthStatus>(out, "/api/health", |x| {
                    render_kv_card(
                        "Agent Health",
                        &[
                            ("Status", format!("{:?}", x.status)),
                            (
                                "Version",
                                format!(
                                    "{} (slot {}, seq {})",
                                    x.version, x.active_slot, x.build_seq
                                ),
                            ),
                            (
                                "RSS / FDs",
                                format!("{} / {} fds", format_bytes(x.rss_bytes), x.fd_count),
                            ),
                            ("Uptime", format_uptime(x.uptime_s)),
                            (
                                "rild",
                                if x.rild_connected {
                                    "connected"
                                } else {
                                    "disconnected"
                                }
                                .into(),
                            ),
                            (
                                "Trial",
                                format!(
                                    "active={} ({}s)",
                                    x.trial_active, x.trial_seconds_remaining
                                ),
                            ),
                        ],
                        out.no_color,
                    )
                })
                .await
        }
        DiagCommand::Net => {
            client
                .get_and_emit::<NetDiagnosticsResponse>(out, "/api/diagnostics/net", |x| {
                    render_kv_card(
                        "Network Diagnostics",
                        &[
                            (
                                "IPv4 WAN Table",
                                x.net_plane
                                    .ipv4_wan_table
                                    .clone()
                                    .unwrap_or_else(|| "-".into()),
                            ),
                            ("Offload Disabled", x.net_plane.offload_disabled.to_string()),
                            (
                                "DNS Owner",
                                format!(
                                    "{:?} (effective: {:?})",
                                    x.dns.desired_owner, x.dns.effective_owner
                                ),
                            ),
                            (
                                "VPNs / Routes",
                                format!(
                                    "{} / {}",
                                    x.net_plane.registered_vpns.len(),
                                    x.net_plane.client_routes.len()
                                ),
                            ),
                            ("Recent Commands", x.recent_commands.len().to_string()),
                        ],
                        out.no_color,
                    )
                })
                .await
        }
        DiagCommand::Bundle { output } => {
            let bundle: DiagnosticsBundle = client.get_json("/api/diagnostics/bundle").await?;
            if let Some(path) = output {
                let bytes = serde_json::to_vec_pretty(&bundle)
                    .map_err(|e| CliError::Server(e.to_string()))?;
                fs::write(&path, bytes)
                    .map_err(|e| CliError::Server(format!("failed writing '{path}': {e}")))?;
                return out.emit_data(
                    &json!({ "saved": path, "redacted": bundle.redacted }),
                    |_| format!("Wrote redacted diagnostics bundle to {path}"),
                );
            }
            let val = serde_json::to_value(&bundle).map_err(|e| CliError::Server(e.to_string()))?;
            out.emit_value(&val)
        }
    }
}

pub async fn run_system(
    client: &Client,
    out: &OutputConfig,
    command: SystemCommand,
) -> CliResult<()> {
    match command {
        SystemCommand::Reboot => {
            client
                .mutate_and_emit(
                    out,
                    Method::POST,
                    "/api/system/reboot",
                    None::<&()>,
                    None,
                    Some("Reboots the LA7-5G router after ~2s (severs all connections)"),
                    Some((
                        "reboot LA7-5G router".into(),
                        "Severs all USB, Wi-Fi, cellular, and Tailscale links for ~60s",
                    )),
                    |r: &ActionAcceptedResponse| r.message.clone(),
                )
                .await
        }
        SystemCommand::Debloat { command } => match command.unwrap_or(DebloatCommand::Show) {
            DebloatCommand::Show => {
                client
                    .get_and_emit::<DebloatStatus>(out, "/api/system/debloat", |d| {
                        render_kv_card(
                            "Debloat",
                            &[
                                (
                                    "Tier 1 / Tier 2",
                                    format!("{} / {}", d.tier1_enabled, d.tier2_enabled),
                                ),
                                ("Reclaimed PSS", format!("{:.1} MB", d.reclaimed_pss_mb)),
                                ("Targets", d.targets.len().to_string()),
                            ],
                            out.no_color,
                        )
                    })
                    .await
            }
            DebloatCommand::Set {
                tier1,
                tier2,
                target_id,
                disabled,
            } => {
                let req = DebloatUpdateRequest {
                    tier1_enabled: tier1,
                    tier2_enabled: tier2,
                    target_id,
                    disabled,
                };
                client
                    .mutate_and_emit(
                        out,
                        Method::PUT,
                        "/api/system/debloat",
                        Some(&req),
                        None,
                        Some("Disables Android stock packages (Tier 2 disables BLE recovery)"),
                        Some((
                            "apply system debloat changes".into(),
                            "Tier 2 disables cn.kte.mifi / BLE recovery services",
                        )),
                        |d: &DebloatStatus| {
                            format!("Debloat updated (reclaimed {:.1} MB)", d.reclaimed_pss_mb)
                        },
                    )
                    .await
            }
        },
        SystemCommand::Lcd { command } => match command.unwrap_or(LcdCommand::Show) {
            LcdCommand::Show => {
                client
                    .get_and_emit::<LcdSettings>(out, "/api/lcd/settings", |l| {
                        render_kv_card(
                            "On-Device LCD",
                            &[
                                ("OTP Overlay", l.otp_overlay_enabled.to_string()),
                                ("Stealth", l.stealth.to_string()),
                                ("Brightness", l.brightness.to_string()),
                                ("Screen Timeout", format!("{}s", l.screen_timeout_s)),
                            ],
                            out.no_color,
                        )
                    })
                    .await
            }
            LcdCommand::Set {
                otp_overlay,
                stealth,
                brightness,
                timeout_s,
            } => {
                let req = LcdSettingsUpdateRequest {
                    otp_overlay_enabled: otp_overlay,
                    stealth,
                    brightness,
                    screen_timeout_s: timeout_s,
                };
                let lcd: LcdSettings = client.put_json("/api/lcd/settings", &req).await?;
                out.emit_data(&lcd, |l| {
                    format!(
                        "LCD updated: stealth={} brightness={}",
                        l.stealth, l.brightness
                    )
                })
            }
        },
        SystemCommand::Scheduler { command } => match command.unwrap_or(SchedulerCommand::Show) {
            SchedulerCommand::Show => {
                client
                    .get_and_emit::<SchedulerConfig>(out, "/api/services/scheduler", |c| {
                        format!(
                            "nightly_reboot={} time={} tz={} next={}",
                            c.nightly_reboot_enabled,
                            c.nightly_reboot_time,
                            c.timezone,
                            c.next_run_at.as_deref().unwrap_or("-")
                        )
                    })
                    .await
            }
            SchedulerCommand::Set {
                enabled,
                time,
                timezone,
            } => {
                let req = SchedulerUpdateRequest {
                    nightly_reboot_enabled: enabled,
                    nightly_reboot_time: time,
                    timezone,
                    rules: None,
                };
                let s: SchedulerConfig = client.put_json("/api/services/scheduler", &req).await?;
                out.emit_data(&s, |c| {
                    format!(
                        "Scheduler updated: enabled={} time={}",
                        c.nightly_reboot_enabled, c.nightly_reboot_time
                    )
                })
            }
        },
    }
}

pub fn run_completion(args: CompletionArgs) -> CliResult<()> {
    let mut cmd = Cli::command();
    generate(args.shell, &mut cmd, "linklan", &mut io::stdout());
    Ok(())
}
