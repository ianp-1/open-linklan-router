use std::collections::VecDeque;
use std::io::Write;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use axum::body::Bytes;
use tokio::sync::{broadcast, Notify};

use crate::sysfs::SysfsAdapter;
use crate::types::{
    PowerChargingStatus, SseEvent, SsePowerData, TelemetryHistory, TelemetrySample,
};

const TELEMETRY_RING_CAPACITY: usize = 120;
const REPLAY_RING_CAPACITY: usize = 32;
const BROADCAST_CAPACITY: usize = 64;

#[derive(Debug, Clone)]
pub struct SequencedEvent {
    pub id: u64,
    pub event: SseEvent,
}

#[derive(Debug, Clone)]
pub struct EncodedSseEvent {
    pub id: u64,
    pub frame: Bytes,
}

#[derive(Debug)]
struct ReplayEntry {
    id: u64,
    frame: OnceLock<Bytes>,
    event: SseEvent,
}

impl ReplayEntry {
    fn frame_bytes(&self) -> Bytes {
        self.frame
            .get_or_init(|| encode_sse_frame(self.id, &self.event))
            .clone()
    }
}

/// Encodes an SSE event directly into a single contiguous wire-frame buffer:
/// `id: <id>\nevent: <name>\ndata: <json>\n\n`
pub fn encode_sse_frame(id: u64, event: &SseEvent) -> Bytes {
    let mut buf = Vec::with_capacity(512);
    let _ = write!(&mut buf, "id: {id}\nevent: {}\ndata: ", event.event_name());
    if serde_json::to_writer(&mut buf, event).is_err() {
        buf.extend_from_slice(b"{}");
    }
    buf.extend_from_slice(b"\n\n");
    Bytes::from(buf)
}

#[derive(Debug)]
struct TelemetryRing {
    samples: VecDeque<TelemetrySample>,
}

impl Default for TelemetryRing {
    fn default() -> Self {
        Self {
            samples: VecDeque::with_capacity(TELEMETRY_RING_CAPACITY),
        }
    }
}

#[derive(Debug)]
pub struct EventHub {
    subscribers: AtomicUsize,
    wake_poller: Notify,
    next_id: AtomicU64,
    tx: broadcast::Sender<SequencedEvent>,
    frame_tx: broadcast::Sender<EncodedSseEvent>,
    replay: Mutex<VecDeque<ReplayEntry>>,
    ring: Mutex<TelemetryRing>,
}

impl Default for EventHub {
    fn default() -> Self {
        Self::new()
    }
}

impl EventHub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        let (frame_tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Self {
            subscribers: AtomicUsize::new(0),
            wake_poller: Notify::new(),
            next_id: AtomicU64::new(1),
            tx,
            frame_tx,
            replay: Mutex::new(VecDeque::with_capacity(REPLAY_RING_CAPACITY)),
            ring: Mutex::new(TelemetryRing::default()),
        }
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscribers.load(Ordering::Acquire)
    }

    pub fn current_event_id(&self) -> u64 {
        self.next_id.load(Ordering::Acquire)
    }

    pub async fn wait_for_subscriber(&self) {
        loop {
            let notified = self.wake_poller.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.subscriber_count() > 0 {
                return;
            }
            notified.await;
        }
    }

    pub fn subscribe(
        self: &Arc<Self>,
        last_event_id: Option<u64>,
    ) -> (SseSubscription, Vec<SequencedEvent>) {
        let prev = self.subscribers.fetch_add(1, Ordering::AcqRel);
        if prev == 0 {
            self.wake_poller.notify_waiters();
        }
        let rx = self.tx.subscribe();
        let missed = match last_event_id {
            Some(since) => self
                .replay
                .lock()
                .map(|g| {
                    g.iter()
                        .filter(|e| e.id > since)
                        .map(|e| SequencedEvent {
                            id: e.id,
                            event: e.event.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            None => Vec::new(),
        };
        (
            SseSubscription {
                hub: Arc::clone(self),
                rx,
            },
            missed,
        )
    }

    /// Zero-copy SSE wire-frame subscription used by `/api/events`.
    /// Each published event is JSON-serialized at most once and shared across all
    /// connected SSE streams via O(1) reference-counted `Bytes` clones.
    pub fn subscribe_frames(
        self: &Arc<Self>,
        last_event_id: Option<u64>,
    ) -> (SseFrameSubscription, Vec<Bytes>) {
        let prev = self.subscribers.fetch_add(1, Ordering::AcqRel);
        if prev == 0 {
            self.wake_poller.notify_waiters();
        }
        let rx = self.frame_tx.subscribe();
        let missed = match last_event_id {
            Some(since) => self
                .replay
                .lock()
                .map(|g| {
                    g.iter()
                        .filter(|e| e.id > since)
                        .map(ReplayEntry::frame_bytes)
                        .collect()
                })
                .unwrap_or_default(),
            None => Vec::new(),
        };
        (
            SseFrameSubscription {
                hub: Arc::clone(self),
                rx,
            },
            missed,
        )
    }

    pub fn publish(&self, event: SseEvent) -> u64 {
        crate::coverage::record_sse(event.event_name());
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);

        let pre_encoded = if self.frame_tx.receiver_count() > 0 {
            let frame = encode_sse_frame(id, &event);
            let _ = self.frame_tx.send(EncodedSseEvent {
                id,
                frame: frame.clone(),
            });
            Some(frame)
        } else {
            None
        };

        if self.tx.receiver_count() > 0 {
            let _ = self.tx.send(SequencedEvent {
                id,
                event: event.clone(),
            });
        }

        let cell = OnceLock::new();
        if let Some(frame) = pre_encoded {
            let _ = cell.set(frame);
        }
        if let Ok(mut guard) = self.replay.lock() {
            if guard.len() >= REPLAY_RING_CAPACITY {
                guard.pop_front();
            }
            guard.push_back(ReplayEntry {
                id,
                frame: cell,
                event,
            });
        }
        id
    }

    pub fn record_sample(&self, sample: TelemetrySample) {
        if let Ok(mut guard) = self.ring.lock() {
            if guard.samples.len() >= TELEMETRY_RING_CAPACITY {
                guard.samples.pop_front();
            }
            guard.samples.push_back(sample);
        }
    }

    pub fn history(&self) -> TelemetryHistory {
        let guard = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        TelemetryHistory {
            capacity: TELEMETRY_RING_CAPACITY as u32,
            samples: guard.samples.iter().cloned().collect(),
            window: None,
            buckets: None,
        }
    }
}

pub async fn publish_power_event(
    events: &EventHub,
    sysfs: &SysfsAdapter,
    chg: &PowerChargingStatus,
    timestamp: String,
) {
    if let Ok(therm) = sysfs.get_thermals().await {
        events.publish(SseEvent::Power(SsePowerData {
            timestamp,
            battery_pct: chg.battery_pct,
            charging_state: chg.charging_state,
            charging_watts: chg.charging_watts,
            router_watts: chg.router_watts,
            enable_sc: chg.enable_sc,
            sc_tuisoc: chg.sc_tuisoc,
            charge_full_design_anomaly: chg.charge_full_design_anomaly,
            highest_temp_c: therm.highest_temp_c,
            thermals: therm.zones,
        }));
    }
}

pub struct SseSubscription {
    hub: Arc<EventHub>,
    pub rx: broadcast::Receiver<SequencedEvent>,
}

impl Drop for SseSubscription {
    fn drop(&mut self) {
        self.hub.subscribers.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct SseFrameSubscription {
    hub: Arc<EventHub>,
    pub rx: broadcast::Receiver<EncodedSseEvent>,
}

impl Drop for SseFrameSubscription {
    fn drop(&mut self) {
        self.hub.subscribers.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{LcdSettings, SseLcdSettingsData};

    #[test]
    fn subscriber_guard_tracks_zero_idle_and_replay() {
        let hub = Arc::new(EventHub::new());
        assert_eq!(hub.subscriber_count(), 0);
        let (sub, _) = hub.subscribe(None);
        assert_eq!(hub.subscriber_count(), 1);
        let id1 = hub.publish(SseEvent::LcdSettings(SseLcdSettingsData {
            timestamp: "2026-12-17T00:00:00.000Z".into(),
            otp_overlay_enabled: true,
            stealth: false,
            brightness: 102,
            screen_timeout_s: 60,
        }));
        let _id2 = hub.publish(SseEvent::LcdSettings(SseLcdSettingsData {
            timestamp: "2026-12-17T00:00:01.000Z".into(),
            otp_overlay_enabled: false,
            stealth: true,
            brightness: 0,
            screen_timeout_s: 30,
        }));
        drop(sub);
        assert_eq!(hub.subscriber_count(), 0);

        let (sub2, missed) = hub.subscribe(Some(id1));
        assert_eq!(missed.len(), 1);
        let (fsub, fmissed) = hub.subscribe_frames(Some(id1));
        assert_eq!(fmissed.len(), 1);
        assert!(fmissed[0].starts_with(b"id: 2\nevent: LcdSettings\ndata: "));
        assert!(fmissed[0].ends_with(b"\n\n"));
        let _ = LcdSettings {
            otp_overlay_enabled: true,
            stealth: false,
            brightness: 102,
            screen_timeout_s: 60,
        };
        drop(fsub);
        drop(sub2);
        assert_eq!(hub.subscriber_count(), 0);
    }

    #[tokio::test]
    async fn wait_for_subscriber_wakes_all_pollers_and_stays_idle_at_zero() {
        let hub = Arc::new(EventHub::new());
        let mut waiters = Vec::new();
        for _ in 0..4 {
            let h = Arc::clone(&hub);
            waiters.push(tokio::spawn(async move {
                h.wait_for_subscriber().await;
            }));
        }
        tokio::task::yield_now().await;
        for w in &waiters {
            assert!(!w.is_finished());
        }

        let (sub, _) = hub.subscribe(None);
        for w in waiters {
            tokio::time::timeout(std::time::Duration::from_secs(1), w)
                .await
                .expect("waiter should wake on subscribe")
                .unwrap();
        }
        drop(sub);
        assert_eq!(hub.subscriber_count(), 0);

        let h_idle = Arc::clone(&hub);
        let idle = tokio::spawn(async move {
            h_idle.wait_for_subscriber().await;
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(!idle.is_finished());
        idle.abort();
    }
}
