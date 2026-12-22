use std::collections::HashSet;

use serde::Deserialize;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::clock::{format_rfc3339_millis, now_rfc3339};
use crate::types::{SmsDeliveryStatus, SmsEncoding, SmsMessage, SmsThread};

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct BootStubSmsPayload {
    pub(crate) id: Option<String>,
    #[serde(alias = "sender")]
    pub(crate) address: String,
    pub(crate) body: Option<String>,
    pub(crate) slot: Option<u8>,
    pub(crate) subscription_id: Option<i32>,
    pub(crate) timestamp: Option<String>,
    pub(crate) timestamp_ms: Option<i64>,
    pub(crate) is_flash: bool,
    pub(crate) segments: Option<u32>,
    pub(crate) encoding: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct BootStubDeliveryPayload {
    #[serde(alias = "id")]
    pub(crate) message_id: String,
    pub(crate) status: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AndroidSmsRow {
    pub android_id: i64,
    #[serde(default)]
    pub android_thread_id: i64,
    pub address: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub timestamp_ms: i64,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub direction: String,
    #[serde(default)]
    pub sub_id: i32,
    #[serde(default)]
    pub slot: Option<u8>,
    #[serde(default)]
    pub status: i32,
}

pub fn rfc3339_from_millis(ms: i64) -> String {
    if ms <= 0 {
        return now_rfc3339();
    }
    let nanos = i128::from(ms) * 1_000_000;
    match OffsetDateTime::from_unix_timestamp_nanos(nanos) {
        Ok(dt) => format_rfc3339_millis(dt),
        Err(_) => now_rfc3339(),
    }
}

pub fn merge_android_sms(
    threads: &mut Vec<SmsThread>,
    rows: Vec<AndroidSmsRow>,
    deleted_ids: &HashSet<String>,
    extract_otp: bool,
    active_sub_slot: Option<(i32, u8)>,
) -> bool {
    let mut changed = false;
    for row in rows {
        let msg_id = format!("android_{}", row.android_id);
        if deleted_ids.contains(&msg_id)
            || threads
                .iter()
                .any(|t| t.messages.iter().any(|m| m.id == msg_id))
        {
            continue;
        }
        let address = match row.address.trim() {
            "" => "Unknown".to_string(),
            s => s.to_string(),
        };
        let direction = if row.direction == "outbound" {
            "outbound"
        } else {
            "inbound"
        };
        let timestamp = rfc3339_from_millis(row.timestamp_ms);
        if is_duplicate_live_sms(threads, &address, direction, &row.body, &timestamp) {
            continue;
        }
        let (encoding, segments) = measure_sms(&row.body);
        let otp_code = if direction == "inbound" && extract_otp {
            extract_otp_code(&row.body)
        } else {
            None
        };
        let delivery_status = if direction == "inbound" {
            SmsDeliveryStatus::Received
        } else if row.status == 0 {
            SmsDeliveryStatus::Delivered
        } else if row.status >= 128 {
            SmsDeliveryStatus::Failed
        } else {
            SmsDeliveryStatus::Sent
        };
        let thread_id = find_or_make_thread_id(threads, &address);
        let subscription_id = if row.sub_id > 0 { row.sub_id } else { -1 };
        let slot = row
            .slot
            .filter(|s| *s <= 1)
            .or_else(|| {
                active_sub_slot
                    .filter(|(sub, _)| *sub > 0 && *sub == row.sub_id)
                    .map(|(_, s)| s)
            })
            .unwrap_or(0);
        let msg = SmsMessage {
            id: msg_id,
            thread_id: thread_id.clone(),
            address: address.clone(),
            body: row.body,
            direction: direction.to_string(),
            slot,
            subscription_id,
            timestamp,
            unread: direction == "inbound" && row.unread,
            is_flash: false,
            otp_code,
            delivery_status,
            segments,
            encoding,
        };
        upsert_message(threads, &thread_id, &address, msg);
        changed = true;
    }
    if changed {
        for thr in threads.iter_mut() {
            thr.messages.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
            recompute_thread_meta(thr);
        }
        threads.sort_by(|a, b| b.last_message_at.cmp(&a.last_message_at));
    }
    changed
}

fn is_duplicate_live_sms(
    threads: &[SmsThread],
    address: &str,
    direction: &str,
    body: &str,
    timestamp: &str,
) -> bool {
    let Ok(row_dt) = OffsetDateTime::parse(timestamp, &Rfc3339) else {
        return false;
    };
    threads
        .iter()
        .filter(|t| t.address == address)
        .flat_map(|t| t.messages.iter())
        .any(|m| {
            m.direction == direction
                && m.body == body
                && OffsetDateTime::parse(&m.timestamp, &Rfc3339)
                    .is_ok_and(|dt| (row_dt - dt).whole_seconds().abs() <= 60)
        })
}

pub fn extract_otp_code(body: &str) -> Option<String> {
    let lower = body.to_ascii_lowercase();
    let has_otp_hint = [
        "code",
        "otp",
        "pin",
        "verify",
        "verification",
        "passcode",
        "password",
        "token",
        "2fa",
        "auth",
    ]
    .iter()
    .any(|kw| lower.contains(kw));

    let mut candidates = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let len = i - start;
            let prev_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            let next_ok = i == bytes.len() || !bytes[i].is_ascii_alphanumeric();
            if prev_ok && next_ok && (4..=8).contains(&len) {
                candidates.push(&body[start..i]);
            }
        } else {
            i += 1;
        }
    }

    if candidates.is_empty() {
        return None;
    }
    if has_otp_hint {
        return candidates.first().map(|s| (*s).to_string());
    }
    candidates
        .iter()
        .find(|c| c.len() == 6)
        .or_else(|| {
            candidates
                .iter()
                .find(|c| c.len() >= 5 || !c.starts_with("20"))
        })
        .map(|s| (*s).to_string())
}

pub fn measure_sms(body: &str) -> (SmsEncoding, u32) {
    if body.is_ascii() {
        let len = body.len().max(1);
        let segs = if len <= 160 { 1 } else { len.div_ceil(153) };
        (SmsEncoding::Gsm7, segs as u32)
    } else {
        let units = body.encode_utf16().count().max(1);
        let segs = if units <= 70 { 1 } else { units.div_ceil(67) };
        (SmsEncoding::Ucs2, segs as u32)
    }
}

pub fn find_or_make_thread_id(threads: &[SmsThread], address: &str) -> String {
    if let Some(existing) = threads.iter().find(|t| t.address == address) {
        return existing.thread_id.clone();
    }
    let max_idx = threads
        .iter()
        .filter_map(|t| t.thread_id.strip_prefix("thr_"))
        .filter_map(|s| s.parse::<usize>().ok())
        .max()
        .unwrap_or(0);
    let idx = max_idx.max(threads.len()) + 1;
    format!("thr_{idx:03}")
}

pub fn next_sms_seq(threads: &[SmsThread]) -> u64 {
    let mut count = 0u64;
    let mut max_seq = 0u64;
    for msg in threads.iter().flat_map(|t| t.messages.iter()) {
        count += 1;
        if let Some(rest) = msg.id.strip_prefix("sms_") {
            let head = rest.split('_').next().unwrap_or(rest);
            if let Ok(n) = head.parse::<u64>() {
                max_seq = max_seq.max(n);
            }
        }
    }
    max_seq.max(count) + 1
}

pub fn upsert_message(
    threads: &mut Vec<SmsThread>,
    thread_id: &str,
    address: &str,
    msg: SmsMessage,
) {
    if let Some(thr) = threads.iter_mut().find(|t| t.thread_id == thread_id) {
        thr.messages.push(msg);
        recompute_thread_meta(thr);
    } else {
        let mut thr = SmsThread {
            thread_id: thread_id.to_string(),
            address: address.to_string(),
            last_message_at: msg.timestamp.clone(),
            unread_count: u32::from(msg.unread),
            latest_otp_code: msg.otp_code.clone(),
            messages: vec![msg],
        };
        recompute_thread_meta(&mut thr);
        threads.insert(0, thr);
    }
}

pub fn recompute_thread_meta(thr: &mut SmsThread) {
    if let Some(last) = thr.messages.last() {
        thr.last_message_at = last.timestamp.clone();
    }
    thr.unread_count = thr.messages.iter().filter(|m| m.unread).count() as u32;
    thr.latest_otp_code = thr.messages.iter().rev().find_map(|m| m.otp_code.clone());
}

pub fn mark_messages_read(
    threads: &mut [SmsThread],
    thread_id: Option<&str>,
    message_id: Option<&str>,
) -> (bool, Vec<i64>, Option<String>) {
    let mut changed = false;
    let mut android_ids = Vec::new();
    let mut thread_addr = None;
    if let Some(mid) = message_id {
        for thr in threads.iter_mut() {
            let mut thr_changed = false;
            for msg in &mut thr.messages {
                if msg.id == mid && msg.unread {
                    msg.unread = false;
                    thr_changed = true;
                    changed = true;
                    if let Some(aid) = mid.strip_prefix("android_").and_then(|s| s.parse().ok()) {
                        android_ids.push(aid);
                    }
                }
            }
            if thr_changed {
                recompute_thread_meta(thr);
            }
        }
    } else if let Some(tid) = thread_id {
        if let Some(thr) = threads.iter_mut().find(|t| t.thread_id == tid) {
            let mut has_live_sms = false;
            for msg in &mut thr.messages {
                if msg.unread {
                    msg.unread = false;
                    changed = true;
                    if let Some(aid) = msg.id.strip_prefix("android_").and_then(|s| s.parse().ok())
                    {
                        android_ids.push(aid);
                    } else {
                        has_live_sms = true;
                    }
                }
            }
            if changed {
                if has_live_sms {
                    thread_addr = Some(thr.address.clone());
                }
                recompute_thread_meta(thr);
            }
        }
    }
    (changed, android_ids, thread_addr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn otp_extractor_handles_4_to_8_digits_and_ignores_long_ids() {
        assert_eq!(
            extract_otp_code("Your verification code is 482910."),
            Some("482910".to_string())
        );
        assert_eq!(
            extract_otp_code("OTP: 12345678 valid 5 min"),
            Some("12345678".to_string())
        );
        assert_eq!(extract_otp_code("Order #123456789012 shipped"), None);
    }

    #[test]
    fn merges_android_sms_deduplicates_live_and_skips_deleted() {
        let mut threads = vec![SmsThread {
            thread_id: "thr_001".to_string(),
            address: "CSL".to_string(),
            last_message_at: "2026-12-18T10:00:10.000Z".to_string(),
            unread_count: 1,
            latest_otp_code: Some("123456".to_string()),
            messages: vec![SmsMessage {
                id: "sms_1".to_string(),
                thread_id: "thr_001".to_string(),
                address: "CSL".to_string(),
                body: "Your OTP code is 123456".to_string(),
                direction: "inbound".to_string(),
                slot: 1,
                subscription_id: 5,
                timestamp: "2026-12-18T10:00:10.000Z".to_string(),
                unread: true,
                is_flash: false,
                otp_code: Some("123456".to_string()),
                delivery_status: SmsDeliveryStatus::Received,
                segments: 1,
                encoding: SmsEncoding::Gsm7,
            }],
        }];
        let dup_ms = OffsetDateTime::parse("2026-12-18T10:00:00.000Z", &Rfc3339)
            .unwrap()
            .unix_timestamp_nanos()
            / 1_000_000;
        let older_ms = OffsetDateTime::parse("2026-12-17T08:00:00.000Z", &Rfc3339)
            .unwrap()
            .unix_timestamp_nanos()
            / 1_000_000;
        let mut deleted = HashSet::new();
        deleted.insert("android_99".to_string());

        let rows = vec![
            AndroidSmsRow {
                android_id: 10,
                android_thread_id: 4,
                address: "CSL".into(),
                body: "Your OTP code is 123456".into(),
                timestamp_ms: dup_ms as i64,
                unread: true,
                direction: "inbound".into(),
                sub_id: 5,
                slot: None,
                status: -1,
            },
            AndroidSmsRow {
                android_id: 99,
                android_thread_id: 4,
                address: "CSL".into(),
                body: "Deleted earlier".into(),
                timestamp_ms: older_ms as i64,
                unread: false,
                direction: "inbound".into(),
                sub_id: 5,
                slot: None,
                status: -1,
            },
            AndroidSmsRow {
                android_id: 5,
                android_thread_id: 2,
                address: "+85255501234".into(),
                body: "Welcome to roaming".into(),
                timestamp_ms: older_ms as i64,
                unread: false,
                direction: "inbound".into(),
                sub_id: 5,
                slot: None,
                status: -1,
            },
        ];

        assert!(merge_android_sms(&mut threads, rows, &deleted, true, None));
        assert_eq!(threads.len(), 2);
        assert_eq!(threads[0].address, "CSL");
        assert_eq!(threads[0].messages.len(), 1);
        assert_eq!(threads[1].address, "+85255501234");
        assert_eq!(threads[1].messages[0].id, "android_5");
        assert_eq!(threads[1].messages[0].timestamp, "2026-12-17T08:00:00.000Z");
    }

    #[test]
    fn thread_id_and_sms_seq_never_collide_after_deletes() {
        let thr2 = SmsThread {
            thread_id: "thr_002".to_string(),
            address: "+15550100002".to_string(),
            last_message_at: "2026-12-18T10:00:00.000Z".to_string(),
            unread_count: 0,
            latest_otp_code: None,
            messages: vec![SmsMessage {
                id: "sms_5_1234".to_string(),
                thread_id: "thr_002".to_string(),
                address: "+15550100002".to_string(),
                body: "Hi".to_string(),
                direction: "outbound".to_string(),
                slot: 1,
                subscription_id: 5,
                timestamp: "2026-12-18T10:00:00.000Z".to_string(),
                unread: false,
                is_flash: false,
                otp_code: None,
                delivery_status: SmsDeliveryStatus::Sent,
                segments: 1,
                encoding: SmsEncoding::Gsm7,
            }],
        };
        let threads = vec![thr2];
        // thr_001 was deleted so len()==1, yet thr_002 already exists.
        assert_eq!(find_or_make_thread_id(&threads, "+15550100003"), "thr_003");
        assert_eq!(find_or_make_thread_id(&threads, "+15550100002"), "thr_002");
        assert_eq!(next_sms_seq(&threads), 6);
    }

    #[test]
    fn mark_messages_read_updates_counts_is_idempotent_and_survives_android_resync() {
        let ts = "2026-12-18T10:00:10.000Z";
        let dup_ms = (OffsetDateTime::parse("2026-12-18T10:00:00.000Z", &Rfc3339)
            .unwrap()
            .unix_timestamp_nanos()
            / 1_000_000) as i64;
        let mk_msg = |id: &str, body: &str| SmsMessage {
            id: id.into(),
            thread_id: "thr_001".into(),
            address: "CSL".into(),
            body: body.into(),
            direction: "inbound".into(),
            slot: 1,
            subscription_id: 5,
            timestamp: ts.into(),
            unread: true,
            is_flash: false,
            otp_code: None,
            delivery_status: SmsDeliveryStatus::Received,
            segments: 1,
            encoding: SmsEncoding::Gsm7,
        };
        let mut threads = vec![SmsThread {
            thread_id: "thr_001".into(),
            address: "CSL".into(),
            last_message_at: ts.into(),
            unread_count: 2,
            latest_otp_code: None,
            messages: vec![mk_msg("android_10", "First"), mk_msg("sms_1", "Live")],
        }];

        let (c1, aids1, addr1) = mark_messages_read(&mut threads, None, Some("android_10"));
        assert!(c1);
        assert_eq!(aids1, vec![10]);
        assert!(addr1.is_none());
        assert_eq!(threads[0].unread_count, 1);

        let (c2, aids2, addr2) = mark_messages_read(&mut threads, Some("thr_001"), None);
        assert!(c2);
        assert!(aids2.is_empty());
        assert_eq!(addr2.as_deref(), Some("CSL"));
        assert_eq!(threads[0].unread_count, 0);

        threads[0]
            .messages
            .push(mk_msg("android_12", "AndroidOnly"));
        recompute_thread_meta(&mut threads[0]);
        let (c_android, aids_android, addr_android) =
            mark_messages_read(&mut threads, Some("thr_001"), None);
        assert!(c_android);
        assert_eq!(aids_android, vec![12]);
        assert!(addr_android.is_none());

        let (c3, _, _) = mark_messages_read(&mut threads, Some("thr_001"), None);
        assert!(!c3);

        let rows = vec![
            AndroidSmsRow {
                android_id: 10,
                android_thread_id: 4,
                address: "CSL".into(),
                body: "First".into(),
                timestamp_ms: dup_ms,
                unread: true,
                direction: "inbound".into(),
                sub_id: 5,
                slot: None,
                status: -1,
            },
            AndroidSmsRow {
                android_id: 11,
                android_thread_id: 4,
                address: "CSL".into(),
                body: "Live".into(),
                timestamp_ms: dup_ms,
                unread: true,
                direction: "inbound".into(),
                sub_id: 5,
                slot: None,
                status: -1,
            },
        ];
        assert!(!merge_android_sms(
            &mut threads,
            rows,
            &HashSet::new(),
            true,
            None,
        ));
        assert_eq!(threads[0].unread_count, 0);
        assert!(threads[0].messages.iter().all(|m| !m.unread));
    }

    #[test]
    fn merge_android_sms_preserves_sub_id_and_derives_slot_from_live_mapping() {
        let mut threads = Vec::new();
        let rows = vec![
            AndroidSmsRow {
                android_id: 1,
                android_thread_id: 1,
                address: "SIM7".into(),
                body: "mapped".into(),
                timestamp_ms: 1_700_000_000_000,
                unread: false,
                direction: "inbound".into(),
                sub_id: 7,
                slot: None,
                status: -1,
            },
            AndroidSmsRow {
                android_id: 2,
                android_thread_id: 2,
                address: "NOSUB".into(),
                body: "unknown".into(),
                timestamp_ms: 1_700_000_001_000,
                unread: false,
                direction: "inbound".into(),
                sub_id: 0,
                slot: None,
                status: -1,
            },
            AndroidSmsRow {
                android_id: 3,
                android_thread_id: 3,
                address: "ROW_SLOT".into(),
                body: "explicit".into(),
                timestamp_ms: 1_700_000_002_000,
                unread: false,
                direction: "inbound".into(),
                sub_id: 9,
                slot: Some(1),
                status: -1,
            },
        ];
        assert!(merge_android_sms(
            &mut threads,
            rows,
            &HashSet::new(),
            false,
            Some((7, 1))
        ));
        let find =
            |addr: &str| threads.iter().find(|t| t.address == addr).unwrap().messages[0].clone();
        assert_eq!(find("SIM7").subscription_id, 7);
        assert_eq!(find("SIM7").slot, 1);
        assert_eq!(find("NOSUB").subscription_id, -1);
        assert_eq!(find("NOSUB").slot, 0);
        assert_eq!(find("ROW_SLOT").subscription_id, 9);
        assert_eq!(find("ROW_SLOT").slot, 1);
    }
}
