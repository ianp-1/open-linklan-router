use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Output;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::process::Command;

pub use linklan_types::CommandAuditEntry;

use crate::boot_stub_ipc::{self, BootStubCallbackHub};
use crate::clock::now_rfc3339;
use crate::error::{AppError, AppResult};
use crate::redact::{LogRedactor, LogRing};

const STDERR_LOG_CAP: usize = 240;
const DEFAULT_RUN_TIMEOUT: Duration = Duration::from_secs(10);
pub const COMMAND_AUDIT_CAPACITY: usize = 128;

#[inline]
fn is_secret_flag(s: &str) -> bool {
    if !s.starts_with("--") {
        return false;
    }
    s.eq_ignore_ascii_case("--token")
        || s.eq_ignore_ascii_case("--password")
        || s.eq_ignore_ascii_case("--secret")
        || s.eq_ignore_ascii_case("--passphrase")
        || s.eq_ignore_ascii_case("--psk")
        || s.eq_ignore_ascii_case("--authkey")
        || s.eq_ignore_ascii_case("--auth-key")
        || s.eq_ignore_ascii_case("--api-key")
        || s.eq_ignore_ascii_case("--apikey")
}

pub type CommandFuture = Pin<Box<dyn Future<Output = std::io::Result<Output>> + Send + 'static>>;

pub trait CommandRunner: Send + Sync {
    fn run(&self, exe: PathBuf, args: Vec<OsString>, path_env: String) -> CommandFuture;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct OsCommandRunner;

impl CommandRunner for OsCommandRunner {
    fn run(&self, exe: PathBuf, args: Vec<OsString>, path_env: String) -> CommandFuture {
        Box::pin(async move {
            for attempt in 0..5u8 {
                let res = Command::new(&exe)
                    .args(&args)
                    .env("PATH", &path_env)
                    .kill_on_drop(true)
                    .output()
                    .await;
                match res {
                    // Retry brief ETXTBSY (os error 26 on Linux) when a freshly written script
                    // overlaps with another thread's concurrent fork/exec.
                    Err(e) if e.raw_os_error() == Some(26) && attempt < 4 => {
                        tokio::time::sleep(Duration::from_millis(5 * u64::from(attempt + 1))).await;
                    }
                    other => return other,
                }
            }
            unreachable!()
        })
    }
}

#[derive(Debug, Clone)]
pub struct CommandAuditRing {
    entries: VecDeque<CommandAuditEntry>,
    capacity: usize,
}

impl Default for CommandAuditRing {
    fn default() -> Self {
        Self::new(COMMAND_AUDIT_CAPACITY)
    }
}

impl CommandAuditRing {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(capacity),
            capacity,
        }
    }
    pub fn push(&mut self, entry: CommandAuditEntry) {
        if self.capacity == 0 {
            return;
        }
        if self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }
    pub fn snapshot(&self) -> Vec<CommandAuditEntry> {
        self.entries.iter().cloned().collect()
    }
}

#[derive(Clone)]
pub struct BinRunner {
    bin_dir: PathBuf,
    logs: Option<LogRing>,
    runner: Arc<dyn CommandRunner>,
    audit: Arc<Mutex<CommandAuditRing>>,
    audit_enabled: Arc<AtomicBool>,
    timeout: Duration,
    callback_hub: Option<Arc<BootStubCallbackHub>>,
    callback_url: Option<String>,
}

impl std::fmt::Debug for BinRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BinRunner")
            .field("bin_dir", &self.bin_dir)
            .field("audit_enabled", &self.audit_enabled.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl BinRunner {
    pub fn new(bin_dir: impl Into<PathBuf>) -> Self {
        Self {
            bin_dir: bin_dir.into(),
            logs: None,
            runner: Arc::new(OsCommandRunner),
            audit: Arc::new(Mutex::new(CommandAuditRing::default())),
            audit_enabled: Arc::new(AtomicBool::new(true)),
            timeout: DEFAULT_RUN_TIMEOUT,
            callback_hub: None,
            callback_url: None,
        }
    }
    pub fn with_callback_hub(
        mut self,
        hub: Arc<BootStubCallbackHub>,
        url: impl Into<String>,
    ) -> Self {
        self.callback_hub = Some(hub);
        self.callback_url = Some(url.into());
        self
    }
    pub fn callback_hub(&self) -> Option<&Arc<BootStubCallbackHub>> {
        self.callback_hub.as_ref()
    }
    pub fn delivery_url(&self) -> Option<String> {
        self.callback_url
            .as_deref()
            .and_then(|u| u.strip_suffix("/_internal/boot-stub/reply"))
            .map(|base| format!("{base}/_internal/boot-stub/delivery"))
    }
    pub fn with_logs(mut self, logs: LogRing) -> Self {
        self.logs = Some(logs);
        self
    }
    pub fn with_runner(mut self, runner: Arc<dyn CommandRunner>) -> Self {
        self.runner = runner;
        self
    }
    #[cfg(test)]
    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
    pub fn set_audit_enabled(&self, enabled: bool) {
        self.audit_enabled.store(enabled, Ordering::Relaxed);
    }
    pub fn audit_snapshot(&self) -> Vec<CommandAuditEntry> {
        self.audit
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot()
    }
    fn warn_log(&self, msg: &str) {
        if let Some(logs) = &self.logs {
            logs.push("WARN", "shim_exec", msg);
        }
    }
    pub fn bin_dir(&self) -> &Path {
        &self.bin_dir
    }
    pub fn resolve(&self, tool: &str) -> PathBuf {
        let candidate = self.bin_dir.join(tool);
        if candidate.is_file() {
            candidate
        } else {
            PathBuf::from(tool)
        }
    }

    pub async fn run<I, S>(&self, tool: &str, args: I) -> AppResult<Output>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let os_args: Vec<_> = args
            .into_iter()
            .map(|a| a.as_ref().to_os_string())
            .collect();
        let audit_on = self.audit_enabled.load(Ordering::Relaxed);
        let audit_args = audit_on.then(|| redact_args(&os_args));
        let path_env = std::env::var("PATH")
            .ok()
            .filter(|cur| !cur.is_empty())
            .map_or_else(
                || self.bin_dir.display().to_string(),
                |cur| format!("{}:{cur}", self.bin_dir.display()),
            );
        let started = Instant::now();
        let fut = self.runner.run(self.resolve(tool), os_args, path_env);
        let res = tokio::time::timeout(self.timeout, fut).await;
        let dur = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        let (exit_code, ret) = match res {
            Ok(Ok(out)) => (out.status.code(), Ok(out)),
            Ok(Err(e)) => {
                self.warn_log(&format!("tool={tool} exec failed ({dur}ms): {e}"));
                let msg = format!("failed to exec {tool}: {e}");
                (None, Err(AppError::internal(msg)))
            }
            Err(_) => {
                self.warn_log(&format!("tool={tool} timed out ({dur}ms)"));
                (None, Err(AppError::internal(format!("{tool} timed out"))))
            }
        };
        if let Some(args_redacted) =
            audit_args.filter(|_| self.audit_enabled.load(Ordering::Relaxed))
        {
            let (timestamp, tool) = (now_rfc3339(), tool.to_string());
            let entry = CommandAuditEntry {
                timestamp,
                tool,
                args_redacted,
                exit_code,
                duration_ms: dur,
            };
            self.audit
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(entry);
        }
        ret
    }

    pub async fn run_ok<I, S>(&self, tool: &str, args: I) -> AppResult<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let started = Instant::now();
        let out = self.run(tool, args).await?;
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        if out.status.success() {
            return Ok(stdout);
        }
        let redacted = LogRedactor::redact(String::from_utf8_lossy(&out.stderr).trim());
        if tool != "getprop" {
            let dur = started.elapsed().as_millis();
            let flat = redacted.replace('\n', " ");
            let snippet = truncate_utf8(&flat, STDERR_LOG_CAP);
            let msg = format!(
                "tool={tool} exit_code={:?} duration_ms={dur} stderr={snippet}",
                out.status.code()
            );
            self.warn_log(&msg);
        }
        Err(AppError::internal(format!(
            "{tool} exited {:?}: {redacted}",
            out.status.code()
        )))
    }

    pub async fn getprop(&self, key: &str) -> String {
        self.run_ok("getprop", [key])
            .await
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    pub async fn setprop(&self, key: &str, val: &str) -> AppResult<()> {
        if key == "persist.sys.usb.config" {
            return Err(AppError::forbidden(
                "refusing to mutate persist.sys.usb.config",
            ));
        }
        self.run_ok("setprop", [key, val]).await.map(|_| ())
    }

    /// Invokes `com.openlinklan.bootstub/.ControlReceiver`, preferring the loopback callback hub
    /// when configured and falling back to atomic `out_file` IPC for older APKs and `sim-la7`.
    pub async fn run_boot_stub_ipc(
        &self,
        data_dir: &Path,
        prefix: &str,
        action: &str,
        extra_args: &[&str],
    ) -> Option<String> {
        let callback = self
            .callback_hub
            .as_deref()
            .zip(self.callback_url.as_deref());
        boot_stub_ipc::run_boot_stub_ipc(self, callback, data_dir, prefix, action, extra_args).await
    }
}

fn redact_args(args: &[OsString]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut hide_next = false;
    for arg in args {
        let s = arg.to_string_lossy();
        if hide_next {
            out.push("[REDACTED]".to_string());
            hide_next = false;
            continue;
        }
        hide_next = is_secret_flag(&s);
        let is_bearer = s
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("bearer "));
        let val = if is_bearer {
            "Bearer [REDACTED]".into()
        } else if crate::otel::protocol::needs_redaction(&s) {
            LogRedactor::redact(&s)
        } else {
            s.into_owned()
        };
        out.push(val);
    }
    out
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
#[derive(Debug, Clone)]
pub struct RecordedCommand {
    pub exe: PathBuf,
    pub args: Vec<String>,
    pub path_env: String,
}

#[cfg(test)]
#[derive(Clone)]
enum FakeResp {
    Ok(Duration, i32, Vec<u8>, Vec<u8>),
    Err(std::io::ErrorKind, String),
}

#[cfg(test)]
#[derive(Default)]
pub struct FakeCommandRunner {
    map: Mutex<std::collections::HashMap<String, VecDeque<FakeResp>>>,
    fallback: Mutex<Option<FakeResp>>,
    calls: Mutex<Vec<RecordedCommand>>,
}

#[cfg(test)]
impl FakeCommandRunner {
    pub fn new() -> Self {
        Self::default()
    }
    fn push(&self, t: &str, r: FakeResp) {
        self.map
            .lock()
            .unwrap()
            .entry(t.into())
            .or_default()
            .push_back(r);
    }
    pub fn push_ok(&self, t: &str, out: &str) {
        self.push_exit(t, 0, out, "");
    }
    pub fn push_exit(&self, t: &str, c: i32, o: &str, e: &str) {
        self.push(t, FakeResp::Ok(Duration::ZERO, c, o.into(), e.into()));
    }
    pub fn push_io_err(&self, t: &str, k: std::io::ErrorKind, m: &str) {
        self.push(t, FakeResp::Err(k, m.into()));
    }
    pub fn push_delayed_ok(&self, t: &str, d: Duration, o: &str) {
        self.push(t, FakeResp::Ok(d, 0, o.into(), vec![]));
    }
    pub fn set_fallback_ok(&self, o: &str) {
        *self.fallback.lock().unwrap() = Some(FakeResp::Ok(Duration::ZERO, 0, o.into(), vec![]));
    }
    pub fn calls(&self) -> Vec<RecordedCommand> {
        self.calls.lock().unwrap().clone()
    }
}

#[cfg(test)]
impl CommandRunner for FakeCommandRunner {
    fn run(&self, exe: PathBuf, args: Vec<OsString>, path_env: String) -> CommandFuture {
        let name = exe.file_name().unwrap_or(exe.as_os_str());
        let tool = name.to_string_lossy().into_owned();
        let rec = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let call = RecordedCommand {
            exe: exe.clone(),
            args: rec,
            path_env,
        };
        self.calls.lock().unwrap().push(call);
        let full = exe.to_string_lossy();
        let mut m = self.map.lock().unwrap();
        let resp = m
            .get_mut(&tool)
            .and_then(VecDeque::pop_front)
            .or_else(|| m.get_mut(&*full).and_then(VecDeque::pop_front))
            .or_else(|| self.fallback.lock().unwrap().clone());
        drop(m);
        Box::pin(async move {
            let (d, c, stdout, stderr) = match resp {
                Some(FakeResp::Ok(d, c, o, e)) => (d, c, o, e),
                Some(FakeResp::Err(k, msg)) => return Err(std::io::Error::new(k, msg)),
                None => return Err(std::io::Error::new(std::io::ErrorKind::NotFound, tool)),
            };
            if !d.is_zero() {
                tokio::time::sleep(d).await;
            }
            #[cfg(unix)]
            let status = std::os::unix::process::ExitStatusExt::from_raw(c << 8);
            #[cfg(windows)]
            let status = std::os::windows::process::ExitStatusExt::from_raw(c as u32);
            Ok(Output {
                status,
                stdout,
                stderr,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fake_runner_records_calls_audit_bounds_and_toggles() {
        let fake = Arc::new(FakeCommandRunner::new());
        fake.push_ok("getprop", "LA7-5G\n");
        fake.set_fallback_ok("ok");
        let r = BinRunner::new("/nonexistent/bin").with_runner(fake.clone());
        assert_eq!(r.getprop("ro.product.model").await, "LA7-5G");
        let denied = r.setprop("persist.sys.usb.config", "adb").await;
        assert!(matches!(denied, Err(AppError::Forbidden(_))));
        assert_eq!(fake.calls().len(), 1);
        assert_eq!(fake.calls()[0].args, vec!["ro.product.model"]);
        for i in 0..(COMMAND_AUDIT_CAPACITY + 20) {
            let a = [format!("seq={i}"), "token=s3cr3t".into()];
            assert!(r.run_ok("echo", a).await.is_ok());
        }
        let snap = r.audit_snapshot();
        assert_eq!(snap.len(), COMMAND_AUDIT_CAPACITY);
        assert_eq!(snap[0].args_redacted, vec!["seq=20", "token=[REDACTED]"]);
        let pw = ["--password", "pw123", "Bearer tok456"];
        assert!(r.run_ok("auth", pw).await.is_ok());
        let last = r.audit_snapshot().pop().unwrap();
        let exp = vec!["--password", "[REDACTED]", "Bearer [REDACTED]"];
        assert_eq!(last.args_redacted, exp);
        r.set_audit_enabled(false);
        assert!(r.run_ok("echo", ["ignored"]).await.is_ok());
        assert_eq!(r.audit_snapshot().last().unwrap().tool, "auth");
        r.set_audit_enabled(true);
        assert!(r.run_ok("echo", ["recorded"]).await.is_ok());
        let last = r.audit_snapshot().pop().unwrap();
        assert_eq!(last.args_redacted, vec!["recorded"]);
    }

    #[tokio::test]
    async fn run_ok_redacts_stderr_skips_getprop_and_audits_errors_and_timeouts() {
        let fake = Arc::new(FakeCommandRunner::new());
        fake.push_exit("getprop", 1, "", "missing");
        fake.push_exit("failtool", 7, "", "token=secretpw boom");
        fake.push_io_err("badbin", std::io::ErrorKind::PermissionDenied, "denied");
        fake.push_delayed_ok("slowtool", Duration::from_millis(200), "late");
        let logs = LogRing::new();
        let r = BinRunner::new("/nonexistent/bin").with_logs(logs.clone());
        let r = r.with_runner(fake).with_timeout(Duration::from_millis(30));
        assert!(r.run_ok("getprop", ["ro.missing.prop"]).await.is_err());
        assert!(logs.snapshot().is_empty());
        let err = r.run_ok("failtool", ["--arg"]).await.unwrap_err();
        assert!(!err.to_string().contains("secretpw"));
        assert!(r.run("badbin", ["a"]).await.is_err());
        let terr = r.run("slowtool", ["b"]).await.unwrap_err();
        assert!(terr.to_string().contains("timed out"));
        let snap = logs.snapshot();
        assert_eq!(snap.len(), 3);
        assert!(snap[0].contains("tool=failtool") && !snap[0].contains("secretpw"));
        assert!(snap[1].contains("tool=badbin") && snap[1].contains("exec failed"));
        assert!(snap[2].contains("tool=slowtool") && snap[2].contains("timed out"));
        let codes: Vec<_> = r.audit_snapshot().iter().map(|e| e.exit_code).collect();
        assert_eq!(codes, vec![Some(1), Some(7), None, None]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bin_runner_logs_failures_and_skips_getprop_misses() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let fail_sh = "#!/bin/sh\necho \"token=secretpw boom\" >&2\nexit 7\n";
        let stubs = [("failtool", fail_sh), ("getprop", "#!/bin/sh\nexit 1\n")];
        crate::test_support::write_sh_stubs(&bin, &stubs);
        let logs = LogRing::new();
        let r = BinRunner::new(&bin).with_logs(logs.clone());
        assert!(r.run_ok("getprop", ["ro.missing.prop"]).await.is_err());
        assert!(logs.snapshot().is_empty());
        assert!(r.run_ok("failtool", ["--arg"]).await.is_err());
        assert!(r.run("missing-bin-xyz", ["a"]).await.is_err());
        let snap = logs.snapshot();
        assert_eq!(snap.len(), 2);
        assert!(snap[0].contains("exit_code=Some(7)") && !snap[0].contains("secretpw"));
        assert!(snap[1].contains("tool=missing-bin-xyz") && snap[1].contains("exec failed"));
    }
}
