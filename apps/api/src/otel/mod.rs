pub mod alerts;
pub mod hostmetrics;
pub mod protocol;
pub mod syslog_sources;
pub mod syslogs;
#[cfg(test)]
mod tests;
mod worker;

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use reqwest::header::{HeaderName, HeaderValue};
use tokio::sync::{Notify, RwLock};

use crate::config::{AgentConfig, CliArgs, ObservabilityConfig};
use crate::error::{AppError, AppResult};
use crate::shim_exec::BinRunner;
use crate::types::{ObservabilityStatus, ObservabilityUpdateRequest};

use protocol::{
    merge_effective_config, now_unix_ns, parse_env_otlp_endpoint, parse_otlp_headers,
    validate_otlp_endpoint, DeviceMetricsPoint, EnvOtlpEndpoint, OtlpLogRecord, OtlpSpanRecord,
};

pub(super) const MAX_SPANS: usize = 512;
pub(super) const MAX_LOGS: usize = 1024;
pub(super) const MAX_METRICS: usize = 32;
pub(super) const MAX_CLIENT_BATCH: usize = 200;
pub(super) const FLUSH_THRESHOLD: usize = 48;
pub(super) const FLUSH_INTERVAL_SECS: u64 = 15;

tokio::task_local! {
    pub static CURRENT_TRACE_ID: String;
    pub static CURRENT_SPAN_ID: String;
}

pub fn current_trace_id() -> Option<String> {
    CURRENT_TRACE_ID.try_with(|id| id.clone()).ok()
}

pub fn current_span_id() -> Option<String> {
    CURRENT_SPAN_ID.try_with(|id| id.clone()).ok()
}

pub(super) struct OtelState {
    pub config: ObservabilityConfig,
    pub device_name: String,
    pub spans: VecDeque<OtlpSpanRecord>,
    pub logs: VecDeque<OtlpLogRecord>,
    pub metrics: VecDeque<DeviceMetricsPoint>,
    pub last_export_ok_at: Option<String>,
    pub last_error: Option<String>,
    pub exported_spans: u64,
    pub exported_logs: u64,
    pub exported_metrics: u64,
    pub dropped_items: u64,
}

pub(super) struct OtelInner {
    pub state: Mutex<OtelState>,
    pub traces_active: AtomicBool,
    pub logs_active: AtomicBool,
    pub client: reqwest::Client,
    pub data_dir: PathBuf,
    pub bin_dir: PathBuf,
    pub is_mock: bool,
    pub notify: Notify,
    pub env_override: bool,
    pub env_endpoint: Option<EnvOtlpEndpoint>,
    pub env_headers: BTreeMap<String, String>,
    pub env_service_name: Option<String>,
}

#[derive(Clone)]
pub struct OtelExporter {
    pub(super) inner: Arc<OtelInner>,
}

impl std::fmt::Debug for OtelExporter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OtelExporter").finish_non_exhaustive()
    }
}

impl OtelExporter {
    pub fn new(args: &CliArgs, cfg: &AgentConfig, runner: BinRunner) -> Self {
        crate::config::ensure_ring_tls();
        let env_endpoint = args
            .otlp_endpoint
            .as_deref()
            .and_then(parse_env_otlp_endpoint);
        let env_headers = args
            .otlp_headers
            .as_deref()
            .map(parse_otlp_headers)
            .unwrap_or_default();
        let env_service_name = args
            .otlp_service_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let env_override = env_endpoint.is_some();

        let effective = merge_effective_config(
            &cfg.observability,
            env_endpoint.as_ref(),
            &env_headers,
            env_service_name.as_deref(),
        );

        let client = crate::config::shared_http_client(&runner);

        let traces_active =
            effective.enabled && !effective.endpoint.is_empty() && effective.traces_enabled;
        let logs_active =
            effective.enabled && !effective.endpoint.is_empty() && effective.logs_enabled;

        Self {
            inner: Arc::new(OtelInner {
                state: Mutex::new(OtelState {
                    config: effective,
                    device_name: cfg.device_name.clone(),
                    spans: VecDeque::new(),
                    logs: VecDeque::new(),
                    metrics: VecDeque::new(),
                    last_export_ok_at: None,
                    last_error: None,
                    exported_spans: 0,
                    exported_logs: 0,
                    exported_metrics: 0,
                    dropped_items: 0,
                }),
                traces_active: AtomicBool::new(traces_active),
                logs_active: AtomicBool::new(logs_active),
                client,
                data_dir: args.data_dir.clone(),
                bin_dir: args.bin_dir.clone(),
                is_mock: args.mock,
                notify: Notify::new(),
                env_override,
                env_endpoint,
                env_headers,
                env_service_name,
            }),
        }
    }

    pub fn service_name(&self) -> String {
        self.inner
            .state
            .lock()
            .map(|s| s.config.service_name.clone())
            .unwrap_or_else(|_| "linklan-agent".to_string())
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.inner.traces_active.load(Ordering::Relaxed)
            || self.inner.logs_active.load(Ordering::Relaxed)
    }

    pub fn status(&self) -> ObservabilityStatus {
        let s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        let header_keys: Vec<String> = s.config.headers.keys().cloned().collect();
        ObservabilityStatus {
            enabled: s.config.enabled,
            endpoint: s.config.endpoint.clone(),
            service_name: s.config.service_name.clone(),
            traces_enabled: s.config.traces_enabled,
            logs_enabled: s.config.logs_enabled,
            metrics_enabled: s.config.metrics_enabled,
            log_level: s.config.log_level,
            metrics_interval_s: s.config.metrics_interval_s,
            headers_configured: !header_keys.is_empty(),
            header_keys,
            last_export_ok_at: s.last_export_ok_at.clone(),
            last_error: s.last_error.clone(),
            exported_spans: s.exported_spans,
            exported_logs: s.exported_logs,
            exported_metrics: s.exported_metrics,
            dropped_items: s.dropped_items,
            env_override: self.inner.env_override,
        }
    }

    pub async fn update_config(
        &self,
        req: ObservabilityUpdateRequest,
        config_lock: &Arc<RwLock<AgentConfig>>,
        config_path: &Path,
    ) -> AppResult<ObservabilityStatus> {
        let clean_endpoint =
            validate_otlp_endpoint(&req.endpoint).map_err(AppError::bad_request)?;
        let interval = req.metrics_interval_s.clamp(15, 3600);
        let service_name = req
            .service_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("linklan-agent")
            .to_string();

        let sanitized_headers = req.headers.map(|hdrs| {
            hdrs.into_iter()
                .filter_map(|(k, v)| {
                    let key = k.trim().to_string();
                    let val = v.trim().to_string();
                    if key.is_empty() || val.is_empty() {
                        return None;
                    }
                    HeaderName::from_bytes(key.as_bytes()).ok()?;
                    HeaderValue::from_str(&val).ok()?;
                    Some((key, val))
                })
                .collect::<BTreeMap<String, String>>()
        });

        let device_name;
        let effective = {
            let mut guard = config_lock.write().await;
            let existing_headers = guard.observability.headers.clone();
            guard.observability = ObservabilityConfig {
                enabled: req.enabled,
                endpoint: clean_endpoint,
                service_name,
                traces_enabled: req.traces_enabled,
                logs_enabled: req.logs_enabled,
                metrics_enabled: req.metrics_enabled,
                log_level: req.log_level,
                metrics_interval_s: interval,
                headers: sanitized_headers.unwrap_or(existing_headers),
            };
            guard.save_atomic(config_path)?;
            device_name = guard.device_name.clone();
            merge_effective_config(
                &guard.observability,
                self.inner.env_endpoint.as_ref(),
                &self.inner.env_headers,
                self.inner.env_service_name.as_deref(),
            )
        };

        {
            let mut s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            let active_base = effective.enabled && !effective.endpoint.is_empty();
            self.inner
                .traces_active
                .store(active_base && effective.traces_enabled, Ordering::Release);
            self.inner
                .logs_active
                .store(active_base && effective.logs_enabled, Ordering::Release);
            s.config = effective;
            s.device_name = device_name;
            s.last_error = None;
            if !s.config.enabled || s.config.endpoint.is_empty() {
                s.spans.clear();
                s.spans.shrink_to_fit();
                s.logs.clear();
                s.logs.shrink_to_fit();
                s.metrics.clear();
                s.metrics.shrink_to_fit();
            } else {
                if !s.config.traces_enabled {
                    s.spans.clear();
                    s.spans.shrink_to_fit();
                }
                if !s.config.logs_enabled {
                    s.logs.clear();
                    s.logs.shrink_to_fit();
                }
                if !s.config.metrics_enabled {
                    s.metrics.clear();
                    s.metrics.shrink_to_fit();
                }
            }
        }
        self.inner.notify.notify_waiters();
        Ok(self.status())
    }

    pub fn record_span(&self, span: OtlpSpanRecord) {
        if !self.inner.traces_active.load(Ordering::Relaxed) {
            return;
        }
        let should_notify = {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            let s = &mut *guard;
            if !s.config.enabled || !s.config.traces_enabled || s.config.endpoint.is_empty() {
                return;
            }
            push_bounded(&mut s.spans, span, MAX_SPANS, &mut s.dropped_items);
            s.spans.len() + s.logs.len() >= FLUSH_THRESHOLD
        };
        if should_notify {
            self.inner.notify.notify_one();
        }
    }

    #[inline]
    pub fn record_agent_log(&self, level: &str, module: &str, clean_msg: &str) {
        if !self.inner.logs_active.load(Ordering::Relaxed) {
            return;
        }
        self.record_agent_log_with_attrs(level, module, clean_msg, BTreeMap::new());
    }

    pub fn record_agent_log_with_attrs(
        &self,
        level: &str,
        module: &str,
        body: &str,
        attrs: BTreeMap<String, String>,
    ) {
        if !self.inner.logs_active.load(Ordering::Relaxed) {
            return;
        }
        self.push_log_record(
            level,
            module,
            body,
            now_unix_ns(),
            current_trace_id(),
            current_span_id(),
            attrs,
        );
    }

    pub fn record_system_log(
        &self,
        level: &str,
        module: &str,
        body: &str,
        timestamp_unix_ns: Option<u64>,
        attrs: BTreeMap<String, String>,
    ) {
        if !self.inner.logs_active.load(Ordering::Relaxed) {
            return;
        }
        let ts = timestamp_unix_ns
            .filter(|&v| v > 0)
            .unwrap_or_else(now_unix_ns);
        self.push_log_record(level, module, body, ts, None, None, attrs);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_log_record(
        &self,
        level: &str,
        module: &str,
        body: &str,
        timestamp_unix_ns: u64,
        trace_id: Option<String>,
        span_id: Option<String>,
        mut attrs: BTreeMap<String, String>,
    ) {
        let should_notify = {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            let s = &mut *guard;
            if !s.config.enabled || !s.config.logs_enabled || s.config.endpoint.is_empty() {
                return;
            }
            if !s.config.log_level.allows(level) {
                return;
            }
            attrs.insert("module".to_string(), module.to_string());
            let record = OtlpLogRecord {
                service_name: s.config.service_name.clone(),
                service_version: env!("CARGO_PKG_VERSION").to_string(),
                timestamp_unix_ns,
                severity: crate::types::ObservabilityLogLevel::from_level_str(level),
                body: body.to_string(),
                trace_id,
                span_id,
                attributes: attrs,
            };
            push_bounded(&mut s.logs, record, MAX_LOGS, &mut s.dropped_items);
            s.spans.len() + s.logs.len() >= FLUSH_THRESHOLD
        };
        if should_notify {
            self.inner.notify.notify_one();
        }
    }

    #[cfg(test)]
    pub(crate) fn test_queued(&self) -> (Vec<OtlpSpanRecord>, Vec<OtlpLogRecord>) {
        let s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        (
            s.spans.iter().cloned().collect(),
            s.logs.iter().cloned().collect(),
        )
    }
}

pub(super) fn push_bounded<T>(queue: &mut VecDeque<T>, item: T, cap: usize, dropped: &mut u64) {
    if queue.len() >= cap {
        queue.pop_front();
        *dropped += 1;
    }
    queue.push_back(item);
}
