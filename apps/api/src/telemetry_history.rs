use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::clock::{format_rfc3339_millis, now_unix_secs};
use crate::config::write_atomic_bytes;
use crate::types::{SignalQuality, TelemetryHistory, TelemetryHistoryBucket, TelemetrySample};

pub const BUCKETS_24H_MAX: usize = 288; // 24h at 5-minute resolution
pub const BUCKETS_7D_MAX: usize = 168; // 7d at 1-hour resolution
pub const BUCKET_5M_SECS: u64 = 300;
pub const BUCKET_1H_SECS: u64 = 3600;
const RF_HISTORY_FILE: &str = "state/rf_history.json";

#[derive(Debug, Clone)]
pub struct HistoryIngestSample {
    pub unix_secs: u64,
    pub rsrp: f64,
    pub sinr: f64,
    pub rf_score: u8,
    pub ca_bandwidth_mhz: f64,
    pub rtt_ms: Option<f64>,
    pub loss_pct: Option<f64>,
    pub dl_mbps: f64,
    pub ul_mbps: f64,
    pub primary_band: String,
    pub ca_summary: String,
    pub event_marker: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredBucket {
    #[serde(rename = "t")]
    slot: u64,
    #[serde(rename = "c")]
    count: u32,
    #[serde(rename = "rs")]
    rsrp: f32,
    #[serde(rename = "sn")]
    sinr: f32,
    #[serde(rename = "sc")]
    rf_score: u8,
    #[serde(rename = "bw")]
    ca_bw_mhz: f32,
    #[serde(rename = "rt", skip_serializing_if = "Option::is_none")]
    rtt_ms: Option<f32>,
    #[serde(rename = "ls", skip_serializing_if = "Option::is_none")]
    loss_pct: Option<f32>,
    #[serde(rename = "dl")]
    dl_mbps: f32,
    #[serde(rename = "ul")]
    ul_mbps: f32,
    #[serde(rename = "ev", skip_serializing_if = "Option::is_none")]
    event_marker: Option<String>,
}

impl StoredBucket {
    fn from_sample(slot: u64, s: &HistoryIngestSample) -> Self {
        Self {
            slot,
            count: 1,
            rsrp: round1_f32(s.rsrp),
            sinr: round1_f32(s.sinr),
            rf_score: s.rf_score,
            ca_bw_mhz: round1_f32(s.ca_bandwidth_mhz),
            rtt_ms: s.rtt_ms.map(round1_f32),
            loss_pct: s.loss_pct.map(round1_f32),
            dl_mbps: round1_f32(s.dl_mbps),
            ul_mbps: round1_f32(s.ul_mbps),
            event_marker: s.event_marker.as_deref().map(truncate_marker),
        }
    }

    fn merge(&mut self, s: &HistoryIngestSample) {
        let prev = f64::from(self.count);
        let next = prev + 1.0;
        self.count = self.count.saturating_add(1);
        self.rsrp = round1_f32((f64::from(self.rsrp) * prev + s.rsrp) / next);
        self.sinr = round1_f32((f64::from(self.sinr) * prev + s.sinr) / next);
        self.rf_score = (((f64::from(self.rf_score) * prev + f64::from(s.rf_score)) / next).round()
            as u8)
            .min(100);
        self.ca_bw_mhz = round1_f32((f64::from(self.ca_bw_mhz) * prev + s.ca_bandwidth_mhz) / next);
        self.dl_mbps = round1_f32((f64::from(self.dl_mbps) * prev + s.dl_mbps) / next);
        self.ul_mbps = round1_f32((f64::from(self.ul_mbps) * prev + s.ul_mbps) / next);
        if let Some(rtt) = s.rtt_ms {
            self.rtt_ms = Some(match self.rtt_ms {
                Some(old) => round1_f32((f64::from(old) * prev + rtt) / next),
                None => round1_f32(rtt),
            });
        }
        if let Some(loss) = s.loss_pct {
            self.loss_pct = Some(match self.loss_pct {
                Some(old) => round1_f32((f64::from(old) * prev + loss) / next),
                None => round1_f32(loss),
            });
        }
        if let Some(ref ev) = s.event_marker {
            self.event_marker = Some(truncate_marker(ev));
        }
    }

    fn to_public(&self, bucket_secs: u64) -> TelemetryHistoryBucket {
        let epoch_s = self.slot.saturating_mul(bucket_secs);
        let ts = OffsetDateTime::from_unix_timestamp(epoch_s as i64)
            .map(format_rfc3339_millis)
            .unwrap_or_else(|_| "1970-01-01T00:00:00.000Z".into());
        TelemetryHistoryBucket {
            timestamp: ts,
            bucket_seconds: bucket_secs as u32,
            sample_count: self.count,
            rsrp: f64::from(self.rsrp),
            sinr: f64::from(self.sinr),
            rf_score: self.rf_score,
            ca_bandwidth_mhz: f64::from(self.ca_bw_mhz),
            rtt_ms: self.rtt_ms.map(f64::from),
            loss_pct: self.loss_pct.map(f64::from),
            dl_mbps: f64::from(self.dl_mbps),
            ul_mbps: f64::from(self.ul_mbps),
            event_marker: self.event_marker.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PersistedRfHistory {
    #[serde(rename = "b5m")]
    buckets_5m: VecDeque<StoredBucket>,
    #[serde(rename = "b1h")]
    buckets_1h: VecDeque<StoredBucket>,
}

struct HistoryInner {
    data: PersistedRfHistory,
    last_persisted_unix_s: u64,
    dirty: bool,
}

#[derive(Clone)]
pub struct TelemetryHistoryStore {
    path: PathBuf,
    inner: Arc<Mutex<HistoryInner>>,
}

impl TelemetryHistoryStore {
    pub fn new(data_dir: &Path) -> Self {
        let path = data_dir.join(RF_HISTORY_FILE);
        let mut data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<PersistedRfHistory>(&raw).ok())
            .unwrap_or_default();
        while data.buckets_5m.len() > BUCKETS_24H_MAX {
            data.buckets_5m.pop_front();
        }
        while data.buckets_1h.len() > BUCKETS_7D_MAX {
            data.buckets_1h.pop_front();
        }
        Self {
            path,
            inner: Arc::new(Mutex::new(HistoryInner {
                data,
                last_persisted_unix_s: now_unix_secs(),
                dirty: false,
            })),
        }
    }

    pub fn record(&self, sample: &HistoryIngestSample) -> bool {
        let slot_5m = sample.unix_secs / BUCKET_5M_SECS;
        let slot_1h = sample.unix_secs / BUCKET_1H_SECS;
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let rolled_5m = push_bucket(&mut g.data.buckets_5m, BUCKETS_24H_MAX, slot_5m, sample);
        let rolled_1h = push_bucket(&mut g.data.buckets_1h, BUCKETS_7D_MAX, slot_1h, sample);
        g.dirty = true;
        rolled_5m
            || rolled_1h
            || sample.unix_secs.saturating_sub(g.last_persisted_unix_s) >= BUCKET_5M_SECS
    }

    pub async fn record_and_maybe_persist(&self, sample: &HistoryIngestSample) {
        if self.record(sample) {
            self.flush().await;
        }
    }

    pub async fn flush(&self) {
        let snap = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !g.dirty {
                return;
            }
            g.dirty = false;
            g.last_persisted_unix_s = now_unix_secs();
            g.data.clone()
        };
        let path = self.path.clone();
        if let Ok(bytes) = serde_json::to_vec(&snap) {
            let _ =
                tokio::task::spawn_blocking(move || write_atomic_bytes(&path, &bytes, 0o600)).await;
        }
    }

    pub fn query_window(&self, window: &str) -> Option<TelemetryHistory> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (list, bucket_secs, cap, label) = match window {
            "24h" => (
                &g.data.buckets_5m,
                BUCKET_5M_SECS,
                BUCKETS_24H_MAX as u32,
                "24h",
            ),
            "7d" => (
                &g.data.buckets_1h,
                BUCKET_1H_SECS,
                BUCKETS_7D_MAX as u32,
                "7d",
            ),
            _ => return None,
        };
        let buckets: Vec<TelemetryHistoryBucket> =
            list.iter().map(|b| b.to_public(bucket_secs)).collect();
        let samples: Vec<TelemetrySample> = buckets
            .iter()
            .map(|b| TelemetrySample {
                timestamp: b.timestamp.clone(),
                dl_mbps: b.dl_mbps,
                ul_mbps: b.ul_mbps,
                rsrp: b.rsrp,
                sinr: b.sinr,
                signal_quality: SignalQuality::from_rsrp(b.rsrp),
                ca_summary: if b.ca_bandwidth_mhz > 0.0 {
                    format!("{:.0} MHz", b.ca_bandwidth_mhz)
                } else {
                    String::new()
                },
                primary_band: String::new(),
                event_marker: b.event_marker.clone(),
            })
            .collect();
        Some(TelemetryHistory {
            capacity: cap,
            samples,
            window: Some(label.to_string()),
            buckets: Some(buckets),
        })
    }
}

fn push_bucket(
    ring: &mut VecDeque<StoredBucket>,
    max_len: usize,
    slot: u64,
    sample: &HistoryIngestSample,
) -> bool {
    if let Some(last) = ring.back_mut() {
        if last.slot == slot {
            last.merge(sample);
            return false;
        }
    }
    if ring.len() >= max_len {
        ring.pop_front();
    }
    ring.push_back(StoredBucket::from_sample(slot, sample));
    true
}

fn round1_f32(v: f64) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    ((v * 10.0).round() / 10.0) as f32
}

fn truncate_marker(s: &str) -> String {
    s.chars().take(40).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_sample(unix_secs: u64, rsrp: f64, rtt: f64, ev: Option<&str>) -> HistoryIngestSample {
        HistoryIngestSample {
            unix_secs,
            rsrp,
            sinr: 14.5,
            rf_score: 82,
            ca_bandwidth_mhz: 100.0,
            rtt_ms: Some(rtt),
            loss_pct: Some(0.0),
            dl_mbps: 120.5,
            ul_mbps: 32.0,
            primary_band: "n78".into(),
            ca_summary: "n78 100 MHz".into(),
            event_marker: ev.map(str::to_string),
        }
    }

    #[tokio::test]
    async fn downsamples_caps_buckets_and_stays_under_64kb_at_full_capacity() {
        let dir = tempfile::tempdir().unwrap();
        let store = TelemetryHistoryStore::new(dir.path());

        // Populate beyond both 288 (24h) and 168 (7d) capacities.
        let base_ts: u64 = 1_766_000_000;
        for i in 0..320u64 {
            let ts = base_ts + i * BUCKET_5M_SECS;
            store.record(&mk_sample(
                ts,
                -86.0,
                24.0,
                (i % 10 == 0).then_some("band:B7->n78"),
            ));
            // Second sample inside the same 5-min bucket merges cleanly.
            store.record(&mk_sample(ts + 60, -88.0, 28.0, None));
        }
        for i in 0..190u64 {
            let ts = base_ts + i * BUCKET_1H_SECS;
            store.record(&mk_sample(ts, -90.0, 30.0, None));
        }
        store.flush().await;

        let raw = std::fs::read(dir.path().join(RF_HISTORY_FILE)).unwrap();
        assert!(
            raw.len() < 64 * 1024,
            "rf_history.json must stay < 64 KB at full capacity, got {} bytes",
            raw.len()
        );

        let reloaded = TelemetryHistoryStore::new(dir.path());
        let h24 = reloaded.query_window("24h").unwrap();
        assert_eq!(h24.capacity, 288);
        assert_eq!(h24.window.as_deref(), Some("24h"));
        assert_eq!(h24.buckets.as_ref().unwrap().len(), 288);

        let h7d = reloaded.query_window("7d").unwrap();
        assert_eq!(h7d.capacity, 168);
        assert_eq!(h7d.window.as_deref(), Some("7d"));
        assert_eq!(h7d.buckets.as_ref().unwrap().len(), 168);
        assert!(reloaded.query_window("invalid").is_none());
    }
}
