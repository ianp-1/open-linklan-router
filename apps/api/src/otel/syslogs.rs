use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

pub use super::syslog_sources::{
    infer_text_severity, is_filtered_system_line, parse_kmsg_record, parse_logcat_epoch_line,
    ParsedKmsgRecord, ParsedLogcatLine,
};
#[cfg(unix)]
use super::syslog_sources::{kmsg_to_entry, FIRST_TAIL_LINES_CAP};
use super::syslog_sources::{logcat_to_entry, FileTailer, SyslogEntry, SyslogRateLimiter};
use super::OtelExporter;

const POLL_INTERVAL: Duration = Duration::from_secs(5);
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(10);
const RATE_LIMIT_MAX: usize = 80;
#[cfg(unix)]
const KMSG_TICK_MAX: usize = 40;
#[cfg(unix)]
const KMSG_INIT_DRAIN_MAX: usize = 4096;

#[cfg(unix)]
struct KmsgReader {
    file: Option<std::fs::File>,
    disabled: bool,
    initialized: bool,
}

#[cfg(unix)]
impl KmsgReader {
    fn new() -> Self {
        Self {
            file: None,
            disabled: false,
            initialized: false,
        }
    }

    fn ensure_open(&mut self) -> bool {
        if self.disabled {
            return false;
        }
        if self.file.is_some() {
            return true;
        }
        use std::os::unix::io::FromRawFd;
        // SAFETY: `c"/dev/kmsg"` is a valid NUL-terminated static string.
        let fd = unsafe {
            libc::open(
                c"/dev/kmsg".as_ptr(),
                libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            if matches!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EACCES | libc::ENOENT | libc::EPERM)
            ) {
                self.disabled = true;
            }
            return false;
        }
        // SAFETY: `fd` is a newly opened descriptor owned exclusively by this `File`.
        self.file = Some(unsafe { std::fs::File::from_raw_fd(fd) });
        true
    }

    fn poll(&mut self) -> Vec<SyslogEntry> {
        if !self.ensure_open() {
            return Vec::new();
        }
        if !self.initialized {
            self.initialized = true;
            return self.drain(KMSG_INIT_DRAIN_MAX, true);
        }
        self.drain(KMSG_TICK_MAX, false)
    }

    fn drain(&mut self, max_records: usize, keep_tail_only: bool) -> Vec<SyslogEntry> {
        use std::os::unix::io::AsRawFd;
        let fd = self.file.as_ref().map(AsRawFd::as_raw_fd).unwrap_or(-1);
        let mut buf = [0u8; 8192];
        let mut ring = VecDeque::with_capacity(FIRST_TAIL_LINES_CAP);
        let mut out = Vec::new();
        let mut warned_overrun = false;
        for _ in 0..max_records {
            if !keep_tail_only && out.len() >= max_records {
                break;
            }
            // SAFETY: `buf` is valid writable memory of length `buf.len()`.
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                let raw = String::from_utf8_lossy(&buf[..n as usize]);
                if let Some(entry) = kmsg_to_entry(&raw) {
                    if keep_tail_only {
                        if ring.len() >= FIRST_TAIL_LINES_CAP {
                            ring.pop_front();
                        }
                        ring.push_back(entry);
                    } else {
                        out.push(entry);
                    }
                }
            } else if n == 0 {
                break;
            } else {
                match std::io::Error::last_os_error().raw_os_error() {
                    Some(e) if e == libc::EAGAIN || e == libc::EWOULDBLOCK => break,
                    Some(libc::EPIPE) if !keep_tail_only && !warned_overrun => {
                        warned_overrun = true;
                        out.push(SyslogEntry {
                            level: "WARN",
                            module: "sys::kmsg",
                            body: "kmsg ring overrun; some kernel messages skipped".to_string(),
                            timestamp_unix_ns: None,
                            attrs: BTreeMap::from([("log.source".to_string(), "kmsg".to_string())]),
                        });
                    }
                    Some(libc::EPIPE | libc::EINTR) => continue,
                    _ => {
                        self.file = None;
                        break;
                    }
                }
            }
        }
        if keep_tail_only {
            ring.into_iter().collect()
        } else {
            out
        }
    }
}

pub(crate) const LOGCAT_ARGS: &[&str] = &[
    "-v",
    "epoch",
    "-b",
    "main,system,radio,crash",
    "-T",
    "1",
    "*:W",
    "LinklanLcd:D",
    "LinklanBootStub:D",
    "OpenLinklan:D",
    "hostapd:I",
    "dnsmasq:I",
    "wificond:I",
    "Tethering:I",
    "Netd:I",
    "AndroidRuntime:E",
    "DEBUG:I",
];

fn is_logs_active(otel: &OtelExporter) -> bool {
    let s = otel.inner.state.lock().unwrap_or_else(|e| e.into_inner());
    s.config.enabled && s.config.logs_enabled && !s.config.endpoint.is_empty()
}

fn skip_os_sources(otel: &OtelExporter) -> bool {
    otel.inner.is_mock || std::env::var_os("SIM_LA7_STATE_FILE").is_some()
}

fn emit_entry(otel: &OtelExporter, limiter: &mut SyslogRateLimiter, entry: SyslogEntry) {
    let (allowed, rollover) = limiter.allow(Instant::now());
    if let Some(dropped) = rollover {
        emit_drop_warning(otel, dropped);
    }
    if allowed {
        otel.record_system_log(
            entry.level,
            entry.module,
            &entry.body,
            entry.timestamp_unix_ns,
            entry.attrs,
        );
    }
}

fn emit_drop_warning(otel: &OtelExporter, dropped: u64) {
    let attrs = BTreeMap::from([("log.source".to_string(), "syslogs".to_string())]);
    otel.record_system_log(
        "WARN",
        "sys::rate_limit",
        &format!("system log rate limit exceeded (dropped {dropped} lines in 10s)"),
        None,
        attrs,
    );
}

async fn emit_boot_context(otel: &OtelExporter, data_dir: &Path) {
    let st = data_dir.join("state");
    if let Ok(reason) = tokio::fs::read_to_string(st.join("last_rollback_reason")).await {
        let trimmed = reason.trim();
        if !trimmed.is_empty() {
            let attrs = BTreeMap::from([("log.source".to_string(), "boot".to_string())]);
            otel.record_system_log(
                "WARN",
                "sys::boot",
                &format!("last rollback reason: {trimmed}"),
                None,
                attrs,
            );
        }
    }
    let read_trim = |name: &'static str| {
        let p = st.join(name);
        async move {
            tokio::fs::read_to_string(p)
                .await
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        }
    };
    let slot = read_trim("active_slot")
        .await
        .unwrap_or_else(|| "unknown".into());
    let ver = read_trim("current_version")
        .await
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").into());
    let seq = read_trim("current_build_seq")
        .await
        .unwrap_or_else(|| "0".into());
    let kernel = tokio::fs::read_to_string("/proc/version")
        .await
        .ok()
        .and_then(|s| s.lines().next().map(str::to_string))
        .unwrap_or_else(|| "unavailable".into());
    let attrs = BTreeMap::from([
        ("log.source".to_string(), "boot".to_string()),
        ("active_slot".to_string(), slot.clone()),
        ("version".to_string(), ver.clone()),
        ("build_seq".to_string(), seq.clone()),
    ]);
    otel.record_system_log(
        "INFO",
        "sys::boot",
        &format!("boot summary: active_slot={slot} version={ver} build_seq={seq} kernel={kernel}"),
        None,
        attrs,
    );
}

fn next_logcat_backoff(cur_s: u64) -> u64 {
    match cur_s {
        0..=5 => 15,
        6..=15 => 30,
        _ => 60,
    }
}

type LogcatReader = tokio::io::Lines<BufReader<tokio::process::ChildStdout>>;

fn spawn_logcat(bin_dir: &Path) -> Option<(tokio::process::Child, LogcatReader)> {
    let exe = bin_dir.join("logcat");
    if !exe.is_file() {
        return None;
    }
    let mut child = Command::new(exe)
        .args(LOGCAT_ARGS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    Some((child, BufReader::new(stdout).lines()))
}

pub async fn run_syslogs_loop(otel: OtelExporter) {
    let data_dir = otel.inner.data_dir.clone();
    let bin_dir = otel.inner.bin_dir.clone();
    let mut boot_emitted = false;
    let mut limiter = SyslogRateLimiter::new(RATE_LIMIT_MAX, RATE_LIMIT_WINDOW, Instant::now());
    let mut supervisor = FileTailer::new(
        data_dir.join("state/supervisor.log"),
        "supervisor.log",
        "sys::supervisor",
    );
    let mut tailscaled = FileTailer::new(
        data_dir.join("tailscale/tailscaled.log"),
        "tailscaled.log",
        "sys::tailscaled",
    );
    #[cfg(unix)]
    let mut kmsg = KmsgReader::new();
    let mut logcat: Option<(tokio::process::Child, LogcatReader, Instant)> = None;
    let mut logcat_backoff_s = 5u64;
    let mut logcat_retry_at: Option<tokio::time::Instant> = None;
    let mut poll_tick = tokio::time::interval(POLL_INTERVAL);
    poll_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        if !is_logs_active(&otel) {
            if let Some((mut child, _, _)) = logcat.take() {
                let _ = child.start_kill();
            }
            otel.inner.notify.notified().await;
            continue;
        }
        if !boot_emitted {
            boot_emitted = true;
            emit_boot_context(&otel, &data_dir).await;
        }
        if !skip_os_sources(&otel) && logcat.is_none() && bin_dir.join("logcat").is_file() {
            if logcat_retry_at.is_none_or(|t| tokio::time::Instant::now() >= t) {
                match spawn_logcat(&bin_dir) {
                    Some((child, lines)) => {
                        logcat = Some((child, lines, Instant::now()));
                        logcat_retry_at = None;
                    }
                    None => {
                        logcat_retry_at = Some(
                            tokio::time::Instant::now() + Duration::from_secs(logcat_backoff_s),
                        );
                        logcat_backoff_s = next_logcat_backoff(logcat_backoff_s);
                    }
                }
            }
        } else if skip_os_sources(&otel) {
            if let Some((mut child, _, _)) = logcat.take() {
                let _ = child.start_kill();
            }
        }

        tokio::select! {
            _ = otel.inner.notify.notified() => {}
            _ = poll_tick.tick() => {
                if let Some(dropped) = limiter.flush_rollover(Instant::now()) {
                    emit_drop_warning(&otel, dropped);
                }
                for entry in supervisor.poll().await {
                    emit_entry(&otel, &mut limiter, entry);
                }
                for entry in tailscaled.poll().await {
                    emit_entry(&otel, &mut limiter, entry);
                }
                #[cfg(unix)]
                if !skip_os_sources(&otel) {
                    for entry in kmsg.poll() {
                        emit_entry(&otel, &mut limiter, entry);
                    }
                }
            }
            line_res = async {
                match logcat.as_mut() {
                    Some((_, lines, _)) => lines.next_line().await,
                    None => std::future::pending().await,
                }
            } => match line_res {
                Ok(Some(line)) => {
                    if let Some(entry) = logcat_to_entry(&line) {
                        emit_entry(&otel, &mut limiter, entry);
                    }
                }
                _ => {
                    if let Some((mut child, _, started)) = logcat.take() {
                        let _ = child.start_kill();
                        if started.elapsed() >= Duration::from_secs(60) {
                            logcat_backoff_s = 5;
                        }
                    }
                    logcat_retry_at = Some(tokio::time::Instant::now() + Duration::from_secs(logcat_backoff_s));
                    logcat_backoff_s = next_logcat_backoff(logcat_backoff_s);
                }
            }
        }
    }
}
