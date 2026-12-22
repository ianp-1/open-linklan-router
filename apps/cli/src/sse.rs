use std::ops::ControlFlow;
use std::time::Duration;

use futures_util::StreamExt;
use linklan_types::SseEvent;
use reqwest::header::{ACCEPT, AUTHORIZATION};
use tokio::time::{sleep, Instant};

use crate::client::Client;
use crate::error::{CliError, CliResult};

pub const DEFAULT_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);
const INITIAL_BACKOFF_MS: u64 = 250;
const MAX_BACKOFF_MS: u64 = 5000;
const MAX_SSE_LINE_BYTES: usize = 256 * 1024;
const MAX_SSE_EVENT_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamHealth {
    Live,
    Stale,
    Restarting,
    Offline,
}

impl StreamHealth {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Stale => "Stale",
            Self::Restarting => "Restarting",
            Self::Offline => "Offline",
        }
    }
}

#[derive(Debug, Clone)]
pub enum SseItem {
    Event {
        id: Option<String>,
        event: Option<String>,
        data: String,
        parsed: Option<Box<SseEvent>>,
    },
    Ping,
    Lagged(u64),
    Comment(String),
}

#[derive(Debug, Default)]
pub struct SseParser {
    buf: Vec<u8>,
    id: Option<String>,
    event: Option<String>,
    data_lines: Vec<String>,
    data_bytes: usize,
    dropping_line: bool,
    dropping_event: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_chunk(&mut self, bytes: &[u8]) -> Vec<SseItem> {
        let mut items = Vec::new();
        let mut slice = bytes;
        while !slice.is_empty() {
            if let Some(nl) = slice.iter().position(|&b| b == b'\n') {
                let seg = &slice[..nl];
                slice = &slice[nl + 1..];
                if self.dropping_line {
                    self.dropping_line = false;
                    self.buf.clear();
                    continue;
                }
                if self.buf.len().saturating_add(seg.len()) > MAX_SSE_LINE_BYTES {
                    self.buf.clear();
                    self.dropping_event = true;
                    self.data_lines.clear();
                    self.data_bytes = 0;
                    continue;
                }
                self.buf.extend_from_slice(seg);
                let mut raw = std::mem::take(&mut self.buf);
                if raw.last() == Some(&b'\r') {
                    raw.pop();
                }
                let line = String::from_utf8_lossy(&raw);
                if let Some(item) = self.process_line(&line) {
                    items.push(item);
                }
            } else {
                if !self.dropping_line {
                    if self.buf.len().saturating_add(slice.len()) > MAX_SSE_LINE_BYTES {
                        self.buf.clear();
                        self.dropping_line = true;
                        self.dropping_event = true;
                        self.data_lines.clear();
                        self.data_bytes = 0;
                    } else {
                        self.buf.extend_from_slice(slice);
                    }
                }
                break;
            }
        }
        items
    }

    pub fn finish(&mut self) -> Vec<SseItem> {
        let mut items = Vec::new();
        if !self.dropping_line && !self.buf.is_empty() {
            let mut raw = std::mem::take(&mut self.buf);
            if raw.last() == Some(&b'\r') {
                raw.pop();
            }
            let line = String::from_utf8_lossy(&raw);
            if let Some(item) = self.process_line(&line) {
                items.push(item);
            }
        }
        self.dropping_line = false;
        self.buf.clear();
        if let Some(ev) = self.flush_event() {
            items.push(ev);
        }
        items
    }

    fn process_line(&mut self, line: &str) -> Option<SseItem> {
        if line.is_empty() {
            return self.flush_event();
        }
        if self.dropping_event {
            return None;
        }
        if let Some(comment) = line.strip_prefix(':') {
            let trimmed = comment.trim();
            if trimmed == "ping" {
                return Some(SseItem::Ping);
            }
            if let Some(n) = trimmed
                .strip_prefix("lagged")
                .and_then(|r| r.trim().parse().ok())
            {
                return Some(SseItem::Lagged(n));
            }
            return Some(SseItem::Comment(trimmed.to_string()));
        }
        let (field, val) = line
            .split_once(':')
            .map_or((line, ""), |(k, v)| (k, v.strip_prefix(' ').unwrap_or(v)));
        match field {
            "id" if !val.contains('\0') => self.id = Some(val.to_string()),
            "event" => self.event = Some(val.to_string()),
            "data" => {
                let next_bytes = self.data_bytes.saturating_add(val.len()).saturating_add(1);
                if next_bytes > MAX_SSE_EVENT_BYTES {
                    self.dropping_event = true;
                    self.data_lines.clear();
                    self.data_bytes = 0;
                    self.event = None;
                } else {
                    self.data_bytes = next_bytes;
                    self.data_lines.push(val.to_string());
                }
            }
            _ => {}
        }
        None
    }

    fn flush_event(&mut self) -> Option<SseItem> {
        if self.dropping_event {
            self.dropping_event = false;
            self.data_lines.clear();
            self.data_bytes = 0;
            self.event = None;
            return None;
        }
        if self.data_lines.is_empty() && self.event.is_none() {
            return None;
        }
        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        self.data_bytes = 0;
        let parsed = serde_json::from_str::<SseEvent>(&data).ok().map(Box::new);
        Some(SseItem::Event {
            id: self.id.clone(),
            event: self.event.take(),
            data,
            parsed,
        })
    }
}

#[derive(Debug, Clone)]
pub struct SseStreamOptions {
    pub path: String,
    pub types: Vec<String>,
    pub once: bool,
    pub limit: Option<usize>,
    pub timeout: Option<Duration>,
    pub heartbeat_timeout: Duration,
    pub reconnect: bool,
    pub last_event_id: Option<String>,
}

impl Default for SseStreamOptions {
    fn default() -> Self {
        Self {
            path: "/api/events".to_string(),
            types: Vec::new(),
            once: false,
            limit: None,
            timeout: None,
            heartbeat_timeout: DEFAULT_HEARTBEAT_TIMEOUT,
            reconnect: true,
            last_event_id: None,
        }
    }
}

pub fn event_matches_filter(
    filters: &[String],
    event_name: Option<&str>,
    parsed: Option<&SseEvent>,
) -> bool {
    if filters.is_empty() {
        return true;
    }
    let norm = normalize_event_type(
        parsed
            .map(SseEvent::event_name)
            .or(event_name)
            .unwrap_or(""),
    );
    filters.iter().any(|f| normalize_event_type(f) == norm)
}

pub fn normalize_event_type(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "telemetry" => "telemetry",
        "power" => "power",
        "clients" => "clients",
        "esim" | "esimprogress" | "esim_progress" => "esim",
        "sms" | "smsreceived" | "sms_received" => "sms",
        "ota" | "otastate" | "ota_state" => "ota",
        "lcd" | "lcdsettings" | "lcd_settings" => "lcd",
        "wan" | "wanstate" | "wan_state" => "wan",
        "controls" | "controlsevent" | "controls_event" => "controls",
        "alert" | "routeralert" | "router_alert" => "alert",
        _ => "other",
    }
}

#[derive(Debug, Clone)]
pub enum StreamNotification {
    Item(SseItem),
    HealthChanged(StreamHealth),
}

pub async fn watch_typed_events(
    client: &Client,
    event_type: &str,
    timeout_dur: Duration,
    reconnect: bool,
    mut on_parsed: impl FnMut(SseEvent) -> ControlFlow<()>,
) -> CliResult<usize> {
    let opts = SseStreamOptions {
        types: vec![event_type.into()],
        timeout: Some(timeout_dur),
        reconnect,
        ..Default::default()
    };
    stream_events(client, opts, |notif| {
        if let StreamNotification::Item(SseItem::Event {
            parsed: Some(ev), ..
        }) = notif
        {
            return on_parsed(*ev);
        }
        ControlFlow::Continue(())
    })
    .await
}

pub async fn wait_for_otp(
    client: &Client,
    timeout_dur: Duration,
    reconnect: bool,
) -> CliResult<Option<(String, String, String)>> {
    let mut found = None;
    watch_typed_events(client, "sms", timeout_dur, reconnect, |ev| {
        if let SseEvent::SmsReceived(sms) = ev {
            if let Some(code) = sms.otp_code.or(sms.message.otp_code) {
                found = Some((code, sms.message.address, sms.timestamp));
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    })
    .await?;
    Ok(found)
}

pub async fn stream_events<F>(
    client: &Client,
    opts: SseStreamOptions,
    mut on_event: F,
) -> CliResult<usize>
where
    F: FnMut(StreamNotification) -> ControlFlow<()>,
{
    let start = Instant::now();
    let max_events = if opts.once { Some(1) } else { opts.limit };
    let mut delivered = 0usize;
    let mut last_event_id = opts.last_event_id.clone();
    let mut health = StreamHealth::Offline;
    let mut backoff_ms = INITIAL_BACKOFF_MS;

    let set_health = |cur: &mut StreamHealth, next: StreamHealth, cb: &mut F| -> bool {
        if *cur != next {
            *cur = next;
            return cb(StreamNotification::HealthChanged(next)).is_break();
        }
        false
    };

    loop {
        if max_events.is_some_and(|l| delivered >= l)
            || opts.timeout.is_some_and(|t| start.elapsed() >= t)
        {
            return Ok(delivered);
        }

        let mut req = client
            .sse_http()
            .get(client.full_url(&opts.path))
            .header(ACCEPT, "text/event-stream");
        if let Some(auth) = client.auth_header_value() {
            req = req.header(AUTHORIZATION, auth);
        }
        if let Some(id) = &last_event_id {
            req = req.header("Last-Event-ID", id);
        }

        let resp_res = tokio::select! {
            _ = tokio::signal::ctrl_c() => return Err(CliError::Interrupted),
            _ = sleep_until_opt(opts.timeout.map(|t| start + t)) => return Ok(delivered),
            r = req.send() => r,
        };

        let resp = match resp_res {
            Ok(r) => r,
            Err(e) => {
                if set_health(&mut health, StreamHealth::Offline, &mut on_event) {
                    return Ok(delivered);
                }
                if !opts.reconnect {
                    return Err(CliError::Unreachable(format!("SSE connect failed: {e}")));
                }
                if sleep_or_stop(Duration::from_millis(backoff_ms), start, opts.timeout).await? {
                    return Ok(delivered);
                }
                backoff_ms = (backoff_ms * 2).min(MAX_BACKOFF_MS);
                continue;
            }
        };

        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err(CliError::Auth(format!(
                "SSE authentication failed (HTTP {status})"
            )));
        }
        if status == 421 {
            return Err(CliError::Unreachable(
                "421 Misdirected Request on /api/events: Host header rejected by router allowlist"
                    .into(),
            ));
        }
        if !(200..300).contains(&status) {
            return Err(CliError::Server(format!(
                "SSE endpoint returned HTTP {status}"
            )));
        }

        backoff_ms = INITIAL_BACKOFF_MS;
        if set_health(&mut health, StreamHealth::Live, &mut on_event) {
            return Ok(delivered);
        }

        let mut parser = SseParser::new();
        let mut byte_stream = resp.bytes_stream();
        let mut last_activity = Instant::now();

        loop {
            let next_chunk = tokio::select! {
                _ = tokio::signal::ctrl_c() => return Err(CliError::Interrupted),
                _ = sleep_until_opt(opts.timeout.map(|t| start + t)) => return Ok(delivered),
                _ = tokio::time::sleep_until(last_activity + opts.heartbeat_timeout) => {
                    if health == StreamHealth::Live {
                        if set_health(&mut health, StreamHealth::Stale, &mut on_event) {
                            return Ok(delivered);
                        }
                        last_activity = Instant::now();
                        continue;
                    }
                    if set_health(&mut health, StreamHealth::Restarting, &mut on_event) {
                        return Ok(delivered);
                    }
                    break;
                }
                chunk = byte_stream.next() => chunk,
            };

            match next_chunk {
                Some(Ok(bytes)) => {
                    last_activity = Instant::now();
                    if set_health(&mut health, StreamHealth::Live, &mut on_event) {
                        return Ok(delivered);
                    }
                    for item in parser.push_chunk(&bytes) {
                        match &item {
                            SseItem::Event {
                                id, event, parsed, ..
                            } => {
                                if let Some(ev_id) = id {
                                    last_event_id = Some(ev_id.clone());
                                }
                                if !event_matches_filter(
                                    &opts.types,
                                    event.as_deref(),
                                    parsed.as_deref(),
                                ) {
                                    continue;
                                }
                                delivered += 1;
                                if on_event(StreamNotification::Item(item)).is_break()
                                    || max_events.is_some_and(|l| delivered >= l)
                                {
                                    return Ok(delivered);
                                }
                            }
                            _ => {
                                if on_event(StreamNotification::Item(item)).is_break() {
                                    return Ok(delivered);
                                }
                            }
                        }
                    }
                }
                Some(Err(_)) | None => {
                    for item in parser.finish() {
                        if let SseItem::Event {
                            id, event, parsed, ..
                        } = &item
                        {
                            if let Some(ev_id) = id {
                                last_event_id = Some(ev_id.clone());
                            }
                            if event_matches_filter(
                                &opts.types,
                                event.as_deref(),
                                parsed.as_deref(),
                            ) {
                                delivered += 1;
                                let _ = on_event(StreamNotification::Item(item));
                            }
                        }
                    }
                    break;
                }
            }
        }

        drop(byte_stream);
        if !opts.reconnect
            || set_health(&mut health, StreamHealth::Restarting, &mut on_event)
            || sleep_or_stop(Duration::from_millis(backoff_ms), start, opts.timeout).await?
        {
            return Ok(delivered);
        }
        backoff_ms = (backoff_ms * 2).min(MAX_BACKOFF_MS);
    }
}

async fn sleep_until_opt(deadline: Option<Instant>) {
    match deadline {
        Some(dl) => tokio::time::sleep_until(dl).await,
        None => std::future::pending::<()>().await,
    }
}

async fn sleep_or_stop(
    delay: Duration,
    start: Instant,
    total_timeout: Option<Duration>,
) -> CliResult<bool> {
    let wait = match total_timeout {
        Some(total) => {
            let rem = total.saturating_sub(start.elapsed());
            if rem.is_zero() {
                return Ok(true);
            }
            delay.min(rem)
        }
        None => delay,
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => Err(CliError::Interrupted),
        _ = sleep(wait) => Ok(total_timeout.is_some_and(|t| start.elapsed() >= t)),
    }
}

pub fn parse_duration_arg(raw: &str) -> CliResult<Duration> {
    let s = raw.trim().to_ascii_lowercase();
    let parse_u64 = |num: &str| {
        num.trim()
            .parse::<u64>()
            .map_err(|_| CliError::Usage(format!("invalid duration '{raw}'")))
    };
    if let Some(ms) = s.strip_suffix("ms") {
        Ok(Duration::from_millis(parse_u64(ms)?))
    } else if let Some(secs) = s.strip_suffix('s') {
        Ok(Duration::from_secs(parse_u64(secs)?))
    } else if let Some(mins) = s.strip_suffix('m') {
        Ok(Duration::from_secs(parse_u64(mins)?.saturating_mul(60)))
    } else {
        let secs: u64 = s.parse().map_err(|_| {
            CliError::Usage(format!(
                "invalid duration '{raw}' (use e.g. 30s, 500ms, 2m)"
            ))
        })?;
        Ok(Duration::from_secs(secs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_parser_preserves_split_utf8_and_caps_oversized_frames() {
        let mut parser = SseParser::new();
        let full = "event: ping\ndata: Café-5G-東京\n\n".as_bytes();
        // Split right inside multi-byte UTF-8 sequences.
        let mut items = Vec::new();
        for chunk in full.chunks(3) {
            items.extend(parser.push_chunk(chunk));
        }
        assert_eq!(items.len(), 1);
        match &items[0] {
            SseItem::Event { data, .. } => assert_eq!(data, "Café-5G-東京"),
            other => panic!("unexpected item: {other:?}"),
        }

        // Oversized line exceeding MAX_SSE_LINE_BYTES is dropped cleanly, next valid event works.
        let mut huge = b"data: ".to_vec();
        huge.resize(MAX_SSE_LINE_BYTES + 64, b'x');
        huge.extend_from_slice(b"\n\ndata: recovered\n\n");
        let after = parser.push_chunk(&huge);
        assert_eq!(after.len(), 1);
        match &after[0] {
            SseItem::Event { data, .. } => assert_eq!(data, "recovered"),
            other => panic!("unexpected item: {other:?}"),
        }
    }
}
