use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use tokio::task::JoinHandle;

use crate::clock::now_rfc3339;
use crate::config::write_atomic_bytes;
use crate::error::{AppError, AppResult};
pub use crate::plugins::manifest::verify_plugin_binary;
use crate::plugins::manifest::PluginManifest;
use crate::redact::LogRedactor;
use crate::services::push_bounded;
pub use linklan_types::plugins::{PluginRuntimeStatus, PluginState};

pub const MAX_LOG_LINES: usize = 200;
pub const MAX_LOG_FILE_BYTES: u64 = 256 * 1024;
pub const BACKOFF_BASE_SECS: u64 = 1;
pub const BACKOFF_MAX_SECS: u64 = 60;
const STOP_GRACE_TIMEOUT: Duration = Duration::from_secs(3);
const READER_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);
const LOG_CHANNEL_CAP: usize = 256;
const MINIMAL_PATH: &str =
    "/system/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

pub fn crash_backoff_delay(consecutive_failures: u32) -> Duration {
    if consecutive_failures == 0 {
        return Duration::ZERO;
    }
    let shift = (consecutive_failures - 1).min(6);
    Duration::from_secs(
        BACKOFF_BASE_SECS
            .saturating_mul(1u64 << shift)
            .min(BACKOFF_MAX_SECS),
    )
}

pub fn parse_vm_rss_kib(status_text: &str) -> Option<u64> {
    status_text.lines().find_map(|l| {
        l.strip_prefix("VmRSS:")?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?
            .checked_mul(1024)
    })
}

pub fn read_pid_rss_bytes(pid: u32) -> Option<u64> {
    parse_vm_rss_kib(&fs::read_to_string(format!("/proc/{pid}/status")).ok()?)
}

#[derive(Default)]
struct RuntimeInner {
    state: PluginState,
    pid: Option<u32>,
    consecutive_failures: u32,
    restart_count: u32,
    backoff_secs: Option<u64>,
    last_exit_code: Option<i32>,
    last_error: Option<String>,
    started_at: Option<String>,
    stop_tx: Option<oneshot::Sender<()>>,
    monitor: Option<JoinHandle<()>>,
}

impl RuntimeInner {
    fn apply_crash(&mut self, exit_code: Option<i32>, reason: &str) -> Duration {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        let delay = crash_backoff_delay(self.consecutive_failures);
        self.state = PluginState::Backoff;
        self.backoff_secs = Some(delay.as_secs());
        self.last_exit_code = exit_code;
        self.last_error = Some(LogRedactor::redact(reason));
        delay
    }
}

pub struct SidecarSupervisor {
    manifest: PluginManifest,
    plugin_dir: PathBuf,
    inner: Arc<Mutex<RuntimeInner>>,
    logs: Arc<Mutex<VecDeque<String>>>,
    op_lock: AsyncMutex<()>,
}

impl SidecarSupervisor {
    pub fn new(manifest: PluginManifest, plugin_dir: PathBuf) -> Self {
        Self {
            manifest,
            plugin_dir,
            inner: Arc::new(Mutex::new(RuntimeInner::default())),
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES))),
            op_lock: AsyncMutex::new(()),
        }
    }

    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }
    pub fn plugin_dir(&self) -> &Path {
        &self.plugin_dir
    }
    pub fn state_dir(&self) -> PathBuf {
        self.plugin_dir.join("state")
    }
    pub fn pid_file(&self) -> PathBuf {
        self.state_dir().join("plugin.pid")
    }
    pub fn log_file(&self) -> PathBuf {
        self.state_dir().join("plugin.log")
    }

    pub fn is_running(&self) -> bool {
        self.inner
            .lock()
            .is_ok_and(|g| g.state == PluginState::Running)
    }

    pub fn logs(&self) -> Vec<String> {
        self.logs
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn status(&self) -> PluginRuntimeStatus {
        let mut st = PluginRuntimeStatus {
            id: self.manifest.id.clone(),
            state: PluginState::Failed,
            max_rss_mb: self.manifest.max_rss_mb,
            ..Default::default()
        };
        if let Ok(g) = self.inner.lock() {
            (
                st.state,
                st.pid,
                st.restart_count,
                st.backoff_secs,
                st.last_exit_code,
            ) = (
                g.state,
                g.pid,
                g.restart_count,
                g.backoff_secs,
                g.last_exit_code,
            );
            st.last_error.clone_from(&g.last_error);
            st.started_at.clone_from(&g.started_at);
        } else {
            st.last_error = Some("plugin state lock poisoned".into());
        }
        st.rss_bytes = st.pid.and_then(read_pid_rss_bytes);
        st.over_rss_limit = matches!(
            (st.rss_bytes, st.max_rss_mb),
            (Some(rss), Some(mb)) if rss > u64::from(mb).saturating_mul(1024 * 1024)
        );
        st
    }

    pub fn record_crash(&self, exit_code: Option<i32>, reason: String) -> Duration {
        self.inner
            .lock()
            .map_or(Duration::from_secs(BACKOFF_MAX_SECS), |mut g| {
                g.apply_crash(exit_code, &reason)
            })
    }

    pub async fn start(&self) -> AppResult<PluginRuntimeStatus> {
        let _guard = self.op_lock.lock().await;
        self.start_unlocked().await
    }

    pub async fn stop(&self) -> AppResult<PluginRuntimeStatus> {
        let _guard = self.op_lock.lock().await;
        self.stop_unlocked().await
    }

    pub async fn restart(&self) -> AppResult<PluginRuntimeStatus> {
        let _guard = self.op_lock.lock().await;
        self.stop_unlocked().await?;
        if let Ok(mut g) = self.inner.lock() {
            g.restart_count = g.restart_count.saturating_add(1);
        }
        self.start_unlocked().await
    }

    async fn start_unlocked(&self) -> AppResult<PluginRuntimeStatus> {
        if self.is_running() {
            return Ok(self.status());
        }
        if let Some(h) = self.inner.lock().ok().and_then(|mut g| g.monitor.take()) {
            let _ = h.await;
        }
        if let Ok(mut g) = self.inner.lock() {
            (g.state, g.last_error, g.backoff_secs) = (PluginState::Starting, None, None);
        }
        let bin = verify_plugin_binary(
            self.plugin_dir.clone(),
            self.manifest.binary.clone(),
            self.manifest.sha256.clone(),
        )
        .await
        .inspect_err(|e| self.mark_failed(&e.to_string()))?;
        let dirs = prepare_isolated_dirs(self.plugin_dir.clone())
            .await
            .inspect_err(|e| self.mark_failed(&e.to_string()))?;

        let mut cmd = Command::new(&bin);
        cmd.args(&self.manifest.args)
            .current_dir(&dirs[0])
            .env_clear()
            .env("PATH", MINIMAL_PATH)
            .env("LANG", "C.UTF-8")
            .env("PLUGIN_DATA_DIR", &dirs[1])
            .env("HOME", &dirs[2])
            .env("XDG_CACHE_HOME", &dirs[3])
            .env("TMPDIR", &dirs[4])
            .envs(&self.manifest.env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd
            .spawn()
            .map_err(|e| AppError::internal(format!("failed to spawn '{}': {e}", self.manifest.id)))
            .inspect_err(|e| self.mark_failed(&e.to_string()))?;

        let pid = child.id();
        if let Some(p) = pid {
            let (pid_path, body) = (self.pid_file(), format!("{p}\n"));
            let res = tokio::task::spawn_blocking(move || {
                write_atomic_bytes(&pid_path, body.as_bytes(), 0o600)
            })
            .await
            .map_err(|e| AppError::internal(format!("pid write join error: {e}")))?;
            if let Err(err) = res {
                let _ = child.kill().await;
                let _ = child.wait().await;
                self.mark_failed(&err.to_string());
                return Err(err);
            }
        }

        let (log_tx, log_rx) = mpsc::channel(LOG_CHANNEL_CAP);
        let log_writer = spawn_log_writer(self.log_file(), log_rx);
        let out_t = child
            .stdout
            .take()
            .map(|s| spawn_reader("stdout", s, Arc::clone(&self.logs), log_tx.clone()));
        let err_t = child
            .stderr
            .take()
            .map(|s| spawn_reader("stderr", s, Arc::clone(&self.logs), log_tx.clone()));
        drop(log_tx);

        let (stop_tx, stop_rx) = oneshot::channel();
        // Publish Running state and stop_tx before spawning monitor so an immediate
        // child exit cannot be overwritten back to Running after apply_crash runs.
        let published = match self.inner.lock() {
            Ok(mut g) => {
                (g.state, g.pid, g.consecutive_failures, g.backoff_secs) =
                    (PluginState::Running, pid, 0, None);
                g.last_error = None;
                g.started_at = Some(now_rfc3339());
                g.stop_tx = Some(stop_tx);
                true
            }
            Err(_) => false,
        };
        if !published {
            let _ = child.kill().await;
            let _ = child.wait().await;
            for h in [out_t, err_t].into_iter().flatten() {
                h.abort();
            }
            return Err(AppError::internal("plugin state lock poisoned"));
        }
        let monitor = spawn_monitor(
            child,
            stop_rx,
            out_t,
            err_t,
            log_writer,
            self.pid_file(),
            Arc::clone(&self.inner),
        );
        if let Ok(mut g) = self.inner.lock() {
            g.monitor = Some(monitor);
        }
        Ok(self.status())
    }

    async fn stop_unlocked(&self) -> AppResult<PluginRuntimeStatus> {
        let (stop_tx, monitor) = {
            let mut g = self
                .inner
                .lock()
                .map_err(|_| AppError::internal("plugin state lock poisoned"))?;
            if g.stop_tx.is_some() {
                g.state = PluginState::Stopping;
            } else {
                (g.state, g.pid, g.backoff_secs) = (PluginState::Stopped, None, None);
            }
            (g.stop_tx.take(), g.monitor.take())
        };
        if let Some(tx) = stop_tx {
            let _ = tx.send(());
        }
        if let Some(h) = monitor {
            let _ = h.await;
        }
        Ok(self.status())
    }

    fn mark_failed(&self, err: &str) {
        if let Ok(mut g) = self.inner.lock() {
            (g.state, g.pid, g.last_error) =
                (PluginState::Failed, None, Some(LogRedactor::redact(err)));
        }
    }
}

fn spawn_monitor(
    mut child: Child,
    stop_rx: oneshot::Receiver<()>,
    out_t: Option<JoinHandle<()>>,
    err_t: Option<JoinHandle<()>>,
    log_writer: JoinHandle<()>,
    pid_file: PathBuf,
    inner: Arc<Mutex<RuntimeInner>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let (exit_code, stopped) = tokio::select! {
            s = child.wait() => (s.ok().and_then(|c| c.code()), false),
            _ = stop_rx => {
                send_group_signal(child.id(), true);
                let code = match tokio::time::timeout(STOP_GRACE_TIMEOUT, child.wait()).await {
                    Ok(res) => res.ok().and_then(|c| c.code()),
                    Err(_) => {
                        send_group_signal(child.id(), false);
                        let _ = child.kill().await;
                        child.wait().await.ok().and_then(|c| c.code())
                    }
                };
                (code, true)
            }
        };
        for task in [out_t, err_t].into_iter().flatten() {
            let mut h = task;
            if tokio::time::timeout(READER_DRAIN_TIMEOUT, &mut h)
                .await
                .is_err()
            {
                h.abort();
            }
        }
        let _ = log_writer.await;
        let _ = tokio::task::spawn_blocking(move || fs::remove_file(&pid_file)).await;
        if let Ok(mut g) = inner.lock() {
            (g.pid, g.stop_tx) = (None, None);
            if stopped {
                (
                    g.state,
                    g.consecutive_failures,
                    g.backoff_secs,
                    g.last_exit_code,
                    g.last_error,
                ) = (PluginState::Stopped, 0, None, exit_code, None);
            } else {
                let msg = exit_code.map_or_else(
                    || "plugin terminated unexpectedly".into(),
                    |c| format!("plugin exited unexpectedly with code {c}"),
                );
                g.apply_crash(exit_code, &msg);
            }
        }
    })
}

async fn prepare_isolated_dirs(plugin_dir: PathBuf) -> AppResult<[PathBuf; 5]> {
    tokio::task::spawn_blocking(move || {
        let root = fs::canonicalize(&plugin_dir)?;
        let state = root.join("state");
        let dirs = [
            root,
            state.clone(),
            state.join("home"),
            state.join("cache"),
            state.join("tmp"),
        ];
        for dir in &dirs[1..] {
            fs::create_dir_all(dir)?;
            #[cfg(unix)]
            let _ = fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700));
        }
        Ok(dirs)
    })
    .await
    .map_err(|e| AppError::internal(format!("prepare dirs join error: {e}")))?
}

fn spawn_reader<R: AsyncRead + Unpin + Send + 'static>(
    name: &'static str,
    reader: R,
    ring: Arc<Mutex<VecDeque<String>>>,
    log_tx: mpsc::Sender<String>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(raw)) = lines.next_line().await {
            let entry = format!("{} {} {}", now_rfc3339(), name, LogRedactor::redact(&raw));
            if let Ok(mut guard) = ring.lock() {
                push_bounded(&mut guard, MAX_LOG_LINES, entry.clone());
            }
            if log_tx.send(entry).await.is_err() {
                break;
            }
        }
    })
}

fn spawn_log_writer(log_path: PathBuf, mut rx: mpsc::Receiver<String>) -> JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            let mut batch = vec![line];
            while batch.len() < 32 {
                let Ok(more) = rx.try_recv() else { break };
                batch.push(more);
            }
            let path = log_path.clone();
            let _ = tokio::task::spawn_blocking(move || append_capped_lines(&path, &batch)).await;
        }
    })
}

fn append_capped_lines(path: &Path, lines: &[String]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let (mut len, max_len) = (
        fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        MAX_LOG_FILE_BYTES as usize,
    );
    for line in lines {
        let mut chunk = format!("{line}\n").into_bytes();
        if chunk.len() > max_len {
            let mut cut = max_len.saturating_sub(1);
            while cut > 0 && (chunk[cut] & 0b1100_0000) == 0b1000_0000 {
                cut -= 1;
            }
            chunk.truncate(cut);
            chunk.push(b'\n');
        }
        let truncate = len.saturating_add(chunk.len() as u64) > MAX_LOG_FILE_BYTES;
        if truncate {
            len = 0;
        }
        let mut opts = OpenOptions::new();
        opts.create(true)
            .write(true)
            .truncate(truncate)
            .append(!truncate);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        opts.open(path)?.write_all(&chunk)?;
        len = len.saturating_add(chunk.len() as u64);
    }
    Ok(())
}

fn send_group_signal(pid: Option<u32>, term: bool) {
    #[cfg(unix)]
    if let Some(Ok(signed)) = pid.map(i32::try_from) {
        if let Some(neg) = (signed > 1).then(|| signed.checked_neg()).flatten() {
            let sig = if term { libc::SIGTERM } else { libc::SIGKILL };
            // SAFETY: `neg` is the negated PID/PGID of the child spawned with `process_group(0)`.
            unsafe {
                let _ = libc::kill(neg, sig);
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (pid, term);
}
