use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use linklan_modem::ber::{encode_tlv, extract_notifications, find_child_bytes, parse_tlv};

use super::apdu::EuiccApdu;
use super::direct::{get_smdp_client_impl, is_es10x_ok, send_isdr_tlv};
use super::sgp22::{encode_min_der_uint, Slot1RoutingGuard};
use super::{check_isdr_access, EsimService, B64};
use crate::error::{AppError, AppResult};
use crate::types::EsimNotificationFlushResponse;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundFlushOutcome {
    Drained,
    Busy,
    RetryLater,
}

pub(crate) async fn list_notifications_meta(
    apdu: &EuiccApdu,
    ch: Option<u8>,
) -> AppResult<Vec<u8>> {
    let bf28 = encode_tlv(0xBF28, &[]);
    let bf2b = encode_tlv(0xBF2B, &[]);
    let res = match ch {
        Some(c) => apdu.transmit_es10x(c, &bf28).await,
        None => send_isdr_tlv(apdu, &bf28).await,
    };
    match res {
        Ok(raw) => Ok(raw),
        Err(e) if EuiccApdu::is_wedged_channel_error(&e) => Err(e),
        Err(_) => match ch {
            Some(c) => apdu.transmit_es10x(c, &bf2b).await,
            None => send_isdr_tlv(apdu, &bf2b).await,
        },
    }
}

pub fn extract_pending_notification_tlv(raw: &[u8]) -> AppResult<Vec<u8>> {
    let (tag, val, _) = parse_tlv(raw)?;
    if matches!(tag, 0xBF37 | 0x30) {
        return Ok(raw.to_vec());
    }
    if tag != 0xBF2B {
        return Err(AppError::bad_request(format!(
            "expected RetrieveNotificationsListResponse 0xBF2B, got 0x{tag:X}"
        )));
    }
    if let Some(err_bytes) = find_child_bytes(val, 0xA1) {
        return Err(AppError::bad_request(format!(
            "eUICC RetrieveNotificationsList error: 0x{}",
            hex::encode_upper(err_bytes)
        )));
    }
    let Some(a0) = find_child_bytes(val, 0xA0) else {
        return Err(AppError::bad_request(
            "BF2B response missing notification list 0xA0",
        ));
    };
    let mut cursor = a0;
    while !cursor.is_empty() {
        let (child_tag, _, rest) = parse_tlv(cursor)?;
        let span_len = cursor.len() - rest.len();
        if matches!(child_tag, 0xBF37 | 0x30) {
            return Ok(cursor[..span_len].to_vec());
        }
        cursor = rest;
    }
    Err(AppError::bad_request(
        "BF2B notification list contained no signed BF37 or 0x30 notification",
    ))
}

pub(crate) async fn flush_with_apdu_impl(
    svc: &EsimService,
    apdu: &EuiccApdu,
) -> AppResult<EsimNotificationFlushResponse> {
    let smdp = get_smdp_client_impl(svc).await?;
    let list_raw = list_notifications_meta(apdu, None).await?;
    let notifs = extract_notifications(&list_raw)?;
    let (mut flushed, mut failed) = (0usize, 0usize);

    for n in &notifs {
        let seq_der = encode_min_der_uint(n.seq_number);
        let ret_req = encode_tlv(0xBF2B, &encode_tlv(0xA0, &encode_tlv(0x80, &seq_der)));
        let pending_tlv = match send_isdr_tlv(apdu, &ret_req)
            .await
            .and_then(|raw| extract_pending_notification_tlv(&raw))
        {
            Ok(tlv) => tlv,
            Err(err) => {
                failed += 1;
                record_notif_error(svc, n.seq_number, err.to_string()).await;
                continue;
            }
        };
        match smdp
            .handle_notification(&n.address, &B64.encode(&pending_tlv))
            .await
        {
            Ok(()) => {
                // Remove notification (BF30) ONLY after SM-DP+ 2xx/non-Failed ack.
                let rm_req = encode_tlv(0xBF30, &encode_tlv(0x80, &seq_der));
                if is_es10x_ok(&send_isdr_tlv(apdu, &rm_req).await?, 0xBF30) {
                    flushed += 1;
                    svc.notif_attempts.lock().await.remove(&n.seq_number);
                } else {
                    failed += 1;
                    record_notif_error(
                        svc,
                        n.seq_number,
                        "eUICC refused RemoveNotificationFromList (BF30)".into(),
                    )
                    .await;
                }
            }
            Err(err) => {
                failed += 1;
                record_notif_error(svc, n.seq_number, err.to_string()).await;
            }
        }
    }
    Ok(EsimNotificationFlushResponse {
        flushed,
        remaining: notifs.len().saturating_sub(flushed),
        failed,
    })
}

async fn record_notif_error(svc: &EsimService, seq_number: u64, msg: String) {
    let mut att = svc.notif_attempts.lock().await;
    let entry = att.entry(seq_number).or_insert((0, None));
    entry.0 += 1;
    entry.1 = Some(msg);
}

pub async fn try_background_flush_once(svc: &EsimService) -> BackgroundFlushOutcome {
    let Ok(_isdr) = svc.isdr_apdu_lock.try_lock() else {
        return BackgroundFlushOutcome::Busy;
    };
    if check_isdr_access(&svc.lock, true).await.is_err() {
        return BackgroundFlushOutcome::Busy;
    }
    let guard = Slot1RoutingGuard::acquire(&svc.runner).await;
    let res = flush_with_apdu_impl(svc, &svc.apdu).await;
    guard.restore().await;
    match res {
        Ok(report) => {
            if report.flushed > 0 {
                svc.invalidate_cache();
                svc.logs.push(
                    "INFO",
                    "esim::sgp22",
                    &format!(
                        "background notification sync flushed {} ({} remaining, {} failed)",
                        report.flushed, report.remaining, report.failed
                    ),
                );
            }
            if report.remaining == 0 {
                svc.flush_pending.store(false, Ordering::Release);
                BackgroundFlushOutcome::Drained
            } else {
                BackgroundFlushOutcome::RetryLater
            }
        }
        Err(_) => BackgroundFlushOutcome::RetryLater,
    }
}

pub fn spawn_notification_worker(svc: Arc<EsimService>) -> tokio::task::JoinHandle<()> {
    const INITIAL_SETTLE: Duration = Duration::from_secs(4);
    const BUSY_DELAY: Duration = Duration::from_secs(15);
    const BACKOFF_SECS: &[u64] = &[15, 60, 300, 900, 3600];

    tokio::spawn(async move {
        let mut backoff_idx = 0usize;
        loop {
            if !svc.flush_pending.load(Ordering::Acquire) {
                svc.flush_notify.notified().await;
                backoff_idx = 0;
            }
            tokio::time::sleep(INITIAL_SETTLE).await;
            let wait = match try_background_flush_once(&svc).await {
                BackgroundFlushOutcome::Drained => {
                    backoff_idx = 0;
                    continue;
                }
                BackgroundFlushOutcome::Busy => BUSY_DELAY,
                BackgroundFlushOutcome::RetryLater => {
                    let d =
                        Duration::from_secs(BACKOFF_SECS[backoff_idx.min(BACKOFF_SECS.len() - 1)]);
                    backoff_idx = (backoff_idx + 1).min(BACKOFF_SECS.len() - 1);
                    d
                }
            };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = svc.flush_notify.notified() => backoff_idx = 0,
            }
        }
    })
}
