use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::clock::{boottime_secs, now_rfc3339};
use crate::config_store::JsonStateStore;
use crate::error::{AppError, AppResult};
use crate::events::EventHub;
use crate::redact::LogRing;
use crate::types::{
    RouterAlertConfig, RouterAlertEvent, RouterAlertKind, RouterAlertTestRequest,
    RouterAlertTestResponse, RouterAlertsResponse, SseEvent, SseRouterAlertData,
};

use super::forward_sinks::AlertPushMeta;
use super::sms_forwarder::SmsForwarder;
use super::{check_range, push_bounded};

const ALERTS_FILE: &str = "state/alerts.json";
const MAX_RECENT_ALERTS: usize = 32;
const VALID_SINKS: &[&str] = &[
    "bark",
    "ntfy",
    "webhook",
    "smtp",
    "sms_to_sms",
    "apns",
    "web_push",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PersistedAlerts {
    config: RouterAlertConfig,
    recent_alerts: VecDeque<RouterAlertEvent>,
}

#[derive(Debug, Default)]
struct AlertBusRuntime {
    last_fired_boot_s: BTreeMap<RouterAlertKind, u64>,
    counter: u64,
}

#[derive(Clone)]
pub struct AlertBus {
    store: JsonStateStore<PersistedAlerts>,
    forwarder: SmsForwarder,
    events: Arc<EventHub>,
    logs: LogRing,
    runtime: Arc<Mutex<AlertBusRuntime>>,
}

impl AlertBus {
    pub fn new(
        data_dir: PathBuf,
        forwarder: SmsForwarder,
        events: Arc<EventHub>,
        logs: LogRing,
    ) -> Self {
        Self {
            store: JsonStateStore::load_or_default(data_dir.join(ALERTS_FILE), 0o600),
            forwarder,
            events,
            logs,
            runtime: Arc::new(Mutex::new(AlertBusRuntime::default())),
        }
    }

    pub async fn get_config(&self) -> RouterAlertConfig {
        self.store.read_sync(|p| p.config.clone())
    }

    pub async fn get_status(&self) -> RouterAlertsResponse {
        let retry_queue_depth = self.forwarder.queue_depth().await;
        self.store.read_sync(|p| RouterAlertsResponse {
            config: p.config.clone(),
            recent_alerts: p.recent_alerts.iter().cloned().collect(),
            retry_queue_depth,
        })
    }

    pub async fn update_config(&self, req: RouterAlertConfig) -> AppResult<RouterAlertsResponse> {
        check_range("cooldown_s", req.cooldown_s, 30, 86_400)?;
        check_range("low_battery_pct", req.low_battery_pct, 5, 50)?;
        check_range("quota_warn_pct", req.quota_warn_pct, 50, 99)?;
        for s in &req.sinks {
            if !VALID_SINKS.contains(&s.as_str()) {
                return Err(AppError::bad_request(format!(
                    "unsupported alert sink '{s}'"
                )));
            }
        }
        self.store
            .update(|p| {
                p.config = req;
            })
            .await?;
        Ok(self.get_status().await)
    }

    /// Emits a router-level alert if enabled and outside the per-event cooldown window.
    /// Returns `Some(RouterAlertEvent)` when emitted, `None` when suppressed by config/cooldown.
    pub async fn emit(
        &self,
        kind: RouterAlertKind,
        severity: &str,
        title: &str,
        message: &str,
    ) -> Option<RouterAlertEvent> {
        self.emit_at(kind, severity, title, message, boottime_secs())
            .await
    }

    pub(crate) async fn emit_at(
        &self,
        kind: RouterAlertKind,
        severity: &str,
        title: &str,
        message: &str,
        now_boot_s: u64,
    ) -> Option<RouterAlertEvent> {
        let (enabled, event_enabled, cooldown_s, target_sinks) = self.store.read_sync(|p| {
            let cfg = &p.config;
            (
                cfg.enabled,
                cfg.enabled_events.contains(&kind),
                cfg.cooldown_s,
                cfg.sinks.clone(),
            )
        });
        if !enabled || !event_enabled {
            return None;
        }
        let alert_id = {
            let mut g = self.runtime.lock().await;
            if let Some(&prev) = g.last_fired_boot_s.get(&kind) {
                if now_boot_s.saturating_sub(prev) < cooldown_s {
                    return None;
                }
            }
            g.last_fired_boot_s.insert(kind, now_boot_s);
            g.counter = g.counter.saturating_add(1);
            format!("al_{}_{}", kind.as_str(), g.counter)
        };

        let meta = AlertPushMeta {
            kind: kind.as_str().to_string(),
            severity: severity.to_string(),
            title: title.to_string(),
            body: message.to_string(),
        };
        let (dispatched_sinks, queued_retries, _err) = self
            .forwarder
            .dispatch_router_alert(&alert_id, meta.clone(), &target_sinks, true)
            .await;

        let ev = self.publish_alert(alert_id, kind, meta, dispatched_sinks, queued_retries);
        let ev_for_store = ev.clone();
        let _ = self
            .store
            .update(|p| {
                push_bounded(&mut p.recent_alerts, MAX_RECENT_ALERTS, ev_for_store);
            })
            .await;
        self.logs.push(
            "INFO",
            "services::alert_bus",
            &format!("alert emitted kind={} severity={severity}", kind.as_str()),
        );
        Some(ev)
    }

    fn publish_alert(
        &self,
        id: String,
        kind: RouterAlertKind,
        meta: AlertPushMeta,
        dispatched_sinks: Vec<String>,
        queued_retries: u32,
    ) -> RouterAlertEvent {
        let timestamp = now_rfc3339();
        let alert = RouterAlertEvent {
            id,
            kind,
            severity: meta.severity,
            title: meta.title,
            message: meta.body,
            timestamp: timestamp.clone(),
            dispatched_sinks,
            queued_retries,
        };
        self.events
            .publish(SseEvent::RouterAlert(SseRouterAlertData {
                timestamp,
                alert: alert.clone(),
            }));
        alert
    }

    pub async fn send_test(
        &self,
        req: RouterAlertTestRequest,
    ) -> AppResult<RouterAlertTestResponse> {
        let kind = req.kind.unwrap_or(RouterAlertKind::WanFailover);
        let requested_sinks = match req.sink.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => {
                if !VALID_SINKS.contains(&s) {
                    return Err(AppError::bad_request(format!(
                        "unsupported alert sink '{s}'"
                    )));
                }
                vec![s.to_string()]
            }
            None => self.store.read_sync(|p| p.config.sinks.clone()),
        };
        let alert_id = format!("al_test_{}", boottime_secs());
        let meta = AlertPushMeta {
            kind: kind.as_str().to_string(),
            severity: "info".to_string(),
            title: "OpenLinklan Test Alert".to_string(),
            body: format!("Synthetic test alert for {}", kind.as_str()),
        };
        let (dispatched_sinks, queued_retries, last_err) = self
            .forwarder
            .dispatch_router_alert(&alert_id, meta.clone(), &requested_sinks, false)
            .await;
        self.publish_alert(
            alert_id,
            kind,
            meta,
            dispatched_sinks.clone(),
            queued_retries,
        );
        let ok = !dispatched_sinks.is_empty() || last_err.is_none();
        let message = if !dispatched_sinks.is_empty() {
            format!("test alert dispatched to {}", dispatched_sinks.join(", "))
        } else if let Some(err) = last_err {
            err
        } else {
            "no forwarding sinks currently enabled; alert recorded locally".into()
        };
        Ok(RouterAlertTestResponse {
            ok,
            kind,
            dispatched_sinks,
            message,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::web_push::WebPushManager;
    use super::*;
    use crate::shim_exec::BinRunner;

    #[tokio::test]
    async fn alert_bus_enforces_cooldown_persists_validates_and_emits_sse() {
        let dir = tempfile::tempdir().unwrap();
        let logs = LogRing::new();
        let runner = BinRunner::new(dir.path());
        let cfg = Arc::new(tokio::sync::RwLock::new(
            crate::config::AgentConfig::default(),
        ));
        let push = WebPushManager::new(&runner, dir.path().to_path_buf(), logs.clone());
        let fwd = SmsForwarder::new(runner, cfg, dir.path().to_path_buf(), logs.clone(), push);
        let events = Arc::new(EventHub::new());
        let (mut sub, _) = events.subscribe(None);
        let bus = AlertBus::new(dir.path().to_path_buf(), fwd, Arc::clone(&events), logs);

        // Invalid cooldown / sink rejected
        let bad = RouterAlertConfig {
            cooldown_s: 5,
            ..Default::default()
        };
        assert!(bus.update_config(bad).await.is_err());

        let bad_sink = RouterAlertConfig {
            sinks: vec!["carrier_pigeon".into()],
            ..Default::default()
        };
        assert!(bus.update_config(bad_sink).await.is_err());

        // web_push sink accepted
        let good_sink = RouterAlertConfig {
            sinks: vec!["web_push".into()],
            ..Default::default()
        };
        assert!(bus.update_config(good_sink).await.is_ok());

        // Reset sinks to empty so test does not enqueue retries
        bus.update_config(RouterAlertConfig::default())
            .await
            .unwrap();

        // Emit respects per-event cooldown and publishes SseEvent::RouterAlert
        let first = bus
            .emit_at(
                RouterAlertKind::CaptivePortal,
                "warn",
                "Captive Portal",
                "Login required on Wi-Fi WAN",
                1000,
            )
            .await;
        assert!(first.is_some());
        match sub.rx.try_recv().unwrap().event {
            SseEvent::RouterAlert(d) => {
                assert_eq!(d.alert.kind, RouterAlertKind::CaptivePortal);
                assert!(d.timestamp.contains('.') && d.timestamp.ends_with('Z'));
            }
            other => panic!("expected RouterAlert SSE event, got {other:?}"),
        }

        let suppressed = bus
            .emit_at(
                RouterAlertKind::CaptivePortal,
                "warn",
                "Captive Portal",
                "Still detected",
                1100,
            )
            .await;
        assert!(suppressed.is_none());
        assert!(sub.rx.try_recv().is_err());

        // Different event kind is NOT blocked by CaptivePortal cooldown
        let other = bus
            .emit_at(
                RouterAlertKind::LowBattery,
                "warn",
                "Low Battery",
                "Battery at 12%",
                1100,
            )
            .await;
        assert!(other.is_some());
        assert!(matches!(
            sub.rx.try_recv().unwrap().event,
            SseEvent::RouterAlert(_)
        ));

        // After cooldown elapses, CaptivePortal can fire again
        let second = bus
            .emit_at(
                RouterAlertKind::CaptivePortal,
                "warn",
                "Captive Portal",
                "Detected again",
                1301,
            )
            .await;
        assert!(second.is_some());
        assert!(matches!(
            sub.rx.try_recv().unwrap().event,
            SseEvent::RouterAlert(_)
        ));

        // send_test also publishes SseEvent::RouterAlert
        let test_resp = bus
            .send_test(RouterAlertTestRequest {
                kind: Some(RouterAlertKind::WanFailover),
                sink: None,
            })
            .await
            .unwrap();
        assert!(test_resp.ok);
        match sub.rx.try_recv().unwrap().event {
            SseEvent::RouterAlert(d) => {
                assert_eq!(d.alert.kind, RouterAlertKind::WanFailover);
                assert_eq!(d.alert.severity, "info");
            }
            other => panic!("expected RouterAlert from send_test, got {other:?}"),
        }

        let status = bus.get_status().await;
        assert_eq!(status.recent_alerts.len(), 3);
    }
}
