use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, Notify, RwLock};

use crate::clock::{boottime_secs, now_rfc3339, secs_from_now_rfc3339};
use crate::config::{write_json_atomic, AgentConfig};
use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{
    SmsDeliveryStatus, SmsEncoding, SmsForwardQueueEntry, SmsForwardQueueStatus,
    SmsForwardTestRequest, SmsForwardTestResponse, SmsForwardingConfig, SmsForwardingUpdateRequest,
    SmsMessage,
};

use super::forward_sinks::{
    dispatch_sink, enabled_sink_names, redact_forwarding_config, AlertPushMeta, ForwarderSecrets,
};
use super::web_push::WebPushManager;
use super::{load_json_or_default, push_bounded};

const MAX_QUEUE_ENTRIES: usize = 50;
const MAX_RETRY_ATTEMPTS: u32 = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredQueueItem {
    entry: SmsForwardQueueEntry,
    next_retry_boot_s: u64,
    message: SmsMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    alert_meta: Option<AlertPushMeta>,
}

#[derive(Debug, Default)]
struct ForwarderInner {
    cfg: ForwarderSecrets,
    queue: VecDeque<StoredQueueItem>,
}

#[derive(Clone)]
pub struct SmsForwarder {
    runner: BinRunner,
    data_dir: PathBuf,
    logs: LogRing,
    http: reqwest::Client,
    push: WebPushManager,
    config: Arc<RwLock<AgentConfig>>,
    inner: Arc<Mutex<ForwarderInner>>,
    persist_lock: Arc<Mutex<()>>,
    wake_worker: Arc<Notify>,
}

impl SmsForwarder {
    pub fn new(
        runner: BinRunner,
        config: Arc<RwLock<AgentConfig>>,
        data_dir: PathBuf,
        logs: LogRing,
        push: WebPushManager,
    ) -> Self {
        let mut inner = ForwarderInner {
            cfg: ForwarderSecrets {
                extract_otp: true,
                bark_time_sensitive: true,
                ..Default::default()
            },
            queue: VecDeque::new(),
        };
        if let Ok(raw) = std::fs::read_to_string(data_dir.join("state/sms_forwarding.json")) {
            if let Ok(cfg) = serde_json::from_str::<ForwarderSecrets>(&raw) {
                inner.cfg = cfg;
            }
        }
        inner.queue = load_json_or_default::<VecDeque<StoredQueueItem>>(
            &data_dir.join("state/sms_forward_queue.json"),
        )
        .into_iter()
        .take(MAX_QUEUE_ENTRIES)
        .collect();
        let http = crate::config::shared_http_client(&runner);
        Self {
            runner,
            data_dir,
            logs,
            http,
            push,
            config,
            inner: Arc::new(Mutex::new(inner)),
            persist_lock: Arc::new(Mutex::new(())),
            wake_worker: Arc::new(Notify::new()),
        }
    }

    pub fn spawn_retry_worker(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            this.retry_loop().await;
        });
    }

    async fn retry_loop(&self) {
        loop {
            let next_due = self
                .inner
                .lock()
                .await
                .queue
                .iter()
                .map(|item| item.next_retry_boot_s)
                .min();
            let Some(due_s) = next_due else {
                self.wake_worker.notified().await;
                continue;
            };
            let now = boottime_secs();
            if due_s > now {
                tokio::select! {
                    _ = self.wake_worker.notified() => continue,
                    _ = tokio::time::sleep(Duration::from_secs(due_s - now)) => {}
                }
            }
            self.process_due_retries().await;
        }
    }

    async fn process_due_retries(&self) {
        let now = boottime_secs();
        let (due_items, cfg) = {
            let mut guard = self.inner.lock().await;
            let cfg = guard.cfg.clone();
            let mut due = Vec::new();
            let mut pending = VecDeque::new();
            while let Some(item) = guard.queue.pop_front() {
                if item.next_retry_boot_s <= now {
                    due.push(item);
                } else {
                    pending.push_back(item);
                }
            }
            guard.queue = pending;
            (due, cfg)
        };
        if due_items.is_empty() {
            return;
        }

        let mut requeue = Vec::new();
        for mut item in due_items {
            if let Err(err) = dispatch_sink(
                &self.http,
                &self.runner,
                &self.push,
                &cfg,
                &item.entry.sink,
                &item.message,
                item.alert_meta.as_ref(),
            )
            .await
            {
                if item.entry.attempts < MAX_RETRY_ATTEMPTS {
                    item.entry.attempts += 1;
                    let delay = 30u64.saturating_mul(1u64 << (item.entry.attempts - 1));
                    item.next_retry_boot_s = boottime_secs().saturating_add(delay);
                    item.entry.next_retry_at = secs_from_now_rfc3339(delay);
                    item.entry.last_error = Some(err.to_string());
                    requeue.push(item);
                } else {
                    self.logs.push(
                        "WARN",
                        "services::sms_forwarder",
                        &format!("dropping forward {} after max retries", item.entry.id),
                    );
                }
            }
        }

        {
            let mut guard = self.inner.lock().await;
            for item in requeue {
                push_bounded(&mut guard.queue, MAX_QUEUE_ENTRIES, item);
            }
        }
        let _ = self.persist_queue().await;
    }

    pub async fn extract_otp_enabled(&self) -> bool {
        self.inner.lock().await.cfg.extract_otp
    }

    pub async fn get_config(&self) -> AppResult<SmsForwardingConfig> {
        let sub_count = self.push.subscription_count().await;
        let guard = self.inner.lock().await;
        Ok(redact_forwarding_config(
            &guard.cfg,
            build_queue_status(&guard.queue),
            sub_count,
        ))
    }

    pub async fn get_queue(&self) -> AppResult<SmsForwardQueueStatus> {
        let guard = self.inner.lock().await;
        Ok(build_queue_status(&guard.queue))
    }

    pub async fn queue_depth(&self) -> usize {
        self.inner.lock().await.queue.len()
    }

    /// Reuses SmsForwarder's configured sink delivery pipeline and 50-entry offline retry
    /// queue for router-level operational alerts.
    pub async fn dispatch_router_alert(
        &self,
        alert_id: &str,
        meta: AlertPushMeta,
        requested_sinks: &[String],
        enqueue_on_error: bool,
    ) -> (Vec<String>, u32, Option<String>) {
        let cfg = self.inner.lock().await.cfg.clone();
        let sinks: Vec<String> = if requested_sinks.is_empty() {
            enabled_sink_names(&cfg)
                .into_iter()
                .map(str::to_string)
                .collect()
        } else {
            let enabled = enabled_sink_names(&cfg);
            requested_sinks
                .iter()
                .filter(|s| {
                    let s = s.as_str();
                    enabled.contains(&s) || !enqueue_on_error
                })
                .cloned()
                .collect()
        };
        if sinks.is_empty() {
            return (Vec::new(), 0, None);
        }
        let device_name = self.config.read().await.device_name.clone();
        let msg = synthetic_sms(
            alert_id.to_string(),
            format!("alert_{}", meta.kind),
            format!("{device_name}:{}", meta.kind),
            format!("{}: {}", meta.title, meta.body),
            0,
            None,
        );
        let mut dispatched = Vec::new();
        let mut queued = 0u32;
        let mut last_err = None;
        for sink in sinks {
            match dispatch_sink(
                &self.http,
                &self.runner,
                &self.push,
                &cfg,
                &sink,
                &msg,
                Some(&meta),
            )
            .await
            {
                Ok(_) => dispatched.push(sink),
                Err(err) => {
                    let msg_err = err.to_string();
                    last_err = Some(msg_err.clone());
                    if enqueue_on_error {
                        self.enqueue_retry(&sink, msg.clone(), Some(meta.clone()), msg_err)
                            .await;
                        queued = queued.saturating_add(1);
                    }
                }
            }
        }
        (dispatched, queued, last_err)
    }

    pub async fn update_config(
        &self,
        req: SmsForwardingUpdateRequest,
    ) -> AppResult<SmsForwardingConfig> {
        if let Some(ref u) = req.bark_url {
            validate_http_url(u, "bark_url")?;
        }
        if let Some(ref u) = req.ntfy_topic_url {
            validate_http_url(u, "ntfy_topic_url")?;
        }
        if let Some(ref u) = req.webhook_url {
            validate_http_url(u, "webhook_url")?;
        }
        if req.smtp_port == Some(0) {
            return Err(AppError::bad_request("smtp_port must be 1..=65535"));
        }
        let updated_cfg = {
            let mut guard = self.inner.lock().await;
            let c = &mut guard.cfg;
            c.enabled = req.enabled;
            c.extract_otp = req.extract_otp;
            if let Some(v) = req.bark_enabled {
                c.bark_enabled = v;
            }
            apply_opt_str(&mut c.bark_url, req.bark_url);
            apply_opt_str(&mut c.bark_key, req.bark_key);
            if let Some(v) = req.bark_time_sensitive {
                c.bark_time_sensitive = v;
            }
            if let Some(v) = req.ntfy_enabled {
                c.ntfy_enabled = v;
            }
            apply_opt_str(&mut c.ntfy_topic_url, req.ntfy_topic_url);
            apply_opt_str(&mut c.ntfy_token, req.ntfy_token);
            if let Some(v) = req.webhook_enabled {
                c.webhook_enabled = v;
            }
            apply_opt_str(&mut c.webhook_url, req.webhook_url);
            apply_opt_str(&mut c.webhook_hmac_secret, req.webhook_hmac_secret);
            if let Some(v) = req.sms_to_sms_enabled {
                c.sms_to_sms_enabled = v;
            }
            if let Some(list) = req.sms_to_sms_allowlist {
                c.sms_to_sms_allowlist = list;
            }
            if let Some(v) = req.web_push_enabled {
                c.web_push_enabled = v;
            }
            c.clone()
        };

        write_json_atomic(
            self.data_dir.join("state/sms_forwarding.json"),
            &updated_cfg,
            0o600,
        )
        .await?;

        self.get_config().await
    }

    pub async fn forward_inbound(&self, msg: &SmsMessage) {
        if is_loop_guarded(msg) {
            return;
        }
        let cfg = self.inner.lock().await.cfg.clone();
        if !cfg.enabled {
            return;
        }
        for sink in enabled_sink_names(&cfg) {
            if sink == "sms_to_sms"
                && cfg
                    .sms_to_sms_allowlist
                    .iter()
                    .any(|n| normalize_phone(n) == normalize_phone(&msg.address))
            {
                continue;
            }
            if let Err(err) =
                dispatch_sink(&self.http, &self.runner, &self.push, &cfg, sink, msg, None).await
            {
                self.enqueue_retry(sink, msg.clone(), None, err.to_string())
                    .await;
            }
        }
    }

    pub async fn test_sink(&self, req: SmsForwardTestRequest) -> AppResult<SmsForwardTestResponse> {
        let cfg = self.inner.lock().await.cfg.clone();
        let sink = req.sink.unwrap_or_else(|| {
            enabled_sink_names(&cfg)
                .into_iter()
                .next()
                .unwrap_or("bark")
                .to_string()
        });
        let test_msg = synthetic_sms(
            format!("test_{}", boottime_secs()),
            "thr_test".to_string(),
            "+15550100000".to_string(),
            "OpenLinklan test verification code: 482910".to_string(),
            -1,
            Some("482910".to_string()),
        );
        match dispatch_sink(
            &self.http,
            &self.runner,
            &self.push,
            &cfg,
            &sink,
            &test_msg,
            None,
        )
        .await
        {
            Ok(code) => Ok(SmsForwardTestResponse {
                ok: true,
                sink,
                status_code: code,
                message: "test notification dispatched".to_string(),
            }),
            Err(e) => Ok(SmsForwardTestResponse {
                ok: false,
                sink,
                status_code: None,
                message: e.to_string(),
            }),
        }
    }

    async fn enqueue_retry(
        &self,
        sink: &str,
        msg: SmsMessage,
        alert_meta: Option<AlertPushMeta>,
        err: String,
    ) {
        let delay = 30u64;
        let entry = SmsForwardQueueEntry {
            id: format!("fq_{sink}_{}", boottime_secs()),
            sink: sink.to_string(),
            message_id: msg.id.clone(),
            attempts: 1,
            next_retry_at: secs_from_now_rfc3339(delay),
            last_error: Some(err),
        };
        {
            let mut guard = self.inner.lock().await;
            push_bounded(
                &mut guard.queue,
                MAX_QUEUE_ENTRIES,
                StoredQueueItem {
                    entry,
                    next_retry_boot_s: boottime_secs().saturating_add(delay),
                    message: msg,
                    alert_meta,
                },
            );
        }
        let _ = self.persist_queue().await;
        self.wake_worker.notify_one();
    }

    async fn persist_queue(&self) -> AppResult<()> {
        let _persist_guard = self.persist_lock.lock().await;
        let snapshot = self.inner.lock().await.queue.clone();
        write_json_atomic(
            self.data_dir.join("state/sms_forward_queue.json"),
            &snapshot,
            0o600,
        )
        .await
    }
}

fn apply_opt_str(slot: &mut Option<String>, incoming: Option<String>) {
    if let Some(val) = incoming {
        let trimmed = val.trim();
        *slot = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
}

fn validate_http_url(url: &str, field: &str) -> AppResult<()> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        Ok(())
    } else {
        Err(AppError::bad_request(format!(
            "{field} must start with http:// or https://"
        )))
    }
}

fn is_loop_guarded(msg: &SmsMessage) -> bool {
    msg.direction != "inbound" || msg.body.trim_start().starts_with("[FWD")
}

fn normalize_phone(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_digit()).collect()
}

fn synthetic_sms(
    id: String,
    thread_id: String,
    address: String,
    body: String,
    subscription_id: i32,
    otp_code: Option<String>,
) -> SmsMessage {
    SmsMessage {
        id,
        thread_id,
        address,
        body,
        direction: "inbound".to_string(),
        slot: 0,
        subscription_id,
        timestamp: now_rfc3339(),
        unread: false,
        is_flash: false,
        otp_code,
        delivery_status: SmsDeliveryStatus::Received,
        segments: 1,
        encoding: SmsEncoding::Gsm7,
    }
}

fn build_queue_status(queue: &VecDeque<StoredQueueItem>) -> SmsForwardQueueStatus {
    SmsForwardQueueStatus {
        max_entries: MAX_QUEUE_ENTRIES as u32,
        pending_count: queue.len(),
        entries: queue.iter().map(|i| i.entry.clone()).collect(),
    }
}
