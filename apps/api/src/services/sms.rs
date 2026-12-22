use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::clock::{boottime_millis, boottime_secs, now_rfc3339};
use crate::config::write_json_atomic;
use crate::error::{AppError, AppResult};
use crate::events::EventHub;
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{
    DeleteSmsResponse, SendSmsRequest, SmsDeliveryStatus, SmsEncoding, SmsMessage, SmsThread,
    SmsThreadsResponse, SseEvent, SseSmsReceivedData,
};

use super::sms_forwarder::SmsForwarder;
use super::sms_parse::{
    extract_otp_code, find_or_make_thread_id, mark_messages_read, measure_sms, merge_android_sms,
    next_sms_seq, recompute_thread_meta, rfc3339_from_millis, upsert_message, AndroidSmsRow,
    BootStubDeliveryPayload, BootStubSmsPayload,
};
use super::{broadcast_boot_stub, broadcast_send_sms, load_json_or_default};

const MAX_IDEM_CACHE: usize = 256;
const MAX_DELETED_ANDROID_IDS: usize = 2048;
const ANDROID_SYNC_COOLDOWN_SECS: u64 = 15;
const SMS_IDEM_WAL_FILE: &str = "state/sms_idem.json";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct SmsIdemEntry {
    key: String,
    sent: bool,
    message: SmsMessage,
}

pub type SubLookupFn = Arc<dyn Fn() -> (Option<u8>, i32) + Send + Sync>;

#[derive(Default)]
struct SmsInner {
    threads: Vec<SmsThread>,
    deleted_android_ids: HashSet<String>,
    deleted_android_order: VecDeque<String>,
    last_android_sync: Option<u64>,
    in_flight: HashSet<String>,
    idem_cache: HashMap<String, SmsMessage>,
    idem_order: VecDeque<String>,
    next_seq: u64,
}

impl SmsInner {
    fn record_deleted_android_id(&mut self, id: String) {
        if self.deleted_android_ids.insert(id.clone()) {
            self.deleted_android_order.push_back(id);
            while self.deleted_android_order.len() > MAX_DELETED_ANDROID_IDS {
                if let Some(old) = self.deleted_android_order.pop_front() {
                    self.deleted_android_ids.remove(&old);
                }
            }
        }
    }
    fn threads_response(&self) -> SmsThreadsResponse {
        SmsThreadsResponse {
            total_unread: self.threads.iter().map(|t| t.unread_count).sum(),
            threads: self.threads.clone(),
        }
    }
}

#[derive(Clone)]
pub struct SmsStore {
    runner: BinRunner,
    data_dir: PathBuf,
    events: Arc<EventHub>,
    logs: LogRing,
    forwarder: SmsForwarder,
    inner: Arc<Mutex<SmsInner>>,
    sync_in_flight: Arc<AtomicBool>,
    sub_lookup: Arc<std::sync::Mutex<Option<SubLookupFn>>>,
}

struct SyncFlagGuard(Arc<AtomicBool>);
impl Drop for SyncFlagGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl SmsStore {
    pub fn new(
        runner: BinRunner,
        data_dir: PathBuf,
        events: Arc<EventHub>,
        logs: LogRing,
        forwarder: SmsForwarder,
    ) -> Self {
        let mut inner = SmsInner {
            next_seq: 1,
            ..Default::default()
        };
        let threads: Vec<SmsThread> =
            load_json_or_default(&data_dir.join("state/sms_threads.json"));
        if !threads.is_empty() {
            inner.next_seq = next_sms_seq(&threads);
            inner.threads = threads;
        }
        for id in load_json_or_default::<Vec<String>>(&data_dir.join("state/sms_deleted_ids.json"))
        {
            inner.record_deleted_android_id(id);
        }
        for entry in load_json_or_default::<Vec<SmsIdemEntry>>(&data_dir.join(SMS_IDEM_WAL_FILE)) {
            if inner.idem_order.len() >= MAX_IDEM_CACHE {
                if let Some(old) = inner.idem_order.pop_front() {
                    inner.idem_cache.remove(&old);
                }
            }
            inner.idem_cache.insert(entry.key.clone(), entry.message);
            inner.idem_order.push_back(entry.key);
        }
        Self {
            runner,
            data_dir,
            events,
            logs,
            forwarder,
            inner: Arc::new(Mutex::new(inner)),
            sync_in_flight: Arc::new(AtomicBool::new(false)),
            sub_lookup: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub fn set_sub_lookup(&self, lookup: SubLookupFn) {
        *self.sub_lookup.lock().unwrap_or_else(|e| e.into_inner()) = Some(lookup);
    }

    fn live_sub_and_slot(&self) -> (Option<u8>, i32) {
        let f = self
            .sub_lookup
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match f {
            Some(cb) => {
                let (slot, sub_id) = cb();
                (
                    slot.filter(|s| *s <= 1),
                    if sub_id > 0 { sub_id } else { -1 },
                )
            }
            None => (None, -1),
        }
    }

    pub async fn warm_sync(&self) {
        if self.sync_in_flight.swap(true, Ordering::AcqRel) {
            return;
        }
        let _flag = SyncFlagGuard(Arc::clone(&self.sync_in_flight));
        self.sync_from_android_telephony().await;
    }

    pub async fn list(&self) -> AppResult<SmsThreadsResponse> {
        let (has_synced, needs_bg_sync, resp) = {
            let now = boottime_secs();
            let guard = self.inner.lock().await;
            let has_synced = guard.last_android_sync.is_some();
            let due = guard
                .last_android_sync
                .is_some_and(|last| now.saturating_sub(last) >= ANDROID_SYNC_COOLDOWN_SECS);
            (has_synced, due, guard.threads_response())
        };
        if !has_synced {
            self.warm_sync().await;
            return Ok(self.inner.lock().await.threads_response());
        }
        if needs_bg_sync && !self.sync_in_flight.swap(true, Ordering::AcqRel) {
            let store = self.clone();
            tokio::spawn(async move {
                let _flag = SyncFlagGuard(Arc::clone(&store.sync_in_flight));
                store.sync_from_android_telephony().await;
            });
        }
        Ok(resp)
    }

    async fn sync_from_android_telephony(&self) {
        let now = boottime_secs();
        {
            let guard = self.inner.lock().await;
            if guard
                .last_android_sync
                .is_some_and(|last| now.saturating_sub(last) < ANDROID_SYNC_COOLDOWN_SECS)
            {
                return;
            }
        }

        let raw = self
            .runner
            .run_boot_stub_ipc(
                &self.data_dir,
                "sms",
                "com.openlinklan.bootstub.ACTION_GET_SMS",
                &[],
            )
            .await;

        let Some(raw_json) = raw else {
            self.inner.lock().await.last_android_sync = Some(boottime_secs());
            return;
        };
        let Ok(rows) = serde_json::from_str::<Vec<AndroidSmsRow>>(&raw_json) else {
            self.inner.lock().await.last_android_sync = Some(boottime_secs());
            return;
        };

        let extract_otp = self.forwarder.extract_otp_enabled().await;
        let (live_slot, live_sub_id) = self.live_sub_and_slot();
        let active_sub_slot = (live_sub_id > 0)
            .then(|| live_slot.map(|s| (live_sub_id, s)))
            .flatten();
        let snapshot_to_persist = {
            let mut guard = self.inner.lock().await;
            guard.last_android_sync = Some(boottime_secs());
            let deleted = guard.deleted_android_ids.clone();
            if merge_android_sms(
                &mut guard.threads,
                rows,
                &deleted,
                extract_otp,
                active_sub_slot,
            ) {
                Some(guard.threads.clone())
            } else {
                None
            }
        };

        if let Some(threads) = snapshot_to_persist {
            let _ = self.persist_threads(threads).await;
        }
    }

    pub async fn send_sms(&self, req: SendSmsRequest, idem_key: &str) -> AppResult<SmsMessage> {
        let recipient = req.recipient.trim().to_string();
        if recipient.len() < 2 || recipient.len() > 32 {
            return Err(AppError::bad_request("recipient must be 2..=32 chars"));
        }
        if req.body.is_empty() || req.body.len() > 1600 {
            return Err(AppError::bad_request("body must be 1..=1600 chars"));
        }
        if idem_key.len() < 8 || idem_key.len() > 128 {
            return Err(AppError::bad_request(
                "X-Idempotency-Key must be 8..=128 chars",
            ));
        }

        let (encoding, segments) = measure_sms(&req.body);
        let ts = now_rfc3339();
        let (live_slot, live_sub_id) = self.live_sub_and_slot();
        let slot = req.slot.map(|s| s.min(1));
        let resolved_slot = slot.or(live_slot).unwrap_or(0);
        let subscription_id = if slot.is_none() || slot == live_slot {
            live_sub_id
        } else {
            -1
        };

        let (msg, pending_wal) = {
            let mut guard = self.inner.lock().await;
            if let Some(cached) = guard.idem_cache.get(idem_key) {
                return Ok(cached.clone());
            }
            if !guard.in_flight.insert(idem_key.to_string()) {
                return Err(AppError::conflict(
                    "SMS send with this X-Idempotency-Key is already in flight",
                ));
            }
            let seq = guard.next_seq;
            guard.next_seq += 1;
            let msg_id = format!("sms_{seq}_{}", boottime_millis() % 10000);
            let thread_id = find_or_make_thread_id(&guard.threads, &recipient);
            let msg = SmsMessage {
                id: msg_id,
                thread_id,
                address: recipient.clone(),
                body: req.body,
                direction: "outbound".to_string(),
                slot: resolved_slot,
                subscription_id,
                timestamp: ts,
                unread: false,
                is_flash: false,
                otp_code: None,
                delivery_status: SmsDeliveryStatus::Queued,
                segments,
                encoding,
            };
            let mut wal = snapshot_idem_entries(&guard);
            if wal.len() >= MAX_IDEM_CACHE {
                wal.remove(0);
            }
            wal.push(SmsIdemEntry {
                key: idem_key.to_string(),
                sent: false,
                message: msg.clone(),
            });
            (msg, wal)
        };

        // Persist idempotency WAL BEFORE dispatching `am broadcast ACTION_SEND_SMS` so RO/ENOSPC
        // aborts cleanly without sending and crash/restart retries never double-send.
        if let Err(e) = self.persist_idem_wal(&pending_wal).await {
            self.inner.lock().await.in_flight.remove(idem_key);
            return Err(e);
        }

        if let Err(e) =
            broadcast_send_sms(&self.runner, &msg.address, &msg.body, &msg.id, req.slot).await
        {
            let rollback_wal = {
                let mut guard = self.inner.lock().await;
                guard.in_flight.remove(idem_key);
                snapshot_idem_entries(&guard)
            };
            let _ = self.persist_idem_wal(&rollback_wal).await;
            return Err(e);
        }

        // Broadcast succeeded: immediately record in RAM idem_cache (and WAL already has it on disk)
        // so any retry—even if persist_threads fails—returns the sent message instead of double-sending.
        let (threads_snapshot, committed_wal) = {
            let mut guard = self.inner.lock().await;
            guard.in_flight.remove(idem_key);
            if guard.idem_order.len() >= MAX_IDEM_CACHE {
                if let Some(old) = guard.idem_order.pop_front() {
                    guard.idem_cache.remove(&old);
                }
            }
            guard.idem_cache.insert(idem_key.to_string(), msg.clone());
            guard.idem_order.push_back(idem_key.to_string());
            upsert_message(
                &mut guard.threads,
                &msg.thread_id,
                &msg.address,
                msg.clone(),
            );
            (guard.threads.clone(), snapshot_idem_entries(&guard))
        };

        let _ = self.persist_idem_wal(&committed_wal).await;
        self.persist_threads(threads_snapshot).await?;
        Ok(msg)
    }

    pub async fn delete_sms(
        &self,
        thread_id: Option<&str>,
        message_id: Option<&str>,
    ) -> AppResult<DeleteSmsResponse> {
        if thread_id.is_none() && message_id.is_none() {
            return Err(AppError::bad_request(
                "thread_id or message_id query parameter is required",
            ));
        }

        let (
            deleted_count,
            threads_snapshot,
            deleted_android_ids_snap,
            single_android_id,
            thread_addr,
        ) = {
            let mut guard = self.inner.lock().await;
            let mut deleted = 0u64;
            let mut android_id_to_del: Option<i64> = None;
            let mut addr_to_del: Option<String> = None;
            if let Some(mid) = message_id {
                if let Some(raw_num) = mid.strip_prefix("android_") {
                    if let Ok(num) = raw_num.parse::<i64>() {
                        android_id_to_del = Some(num);
                    }
                    guard.record_deleted_android_id(mid.to_string());
                }
                for thr in &mut guard.threads {
                    let before = thr.messages.len();
                    thr.messages.retain(|m| m.id != mid);
                    let diff = before - thr.messages.len();
                    deleted += diff as u64;
                    if diff > 0 {
                        recompute_thread_meta(thr);
                    }
                }
                guard.threads.retain(|t| !t.messages.is_empty());
            } else if let Some(tid) = thread_id {
                let mut kept = Vec::with_capacity(guard.threads.len());
                let mut newly_deleted = Vec::new();
                for thr in guard.threads.drain(..) {
                    if thr.thread_id == tid {
                        deleted += thr.messages.len() as u64;
                        addr_to_del = Some(thr.address);
                        for m in thr.messages {
                            if m.id.starts_with("android_") {
                                newly_deleted.push(m.id);
                            }
                        }
                    } else {
                        kept.push(thr);
                    }
                }
                for id in newly_deleted {
                    guard.record_deleted_android_id(id);
                }
                guard.threads = kept;
            }
            (
                deleted,
                guard.threads.clone(),
                guard.deleted_android_order.iter().cloned().collect(),
                android_id_to_del,
                addr_to_del,
            )
        };

        self.persist_threads(threads_snapshot).await?;
        let _ = self.persist_deleted_ids(deleted_android_ids_snap).await;
        if let Some(aid) = single_android_id {
            let aid_str = aid.to_string();
            broadcast_boot_stub(
                &self.runner,
                "com.openlinklan.bootstub.ACTION_DELETE_SMS",
                &["--el", "android_id", &aid_str],
            )
            .await;
        } else if let Some(addr) = thread_addr {
            broadcast_boot_stub(
                &self.runner,
                "com.openlinklan.bootstub.ACTION_DELETE_SMS",
                &["--es", "address", &addr],
            )
            .await;
        }
        Ok(DeleteSmsResponse { deleted_count })
    }

    pub async fn mark_read(
        &self,
        thread_id: Option<&str>,
        message_id: Option<&str>,
    ) -> AppResult<SmsThreadsResponse> {
        let tid = thread_id.map(str::trim).filter(|s| !s.is_empty());
        let mid = message_id.map(str::trim).filter(|s| !s.is_empty());
        if tid.is_none() && mid.is_none() {
            return Err(AppError::bad_request("thread_id or message_id is required"));
        }

        let (changed, android_ids, thread_addr, max_date_ms, resp) = {
            let mut guard = self.inner.lock().await;
            let max_date_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let (changed, android_ids, thread_addr) =
                mark_messages_read(&mut guard.threads, tid, mid);
            (
                changed,
                android_ids,
                thread_addr,
                max_date_ms,
                guard.threads_response(),
            )
        };

        if changed {
            self.persist_threads(resp.threads.clone()).await?;
            let runner = self.runner.clone();
            tokio::spawn(async move {
                for aid in android_ids {
                    let aid_str = aid.to_string();
                    broadcast_boot_stub(
                        &runner,
                        "com.openlinklan.bootstub.ACTION_MARK_SMS_READ",
                        &["--el", "android_id", &aid_str],
                    )
                    .await;
                }
                if let Some(addr) = thread_addr {
                    let max_ms_str = max_date_ms.to_string();
                    broadcast_boot_stub(
                        &runner,
                        "com.openlinklan.bootstub.ACTION_MARK_SMS_READ",
                        &["--es", "address", &addr, "--el", "max_date_ms", &max_ms_str],
                    )
                    .await;
                }
            });
        }
        Ok(resp)
    }

    pub async fn ingest_boot_stub_sms(&self, payload: serde_json::Value) -> AppResult<()> {
        let p: BootStubSmsPayload = serde_json::from_value(payload)
            .map_err(|e| AppError::bad_request(format!("invalid SMS payload: {e}")))?;
        let address = p.address.trim().to_string();
        if address.is_empty() {
            return Err(AppError::bad_request("missing SMS address"));
        }
        let body = p
            .body
            .ok_or_else(|| AppError::bad_request("missing SMS body"))?;
        let (live_slot, live_sub_id) = self.live_sub_and_slot();
        let req_slot = p.slot.map(|s| s.min(1));
        let slot = req_slot.or(live_slot).unwrap_or(0);
        let subscription_id = match p.subscription_id.filter(|id| *id > 0) {
            Some(id) => id,
            None if req_slot.is_none() || req_slot == live_slot => live_sub_id,
            None => -1,
        };
        let timestamp = p
            .timestamp
            .or_else(|| p.timestamp_ms.map(rfc3339_from_millis))
            .unwrap_or_else(now_rfc3339);
        let (inferred_enc, inferred_seg) = measure_sms(&body);
        let segments = p.segments.map(|v| v.max(1)).unwrap_or(inferred_seg);
        let encoding = match p.encoding.as_deref() {
            Some("ucs2") => SmsEncoding::Ucs2,
            Some("gsm7") => SmsEncoding::Gsm7,
            _ => inferred_enc,
        };
        let otp_code = if self.forwarder.extract_otp_enabled().await {
            extract_otp_code(&body)
        } else {
            None
        };
        let (msg, total_unread, threads_snapshot) = {
            let mut guard = self.inner.lock().await;
            let seq = guard.next_seq;
            guard.next_seq += 1;
            let msg_id = p.id.unwrap_or_else(|| format!("sms_{seq}"));
            let thread_id = find_or_make_thread_id(&guard.threads, &address);
            let msg = SmsMessage {
                id: msg_id,
                thread_id: thread_id.clone(),
                address: address.clone(),
                body,
                direction: "inbound".to_string(),
                slot,
                subscription_id,
                timestamp: timestamp.clone(),
                unread: true,
                is_flash: p.is_flash,
                otp_code: otp_code.clone(),
                delivery_status: SmsDeliveryStatus::Received,
                segments,
                encoding,
            };
            upsert_message(&mut guard.threads, &thread_id, &address, msg.clone());
            let total_unread: u32 = guard.threads.iter().map(|t| t.unread_count).sum();
            (msg, total_unread, guard.threads.clone())
        };
        self.persist_threads(threads_snapshot).await?;
        self.events
            .publish(SseEvent::SmsReceived(SseSmsReceivedData {
                timestamp,
                otp_code,
                unread_count: total_unread,
                message: msg.clone(),
            }));
        let fwd = self.forwarder.clone();
        tokio::spawn(async move {
            fwd.forward_inbound(&msg).await;
        });
        self.logs
            .push("INFO", "services::sms", "ingested inbound SMS");
        Ok(())
    }

    pub async fn ingest_boot_stub_delivery(&self, payload: serde_json::Value) -> AppResult<()> {
        let p: BootStubDeliveryPayload = serde_json::from_value(payload)
            .map_err(|e| AppError::bad_request(format!("invalid delivery payload: {e}")))?;
        if p.message_id.is_empty() {
            return Err(AppError::bad_request("missing message_id"));
        }
        let status = match p.status.to_ascii_uppercase().as_str() {
            "SENT" => SmsDeliveryStatus::Sent,
            "DELIVERED" => SmsDeliveryStatus::Delivered,
            "FAILED" => SmsDeliveryStatus::Failed,
            "" => return Err(AppError::bad_request("missing delivery status")),
            other => return Err(AppError::bad_request(format!("unknown status: {other}"))),
        };
        let threads_snapshot = {
            let mut guard = self.inner.lock().await;
            let mut found = false;
            for thr in &mut guard.threads {
                for msg in &mut thr.messages {
                    if msg.id == p.message_id {
                        msg.delivery_status = status;
                        found = true;
                    }
                }
            }
            if !found {
                return Err(AppError::not_found(format!(
                    "SMS message {} not found",
                    p.message_id
                )));
            }
            guard.threads.clone()
        };
        self.persist_threads(threads_snapshot).await
    }

    async fn persist_threads(&self, threads: Vec<SmsThread>) -> AppResult<()> {
        write_json_atomic(
            self.data_dir.join("state/sms_threads.json"),
            &threads,
            0o600,
        )
        .await
    }

    async fn persist_deleted_ids(&self, ids: Vec<String>) -> AppResult<()> {
        write_json_atomic(
            self.data_dir.join("state/sms_deleted_ids.json"),
            &ids,
            0o600,
        )
        .await
    }

    async fn persist_idem_wal(&self, entries: &Vec<SmsIdemEntry>) -> AppResult<()> {
        write_json_atomic(self.data_dir.join(SMS_IDEM_WAL_FILE), entries, 0o600).await
    }
}

fn snapshot_idem_entries(inner: &SmsInner) -> Vec<SmsIdemEntry> {
    inner
        .idem_order
        .iter()
        .filter_map(|k| {
            inner.idem_cache.get(k).map(|m| SmsIdemEntry {
                key: k.clone(),
                sent: true,
                message: m.clone(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_android_ids_is_bounded_fifo() {
        let mut inner = SmsInner::default();
        for i in 0..(MAX_DELETED_ANDROID_IDS + 200) {
            inner.record_deleted_android_id(format!("android_{i}"));
        }
        assert_eq!(inner.deleted_android_ids.len(), MAX_DELETED_ANDROID_IDS);
        assert_eq!(inner.deleted_android_order.len(), MAX_DELETED_ANDROID_IDS);
        assert!(!inner.deleted_android_ids.contains("android_0"));
        assert!(!inner.deleted_android_ids.contains("android_199"));
        assert!(inner.deleted_android_ids.contains("android_200"));
        assert!(inner
            .deleted_android_ids
            .contains(&format!("android_{}", MAX_DELETED_ANDROID_IDS + 199)));
    }

    #[tokio::test]
    async fn send_sms_wal_persists_before_broadcast_and_reloads_across_restart() {
        use crate::config::AgentConfig;
        use crate::services::web_push::WebPushManager;
        use crate::shim_exec::FakeCommandRunner;
        use tokio::sync::RwLock;

        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCommandRunner::new());
        fake.set_fallback_ok("");
        let runner = BinRunner::new(dir.path().join("bin")).with_runner(fake.clone());
        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let logs = LogRing::new();
        let push = WebPushManager::new(&runner, dir.path().to_path_buf(), logs.clone());
        let fwd = SmsForwarder::new(
            runner.clone(),
            cfg,
            dir.path().to_path_buf(),
            logs.clone(),
            push,
        );
        let events = Arc::new(EventHub::new());
        let store = SmsStore::new(
            runner.clone(),
            dir.path().to_path_buf(),
            Arc::clone(&events),
            logs.clone(),
            fwd.clone(),
        );

        let req = SendSmsRequest {
            recipient: "+15550101234".into(),
            body: "hello idempotent".into(),
            slot: Some(0),
        };
        let first = store
            .send_sms(req.clone(), "idem-key-restart-001")
            .await
            .unwrap();
        assert_eq!(fake.calls().len(), 1);

        // Simulate agent restart by creating a brand new SmsStore pointing at same data_dir.
        let reloaded = SmsStore::new(runner, dir.path().to_path_buf(), events, logs, fwd);
        let second = reloaded
            .send_sms(req, "idem-key-restart-001")
            .await
            .unwrap();
        assert_eq!(second.id, first.id);
        assert_eq!(
            fake.calls().len(),
            1,
            "restarted SmsStore must not double-send SMS for persisted idempotency key"
        );
    }

    #[tokio::test]
    async fn send_sms_aborts_before_broadcast_when_wal_cannot_be_written() {
        use crate::config::AgentConfig;
        use crate::services::web_push::WebPushManager;
        use crate::shim_exec::FakeCommandRunner;
        use tokio::sync::RwLock;

        let dir = tempfile::tempdir().unwrap();
        // Block `state` by placing a regular file where the `state/` directory must be.
        std::fs::write(dir.path().join("state"), b"not-a-dir").unwrap();
        let fake = Arc::new(FakeCommandRunner::new());
        fake.set_fallback_ok("");
        let runner = BinRunner::new(dir.path().join("bin")).with_runner(fake.clone());
        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let logs = LogRing::new();
        let push = WebPushManager::new(&runner, dir.path().to_path_buf(), logs.clone());
        let fwd = SmsForwarder::new(
            runner.clone(),
            cfg,
            dir.path().to_path_buf(),
            logs.clone(),
            push,
        );
        let store = SmsStore::new(
            runner,
            dir.path().to_path_buf(),
            Arc::new(EventHub::new()),
            logs,
            fwd,
        );
        let res = store
            .send_sms(
                SendSmsRequest {
                    recipient: "+15550101234".into(),
                    body: "must not broadcast".into(),
                    slot: None,
                },
                "idem-key-disk-fail-001",
            )
            .await;
        assert!(res.is_err());
        assert_eq!(
            fake.calls().len(),
            0,
            "am broadcast must never fire if WAL write fails"
        );
    }
}
