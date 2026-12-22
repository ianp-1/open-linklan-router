use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};

const FIRST_TAIL_BYTES: u64 = 16 * 1024;
const FIRST_TAIL_LINES: usize = 24;
const TICK_MAX_BYTES: usize = 64 * 1024;
const TICK_MAX_LINES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedKmsgRecord {
    pub level: &'static str,
    pub seq: u64,
    pub facility: u32,
    pub message: String,
    pub subsystem: Option<String>,
    pub device: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLogcatLine {
    pub timestamp_unix_ns: u64,
    pub pid: u32,
    pub tid: u32,
    pub level: &'static str,
    pub tag: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct SyslogEntry {
    pub level: &'static str,
    pub module: &'static str,
    pub body: String,
    pub timestamp_unix_ns: Option<u64>,
    pub attrs: BTreeMap<String, String>,
}

#[inline]
fn contains_ascii_ci(haystack: &str, needle_lower: &[u8]) -> bool {
    let hb = haystack.as_bytes();
    let nlen = needle_lower.len();
    if nlen == 0 {
        return true;
    }
    if nlen > hb.len() {
        return false;
    }
    let first = needle_lower[0];
    let first_upper = first.to_ascii_uppercase();
    let end = hb.len() - nlen + 1;
    let mut i = 0usize;
    while i < end {
        let b = hb[i];
        if (b == first || b == first_upper)
            && hb[i + 1..i + nlen].eq_ignore_ascii_case(&needle_lower[1..])
        {
            return true;
        }
        i += 1;
    }
    false
}

pub fn is_filtered_system_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed.contains("/v1/logs")
        || trimmed.contains("/v1/traces")
        || trimmed.contains("/v1/metrics")
        || trimmed.contains("chatty  : identical")
}

pub fn infer_text_severity(line: &str) -> &'static str {
    if contains_ascii_ci(line, b"panic")
        || contains_ascii_ci(line, b"fatal")
        || contains_ascii_ci(line, b"error")
    {
        "ERROR"
    } else if contains_ascii_ci(line, b"warn") {
        "WARN"
    } else if contains_ascii_ci(line, b"debug") {
        "DEBUG"
    } else {
        "INFO"
    }
}

fn unescape_kmsg(raw: &str) -> String {
    if !raw.as_bytes().contains(&b'\\') {
        return raw.trim_end().to_string();
    }
    let b = raw.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1] == b'x' {
            if let (Some(hi), Some(lo)) = (hex_val(b[i + 2]), hex_val(b[i + 3])) {
                out.push((hi << 4) | lo);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).trim_end().to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn parse_kmsg_record(raw: &str) -> Option<ParsedKmsgRecord> {
    let mut lines = raw.lines();
    let (header, msg_raw) = lines.next()?.split_once(';')?;
    let mut fields = header.split(',');
    let priority: u32 = fields.next()?.trim().parse().ok()?;
    let seq: u64 = fields.next()?.trim().parse().ok()?;
    let _timestamp_us: u64 = fields.next()?.trim().parse().ok()?;
    let level = match priority & 0x7 {
        0..=3 => "ERROR",
        4 => "WARN",
        5..=6 => "INFO",
        _ => "DEBUG",
    };
    let (mut subsystem, mut device) = (None, None);
    for cont in lines {
        let t = cont.trim();
        if let Some(v) = t.strip_prefix("SUBSYSTEM=").filter(|v| !v.is_empty()) {
            subsystem = Some(v.to_string());
        } else if let Some(v) = t.strip_prefix("DEVICE=").filter(|v| !v.is_empty()) {
            device = Some(v.to_string());
        }
    }
    Some(ParsedKmsgRecord {
        level,
        seq,
        facility: priority >> 3,
        message: unescape_kmsg(msg_raw),
        subsystem,
        device,
    })
}

pub fn parse_logcat_epoch_line(line: &str) -> Option<ParsedLogcatLine> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with("---------") {
        return None;
    }
    let (epoch_tok, rest) = split_ws(trimmed)?;
    let timestamp_unix_ns = parse_epoch_ns(epoch_tok)?;
    let (pid_tok, rest) = split_ws(rest)?;
    let (tid_tok, rest) = split_ws(rest)?;
    let (lvl_tok, rest) = split_ws(rest)?;
    let level = match lvl_tok {
        "E" | "F" | "A" => "ERROR",
        "W" => "WARN",
        "I" => "INFO",
        "D" | "V" => "DEBUG",
        _ => return None,
    };
    let (tag_raw, msg_raw) = rest.split_once(": ").or_else(|| rest.split_once(':'))?;
    let tag = tag_raw.trim().to_string();
    if tag.is_empty() {
        return None;
    }
    Some(ParsedLogcatLine {
        timestamp_unix_ns,
        pid: pid_tok.parse().ok()?,
        tid: tid_tok.parse().ok()?,
        level,
        tag,
        message: msg_raw.trim_end().to_string(),
    })
}

fn split_ws(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    let idx = s.find(char::is_whitespace)?;
    Some((&s[..idx], s[idx..].trim_start()))
}

fn parse_epoch_ns(tok: &str) -> Option<u64> {
    let (sec_s, frac_s) = tok.split_once('.').unwrap_or((tok, ""));
    let secs: u64 = sec_s.parse().ok().filter(|&v| v > 0)?;
    let (mut frac_ns, mut digits) = (0u64, 0u32);
    for b in frac_s.bytes().take(9) {
        if !b.is_ascii_digit() {
            return None;
        }
        frac_ns = frac_ns * 10 + u64::from(b - b'0');
        digits += 1;
    }
    Some(
        secs.saturating_mul(1_000_000_000)
            .saturating_add(frac_ns * 10u64.pow(9 - digits)),
    )
}

#[derive(Debug)]
pub struct SyslogRateLimiter {
    limit: usize,
    window: Duration,
    window_start: Instant,
    count: usize,
    dropped: u64,
}

impl SyslogRateLimiter {
    pub fn new(limit: usize, window: Duration, now: Instant) -> Self {
        Self {
            limit,
            window,
            window_start: now,
            count: 0,
            dropped: 0,
        }
    }

    pub fn flush_rollover(&mut self, now: Instant) -> Option<u64> {
        if now.duration_since(self.window_start) < self.window {
            return None;
        }
        let dropped = std::mem::take(&mut self.dropped);
        self.window_start = now;
        self.count = 0;
        (dropped > 0).then_some(dropped)
    }

    pub fn allow(&mut self, now: Instant) -> (bool, Option<u64>) {
        let rollover = self.flush_rollover(now);
        if self.count < self.limit {
            self.count += 1;
            (true, rollover)
        } else {
            self.dropped += 1;
            (false, rollover)
        }
    }
}

pub struct FileTailer {
    path: PathBuf,
    source: &'static str,
    module: &'static str,
    offset: u64,
    initialized: bool,
    #[cfg(unix)]
    ino: Option<u64>,
}

impl FileTailer {
    pub fn new(path: PathBuf, source: &'static str, module: &'static str) -> Self {
        Self {
            path,
            source,
            module,
            offset: 0,
            initialized: false,
            #[cfg(unix)]
            ino: None,
        }
    }

    pub async fn poll(&mut self) -> Vec<SyslogEntry> {
        let Ok(meta) = tokio::fs::metadata(&self.path).await else {
            self.offset = 0;
            self.initialized = false;
            #[cfg(unix)]
            {
                self.ino = None;
            }
            return Vec::new();
        };
        let len = meta.len();
        #[cfg(unix)]
        let cur_ino = Some(std::os::unix::fs::MetadataExt::ino(&meta));
        if !self.initialized {
            self.initialized = true;
            #[cfg(unix)]
            {
                self.ino = cur_ino;
            }
            return self.read_initial(len).await;
        }
        #[cfg(unix)]
        if cur_ino != self.ino {
            self.ino = cur_ino;
            self.offset = 0;
        }
        if len < self.offset {
            self.offset = 0;
        }
        if len == self.offset {
            return Vec::new();
        }
        self.read_incremental().await
    }

    async fn read_initial(&mut self, len: u64) -> Vec<SyslogEntry> {
        if len == 0 {
            self.offset = 0;
            return Vec::new();
        }
        let start = len.saturating_sub(FIRST_TAIL_BYTES);
        let Ok(mut f) = tokio::fs::File::open(&self.path).await else {
            return Vec::new();
        };
        if start > 0 && f.seek(SeekFrom::Start(start)).await.is_err() {
            return Vec::new();
        }
        let mut buf = Vec::new();
        if f.take(FIRST_TAIL_BYTES)
            .read_to_end(&mut buf)
            .await
            .is_err()
        {
            return Vec::new();
        }
        self.offset = start + buf.len() as u64;
        let slice = if start > 0 {
            buf.iter()
                .position(|&b| b == b'\n')
                .map(|i| &buf[i + 1..])
                .unwrap_or(&[])
        } else {
            &buf[..]
        };
        let mut ring = VecDeque::with_capacity(FIRST_TAIL_LINES);
        for line in String::from_utf8_lossy(slice).lines() {
            if !is_filtered_system_line(line) {
                if ring.len() >= FIRST_TAIL_LINES {
                    ring.pop_front();
                }
                ring.push_back(self.make_entry(line.trim_end()));
            }
        }
        ring.into_iter().collect()
    }

    async fn read_incremental(&mut self) -> Vec<SyslogEntry> {
        let Ok(mut f) = tokio::fs::File::open(&self.path).await else {
            return Vec::new();
        };
        if f.seek(SeekFrom::Start(self.offset)).await.is_err() {
            return Vec::new();
        }
        let mut buf = Vec::new();
        if f.take(TICK_MAX_BYTES as u64)
            .read_to_end(&mut buf)
            .await
            .is_err()
        {
            return Vec::new();
        }
        let (mut out, mut pos, mut count) = (Vec::new(), 0usize, 0usize);
        while pos < buf.len() && count < TICK_MAX_LINES {
            let Some(rel_nl) = buf[pos..].iter().position(|&b| b == b'\n') else {
                if buf.len() == TICK_MAX_BYTES && pos == 0 {
                    let t = String::from_utf8_lossy(&buf);
                    if !is_filtered_system_line(&t) {
                        out.push(self.make_entry(t.trim_end()));
                    }
                    pos = buf.len();
                }
                break;
            };
            let t = String::from_utf8_lossy(&buf[pos..pos + rel_nl]);
            pos += rel_nl + 1;
            count += 1;
            if !is_filtered_system_line(&t) {
                out.push(self.make_entry(t.trim_end()));
            }
        }
        self.offset += pos as u64;
        out
    }

    fn make_entry(&self, line: &str) -> SyslogEntry {
        let attrs = BTreeMap::from([("log.source".to_string(), self.source.to_string())]);
        SyslogEntry {
            level: infer_text_severity(line),
            module: self.module,
            body: line.to_string(),
            timestamp_unix_ns: None,
            attrs,
        }
    }
}

pub(crate) const FIRST_TAIL_LINES_CAP: usize = FIRST_TAIL_LINES;

pub(crate) fn kmsg_to_entry(raw: &str) -> Option<SyslogEntry> {
    if is_filtered_system_line(raw) {
        return None;
    }
    let parsed = parse_kmsg_record(raw)?;
    if is_filtered_system_line(&parsed.message) {
        return None;
    }
    let mut attrs = BTreeMap::from([
        ("log.source".to_string(), "kmsg".to_string()),
        ("kernel.seq".to_string(), parsed.seq.to_string()),
        ("kernel.facility".to_string(), parsed.facility.to_string()),
    ]);
    if let Some(sub) = parsed.subsystem {
        attrs.insert("kernel.subsystem".to_string(), sub);
    }
    Some(SyslogEntry {
        level: parsed.level,
        module: "sys::kmsg",
        body: parsed.message,
        timestamp_unix_ns: None,
        attrs,
    })
}

pub(crate) fn logcat_to_entry(line: &str) -> Option<SyslogEntry> {
    if is_filtered_system_line(line) {
        return None;
    }
    let parsed = parse_logcat_epoch_line(line)?;
    if is_filtered_system_line(&parsed.message) {
        return None;
    }
    let attrs = BTreeMap::from([
        ("log.source".to_string(), "logcat".to_string()),
        ("android.tag".to_string(), parsed.tag.clone()),
        ("android.pid".to_string(), parsed.pid.to_string()),
        ("android.tid".to_string(), parsed.tid.to_string()),
    ]);
    Some(SyslogEntry {
        level: parsed.level,
        module: "sys::logcat",
        body: format!("{}: {}", parsed.tag, parsed.message),
        timestamp_unix_ns: Some(parsed.timestamp_unix_ns),
        attrs,
    })
}
