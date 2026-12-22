use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use flate2::write::GzEncoder;
use flate2::Compression;
use tokio::sync::Mutex as AsyncMutex;

use crate::error::AppResult;
use crate::types::{BootstrapSnapshot, TelemetrySample};

use super::http_cache::MIN_GZIP_BYTES;
use super::routes_core::build_bootstrap_snapshot;
use super::HttpContext;

const BOOTSTRAP_CACHE_TTL: Duration = Duration::from_millis(500);
const MAX_INLINE_HISTORY_SAMPLES: usize = 30;
const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

pub struct CachedBootstrap {
    pub raw_json: Bytes,
    pub gz_json: Option<Bytes>,
    pub escaped_html_json: String,
    pub etag: String,
    built_at: Instant,
    event_id: u64,
}

impl CachedBootstrap {
    fn is_fresh(&self, current_event_id: u64) -> bool {
        self.event_id == current_event_id && self.built_at.elapsed() < BOOTSTRAP_CACHE_TTL
    }
}

pub struct BootstrapCache {
    epoch: AtomicU64,
    entry: Mutex<Option<Arc<CachedBootstrap>>>,
    build_lock: AsyncMutex<()>,
}

impl Default for BootstrapCache {
    fn default() -> Self {
        Self::new()
    }
}

impl BootstrapCache {
    pub fn new() -> Self {
        Self {
            epoch: AtomicU64::new(0),
            entry: Mutex::new(None),
            build_lock: AsyncMutex::new(()),
        }
    }

    pub fn invalidate(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut guard) = self.entry.lock() {
            *guard = None;
        }
    }

    fn fresh(&self, current_event_id: u64) -> Option<Arc<CachedBootstrap>> {
        self.entry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|e| e.is_fresh(current_event_id))
            .cloned()
    }

    pub async fn get_or_build(&self, ctx: &HttpContext) -> AppResult<Arc<CachedBootstrap>> {
        let ev_id = ctx.app.events.current_event_id();
        if let Some(hit) = self.fresh(ev_id) {
            return Ok(hit);
        }

        let _guard = self.build_lock.lock().await;
        let ev_id = ctx.app.events.current_event_id();
        if let Some(hit) = self.fresh(ev_id) {
            return Ok(hit);
        }

        let start_epoch = self.epoch.load(Ordering::Acquire);
        let mut snapshot = build_bootstrap_snapshot(ctx).await?;
        let built = Arc::new(encode_snapshot(&mut snapshot, ev_id)?);

        if self.epoch.load(Ordering::Acquire) == start_epoch {
            *self.entry.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&built));
        }
        Ok(built)
    }
}

#[inline]
fn fnv_update(mut h: u64, data: &[u8]) -> u64 {
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

#[inline]
fn format_weak_etag(h: u64) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buf = [0u8; 20];
    buf[0] = b'W';
    buf[1] = b'/';
    buf[2] = b'"';
    for i in 0..16 {
        let shift = 60 - i * 4;
        buf[3 + i] = HEX[((h >> shift) & 0x0f) as usize];
    }
    buf[19] = b'"';
    // SAFETY: All bytes are ASCII.
    unsafe { std::str::from_utf8_unchecked(&buf) }.to_string()
}

/// Finds the insertion byte offset directly between `[` and `]` of `"history":{...,"samples":[]`
/// in a serialized `BootstrapSnapshot` whose `history.samples` was temporarily emptied.
fn find_history_samples_insert(shell: &[u8]) -> Option<usize> {
    let hist_key = br#""history":{"#;
    let hist_pos = shell.windows(hist_key.len()).position(|w| w == hist_key)?;
    let needle = br#""samples":[]"#;
    let rel = shell[hist_pos..]
        .windows(needle.len())
        .position(|w| w == needle)?;
    // Offset of `]` inside `"samples":[]`
    Some(hist_pos + rel + needle.len() - 1)
}

/// Serializes all `TelemetrySample` elements once (comma-separated, without outer `[` / `]`),
/// returning `(all_bytes, slim_start_offset)` where `&all_bytes[slim_start_offset..]` is the
/// exact serialized suffix for the trailing `MAX_INLINE_HISTORY_SAMPLES` entries.
fn serialize_samples_once(samples: &[TelemetrySample]) -> AppResult<(Vec<u8>, usize)> {
    let mut buf = Vec::with_capacity(samples.len().saturating_mul(180));
    let keep_from = samples.len().saturating_sub(MAX_INLINE_HISTORY_SAMPLES);
    let mut slim_start = 0usize;
    for (idx, sample) in samples.iter().enumerate() {
        if idx > 0 {
            buf.push(b',');
        }
        if idx == keep_from {
            slim_start = buf.len();
        }
        serde_json::to_writer(&mut buf, sample)?;
    }
    Ok((buf, slim_start))
}

pub(super) fn encode_snapshot(
    snap: &mut BootstrapSnapshot,
    event_id: u64,
) -> AppResult<CachedBootstrap> {
    let samples = std::mem::take(&mut snap.history.samples);
    let samples_res = serialize_samples_once(&samples);
    let shell_res = serde_json::to_vec(snap);

    let saved_ts = std::mem::take(&mut snap.status.timestamp);
    let saved_uptime = std::mem::replace(&mut snap.status.uptime_s, 0);
    let etag_shell_res = serde_json::to_vec(snap);
    snap.status.timestamp = saved_ts;
    snap.status.uptime_s = saved_uptime;
    snap.history.samples = samples;

    let (samples_bytes, slim_start) = samples_res?;
    let shell_vec = shell_res?;
    let etag_shell_vec = etag_shell_res?;

    let (raw_vec, escaped_html_json, etag) = match (
        find_history_samples_insert(&shell_vec),
        find_history_samples_insert(&etag_shell_vec),
    ) {
        (Some(shell_ins), Some(etag_ins)) => {
            let mut raw = Vec::with_capacity(shell_vec.len() + samples_bytes.len());
            raw.extend_from_slice(&shell_vec[..shell_ins]);
            raw.extend_from_slice(&samples_bytes);
            raw.extend_from_slice(&shell_vec[shell_ins..]);

            let h = fnv_update(FNV_OFFSET, &etag_shell_vec[..etag_ins]);
            let h = fnv_update(h, &samples_bytes);
            let h = fnv_update(h, &etag_shell_vec[etag_ins..]);
            let etag = format_weak_etag(h);

            let slim_slice = &samples_bytes[slim_start..];
            let escaped_html_json = if slim_start == 0 {
                escape_json_for_script(std::str::from_utf8(&raw).unwrap_or("{}"))
            } else {
                let mut slim = Vec::with_capacity(shell_vec.len() + slim_slice.len());
                slim.extend_from_slice(&shell_vec[..shell_ins]);
                slim.extend_from_slice(slim_slice);
                slim.extend_from_slice(&shell_vec[shell_ins..]);
                escape_json_for_script(std::str::from_utf8(&slim).unwrap_or("{}"))
            };
            (raw, escaped_html_json, etag)
        }
        _ => {
            let etag = compute_content_etag(snap)?;
            let raw = serde_json::to_vec(snap)?;
            let escaped = escape_json_for_script(std::str::from_utf8(&raw).unwrap_or("{}"));
            (raw, escaped, etag)
        }
    };

    let gz_json = if raw_vec.len() >= MIN_GZIP_BYTES {
        gzip_fast(&raw_vec)
            .filter(|gz| gz.len() < raw_vec.len())
            .map(Bytes::from)
    } else {
        None
    };

    Ok(CachedBootstrap {
        raw_json: Bytes::from(raw_vec),
        gz_json,
        escaped_html_json,
        etag,
        built_at: Instant::now(),
        event_id,
    })
}

fn compute_content_etag(snap: &mut BootstrapSnapshot) -> AppResult<String> {
    let saved_ts = std::mem::take(&mut snap.status.timestamp);
    let saved_uptime = std::mem::replace(&mut snap.status.uptime_s, 0);
    let res = serde_json::to_vec(snap);
    snap.status.timestamp = saved_ts;
    snap.status.uptime_s = saved_uptime;
    let buf = res?;
    Ok(format_weak_etag(fnv_update(FNV_OFFSET, &buf)))
}

pub fn escape_json_for_script(raw: &str) -> String {
    if !raw.as_bytes().contains(&b'<') && !raw.contains(['\u{2028}', '\u{2029}']) {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len() + 16);
    let mut last = 0usize;
    for (idx, ch) in raw.char_indices() {
        let repl = match ch {
            '<' => r"\u003c",
            '\u{2028}' => r"\u2028",
            '\u{2029}' => r"\u2029",
            _ => continue,
        };
        out.push_str(&raw[last..idx]);
        out.push_str(repl);
        last = idx + ch.len_utf8();
    }
    out.push_str(&raw[last..]);
    out
}

fn gzip_fast(raw: &[u8]) -> Option<Vec<u8>> {
    let mut enc = GzEncoder::new(Vec::with_capacity(raw.len() / 3 + 64), Compression::fast());
    enc.write_all(raw).ok()?;
    enc.finish().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_json_escaping_blocks_breakout_and_roundtrips() {
        let input = r#"{"name":"</script><script>alert(1)</script>","ls":"a b c"}"#;
        let escaped = escape_json_for_script(input);
        assert!(!escaped.contains('<'));
        assert!(!escaped.contains("</script>"));
        assert!(!escaped.contains('\u{2028}'));
        assert!(!escaped.contains('\u{2029}'));
        assert!(escaped.contains(r"\u003c/script>"));
        let decoded: serde_json::Value = serde_json::from_str(&escaped).unwrap();
        let orig: serde_json::Value = serde_json::from_str(input).unwrap();
        assert_eq!(decoded, orig);
    }

    #[test]
    fn content_etag_ignores_timestamp_and_uptime_only() {
        let raw = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../contracts/fixtures/bootstrap.json"),
        );
        let Ok(raw) = raw else {
            return;
        };
        let mut a: BootstrapSnapshot = serde_json::from_str(&raw).unwrap();
        let mut b = a.clone();
        b.status.timestamp = "2099-01-01T00:00:00.999Z".to_string();
        b.status.uptime_s = 999_999;
        let etag_a = compute_content_etag(&mut a).unwrap();
        let etag_b = compute_content_etag(&mut b).unwrap();
        assert_eq!(etag_a, etag_b);
        assert_eq!(b.status.timestamp, "2099-01-01T00:00:00.999Z");
        assert_eq!(b.status.uptime_s, 999_999);

        let cached_a = encode_snapshot(&mut a, 1).unwrap();
        assert_eq!(cached_a.etag, etag_a);

        b.status.battery_pct = b.status.battery_pct.wrapping_add(1);
        let etag_c = compute_content_etag(&mut b).unwrap();
        assert_ne!(etag_a, etag_c);
    }

    #[test]
    fn encode_snapshot_preserves_full_api_json_and_caps_inline_html_history() {
        let raw = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../contracts/fixtures/bootstrap.json"),
        )
        .expect("bootstrap fixture must exist");
        let mut snap: BootstrapSnapshot = serde_json::from_str(&raw).unwrap();
        let template = snap.history.samples[0].clone();
        snap.history.capacity = 120;
        snap.history.samples = (0..120)
            .map(|i| {
                let mut sample = template.clone();
                sample.dl_mbps = i as f64;
                sample.timestamp = format!("2026-12-17T09:{:02}:{:02}.000Z", i / 60, i % 60);
                sample
            })
            .collect();

        let expected_etag = compute_content_etag(&mut snap).unwrap();
        let cached = encode_snapshot(&mut snap, 42).unwrap();
        assert_eq!(snap.history.samples.len(), 120);
        assert_eq!(cached.etag, expected_etag);

        let api_val: BootstrapSnapshot = serde_json::from_slice(&cached.raw_json).unwrap();
        assert_eq!(api_val.history.capacity, 120);
        assert_eq!(api_val.history.samples.len(), 120);
        assert_eq!(api_val.history.samples[0].dl_mbps, 0.0);
        assert_eq!(api_val.history.samples[119].dl_mbps, 119.0);

        let html_val: BootstrapSnapshot = serde_json::from_str(&cached.escaped_html_json).unwrap();
        assert_eq!(html_val.history.capacity, 120);
        assert_eq!(html_val.history.samples.len(), MAX_INLINE_HISTORY_SAMPLES);
        assert_eq!(
            html_val.history.samples[0].dl_mbps,
            (120 - MAX_INLINE_HISTORY_SAMPLES) as f64
        );
        assert_eq!(
            html_val.history.samples[MAX_INLINE_HISTORY_SAMPLES - 1].dl_mbps,
            119.0
        );
        assert!(cached.escaped_html_json.len() < cached.raw_json.len());

        snap.history.samples.truncate(MAX_INLINE_HISTORY_SAMPLES);
        snap.status.device_name = "LA7</script>Test".to_string();
        let small = encode_snapshot(&mut snap, 43).unwrap();
        assert!(!small.escaped_html_json.contains("</script>"));
        let small_html: BootstrapSnapshot = serde_json::from_str(&small.escaped_html_json).unwrap();
        assert_eq!(small_html.history.samples.len(), MAX_INLINE_HISTORY_SAMPLES);
        assert_eq!(small_html.status.device_name, "LA7</script>Test");
    }
}
