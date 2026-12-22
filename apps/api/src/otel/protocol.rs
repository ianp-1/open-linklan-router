use std::borrow::Cow;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use rand::Rng;
use reqwest::Url;
use serde::{Serialize, Serializer};

use crate::config::ObservabilityConfig;
use crate::redact::LogRedactor;
use crate::types::ObservabilityLogLevel;

const MAX_BODY_BYTES: usize = 2048;
const MAX_ATTR_BYTES: usize = 256;
const MAX_ATTRS: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceContext {
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
}

impl TraceContext {
    pub fn from_header(header: Option<&str>) -> Self {
        let parsed = header.and_then(parse_traceparent);
        match parsed {
            Some((trace_id, parent_span_id)) => Self {
                trace_id,
                span_id: new_span_id(),
                parent_span_id: Some(parent_span_id),
            },
            None => Self {
                trace_id: new_trace_id(),
                span_id: new_span_id(),
                parent_span_id: None,
            },
        }
    }

    pub fn header_value(&self) -> String {
        format!("00-{}-{}-01", self.trace_id, self.span_id)
    }
}

pub fn parse_traceparent(raw: &str) -> Option<(String, String)> {
    let mut parts = raw.trim().split('-');
    let version = parts.next()?;
    let trace_id = parts.next()?;
    let span_id = parts.next()?;
    let flags = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if version.len() != 2 || !is_hex(version) || version == "ff" {
        return None;
    }
    if !is_valid_trace_id(trace_id) || !is_valid_span_id(span_id) {
        return None;
    }
    if flags.len() != 2 || !is_hex(flags) {
        return None;
    }
    Some((trace_id.to_ascii_lowercase(), span_id.to_ascii_lowercase()))
}

pub fn is_valid_trace_id(raw: &str) -> bool {
    raw.len() == 32 && is_hex(raw) && !raw.bytes().all(|b| b == b'0')
}

pub fn is_valid_span_id(raw: &str) -> bool {
    raw.len() == 16 && is_hex(raw) && !raw.bytes().all(|b| b == b'0')
}

fn is_hex(raw: &str) -> bool {
    raw.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn new_trace_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    if bytes.iter().all(|b| *b == 0) {
        bytes[15] = 1;
    }
    hex::encode(bytes)
}

pub fn new_span_id() -> String {
    let mut bytes = [0u8; 8];
    rand::rng().fill_bytes(&mut bytes);
    if bytes.iter().all(|b| *b == 0) {
        bytes[7] = 1;
    }
    hex::encode(bytes)
}

pub fn now_unix_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

pub fn validate_otlp_endpoint(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("endpoint must not contain whitespace or control characters".to_string());
    }
    let parsed = Url::parse(trimmed).map_err(|e| format!("invalid endpoint URL: {e}"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(format!("unsupported endpoint scheme: {other}")),
    }
    if parsed.host_str().is_none() {
        return Err("endpoint URL must include a host".to_string());
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvOtlpEndpoint {
    Disabled,
    Url(String),
}

pub fn parse_env_otlp_endpoint(raw: &str) -> Option<EnvOtlpEndpoint> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "off" | "false" | "none" | "disabled"
        )
    {
        return Some(EnvOtlpEndpoint::Disabled);
    }
    validate_otlp_endpoint(trimmed)
        .ok()
        .filter(|s| !s.is_empty())
        .map(EnvOtlpEndpoint::Url)
}

pub fn merge_effective_config(
    base: &ObservabilityConfig,
    env_endpoint: Option<&EnvOtlpEndpoint>,
    env_headers: &BTreeMap<String, String>,
    env_service_name: Option<&str>,
) -> ObservabilityConfig {
    let mut cfg = base.clone();
    match env_endpoint {
        Some(EnvOtlpEndpoint::Url(ep)) => {
            cfg.enabled = true;
            cfg.endpoint = ep.clone();
        }
        Some(EnvOtlpEndpoint::Disabled) => {
            cfg.enabled = false;
            cfg.endpoint.clear();
        }
        None => {}
    }
    if !env_headers.is_empty() {
        cfg.headers = env_headers.clone();
    }
    if let Some(svc) = env_service_name {
        cfg.service_name = svc.to_string();
    }
    cfg
}

pub fn parse_otlp_headers(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in raw.split(',') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if !key.is_empty() && !val.is_empty() {
            map.insert(key.to_string(), val.to_string());
        }
    }
    map
}

#[derive(Debug, Clone)]
pub struct OtlpSpanRecord {
    pub service_name: String,
    pub service_version: String,
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub name: String,
    pub kind: u8,
    pub start_unix_ns: u64,
    pub end_unix_ns: u64,
    pub status_code: u8,
    pub status_message: Option<String>,
    pub attributes: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct OtlpLogRecord {
    pub service_name: String,
    pub service_version: String,
    pub timestamp_unix_ns: u64,
    pub severity: ObservabilityLogLevel,
    pub body: String,
    pub trace_id: Option<String>,
    pub span_id: Option<String>,
    pub attributes: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct DeviceMetricsPoint {
    pub service_name: String,
    pub timestamp_unix_ns: u64,
    pub carrier_name: String,
    pub network_mode: String,
    pub rsrp_dbm: f64,
    pub rsrq_db: f64,
    pub sinr_db: f64,
    pub battery_pct: u8,
    pub battery_temp_c: f64,
    pub cpu_temp_c: f64,
    pub clients_active: u64,
    pub dl_mbps: f64,
    pub ul_mbps: f64,
    pub host: Option<super::hostmetrics::HostMetricsSample>,
}

#[inline]
fn contains_ascii_ci(haystack: &[u8], needle_lower: &[u8]) -> bool {
    let nlen = needle_lower.len();
    if nlen == 0 {
        return true;
    }
    if nlen > haystack.len() {
        return false;
    }
    let first = needle_lower[0];
    let first_upper = first.to_ascii_uppercase();
    let end = haystack.len() - nlen + 1;
    let mut i = 0usize;
    while i < end {
        let b = haystack[i];
        if (b == first || b == first_upper)
            && haystack[i + 1..i + nlen].eq_ignore_ascii_case(&needle_lower[1..])
        {
            return true;
        }
        i += 1;
    }
    false
}

/// Fast single-pass prefilter mathematically equivalent to checking whether
/// `LogRedactor::redact(s)` can possibly modify `s`. Any string containing a
/// trigger byte (`"`, `=`, `:`, `+`), >=15 ASCII digits, or `tskey-` /
/// `connect-network` / `llk_` / `bearer ` falls through to full redaction.
#[inline]
pub(crate) fn needs_redaction(input: &str) -> bool {
    let bytes = input.as_bytes();
    let mut digits = 0usize;
    let mut has_hyphen = false;
    let mut has_underscore = false;
    let mut has_space = false;
    for &b in bytes {
        match b {
            b'"' | b'=' | b':' | b'+' => return true,
            b'0'..=b'9' => {
                digits += 1;
                if digits >= 15 {
                    return true;
                }
            }
            b'-' => has_hyphen = true,
            b'_' => has_underscore = true,
            b' ' | b'\t' => has_space = true,
            _ => {}
        }
    }
    if has_hyphen
        && (contains_ascii_ci(bytes, b"tskey-")
            || bytes.windows(15).any(|w| w == b"connect-network"))
    {
        return true;
    }
    if has_underscore && bytes.len() > 12 && contains_ascii_ci(bytes, b"llk_") {
        return true;
    }
    if has_space && bytes.len() >= 8 && contains_ascii_ci(bytes, b"bearer") {
        return true;
    }
    false
}

#[inline]
fn truncate_utf8_str(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[inline]
fn sanitize_cow<'a>(input: &'a str, max_bytes: usize) -> Cow<'a, str> {
    if !needs_redaction(input) {
        return Cow::Borrowed(truncate_utf8_str(input, max_bytes));
    }
    let mut clean = LogRedactor::redact(input);
    if clean.len() > max_bytes {
        let end = truncate_utf8_str(&clean, max_bytes).len();
        clean.truncate(end);
    }
    Cow::Owned(clean)
}

#[derive(Debug, Serialize)]
pub struct OtlpAnyValue<'a> {
    #[serde(rename = "stringValue")]
    pub string_value: Cow<'a, str>,
}

#[derive(Debug, Serialize)]
pub struct OtlpKeyValue<'a> {
    pub key: Cow<'a, str>,
    pub value: OtlpAnyValue<'a>,
}

impl<'a> OtlpKeyValue<'a> {
    pub fn borrowed(key: &'a str, val: &'a str) -> Self {
        Self {
            key: Cow::Borrowed(key),
            value: OtlpAnyValue {
                string_value: Cow::Borrowed(val),
            },
        }
    }

    fn static_key(key: &'static str, val: Cow<'a, str>) -> Self {
        Self {
            key: Cow::Borrowed(key),
            value: OtlpAnyValue { string_value: val },
        }
    }
}

#[derive(Debug, Serialize)]
pub struct OtlpResource<'a> {
    pub attributes: [OtlpKeyValue<'a>; 5],
}

#[derive(Debug, Serialize)]
pub struct OtlpScope {
    pub name: &'static str,
    pub version: &'static str,
}

#[derive(Debug, Serialize)]
pub struct OtlpStatus<'a> {
    pub code: u8,
    pub message: Cow<'a, str>,
}

#[derive(Debug, Serialize)]
pub struct OtlpSpan<'a> {
    #[serde(rename = "traceId")]
    pub trace_id: &'a str,
    #[serde(rename = "spanId")]
    pub span_id: &'a str,
    #[serde(rename = "parentSpanId", skip_serializing_if = "Option::is_none")]
    pub parent_span_id: Option<&'a str>,
    pub name: Cow<'a, str>,
    pub kind: u8,
    #[serde(rename = "startTimeUnixNano", serialize_with = "ser_u64_str")]
    pub start_time_unix_nano: u64,
    #[serde(rename = "endTimeUnixNano", serialize_with = "ser_u64_str")]
    pub end_time_unix_nano: u64,
    pub attributes: Vec<OtlpKeyValue<'a>>,
    pub status: OtlpStatus<'a>,
}

#[derive(Debug, Serialize)]
pub struct OtlpScopeSpans<'a> {
    pub scope: OtlpScope,
    pub spans: Vec<OtlpSpan<'a>>,
}

#[derive(Debug, Serialize)]
pub struct OtlpResourceSpans<'a> {
    pub resource: OtlpResource<'a>,
    #[serde(rename = "scopeSpans")]
    pub scope_spans: [OtlpScopeSpans<'a>; 1],
}

#[derive(Debug, Serialize)]
pub struct OtlpTracesPayload<'a> {
    #[serde(rename = "resourceSpans")]
    pub resource_spans: Vec<OtlpResourceSpans<'a>>,
}

#[derive(Debug, Serialize)]
pub struct OtlpLog<'a> {
    #[serde(rename = "timeUnixNano", serialize_with = "ser_u64_str")]
    pub time_unix_nano: u64,
    #[serde(rename = "severityNumber")]
    pub severity_number: u8,
    #[serde(rename = "severityText")]
    pub severity_text: &'static str,
    pub body: OtlpAnyValue<'a>,
    pub attributes: Vec<OtlpKeyValue<'a>>,
    #[serde(rename = "traceId", skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<&'a str>,
    #[serde(rename = "spanId", skip_serializing_if = "Option::is_none")]
    pub span_id: Option<&'a str>,
}

#[derive(Debug, Serialize)]
pub struct OtlpScopeLogs<'a> {
    pub scope: OtlpScope,
    #[serde(rename = "logRecords")]
    pub log_records: Vec<OtlpLog<'a>>,
}

#[derive(Debug, Serialize)]
pub struct OtlpResourceLogs<'a> {
    pub resource: OtlpResource<'a>,
    #[serde(rename = "scopeLogs")]
    pub scope_logs: [OtlpScopeLogs<'a>; 1],
}

#[derive(Debug, Serialize)]
pub struct OtlpLogsPayload<'a> {
    #[serde(rename = "resourceLogs")]
    pub resource_logs: Vec<OtlpResourceLogs<'a>>,
}

#[derive(Debug, Serialize)]
pub struct OtlpNumberDataPoint<'a> {
    #[serde(rename = "timeUnixNano", serialize_with = "ser_u64_str")]
    pub time_unix_nano: u64,
    #[serde(rename = "asDouble", skip_serializing_if = "Option::is_none")]
    pub as_double: Option<f64>,
    #[serde(
        rename = "asInt",
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_i64_str"
    )]
    pub as_int: Option<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<OtlpKeyValue<'a>>,
}

#[derive(Debug, Serialize)]
pub struct OtlpGauge<'a> {
    #[serde(rename = "dataPoints")]
    pub data_points: Vec<OtlpNumberDataPoint<'a>>,
}

#[derive(Debug, Serialize)]
pub struct OtlpSum<'a> {
    #[serde(rename = "aggregationTemporality")]
    pub aggregation_temporality: u8,
    #[serde(rename = "isMonotonic")]
    pub is_monotonic: bool,
    #[serde(rename = "dataPoints")]
    pub data_points: Vec<OtlpNumberDataPoint<'a>>,
}

#[derive(Debug, Serialize)]
pub struct OtlpMetric<'a> {
    pub name: &'static str,
    pub unit: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gauge: Option<OtlpGauge<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sum: Option<OtlpSum<'a>>,
}

#[derive(Debug, Serialize)]
pub struct OtlpScopeMetrics<'a> {
    pub scope: OtlpScope,
    pub metrics: Vec<OtlpMetric<'a>>,
}

#[derive(Debug, Serialize)]
pub struct OtlpResourceMetrics<'a> {
    pub resource: OtlpResource<'a>,
    #[serde(rename = "scopeMetrics")]
    pub scope_metrics: [OtlpScopeMetrics<'a>; 1],
}

#[derive(Debug, Serialize)]
pub struct OtlpMetricsPayload<'a> {
    #[serde(rename = "resourceMetrics")]
    pub resource_metrics: Vec<OtlpResourceMetrics<'a>>,
}

fn ser_u64_str<S: Serializer>(val: &u64, s: S) -> Result<S::Ok, S::Error> {
    s.collect_str(val)
}

fn ser_opt_i64_str<S: Serializer>(val: &Option<i64>, s: S) -> Result<S::Ok, S::Error> {
    match val {
        Some(v) => s.collect_str(v),
        None => s.serialize_none(),
    }
}

fn otlp_scope() -> OtlpScope {
    OtlpScope {
        name: "linklan-otel",
        version: env!("CARGO_PKG_VERSION"),
    }
}

fn build_resource<'a>(
    service_name: &'a str,
    service_version: &'a str,
    device_name: &'a str,
) -> OtlpResource<'a> {
    OtlpResource {
        attributes: [
            OtlpKeyValue::static_key("service.name", sanitize_cow(service_name, 128)),
            OtlpKeyValue::static_key("service.version", sanitize_cow(service_version, 64)),
            OtlpKeyValue::static_key("host.name", sanitize_cow(device_name, 128)),
            OtlpKeyValue::borrowed("os.type", std::env::consts::OS),
            OtlpKeyValue::borrowed("host.arch", std::env::consts::ARCH),
        ],
    }
}

#[inline]
fn is_sensitive_attr_key(key: &str) -> bool {
    let t = key.trim();
    t.eq_ignore_ascii_case("token")
        || t.eq_ignore_ascii_case("secret")
        || t.eq_ignore_ascii_case("password")
        || t.eq_ignore_ascii_case("authorization")
        || t.eq_ignore_ascii_case("cookie")
        || t.eq_ignore_ascii_case("api_key")
        || t.eq_ignore_ascii_case("x-api-key")
}

fn encode_attrs<'a>(attrs: &'a BTreeMap<String, String>) -> Vec<OtlpKeyValue<'a>> {
    let mut out = Vec::with_capacity(attrs.len().min(MAX_ATTRS));
    for (k, v) in attrs.iter().take(MAX_ATTRS) {
        let val = if is_sensitive_attr_key(k) {
            Cow::Borrowed("[REDACTED]")
        } else {
            sanitize_cow(v, MAX_ATTR_BYTES)
        };
        out.push(OtlpKeyValue {
            key: sanitize_cow(k, 128),
            value: OtlpAnyValue { string_value: val },
        });
    }
    out
}

#[inline]
fn encode_span<'a>(s: &'a OtlpSpanRecord) -> OtlpSpan<'a> {
    OtlpSpan {
        trace_id: s.trace_id.as_str(),
        span_id: s.span_id.as_str(),
        parent_span_id: s.parent_span_id.as_deref(),
        name: sanitize_cow(&s.name, 256),
        kind: s.kind,
        start_time_unix_nano: s.start_unix_ns,
        end_time_unix_nano: s.end_unix_ns.max(s.start_unix_ns),
        attributes: encode_attrs(&s.attributes),
        status: OtlpStatus {
            code: s.status_code,
            message: s
                .status_message
                .as_deref()
                .map(|m| sanitize_cow(m, 256))
                .unwrap_or(Cow::Borrowed("")),
        },
    }
}

pub fn build_traces_payload<'a>(
    device_name: &'a str,
    spans: &'a [OtlpSpanRecord],
) -> OtlpTracesPayload<'a> {
    let Some(first) = spans.first() else {
        return OtlpTracesPayload {
            resource_spans: Vec::new(),
        };
    };
    let same_group = spans.iter().all(|s| {
        s.service_name == first.service_name && s.service_version == first.service_version
    });
    if same_group {
        let encoded_spans = spans.iter().map(encode_span).collect();
        return OtlpTracesPayload {
            resource_spans: vec![OtlpResourceSpans {
                resource: build_resource(&first.service_name, &first.service_version, device_name),
                scope_spans: [OtlpScopeSpans {
                    scope: otlp_scope(),
                    spans: encoded_spans,
                }],
            }],
        };
    }

    let mut groups: BTreeMap<(&'a str, &'a str), Vec<&'a OtlpSpanRecord>> = BTreeMap::new();
    for s in spans {
        groups
            .entry((s.service_name.as_str(), s.service_version.as_str()))
            .or_default()
            .push(s);
    }

    let resource_spans = groups
        .into_iter()
        .map(|((svc, ver), items)| OtlpResourceSpans {
            resource: build_resource(svc, ver, device_name),
            scope_spans: [OtlpScopeSpans {
                scope: otlp_scope(),
                spans: items.into_iter().map(encode_span).collect(),
            }],
        })
        .collect();

    OtlpTracesPayload { resource_spans }
}

#[inline]
fn encode_log<'a>(l: &'a OtlpLogRecord) -> OtlpLog<'a> {
    OtlpLog {
        time_unix_nano: l.timestamp_unix_ns,
        severity_number: l.severity.severity_number(),
        severity_text: l.severity.severity_text(),
        body: OtlpAnyValue {
            string_value: sanitize_cow(&l.body, MAX_BODY_BYTES),
        },
        attributes: encode_attrs(&l.attributes),
        trace_id: l.trace_id.as_deref(),
        span_id: l.span_id.as_deref(),
    }
}

pub fn build_logs_payload<'a>(
    device_name: &'a str,
    logs: &'a [OtlpLogRecord],
) -> OtlpLogsPayload<'a> {
    let Some(first) = logs.first() else {
        return OtlpLogsPayload {
            resource_logs: Vec::new(),
        };
    };
    let same_group = logs.iter().all(|l| {
        l.service_name == first.service_name && l.service_version == first.service_version
    });
    if same_group {
        let encoded_logs = logs.iter().map(encode_log).collect();
        return OtlpLogsPayload {
            resource_logs: vec![OtlpResourceLogs {
                resource: build_resource(&first.service_name, &first.service_version, device_name),
                scope_logs: [OtlpScopeLogs {
                    scope: otlp_scope(),
                    log_records: encoded_logs,
                }],
            }],
        };
    }

    let mut groups: BTreeMap<(&'a str, &'a str), Vec<&'a OtlpLogRecord>> = BTreeMap::new();
    for item in logs {
        groups
            .entry((item.service_name.as_str(), item.service_version.as_str()))
            .or_default()
            .push(item);
    }

    let resource_logs = groups
        .into_iter()
        .map(|((svc, ver), items)| OtlpResourceLogs {
            resource: build_resource(svc, ver, device_name),
            scope_logs: [OtlpScopeLogs {
                scope: otlp_scope(),
                log_records: items.into_iter().map(encode_log).collect(),
            }],
        })
        .collect();

    OtlpLogsPayload { resource_logs }
}

pub fn build_metrics_payload<'a>(
    device_name: &'a str,
    points: &'a [DeviceMetricsPoint],
) -> OtlpMetricsPayload<'a> {
    let Some(first) = points.first() else {
        return OtlpMetricsPayload {
            resource_metrics: Vec::new(),
        };
    };

    // Sanitize carrier_name and network_mode once per point instead of once per gauge (9x savings).
    let point_attrs: Vec<(Cow<'a, str>, Cow<'a, str>)> = points
        .iter()
        .map(|p| {
            (
                sanitize_cow(&p.carrier_name, 64),
                sanitize_cow(&p.network_mode, 32),
            )
        })
        .collect();

    let gauge = |name: &'static str,
                 unit: &'static str,
                 extractor: fn(&DeviceMetricsPoint) -> f64|
     -> OtlpMetric<'a> {
        let data_points = points
            .iter()
            .zip(point_attrs.iter())
            .map(|(p, (carrier, mode))| OtlpNumberDataPoint {
                time_unix_nano: p.timestamp_unix_ns,
                as_double: Some(extractor(p)),
                as_int: None,
                attributes: vec![
                    OtlpKeyValue::static_key("carrier", carrier.clone()),
                    OtlpKeyValue::static_key("network_mode", mode.clone()),
                ],
            })
            .collect();
        OtlpMetric {
            name,
            unit,
            gauge: Some(OtlpGauge { data_points }),
            sum: None,
        }
    };

    let mut metrics = vec![
        gauge("linklan.cellular.rsrp_dbm", "dBm", |p| p.rsrp_dbm),
        gauge("linklan.cellular.rsrq_db", "dB", |p| p.rsrq_db),
        gauge("linklan.cellular.sinr_db", "dB", |p| p.sinr_db),
        gauge("linklan.power.battery_pct", "%", |p| {
            f64::from(p.battery_pct)
        }),
        gauge("linklan.power.battery_temp_c", "Cel", |p| p.battery_temp_c),
        gauge("linklan.power.cpu_temp_c", "Cel", |p| p.cpu_temp_c),
        gauge("linklan.clients.active", "1", |p| p.clients_active as f64),
        gauge("linklan.net.dl_mbps", "Mbit/s", |p| p.dl_mbps),
        gauge("linklan.net.ul_mbps", "Mbit/s", |p| p.ul_mbps),
    ];
    if let Some(host) = points.iter().rev().find_map(|p| p.host.as_ref()) {
        metrics.extend(super::hostmetrics::build_host_metrics_entries(host));
    }

    OtlpMetricsPayload {
        resource_metrics: vec![OtlpResourceMetrics {
            resource: build_resource(&first.service_name, env!("CARGO_PKG_VERSION"), device_name),
            scope_metrics: [OtlpScopeMetrics {
                scope: otlp_scope(),
                metrics,
            }],
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_format_traceparent() {
        let valid = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
        let ctx = TraceContext::from_header(Some(valid));
        assert_eq!(ctx.trace_id, "4bf92f3577b34da6a3ce929d0e0e4736");
        assert_eq!(ctx.parent_span_id.as_deref(), Some("00f067aa0ba902b7"));
        assert_eq!(ctx.span_id.len(), 16);
        assert!(ctx
            .header_value()
            .starts_with("00-4bf92f3577b34da6a3ce929d0e0e4736-"));

        assert!(
            parse_traceparent("00-00000000000000000000000000000000-00f067aa0ba902b7-01").is_none()
        );
        assert!(parse_traceparent("bad").is_none());
    }

    #[test]
    fn validate_endpoint_and_headers() {
        assert_eq!(validate_otlp_endpoint("").unwrap(), "");
        assert_eq!(
            validate_otlp_endpoint("https://otel.example.com/").unwrap(),
            "https://otel.example.com"
        );
        assert!(validate_otlp_endpoint("ftp://otel.example.com").is_err());
        assert!(validate_otlp_endpoint("https://otel.example.com/bad path").is_err());

        let headers = parse_otlp_headers("Authorization=Bearer tok123, X-Org=example");
        assert_eq!(headers.get("Authorization").unwrap(), "Bearer tok123");
        assert_eq!(headers.get("X-Org").unwrap(), "example");
    }

    #[test]
    fn payloads_redact_secrets_and_preserve_otlp_shape() {
        let mut attrs = BTreeMap::new();
        attrs.insert("detail".to_string(), "token=supersecret123".to_string());
        attrs.insert("authorization".to_string(), "raw-bearer-value".to_string());
        let span = OtlpSpanRecord {
            service_name: "linklan-agent".to_string(),
            service_version: "1.0.0".to_string(),
            trace_id: new_trace_id(),
            span_id: new_span_id(),
            parent_span_id: None,
            name: "GET /api/status".to_string(),
            kind: 2,
            start_unix_ns: 1_000,
            end_unix_ns: 2_000,
            status_code: 1,
            status_message: None,
            attributes: attrs.clone(),
        };
        let traces: serde_json::Value = serde_json::from_slice(
            &serde_json::to_vec(&build_traces_payload("LA7-5G", &[span])).unwrap(),
        )
        .unwrap();
        let s = traces.to_string();
        assert!(!s.contains("supersecret123"));
        assert!(!s.contains("raw-bearer-value"));
        assert!(traces["resourceSpans"][0]["scopeSpans"][0]["spans"][0]["traceId"].is_string());
        assert_eq!(
            traces["resourceSpans"][0]["scopeSpans"][0]["spans"][0]["startTimeUnixNano"],
            "1000"
        );
        assert_eq!(
            traces["resourceSpans"][0]["scopeSpans"][0]["spans"][0]["endTimeUnixNano"],
            "2000"
        );
        assert!(traces["resourceSpans"][0]["scopeSpans"][0]["spans"][0]
            .get("parentSpanId")
            .is_none());

        let log = OtlpLogRecord {
            service_name: "linklan-web".to_string(),
            service_version: "1.0.0".to_string(),
            timestamp_unix_ns: 5_000,
            severity: ObservabilityLogLevel::Error,
            body: "auth failed password=mysecretpw".to_string(),
            trace_id: Some(new_trace_id()),
            span_id: None,
            attributes: attrs,
        };
        let logs: serde_json::Value = serde_json::from_slice(
            &serde_json::to_vec(&build_logs_payload("LA7-5G", &[log])).unwrap(),
        )
        .unwrap();
        let ls = logs.to_string();
        assert!(!ls.contains("mysecretpw"));
        assert_eq!(
            logs["resourceLogs"][0]["scopeLogs"][0]["logRecords"][0]["severityNumber"],
            17
        );
        assert_eq!(
            logs["resourceLogs"][0]["scopeLogs"][0]["logRecords"][0]["timeUnixNano"],
            "5000"
        );
        assert!(logs["resourceLogs"][0]["scopeLogs"][0]["logRecords"][0]
            .get("spanId")
            .is_none());
    }

    #[test]
    fn sanitize_cow_matches_log_redactor_on_adversarial_and_clean_inputs() {
        let cases = [
            "GET /api/status",
            "T-Mobile",
            "5G NSA",
            "linklan-agent",
            "token=abc123",
            "password=secret",
            "Authorization: Bearer xyz789",
            "bearer   tok456",
            "BEARER \"quotedtok\"",
            "llk_1234567890abcdef",
            "llk_short",
            "tskey-auth-k123456-abcdef",
            "connect-network MySsid wpa2 MyPass123",
            "{\"psk\":\"hunter2\",\"other\":\"ok\"}",
            "LPA:1$smdp.example$MATCH",
            "aa:bb:cc:dd:ee:ff",
            "+14155551234",
            "8901234567890123456F",
            "123456789012345",
            "12345678901234",
            "/api/esim/8901234567890123456F/enable",
            "http.response.status_code",
            "200",
        ];
        for s in cases {
            let expected = LogRedactor::redact(s);
            let actual = sanitize_cow(s, 256);
            assert_eq!(actual.as_ref(), expected.as_str(), "mismatch for {s:?}");
        }
    }
}
