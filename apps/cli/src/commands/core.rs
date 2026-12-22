use std::ops::ControlFlow;

use clap::Args;
use linklan_types::{
    BootstrapSnapshot, RouterStatus, SignalQuality, SmsThreadsResponse, SseEvent, TelemetryHistory,
};
use serde_json::json;

use crate::client::Client;
use crate::error::{CliError, CliResult};
use crate::output::{format_uptime, render_kv_card, render_table, OutputConfig, OutputMode};
use crate::redact;
use crate::sse::{self, SseItem, SseStreamOptions, StreamNotification};

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Fetch full single-RTT /api/bootstrap snapshot
    #[arg(long)]
    pub full: bool,
    /// Fetch warm /api/telemetry/history ring
    #[arg(long)]
    pub history: bool,
}

#[derive(Debug, Args)]
pub struct WatchArgs {
    /// Filter event types (comma-separated: telemetry,power,clients,esim,sms,ota,lcd,wan)
    #[arg(long = "type", value_delimiter = ',')]
    pub types: Vec<String>,
    /// Exit after receiving a single matching event
    #[arg(long)]
    pub once: bool,
    /// Exit after receiving N matching events
    #[arg(long)]
    pub limit: Option<usize>,
    /// Maximum time to listen (e.g. 30s, 2m, 500ms)
    #[arg(long)]
    pub timeout: Option<String>,
    /// Emit raw newline-delimited JSON events
    #[arg(long)]
    pub ndjson: bool,
    /// Resume stream from a specific Last-Event-ID
    #[arg(long)]
    pub last_event_id: Option<String>,
    /// Do not reconnect automatically on stream EOF/error
    #[arg(long)]
    pub no_reconnect: bool,
}

#[derive(Debug, Args)]
pub struct OtpArgs {
    /// Wait for a newly arriving OTP via SSE (e.g. 60s)
    #[arg(long)]
    pub wait: Option<String>,
}

pub async fn run_status(client: &Client, out: &OutputConfig, args: StatusArgs) -> CliResult<()> {
    if args.full {
        return client
            .get_and_emit::<BootstrapSnapshot>(out, "/api/bootstrap", |b| {
                format!(
                    "{}\n\nSummary: clients={} (blocked={}), highest_temp={:.1}C ({:?}), ota_trial={:?}, plugins={}, vpns={}",
                    render_status_card(&b.status, out),
                    b.clients.total_count,
                    b.clients.blocked_count,
                    b.thermals.highest_temp_c,
                    b.thermals.overall_severity,
                    b.ota.trial_status,
                    b.plugins.as_ref().map_or(0, Vec::len),
                    b.tunnels.as_ref().map_or(0, Vec::len),
                )
            })
            .await;
    }
    if args.history {
        return client
            .get_and_emit::<TelemetryHistory>(out, "/api/telemetry/history", |h| {
                let rows: Vec<Vec<String>> = h
                    .samples
                    .iter()
                    .rev()
                    .take(20)
                    .map(|s| {
                        vec![
                            s.timestamp.clone(),
                            format!("{:?}", s.signal_quality),
                            format!("{:.1}", s.rsrp),
                            format!("{:.1}", s.sinr),
                            format!("{:.1}/{:.1}", s.dl_mbps, s.ul_mbps),
                            s.ca_summary.clone(),
                        ]
                    })
                    .collect();
                render_table(
                    &["TIMESTAMP", "SIGNAL", "RSRP", "SINR", "DL/UL Mbps", "CA"],
                    &rows,
                    out.no_color,
                )
            })
            .await;
    }

    let status: RouterStatus = client.get_json("/api/status").await?;
    if out.quiet {
        println!("{}", status.device_name);
        return Ok(());
    }
    out.emit_data(&status, |s| render_status_card(s, out))
}

pub fn render_status_card(s: &RouterStatus, out: &OutputConfig) -> String {
    let quality = match s.signal_quality {
        SignalQuality::Strong => out.paint("1;32", "Strong"),
        SignalQuality::Good => out.paint("32", "Good"),
        SignalQuality::Fair => out.paint("33", "Fair"),
        SignalQuality::Weak => out.paint("31", "Weak"),
    };
    let wan = s
        .active_wan
        .map_or_else(|| "Cellular".into(), |w| format!("{w:?}"));
    let sc = if s.enable_sc {
        format!("SmartCap {}%", s.sc_tuisoc)
    } else {
        "Uncapped".into()
    };
    render_kv_card(
        &format!("{} Status", s.device_name),
        &[
            ("Version", format!("{} (slot {})", s.version, s.active_slot)),
            (
                "Carrier",
                format!(
                    "{} ({}, SIM {})",
                    s.carrier_name, s.network_mode, s.sim_slot
                ),
            ),
            (
                "Signal",
                format!(
                    "{quality} | RSRP {:.1} dBm | SINR {:.1} dB | {}",
                    s.rsrp, s.sinr, s.ca_summary
                ),
            ),
            (
                "Throughput",
                format!("DL {:.2} Mbps / UL {:.2} Mbps", s.dl_mbps, s.ul_mbps),
            ),
            (
                "WAN",
                format!(
                    "{wan} (IP: {}, failover: {})",
                    s.wan_ip.as_deref().unwrap_or("-"),
                    s.wan_failover_active.unwrap_or(false)
                ),
            ),
            (
                "Battery",
                format!("{}% ({:?}, {sc})", s.battery_pct, s.charging_state),
            ),
            (
                "Network",
                format!(
                    "clients={} | LAN {} | USB {} | TS {} | DoH {}",
                    s.clients_count,
                    s.lan_ip,
                    s.usb_ip,
                    if s.tailscale_connected {
                        s.tailscale_ip.as_deref().unwrap_or("connected")
                    } else {
                        "down"
                    },
                    if s.doh_enabled { "on" } else { "off" }
                ),
            ),
            ("Uptime", format_uptime(s.uptime_s)),
        ],
        out.no_color,
    )
}

pub async fn run_watch(client: &Client, out: &OutputConfig, args: WatchArgs) -> CliResult<()> {
    let timeout = args
        .timeout
        .as_deref()
        .map(sse::parse_duration_arg)
        .transpose()?;
    let opts = SseStreamOptions {
        types: args.types,
        once: args.once,
        limit: args.limit,
        timeout,
        reconnect: !args.no_reconnect,
        last_event_id: args.last_event_id,
        ..Default::default()
    };
    let emit_json = args.ndjson || out.mode == OutputMode::Json;

    sse::stream_events(client, opts, |notif| {
        match notif {
            StreamNotification::HealthChanged(state) if !emit_json && !out.quiet => {
                eprintln!("[stream] {}", state.as_str());
            }
            StreamNotification::Item(SseItem::Lagged(n)) if !out.quiet => {
                eprintln!("[stream] lagged {n} events");
            }
            StreamNotification::Item(SseItem::Event {
                id,
                event,
                data,
                parsed,
            }) => {
                if emit_json {
                    if let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&data) {
                        if !out.reveal {
                            mask_sse_json_if_sms(&mut val);
                        }
                        if let Some(fields) = &out.fields {
                            val = crate::output::project_fields(&val, fields);
                        }
                        if let Ok(line) = serde_json::to_string(&val) {
                            println!("{line}");
                        }
                    } else {
                        println!(
                            "{}",
                            json!({ "id": id, "event": event, "data": redact::redact_text(&data) })
                        );
                    }
                } else if let Some(ev) = parsed {
                    println!("{}", format_sse_human(&ev, out));
                } else {
                    println!(
                        "[{}] {}",
                        event.as_deref().unwrap_or("event"),
                        redact::redact_text(&data)
                    );
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .await?;
    Ok(())
}

fn mask_sse_json_if_sms(val: &mut serde_json::Value) {
    if val.get("type").and_then(|v| v.as_str()) != Some("SmsReceived") {
        return;
    }
    if let Some(msg) = val
        .pointer_mut("/data/message")
        .and_then(|v| v.as_object_mut())
    {
        if let Some(body) = msg
            .get("body")
            .and_then(|v| v.as_str())
            .map(redact::mask_sms_body)
        {
            msg.insert("body".into(), serde_json::Value::String(body));
        }
        if let Some(addr) = msg
            .get("address")
            .and_then(|v| v.as_str())
            .map(redact::mask_phone)
        {
            msg.insert("address".into(), serde_json::Value::String(addr));
        }
    }
}

fn format_sse_human(ev: &SseEvent, out: &OutputConfig) -> String {
    match ev {
        SseEvent::Telemetry(t) => format!(
            "[Telemetry] {} {:?} RSRP={:.1} SINR={:.1} DL={:.1}Mbps UL={:.1}Mbps ({})",
            t.timestamp, t.signal_quality, t.rsrp, t.sinr, t.dl_mbps, t.ul_mbps, t.ca_summary
        ),
        SseEvent::Power(p) => format!(
            "[Power] {} bat={}% {:?} {:.1}W sc={}({}%) max_temp={:.1}C",
            p.timestamp,
            p.battery_pct,
            p.charging_state,
            p.charging_watts,
            p.enable_sc,
            p.sc_tuisoc,
            p.highest_temp_c
        ),
        SseEvent::Clients(c) => format!(
            "[Clients] {} total={} wifi={} usb={}",
            c.timestamp, c.total_count, c.wifi_count, c.usb_count
        ),
        SseEvent::EsimProgress(e) => format!(
            "[EsimProgress] session={} phase={:?} step={}/{} {}",
            e.session_id, e.phase, e.step, e.total_steps, e.phase_label
        ),
        SseEvent::SmsReceived(s) => {
            let from = if out.reveal {
                s.message.address.clone()
            } else {
                redact::mask_phone(&s.message.address)
            };
            let body = if out.reveal {
                s.message.body.clone()
            } else {
                redact::mask_sms_body(&s.message.body)
            };
            format!(
                "[SmsReceived] from={from} otp={} unread={} body={body}",
                s.otp_code.as_deref().unwrap_or("-"),
                s.unread_count
            )
        }
        SseEvent::OtaState(o) => format!(
            "[OtaState] slot={} trial={:?} remaining={}s",
            o.active_slot, o.trial_status, o.trial_seconds_remaining
        ),
        SseEvent::LcdSettings(l) => format!(
            "[LcdSettings] otp_overlay={} stealth={} brightness={} timeout={}s",
            l.otp_overlay_enabled, l.stealth, l.brightness, l.screen_timeout_s
        ),
        SseEvent::WanState(w) => format!(
            "[WanState] active={:?} mode={:?} failover={} captive={:?}",
            w.active_wan, w.mode, w.failover_active, w.captive_state
        ),
        SseEvent::ControlsEvent(c) => format!(
            "[ControlsEvent] kind={:?} preset={:?} intercept={} cmd={} feedback={}",
            c.kind,
            c.preset,
            c.intercept_power_button,
            c.command.as_deref().unwrap_or("-"),
            c.feedback.as_deref().unwrap_or("-")
        ),
        SseEvent::RouterAlert(a) => format!(
            "[RouterAlert] {} [{}] {}: {}",
            a.timestamp, a.alert.severity, a.alert.title, a.alert.message
        ),
    }
}

pub async fn run_otp(client: &Client, out: &OutputConfig, args: OtpArgs) -> CliResult<()> {
    if let Some(wait_raw) = args.wait {
        let wait_dur = sse::parse_duration_arg(&wait_raw)?;
        let (code, address, ts) = sse::wait_for_otp(client, wait_dur, true)
            .await?
            .ok_or_else(|| {
                CliError::Unreachable(format!("timed out after {wait_raw} waiting for an OTP SMS"))
            })?;
        return emit_otp_result(out, &code, &address, &ts);
    }

    let threads: SmsThreadsResponse = client.get_json("/api/sms").await?;
    let msg = threads
        .threads
        .iter()
        .flat_map(|t| t.messages.iter())
        .filter(|m| m.otp_code.is_some())
        .max_by(|a, b| a.timestamp.cmp(&b.timestamp))
        .ok_or_else(|| {
            CliError::Usage("no OTP code found in recent SMS threads; use `linklan otp --wait 60s` to wait for incoming OTP".into())
        })?;
    emit_otp_result(
        out,
        msg.otp_code.as_deref().unwrap_or(""),
        &msg.address,
        &msg.timestamp,
    )
}

fn emit_otp_result(
    out: &OutputConfig,
    code: &str,
    address: &str,
    timestamp: &str,
) -> CliResult<()> {
    if out.quiet {
        println!("{code}");
        return Ok(());
    }
    let display_addr = if out.reveal {
        address.to_string()
    } else {
        redact::mask_phone(address)
    };
    let doc = json!({ "otp_code": code, "from": display_addr, "timestamp": timestamp });
    out.emit_data(&doc, |_| {
        format!("{code}  (from {display_addr} at {timestamp})")
    })
}
