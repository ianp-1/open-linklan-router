use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio::sync::watch;

use crate::clock::now_rfc3339;
use crate::error::{AppError, AppResult};
use crate::net::util::round2;
use crate::shim_exec::BinRunner;
use crate::types::{BufferbloatGrade, SpeedtestRequest, SpeedtestResponse};

const DEFAULT_SPEEDTEST_BASE: &str = "https://speed.cloudflare.com";
const DEFAULT_DURATION_S: u8 = 6;
const MAX_DURATION_S: u8 = 15;
const MAX_DOWNLOAD_BYTES: u64 = 16 * 1024 * 1024;
const MAX_UPLOAD_BYTES: usize = 4 * 1024 * 1024;
const UPLOAD_CHUNK_BYTES: usize = 256 * 1024;
const IDLE_PING_COUNT: usize = 4;

static SPEEDTEST_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct InFlightGuard;
impl Drop for InFlightGuard {
    fn drop(&mut self) {
        SPEEDTEST_IN_FLIGHT.store(false, Ordering::Release);
    }
}

#[derive(Debug, Clone)]
struct SpeedtestEndpoints {
    label: String,
    ping_url: String,
    download_url: String,
    upload_url: String,
}

fn resolve_endpoints(target_url: Option<&str>) -> AppResult<SpeedtestEndpoints> {
    let env_url = std::env::var("LINKLAN_SPEEDTEST_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let base = target_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(env_url)
        .unwrap_or_else(|| DEFAULT_SPEEDTEST_BASE.to_string());

    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return Err(AppError::bad_request(
            "target_url must start with http:// or https://",
        ));
    }
    if base.len() > 256 || base.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AppError::bad_request("target_url is malformed"));
    }

    let trimmed = base.trim_end_matches('/');
    if trimmed.contains("speed.cloudflare.com") {
        Ok(SpeedtestEndpoints {
            label: trimmed.to_string(),
            ping_url: format!("{trimmed}/__down?bytes=0"),
            download_url: format!("{trimmed}/__down?bytes={MAX_DOWNLOAD_BYTES}"),
            upload_url: format!("{trimmed}/__up"),
        })
    } else {
        let sep = if trimmed.contains('?') { '&' } else { '?' };
        Ok(SpeedtestEndpoints {
            label: trimmed.to_string(),
            ping_url: format!("{trimmed}{sep}ping=1"),
            download_url: format!("{trimmed}{sep}bytes={MAX_DOWNLOAD_BYTES}"),
            upload_url: trimmed.to_string(),
        })
    }
}

/// Strictly on-demand HTTP speedtest and loaded-latency bufferbloat probe.
/// Zero background traffic; bounded total time <= 15s and capped byte transfer.
pub async fn run_speedtest(
    runner: &BinRunner,
    req: SpeedtestRequest,
) -> AppResult<SpeedtestResponse> {
    let duration_s = req.duration_s.unwrap_or(DEFAULT_DURATION_S);
    if !(1..=MAX_DURATION_S).contains(&duration_s) {
        return Err(AppError::bad_request(format!(
            "duration_s must be between 1 and {MAX_DURATION_S}"
        )));
    }
    let endpoints = resolve_endpoints(req.target_url.as_deref())?;

    if SPEEDTEST_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err(AppError::conflict("speedtest already in progress"));
    }
    let _guard = InFlightGuard;

    let http = crate::config::shared_http_client(runner);
    let started = Instant::now();
    let total_budget = Duration::from_secs(u64::from(duration_s));

    // 1. Measure idle latency (4 quick HTTP probes, median).
    let idle_samples = measure_idle_rtts(&http, &endpoints.ping_url, IDLE_PING_COUNT).await;
    let Some(idle_rtt_ms) = median_f64(&idle_samples) else {
        return Ok(SpeedtestResponse {
            ok: false,
            target: endpoints.label,
            dl_mbps: 0.0,
            ul_mbps: 0.0,
            idle_rtt_ms: 0.0,
            loaded_rtt_ms: 0.0,
            bloat_ms: 0.0,
            grade: BufferbloatGrade::F,
            bytes_downloaded: 0,
            bytes_uploaded: 0,
            duration_ms: started.elapsed().as_millis() as u64,
            timestamp: now_rfc3339(),
            error: Some("idle latency probe failed; target unreachable".into()),
        });
    };

    let phase_ms = ((u64::from(duration_s) * 1000) / 2).clamp(400, 7000);
    let dl_budget = Duration::from_millis(phase_ms);
    let ul_budget = Duration::from_millis(phase_ms);

    // 2. Download phase with concurrent loaded-latency probe.
    let (bytes_downloaded, dl_elapsed, mut loaded_rtts) =
        run_download_with_probes(&http, &endpoints, dl_budget).await;

    // 3. Upload phase with concurrent loaded-latency probe (within total budget).
    let rem = total_budget.saturating_sub(started.elapsed());
    let (bytes_uploaded, ul_elapsed, ul_rtts) = if rem >= Duration::from_millis(200) {
        run_upload_with_probes(&http, &endpoints, ul_budget.min(rem)).await
    } else {
        (0, Duration::from_millis(1), Vec::new())
    };
    loaded_rtts.extend(ul_rtts);

    let dl_mbps = compute_mbps(bytes_downloaded, dl_elapsed);
    let ul_mbps = compute_mbps(bytes_uploaded, ul_elapsed);
    let loaded_rtt_ms = median_f64(&loaded_rtts).unwrap_or(idle_rtt_ms);
    let bloat_ms = round2((loaded_rtt_ms - idle_rtt_ms).max(0.0));
    let grade = BufferbloatGrade::from_bloat_ms(bloat_ms);

    Ok(SpeedtestResponse {
        ok: bytes_downloaded > 0 || bytes_uploaded > 0,
        target: endpoints.label,
        dl_mbps,
        ul_mbps,
        idle_rtt_ms: round2(idle_rtt_ms),
        loaded_rtt_ms: round2(loaded_rtt_ms),
        bloat_ms,
        grade,
        bytes_downloaded,
        bytes_uploaded,
        duration_ms: started.elapsed().as_millis() as u64,
        timestamp: now_rfc3339(),
        error: None,
    })
}

async fn measure_idle_rtts(http: &reqwest::Client, url: &str, count: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let t0 = Instant::now();
        if let Ok(resp) = http.get(url).timeout(Duration::from_secs(3)).send().await {
            if resp.status().is_success() {
                let _ = resp.bytes().await;
                out.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }
    out
}

fn spawn_loaded_probe_task(
    http: reqwest::Client,
    ping_url: String,
    mut stop_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<Vec<f64>> {
    tokio::spawn(async move {
        let mut samples = Vec::new();
        while !*stop_rx.borrow() {
            let t0 = Instant::now();
            let res = tokio::select! {
                biased;
                _ = stop_rx.changed() => break,
                r = http.get(&ping_url).timeout(Duration::from_secs(2)).send() => r,
            };
            if let Ok(resp) = res {
                if resp.status().is_success() {
                    let _ = resp.bytes().await;
                    samples.push(t0.elapsed().as_secs_f64() * 1000.0);
                }
            }
            tokio::select! {
                biased;
                _ = stop_rx.changed() => break,
                _ = tokio::time::sleep(Duration::from_millis(150)) => {}
            }
        }
        samples
    })
}

async fn run_phase_with_probes<F, Fut>(
    http: &reqwest::Client,
    ping_url: &str,
    budget: Duration,
    transfer: F,
) -> (u64, Duration, Vec<f64>)
where
    F: FnOnce(Instant) -> Fut + Send,
    Fut: std::future::Future<Output = u64> + Send,
{
    let (stop_tx, stop_rx) = watch::channel(false);
    let probe_task = spawn_loaded_probe_task(http.clone(), ping_url.to_string(), stop_rx);
    let started = Instant::now();
    let total_bytes = tokio::time::timeout(budget, transfer(started))
        .await
        .unwrap_or(0);
    let elapsed = started.elapsed().max(Duration::from_millis(1));
    let _ = stop_tx.send(true);
    let rtts = probe_task.await.unwrap_or_default();
    (total_bytes, elapsed, rtts)
}

async fn run_download_with_probes(
    http: &reqwest::Client,
    ep: &SpeedtestEndpoints,
    budget: Duration,
) -> (u64, Duration, Vec<f64>) {
    let total = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let total_c = Arc::clone(&total);
    let (_, elapsed, rtts) =
        run_phase_with_probes(http, &ep.ping_url, budget, |started| async move {
            if let Ok(resp) = http.get(&ep.download_url).timeout(budget).send().await {
                if resp.status().is_success() {
                    let mut stream = resp.bytes_stream();
                    while let Some(Ok(chunk)) = stream.next().await {
                        let cur = total_c.fetch_add(chunk.len() as u64, Ordering::Relaxed)
                            + chunk.len() as u64;
                        if cur >= MAX_DOWNLOAD_BYTES || started.elapsed() >= budget {
                            break;
                        }
                    }
                }
            }
            total_c.load(Ordering::Relaxed)
        })
        .await;
    (total.load(Ordering::Relaxed), elapsed, rtts)
}

async fn run_upload_with_probes(
    http: &reqwest::Client,
    ep: &SpeedtestEndpoints,
    budget: Duration,
) -> (u64, Duration, Vec<f64>) {
    let total = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let total_c = Arc::clone(&total);
    let (_, elapsed, rtts) =
        run_phase_with_probes(http, &ep.ping_url, budget, |started| async move {
            let payload = vec![0x5Au8; UPLOAD_CHUNK_BYTES];
            while (total_c.load(Ordering::Relaxed) as usize) < MAX_UPLOAD_BYTES
                && started.elapsed() < budget
            {
                let rem = budget.saturating_sub(started.elapsed());
                if rem < Duration::from_millis(50) {
                    break;
                }
                match http
                    .post(&ep.upload_url)
                    .timeout(rem)
                    .body(payload.clone())
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => {
                        total_c.fetch_add(UPLOAD_CHUNK_BYTES as u64, Ordering::Relaxed);
                    }
                    _ => break,
                }
            }
            total_c.load(Ordering::Relaxed)
        })
        .await;
    (total.load(Ordering::Relaxed), elapsed, rtts)
}

fn compute_mbps(bytes: u64, elapsed: Duration) -> f64 {
    let secs = elapsed.as_secs_f64();
    if bytes == 0 || secs <= 0.0001 {
        return 0.0;
    }
    round2(((bytes as f64) * 8.0) / (secs * 1_000_000.0))
}

fn median_f64(vals: &[f64]) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    let mut sorted = vals.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        Some(sorted[mid])
    } else {
        Some((sorted[mid - 1] + sorted[mid]) * 0.5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use axum::extract::Query;
    use axum::routing::get;
    use axum::Router;
    use serde::Deserialize;
    use tokio::net::TcpListener;

    #[derive(Deserialize)]
    struct SimQuery {
        ping: Option<u8>,
        bytes: Option<usize>,
    }

    #[test]
    fn bufferbloat_grade_matches_waveform_boundaries() {
        assert_eq!(
            BufferbloatGrade::from_bloat_ms(2.0),
            BufferbloatGrade::APlus
        );
        assert_eq!(BufferbloatGrade::from_bloat_ms(18.0), BufferbloatGrade::A);
        assert_eq!(BufferbloatGrade::from_bloat_ms(45.0), BufferbloatGrade::B);
        assert_eq!(BufferbloatGrade::from_bloat_ms(120.0), BufferbloatGrade::C);
        assert_eq!(BufferbloatGrade::from_bloat_ms(250.0), BufferbloatGrade::D);
        assert_eq!(BufferbloatGrade::from_bloat_ms(450.0), BufferbloatGrade::F);
    }

    #[tokio::test]
    async fn speedtest_measures_throughput_and_bloat_against_local_mock_server() {
        let app = Router::new().route(
            "/speedtest",
            get(|Query(q): Query<SimQuery>| async move {
                if q.ping.is_some() {
                    return Bytes::from_static(b"ok");
                }
                let n = q.bytes.unwrap_or(512 * 1024).min(2 * 1024 * 1024);
                Bytes::from(vec![0xABu8; n])
            })
            .post(|_body: Bytes| async move { "ok" }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let runner = BinRunner::new("/nonexistent");
        let resp = run_speedtest(
            &runner,
            SpeedtestRequest {
                target_url: Some(format!("http://{addr}/speedtest")),
                duration_s: Some(2),
            },
        )
        .await
        .unwrap();
        srv.abort();

        assert!(resp.ok);
        assert!(resp.bytes_downloaded > 0);
        assert!(resp.bytes_uploaded > 0);
        assert!(resp.dl_mbps > 0.0);
        assert!(resp.ul_mbps > 0.0);
        assert!(resp.idle_rtt_ms >= 0.0);
        assert!(resp.bloat_ms >= 0.0);
    }
}
