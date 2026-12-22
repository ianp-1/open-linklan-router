use clap::Subcommand;
use linklan_types::{
    DeleteSmsResponse, MarkSmsReadRequest, SendSmsRequest, SmsForwardTestRequest,
    SmsForwardTestResponse, SmsForwardingConfig, SmsMessage, SmsThreadsResponse,
};
use reqwest::Method;
use serde_json::json;

use crate::client::Client;
use crate::error::{CliError, CliResult};
use crate::output::{render_kv_card, render_table, OutputConfig};
use crate::redact;

#[derive(Debug, Subcommand)]
pub enum SmsCommand {
    /// List threaded SMS messages (bodies masked unless --reveal)
    List {
        /// Show only threads with unread messages
        #[arg(long)]
        unread: bool,
    },
    /// Send an outbound SMS (auto X-Idempotency-Key)
    Send {
        /// Recipient phone number
        to: String,
        /// Message text
        text: String,
        /// Optional SIM slot (0 or 1)
        #[arg(long)]
        slot: Option<u8>,
        /// Optional idempotency key for safe manual retries
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Mark a thread or message as read
    Read {
        #[arg(long)]
        thread: Option<String>,
        #[arg(long)]
        message: Option<String>,
    },
    /// Delete an SMS message or thread (irreversible)
    Delete {
        #[arg(long)]
        thread: Option<String>,
        #[arg(long)]
        message: Option<String>,
    },
    /// Manage SMS forwarding sinks
    Forwarding {
        #[command(subcommand)]
        command: SmsForwardingCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum SmsForwardingCommand {
    Show,
    Set {
        #[arg(long)]
        enabled: bool,
        #[arg(long, default_value_t = true)]
        extract_otp: bool,
        #[arg(long)]
        bark_url: Option<String>,
        #[arg(long)]
        ntfy_topic_url: Option<String>,
        #[arg(long)]
        webhook_url: Option<String>,
    },
    Test {
        #[arg(long)]
        sink: Option<String>,
    },
}

pub fn mask_sms_threads(resp: &mut SmsThreadsResponse) {
    for t in &mut resp.threads {
        t.address = redact::mask_phone(&t.address);
        for m in &mut t.messages {
            m.address = redact::mask_phone(&m.address);
            m.body = redact::mask_sms_body(&m.body);
        }
    }
}

pub async fn run_sms(client: &Client, out: &OutputConfig, command: SmsCommand) -> CliResult<()> {
    match command {
        SmsCommand::List { unread } => {
            let mut resp: SmsThreadsResponse = client.get_json("/api/sms").await?;
            if unread {
                resp.threads.retain(|t| t.unread_count > 0);
            }
            if !out.reveal {
                mask_sms_threads(&mut resp);
            }
            out.emit_data(&resp, |r| {
                let rows: Vec<Vec<String>> = r
                    .threads
                    .iter()
                    .map(|t| {
                        let preview = t
                            .messages
                            .last()
                            .map(|m| {
                                if out.reveal {
                                    m.body.chars().take(48).collect()
                                } else {
                                    m.body.clone()
                                }
                            })
                            .unwrap_or_default();
                        vec![
                            t.thread_id.clone(),
                            t.address.clone(),
                            t.unread_count.to_string(),
                            t.latest_otp_code.clone().unwrap_or_else(|| "-".into()),
                            t.last_message_at.clone(),
                            preview,
                        ]
                    })
                    .collect();
                render_table(
                    &["THREAD", "ADDRESS", "UNREAD", "OTP", "LAST AT", "BODY"],
                    &rows,
                    out.no_color,
                )
            })
        }
        SmsCommand::Send {
            to,
            text,
            slot,
            idempotency_key,
        } => {
            let req = SendSmsRequest {
                recipient: to.clone(),
                body: text,
                slot,
            };
            if client.dry_run_if(
                out,
                "POST",
                "/api/sms",
                serde_json::to_value(&req).ok(),
                Some("Sends an external carrier SMS (may incur billing)"),
            )? {
                return Ok(());
            }
            client.guard_destructive(
                out,
                format!("send SMS to {}", redact::mask_phone(&to)),
                "Sends an outbound carrier SMS with external side effects",
            )?;
            let sent: SmsMessage = client
                .post_json_with_idempotency("/api/sms", Some(&req), idempotency_key.as_deref())
                .await?;
            if out.quiet {
                println!("{}", sent.id);
                return Ok(());
            }
            out.emit_data(&sent, |m| {
                format!(
                    "Queued SMS {} to {} ({:?}, {} segments)",
                    m.id,
                    if out.reveal {
                        m.address.clone()
                    } else {
                        redact::mask_phone(&m.address)
                    },
                    m.delivery_status,
                    m.segments
                )
            })
        }
        SmsCommand::Read { thread, message } => {
            if thread.is_none() && message.is_none() {
                return Err(CliError::Usage("specify --thread or --message".into()));
            }
            let req = MarkSmsReadRequest {
                thread_id: thread,
                message_id: message,
            };
            client
                .mutate_and_emit(
                    out,
                    Method::POST,
                    "/api/sms/read",
                    Some(&req),
                    None,
                    None,
                    None,
                    |r: &SmsThreadsResponse| {
                        format!("Marked read (remaining unread: {})", r.total_unread)
                    },
                )
                .await
        }
        SmsCommand::Delete { thread, message } => {
            let mut qs = Vec::new();
            if let Some(t) = &thread {
                qs.push(format!("thread_id={t}"));
            }
            if let Some(m) = &message {
                qs.push(format!("message_id={m}"));
            }
            if qs.is_empty() {
                return Err(CliError::Usage("specify --thread or --message".into()));
            }
            let path = format!("/api/sms?{}", qs.join("&"));
            client
                .mutate_and_emit(
                    out,
                    Method::DELETE,
                    &path,
                    None::<&()>,
                    None,
                    Some("Permanently deletes SMS messages from device storage"),
                    Some((
                        format!("delete SMS ({})", qs.join(", ")),
                        "Irreversible deletion of SMS messages",
                    )),
                    |r: &DeleteSmsResponse| format!("Deleted {} SMS message(s)", r.deleted_count),
                )
                .await
        }
        SmsCommand::Forwarding { command } => match command {
            SmsForwardingCommand::Show => {
                client
                    .get_and_emit::<SmsForwardingConfig>(out, "/api/services/sms-forwarding", |c| {
                        render_kv_card(
                            "SMS Forwarding",
                            &[
                                ("Enabled", c.enabled.to_string()),
                                ("Extract OTP", c.extract_otp.to_string()),
                                ("Bark", c.sinks.bark.enabled.to_string()),
                                ("ntfy", c.sinks.ntfy.enabled.to_string()),
                                ("Webhook", c.sinks.webhook.enabled.to_string()),
                                ("SMTP", c.sinks.smtp.enabled.to_string()),
                                (
                                    "Retry Queue",
                                    format!(
                                        "{}/{}",
                                        c.retry_queue.pending_count, c.retry_queue.max_entries
                                    ),
                                ),
                            ],
                            out.no_color,
                        )
                    })
                    .await
            }
            SmsForwardingCommand::Set {
                enabled,
                extract_otp,
                bark_url,
                ntfy_topic_url,
                webhook_url,
            } => {
                let payload = json!({
                    "enabled": enabled, "extract_otp": extract_otp,
                    "bark_enabled": bark_url.as_ref().map(|_| true), "bark_url": bark_url,
                    "ntfy_enabled": ntfy_topic_url.as_ref().map(|_| true), "ntfy_topic_url": ntfy_topic_url,
                    "webhook_enabled": webhook_url.as_ref().map(|_| true), "webhook_url": webhook_url,
                });
                client
                    .mutate_and_emit(
                        out,
                        Method::PUT,
                        "/api/services/sms-forwarding",
                        Some(&payload),
                        None,
                        None,
                        None,
                        |c: &SmsForwardingConfig| {
                            format!("SMS forwarding updated (enabled={})", c.enabled)
                        },
                    )
                    .await
            }
            SmsForwardingCommand::Test { sink } => {
                let res: SmsForwardTestResponse = client
                    .post_json(
                        "/api/services/sms-forwarding/test",
                        Some(&SmsForwardTestRequest { sink }),
                    )
                    .await?;
                out.emit_data(&res, |r| {
                    format!("Forward test ({}): ok={} - {}", r.sink, r.ok, r.message)
                })
            }
        },
    }
}
