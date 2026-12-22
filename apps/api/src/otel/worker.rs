use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use flate2::write::GzEncoder;
use flate2::Compression;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_ENCODING, CONTENT_TYPE};
use serde::Serialize;

use crate::clock::now_rfc3339;
use crate::modem::ModemService;
use crate::net::NetManager;
use crate::sysfs::SysfsAdapter;
use crate::types::{
    ClientTelemetryBatch, ClientTelemetryIngestResponse, ObservabilityLogLevel,
    ObservabilityTestResponse,
};

use super::alerts::MetricAlertTracker;
use super::hostmetrics::collect_host_metrics;
use super::protocol::{
    build_logs_payload, build_metrics_payload, build_traces_payload, is_valid_span_id,
    is_valid_trace_id, new_span_id, new_trace_id, now_unix_ns, DeviceMetricsPoint, OtlpLogRecord,
    OtlpSpanRecord,
};
use super::syslogs::run_syslogs_loop;
use super::{
    push_bounded, OtelExporter, FLUSH_INTERVAL_SECS, FLUSH_THRESHOLD, MAX_CLIENT_BATCH, MAX_LOGS,
    MAX_METRICS, MAX_SPANS,
};

impl OtelExporter {
    pub fn start_background_tasks(
        &self,
        modem: Arc<ModemService>,
        sysfs: Arc<SysfsAdapter>,
        net: Arc<NetManager>,
    ) {
        let flusher = self.clone();
        tokio::spawn(async move {
            flusher.run_flush_loop().await;
        });

        let sampler = self.clone();
        tokio::spawn(async move {
            sampler.run_metrics_loop(modem, sysfs, net).await;
        });

        let syslogger = self.clone();
        tokio::spawn(async move {
            run_syslogs_loop(syslogger).await;
        });
    }

    pub async fn flush_once(&self) -> bool {
        let (endpoint, headers, device_name, spans, logs, metrics) = {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.config.enabled || guard.config.endpoint.is_empty() {
                guard.spans.clear();
                guard.logs.clear();
                guard.metrics.clear();
                return true;
            }
            (
                guard.config.endpoint.clone(),
                guard.config.headers.clone(),
                guard.device_name.clone(),
                guard.spans.drain(..).collect::<Vec<_>>(),
                guard.logs.drain(..).collect::<Vec<_>>(),
                guard.metrics.drain(..).collect::<Vec<_>>(),
            )
        };

        if spans.is_empty() && logs.is_empty() && metrics.is_empty() {
            return true;
        }

        let mut ok = true;
        let mut last_err = None;
        let mut sent_spans = 0u64;
        let mut sent_logs = 0u64;
        let mut sent_metrics = 0u64;

        const EXPORT_CHUNK_SIZE: usize = 128;
        for chunk in spans.chunks(EXPORT_CHUNK_SIZE) {
            let payload = build_traces_payload(&device_name, chunk);
            match self
                .post_json(&endpoint, "/v1/traces", &headers, &payload)
                .await
            {
                Ok(()) => sent_spans += chunk.len() as u64,
                Err(e) => {
                    ok = false;
                    last_err = Some(e);
                }
            }
        }
        for chunk in logs.chunks(EXPORT_CHUNK_SIZE) {
            let payload = build_logs_payload(&device_name, chunk);
            match self
                .post_json(&endpoint, "/v1/logs", &headers, &payload)
                .await
            {
                Ok(()) => sent_logs += chunk.len() as u64,
                Err(e) => {
                    ok = false;
                    last_err = Some(e);
                }
            }
        }
        if !metrics.is_empty() {
            let payload = build_metrics_payload(&device_name, &metrics);
            match self
                .post_json(&endpoint, "/v1/metrics", &headers, &payload)
                .await
            {
                Ok(()) => sent_metrics = metrics.len() as u64,
                Err(e) => {
                    ok = false;
                    last_err = Some(e);
                }
            }
        }

        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.exported_spans += sent_spans;
        guard.exported_logs += sent_logs;
        guard.exported_metrics += sent_metrics;
        if ok {
            guard.last_export_ok_at = Some(now_rfc3339());
            guard.last_error = None;
        } else if let Some(err) = last_err {
            guard.last_error = Some(err);
        }
        ok
    }

    async fn run_flush_loop(&self) {
        let mut backoff_secs = FLUSH_INTERVAL_SECS;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                _ = self.inner.notify.notified() => {}
            }
            if self.flush_once().await {
                backoff_secs = FLUSH_INTERVAL_SECS;
            } else {
                backoff_secs = match backoff_secs {
                    0..=5 => 15,
                    6..=15 => 30,
                    _ => 60,
                };
            }
        }
    }

    async fn run_metrics_loop(
        &self,
        modem: Arc<ModemService>,
        sysfs: Arc<SysfsAdapter>,
        net: Arc<NetManager>,
    ) {
        let mut alerts = MetricAlertTracker::default();
        loop {
            let (active, interval_s, service_name) = {
                let guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                (
                    guard.config.enabled
                        && guard.config.metrics_enabled
                        && !guard.config.endpoint.is_empty(),
                    u64::from(guard.config.metrics_interval_s.clamp(15, 3600)),
                    guard.config.service_name.clone(),
                )
            };

            if !active {
                self.inner.notify.notified().await;
                continue;
            }

            let snap = modem.snapshot().await;
            let charging = sysfs.get_charging().await.ok();
            let thermals = sysfs.get_thermals().await.ok();
            let (dl_mbps, ul_mbps) = sysfs.read_net_rates().await;
            let clients_active = net
                .clients
                .list_clients()
                .await
                .map(|c| c.total_count.saturating_sub(c.blocked_count) as u64)
                .unwrap_or(0);

            let cpu_temp_c = super::alerts::cpu_temp_c(thermals.as_ref()).unwrap_or(0.0);

            let battery_pct = charging.as_ref().map(|c| c.battery_pct);
            let battery_temp_c = charging.as_ref().map(|c| c.temp_c).unwrap_or(0.0);
            alerts.observe(
                self,
                &snap.carrier_name,
                &snap.network_mode,
                snap.rsrp,
                battery_pct,
                battery_temp_c,
                thermals.as_ref(),
            );
            let now_ns = now_unix_ns();
            let point = DeviceMetricsPoint {
                service_name,
                timestamp_unix_ns: now_ns,
                carrier_name: snap.carrier_name,
                network_mode: snap.network_mode,
                rsrp_dbm: snap.rsrp,
                rsrq_db: snap.rsrq,
                sinr_db: snap.sinr,
                battery_pct: battery_pct.unwrap_or(0),
                battery_temp_c,
                cpu_temp_c,
                clients_active,
                dl_mbps,
                ul_mbps,
                host: collect_host_metrics(&self.inner.data_dir, now_ns),
            };

            {
                let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                let s = &mut *guard;
                push_bounded(&mut s.metrics, point, MAX_METRICS, &mut s.dropped_items);
            }

            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(interval_s)) => {}
                _ = self.inner.notify.notified() => {}
            }
        }
    }

    pub(super) async fn post_json<T: Serialize>(
        &self,
        endpoint: &str,
        path: &str,
        headers: &BTreeMap<String, String>,
        payload: &T,
    ) -> Result<(), String> {
        let mut header_map = HeaderMap::new();
        for (k, v) in headers {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            ) {
                header_map.insert(name, val);
            }
        }
        header_map
            .entry(CONTENT_TYPE)
            .or_insert_with(|| HeaderValue::from_static("application/json"));

        let raw = serde_json::to_vec(payload).map_err(|e| format!("OTLP encode {path}: {e}"))?;
        let (body, gzipped) = if header_map.contains_key(CONTENT_ENCODING) {
            (raw, false)
        } else {
            encode_otlp_body(raw)
        };
        if gzipped {
            header_map.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        }

        let url = format!("{endpoint}{path}");
        let resp = self
            .inner
            .client
            .post(&url)
            .timeout(Duration::from_secs(5))
            .headers(header_map)
            .body(body)
            .send()
            .await
            .map_err(|e| format!("OTLP POST {path}: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("OTLP POST {path} returned HTTP {}", resp.status()));
        }
        Ok(())
    }

    pub fn ingest_client_batch(
        &self,
        batch: ClientTelemetryBatch,
    ) -> ClientTelemetryIngestResponse {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        let s = &mut *guard;
        let total = (batch.spans.len() + batch.logs.len()) as u32;
        if !s.config.enabled || s.config.endpoint.is_empty() {
            return ClientTelemetryIngestResponse {
                enabled: false,
                accepted_spans: 0,
                accepted_logs: 0,
                dropped: total,
            };
        }

        let svc = batch.source.default_service_name().to_string();
        let ver = batch
            .app_version
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("unknown")
            .to_string();

        let mut accepted_spans = 0u32;
        let mut accepted_logs = 0u32;
        let mut dropped = 0u32;

        if s.config.traces_enabled {
            for (idx, span) in batch.spans.into_iter().enumerate() {
                if idx >= MAX_CLIENT_BATCH
                    || !is_valid_trace_id(&span.trace_id)
                    || !is_valid_span_id(&span.span_id)
                {
                    dropped += 1;
                    continue;
                }
                let rec = OtlpSpanRecord {
                    service_name: svc.clone(),
                    service_version: ver.clone(),
                    trace_id: span.trace_id.to_ascii_lowercase(),
                    span_id: span.span_id.to_ascii_lowercase(),
                    parent_span_id: span
                        .parent_span_id
                        .filter(|p| is_valid_span_id(p))
                        .map(|p| p.to_ascii_lowercase()),
                    name: span.name,
                    kind: match span.kind.as_deref() {
                        Some("server") => 2,
                        Some("client") => 3,
                        _ => 1,
                    },
                    start_unix_ns: span.start_unix_ns,
                    end_unix_ns: span.end_unix_ns,
                    status_code: match span.status_code.as_deref() {
                        Some("ok") => 1,
                        Some("error") => 2,
                        _ => 0,
                    },
                    status_message: span.status_message,
                    attributes: span.attributes,
                };
                push_bounded(&mut s.spans, rec, MAX_SPANS, &mut s.dropped_items);
                accepted_spans += 1;
            }
        } else {
            dropped += batch.spans.len() as u32;
        }

        if s.config.logs_enabled {
            let min_rank = s.config.log_level.rank();
            for (idx, log) in batch.logs.into_iter().enumerate() {
                if idx >= MAX_CLIENT_BATCH || log.severity.rank() < min_rank {
                    dropped += 1;
                    continue;
                }
                let rec = OtlpLogRecord {
                    service_name: svc.clone(),
                    service_version: ver.clone(),
                    timestamp_unix_ns: if log.timestamp_unix_ns == 0 {
                        now_unix_ns()
                    } else {
                        log.timestamp_unix_ns
                    },
                    severity: log.severity,
                    body: log.body,
                    trace_id: log
                        .trace_id
                        .filter(|t| is_valid_trace_id(t))
                        .map(|t| t.to_ascii_lowercase()),
                    span_id: log
                        .span_id
                        .filter(|id| is_valid_span_id(id))
                        .map(|id| id.to_ascii_lowercase()),
                    attributes: log.attributes,
                };
                push_bounded(&mut s.logs, rec, MAX_LOGS, &mut s.dropped_items);
                accepted_logs += 1;
            }
        } else {
            dropped += batch.logs.len() as u32;
        }

        let wake = s.spans.len() + s.logs.len() >= FLUSH_THRESHOLD;
        drop(guard);
        if wake {
            self.inner.notify.notify_one();
        }

        ClientTelemetryIngestResponse {
            enabled: true,
            accepted_spans,
            accepted_logs,
            dropped,
        }
    }

    pub async fn send_test_telemetry(&self) -> ObservabilityTestResponse {
        let trace_id = new_trace_id();
        let span_id = new_span_id();
        let (endpoint, headers, service_name, device_name) = {
            let s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            (
                s.config.endpoint.clone(),
                s.config.headers.clone(),
                s.config.service_name.clone(),
                s.device_name.clone(),
            )
        };
        if endpoint.is_empty() {
            return ObservabilityTestResponse {
                ok: false,
                duration_ms: 0,
                trace_id,
                error: Some("OTLP endpoint is not configured".to_string()),
            };
        }

        let now = now_unix_ns();
        let mut attrs = BTreeMap::new();
        attrs.insert("linklan.test".to_string(), "true".to_string());
        let span = OtlpSpanRecord {
            service_name: service_name.clone(),
            service_version: env!("CARGO_PKG_VERSION").to_string(),
            trace_id: trace_id.clone(),
            span_id: span_id.clone(),
            parent_span_id: None,
            name: "linklan.observability.test".to_string(),
            kind: 1,
            start_unix_ns: now,
            end_unix_ns: now + 1_000_000,
            status_code: 1,
            status_message: None,
            attributes: attrs.clone(),
        };
        let log = OtlpLogRecord {
            service_name,
            service_version: env!("CARGO_PKG_VERSION").to_string(),
            timestamp_unix_ns: now,
            severity: ObservabilityLogLevel::Info,
            body: "OpenLinklan OTLP connectivity check".to_string(),
            trace_id: Some(trace_id.clone()),
            span_id: Some(span_id),
            attributes: attrs,
        };

        let started = Instant::now();
        let trace_res = self
            .post_json(
                &endpoint,
                "/v1/traces",
                &headers,
                &build_traces_payload(&device_name, &[span]),
            )
            .await;
        let log_res = self
            .post_json(
                &endpoint,
                "/v1/logs",
                &headers,
                &build_logs_payload(&device_name, &[log]),
            )
            .await;
        let duration_ms = started.elapsed().as_millis() as u64;

        match trace_res.and(log_res) {
            Ok(()) => {
                let mut s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                s.last_export_ok_at = Some(now_rfc3339());
                s.last_error = None;
                s.exported_spans += 1;
                s.exported_logs += 1;
                ObservabilityTestResponse {
                    ok: true,
                    duration_ms,
                    trace_id,
                    error: None,
                }
            }
            Err(err) => {
                let mut s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                s.last_error = Some(err.clone());
                ObservabilityTestResponse {
                    ok: false,
                    duration_ms,
                    trace_id,
                    error: Some(err),
                }
            }
        }
    }
}

pub(super) const OTLP_GZIP_THRESHOLD_BYTES: usize = 512;

pub(super) fn encode_otlp_body(raw: Vec<u8>) -> (Vec<u8>, bool) {
    if raw.len() < OTLP_GZIP_THRESHOLD_BYTES {
        return (raw, false);
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    if encoder.write_all(&raw).is_ok() {
        if let Ok(gz) = encoder.finish() {
            if gz.len() < raw.len() {
                return (gz, true);
            }
        }
    }
    (raw, false)
}
