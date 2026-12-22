use std::ops::ControlFlow;
use std::time::Duration;

use clap::Subcommand;
use linklan_types::redact::LogRedactor;
use linklan_types::{
    EsimActionResponse, EsimDownloadAcceptedResponse, EsimDownloadPhase, EsimDownloadRequest,
    EsimNotificationFlushResponse, EsimNotificationsResponse, EsimProfile, EuiccInfo,
    SetEsimNicknameRequest, SseEvent,
};
use reqwest::Method;

use crate::client::Client;
use crate::error::CliResult;
use crate::output::{render_table, OutputConfig, OutputMode};
use crate::sse;

pub const DEFAULT_ESIM_WATCH_TIMEOUT_S: u64 = 180;

#[derive(Debug, Subcommand)]
pub enum EsimCommand {
    /// List Slot 1 eUICC info and installed profiles (ICCID/EID masked unless --reveal)
    List,
    /// Enable an installed eSIM profile
    Enable { iccid: String },
    /// Disable an active eSIM profile
    Disable { iccid: String },
    /// Rename an eSIM profile nickname
    Rename { iccid: String, name: String },
    /// Permanently delete a disabled eSIM profile (typed ICCID confirmation)
    Delete {
        iccid: String,
        #[arg(long)]
        confirm_iccid: Option<String>,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Download a new eSIM profile via LPA activation code (auto Idempotency-Key + live progress)
    Download {
        /// LPA activation code (LPA:1$...)
        lpa: String,
        #[arg(long)]
        confirmation_code: Option<String>,
        #[arg(long)]
        ppr_confirmed: bool,
        #[arg(long)]
        idempotency_key: Option<String>,
        /// Do not stream EsimProgress SSE updates after accepted response
        #[arg(long)]
        no_watch: bool,
        /// SSE watch timeout after accepted download (e.g. 180s, 5m)
        #[arg(long)]
        timeout: Option<String>,
    },
    /// List or flush pending eUICC notifications
    Notifications {
        /// Flush pending notifications to SM-DP+
        #[arg(long)]
        flush: bool,
    },
}

pub fn mask_euicc_info(info: &mut EuiccInfo) {
    info.eid = info.eid_masked.clone();
    if let Some(active) = info.active_iccid.as_mut() {
        *active = LogRedactor::mask_iccid(active);
    }
    for p in &mut info.profiles {
        p.iccid = p.iccid_masked.clone();
    }
}

pub async fn run_esim(client: &Client, out: &OutputConfig, command: EsimCommand) -> CliResult<()> {
    match command {
        EsimCommand::List => {
            let mut info: EuiccInfo = client.get_json("/api/esim/euicc").await?;
            if !out.reveal {
                mask_euicc_info(&mut info);
            }
            out.emit_data(&info, |i| {
                let rows: Vec<Vec<String>> = i
                    .profiles
                    .iter()
                    .map(|p| {
                        vec![
                            p.iccid.clone(),
                            format!("{:?}", p.state),
                            p.service_provider_name.clone(),
                            p.nickname.clone().unwrap_or_else(|| "-".into()),
                            format!("{:?}", p.profile_class),
                        ]
                    })
                    .collect();
                format!(
                    "eUICC Slot {} | EID: {} | pending_notifications={}\n{}",
                    i.slot,
                    i.eid,
                    i.pending_notifications_count,
                    render_table(
                        &["ICCID", "STATE", "PROVIDER", "NICKNAME", "CLASS"],
                        &rows,
                        out.no_color
                    )
                )
            })
        }
        EsimCommand::Enable { iccid } => {
            let path = format!("/api/esim/profiles/{iccid}/enable");
            client
                .mutate_and_emit(
                    out,
                    Method::POST,
                    &path,
                    None::<&()>,
                    None,
                    Some("Switches active eSIM profile and drops current cellular WAN"),
                    Some((
                        format!("enable eSIM profile {}", LogRedactor::mask_iccid(&iccid)),
                        "Switches cellular SIM profile and temporarily drops cellular WAN",
                    )),
                    |r: &EsimActionResponse| r.message.clone(),
                )
                .await
        }
        EsimCommand::Disable { iccid } => {
            let path = format!("/api/esim/profiles/{iccid}/disable");
            client
                .mutate_and_emit(
                    out,
                    Method::POST,
                    &path,
                    None::<&()>,
                    None,
                    Some("Disables eSIM profile and drops cellular WAN"),
                    Some((
                        format!("disable eSIM profile {}", LogRedactor::mask_iccid(&iccid)),
                        "Drops cellular WAN until another profile is enabled",
                    )),
                    |r: &EsimActionResponse| r.message.clone(),
                )
                .await
        }
        EsimCommand::Rename { iccid, name } => {
            let res: EsimProfile = client
                .patch_json(
                    &format!("/api/esim/profiles/{iccid}"),
                    &SetEsimNicknameRequest { nickname: name },
                )
                .await?;
            out.emit_data(&res, |p| {
                format!(
                    "Renamed {} -> {}",
                    p.iccid_masked,
                    p.nickname.as_deref().unwrap_or("")
                )
            })
        }
        EsimCommand::Delete {
            iccid,
            confirm_iccid,
            idempotency_key,
        } => {
            let path = format!("/api/esim/profiles/{iccid}");
            if client.dry_run_if(
                out,
                "DELETE",
                &path,
                None,
                Some("PERMANENTLY deletes disabled eSIM profile from eUICC"),
            )? {
                return Ok(());
            }
            client.guard_typed(
                out,
                format!(
                    "permanently delete eSIM profile {}",
                    LogRedactor::mask_iccid(&iccid)
                ),
                "Profile deletion is permanent and cannot be undone without a new eSIM",
                iccid.clone(),
                "--confirm-iccid",
                confirm_iccid.as_deref(),
            )?;
            let res: EsimActionResponse = client
                .delete_json(&path, idempotency_key.as_deref())
                .await?;
            out.emit_data(&res, |r| r.message.clone())
        }
        EsimCommand::Download {
            lpa,
            confirmation_code,
            ppr_confirmed,
            idempotency_key,
            no_watch,
            timeout,
        } => {
            let watch_timeout = timeout
                .as_deref()
                .map(sse::parse_duration_arg)
                .transpose()?
                .unwrap_or(Duration::from_secs(DEFAULT_ESIM_WATCH_TIMEOUT_S));
            let req = EsimDownloadRequest {
                activation_code: lpa,
                confirmation_code,
                ppr_confirmed,
            };
            if client.dry_run_if(
                out,
                "POST",
                "/api/esim/download",
                serde_json::to_value(&req).ok(),
                Some("Consumes one-time SM-DP+ activation code and installs onto Slot 1"),
            )? {
                return Ok(());
            }
            client.guard_destructive(
                out,
                "download and install eSIM profile",
                "Consumes a one-time SM-DP+ activation code",
            )?;
            let accepted: EsimDownloadAcceptedResponse = client
                .post_json_with_idempotency(
                    "/api/esim/download",
                    Some(&req),
                    idempotency_key.as_deref(),
                )
                .await?;
            if no_watch || out.mode == OutputMode::Json {
                return out.emit_data(&accepted, |a| {
                    format!(
                        "eSIM download started (session={}, phase={:?})",
                        a.session_id, a.phase
                    )
                });
            }
            eprintln!(
                "eSIM download session {} started ({:?})...",
                accepted.session_id, accepted.phase
            );
            let sid = accepted.session_id.clone();
            sse::watch_typed_events(client, "esim", watch_timeout, true, |ev| {
                if let SseEvent::EsimProgress(p) = ev {
                    if p.session_id == sid {
                        eprintln!(
                            "[{}/{}] {:?}: {}",
                            p.step, p.total_steps, p.phase, p.phase_label
                        );
                        if matches!(
                            p.phase,
                            EsimDownloadPhase::Complete
                                | EsimDownloadPhase::Cancelled
                                | EsimDownloadPhase::Error
                        ) {
                            return ControlFlow::Break(());
                        }
                    }
                }
                ControlFlow::Continue(())
            })
            .await?;
            out.emit_data(&accepted, |a| {
                format!("eSIM session {} finished", a.session_id)
            })
        }
        EsimCommand::Notifications { flush: true } => {
            let res: EsimNotificationFlushResponse = client
                .post_json("/api/esim/notifications/flush", None::<&()>)
                .await?;
            out.emit_data(&res, |r| {
                format!(
                    "Flushed={} remaining={} failed={}",
                    r.flushed, r.remaining, r.failed
                )
            })
        }
        EsimCommand::Notifications { flush: false } => {
            client
                .get_and_emit::<EsimNotificationsResponse>(out, "/api/esim/notifications", |n| {
                    let rows: Vec<Vec<String>> = n
                        .notifications
                        .iter()
                        .map(|x| {
                            vec![
                                x.seq_number.to_string(),
                                format!("{:?}", x.profile_management_operation),
                                x.iccid_masked.clone(),
                                x.notification_address.clone(),
                                x.attempts.to_string(),
                            ]
                        })
                        .collect();
                    render_table(
                        &["SEQ", "OP", "ICCID", "ADDRESS", "ATTEMPTS"],
                        &rows,
                        out.no_color,
                    )
                })
                .await
        }
    }
}
