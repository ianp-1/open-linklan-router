use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use rand::Rng;
use tokio::sync::oneshot;

use crate::config::ensure_group_system_perms;
use crate::shim_exec::BinRunner;

pub const MAX_PENDING_CALLBACKS: usize = 64;
const IPC_POLL_ATTEMPTS: usize = 5;
const IPC_POLL_INTERVAL: Duration = Duration::from_millis(20);
static IPC_SEQ: AtomicU64 = AtomicU64::new(0);

/// Bounded in-memory registry mapping opaque request IDs to one-shot callback receivers
/// for low-latency loopback replies from `com.openlinklan.bootstub/.ControlReceiver`.
#[derive(Debug, Default)]
pub struct BootStubCallbackHub {
    pending: Mutex<HashMap<String, oneshot::Sender<String>>>,
}

impl BootStubCallbackHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self) -> Option<(String, oneshot::Receiver<String>)> {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if pending.len() >= MAX_PENDING_CALLBACKS {
            return None;
        }
        let req_id = loop {
            let candidate = generate_request_id();
            if !pending.contains_key(&candidate) {
                break candidate;
            }
        };
        let (tx, rx) = oneshot::channel();
        pending.insert(req_id.clone(), tx);
        Some((req_id, rx))
    }

    pub fn complete(&self, req_id: &str, payload: String) -> bool {
        let tx = {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            pending.remove(req_id)
        };
        match tx {
            Some(tx) => tx.send(payload).is_ok(),
            None => false,
        }
    }

    pub fn cancel(&self, req_id: &str) {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(req_id);
    }

    pub fn pending_count(&self) -> usize {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

fn generate_request_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

struct PendingGuard<'a> {
    hub: &'a BootStubCallbackHub,
    req_id: Option<String>,
}

impl<'a> PendingGuard<'a> {
    fn new(hub: &'a BootStubCallbackHub, req_id: String) -> Self {
        Self {
            hub,
            req_id: Some(req_id),
        }
    }
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.req_id.take() {
            self.hub.cancel(&id);
        }
    }
}

/// Invokes `com.openlinklan.bootstub/.ControlReceiver`, registering a callback slot when
/// `callback` is configured and capacity allows, while always passing `out_file` as an
/// atomic fallback compatible with `sim-la7` shims and older boot-stub APKs.
pub(crate) async fn run_boot_stub_ipc(
    runner: &BinRunner,
    callback: Option<(&BootStubCallbackHub, &str)>,
    data_dir: &Path,
    prefix: &str,
    action: &str,
    extra_args: &[&str],
) -> Option<String> {
    let ipc_dir = data_dir.join("ipc");
    let seq = IPC_SEQ.fetch_add(1, Ordering::Relaxed);
    let out_file = ipc_dir.join(format!("{prefix}_{}_{seq}.json", std::process::id()));

    let registered = callback.and_then(|(hub, url)| {
        hub.register()
            .map(|(req_id, rx)| (PendingGuard::new(hub, req_id.clone()), req_id, url, rx))
    });
    let (guard_and_rx, req_meta) = match registered {
        Some((guard, req_id, url, rx)) => (Some((guard, rx)), Some((req_id, url))),
        None => (None, None),
    };

    let (prep_dir, prep_file) = (ipc_dir, out_file.clone());
    let _ = tokio::task::spawn_blocking(move || {
        let _ = fs::create_dir_all(&prep_dir);
        let _ = ensure_group_system_perms(&prep_dir, 0o770);
        let _ = fs::remove_file(&prep_file);
    })
    .await;

    let out_str = out_file.to_string_lossy().to_string();
    let mut args = vec![
        "broadcast",
        "-n",
        "com.openlinklan.bootstub/.ControlReceiver",
        "-a",
        action,
        "--es",
        "out_file",
        &out_str,
    ];
    if let Some((ref req_id, reply_url)) = req_meta {
        args.extend_from_slice(&["--es", "request_id", req_id, "--es", "reply_url", reply_url]);
    }
    args.extend_from_slice(extra_args);

    let am_out = runner
        .run("am", args)
        .await
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let am_completed = am_out.contains("Broadcast completed");

    let (_guard, rx) = match guard_and_rx {
        Some((guard, rx)) => (Some(guard), Some(rx)),
        None => (None, None),
    };
    race_callback_or_file(rx, am_completed, out_file).await
}

async fn race_callback_or_file(
    rx: Option<oneshot::Receiver<String>>,
    am_completed: bool,
    out_file: PathBuf,
) -> Option<String> {
    if let Some(mut rx) = rx {
        if let Ok(payload) = rx.try_recv() {
            return Some(payload);
        }
        if out_file.is_file() {
            return read_and_remove_file(out_file).await;
        }
        if !am_completed {
            return None;
        }
        let mut rx_open = true;
        for _ in 0..IPC_POLL_ATTEMPTS {
            if rx_open {
                tokio::select! {
                    biased;
                    res = &mut rx => match res {
                        Ok(payload) => return Some(payload),
                        Err(_) => {
                            rx_open = false;
                            tokio::time::sleep(IPC_POLL_INTERVAL).await;
                        }
                    },
                    () = tokio::time::sleep(IPC_POLL_INTERVAL) => {}
                }
            } else {
                tokio::time::sleep(IPC_POLL_INTERVAL).await;
            }
            if out_file.is_file() {
                return read_and_remove_file(out_file).await;
            }
        }
        if rx_open {
            if let Ok(payload) = rx.try_recv() {
                return Some(payload);
            }
        }
        return read_and_remove_file(out_file).await;
    }

    if am_completed && !out_file.is_file() {
        for _ in 0..IPC_POLL_ATTEMPTS {
            tokio::time::sleep(IPC_POLL_INTERVAL).await;
            if out_file.is_file() {
                break;
            }
        }
    }
    read_and_remove_file(out_file).await
}

async fn read_and_remove_file(out_file: PathBuf) -> Option<String> {
    tokio::task::spawn_blocking(move || {
        let res = fs::read_to_string(&out_file).ok();
        let _ = fs::remove_file(&out_file);
        res
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shim_exec::{CommandFuture, CommandRunner, FakeCommandRunner};
    use std::ffi::OsString;
    use std::process::Output;
    use std::sync::Arc;

    const REPLY_URL: &str = "http://127.0.0.1:9090/_internal/boot-stub/reply";

    struct CallbackTestRunner {
        hub: Arc<BootStubCallbackHub>,
        delay_before_complete: Option<Duration>,
        payload: String,
    }

    impl CommandRunner for CallbackTestRunner {
        fn run(&self, _exe: PathBuf, args: Vec<OsString>, _path_env: String) -> CommandFuture {
            let args_s: Vec<String> = args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let req_id = flag_value(&args_s, "request_id").map(str::to_string);
            let reply_url = flag_value(&args_s, "reply_url").map(str::to_string);
            let out_file = flag_value(&args_s, "out_file").map(str::to_string);
            let hub = self.hub.clone();
            let delay = self.delay_before_complete;
            let payload = self.payload.clone();
            Box::pin(async move {
                assert_eq!(reply_url.as_deref(), Some(REPLY_URL));
                assert!(out_file.is_some());
                let req_id = req_id.expect("request_id extra missing");
                if let Some(d) = delay {
                    tokio::spawn(async move {
                        tokio::time::sleep(d).await;
                        hub.complete(&req_id, payload);
                    });
                } else {
                    assert!(hub.complete(&req_id, payload));
                }
                #[cfg(unix)]
                let status = std::os::unix::process::ExitStatusExt::from_raw(0);
                #[cfg(windows)]
                let status = std::os::windows::process::ExitStatusExt::from_raw(0);
                Ok(Output {
                    status,
                    stdout: b"Broadcast completed: result=0\n".to_vec(),
                    stderr: Vec::new(),
                })
            })
        }
    }

    fn flag_value<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
        args.windows(2).find(|w| w[0] == key).map(|w| w[1].as_str())
    }

    struct FileFallbackRunner {
        payload: String,
    }

    impl CommandRunner for FileFallbackRunner {
        fn run(&self, _exe: PathBuf, args: Vec<OsString>, _path_env: String) -> CommandFuture {
            let args_s: Vec<String> = args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let out_file = PathBuf::from(flag_value(&args_s, "out_file").expect("out_file extra"));
            let payload = self.payload.clone();
            Box::pin(async move {
                fs::write(&out_file, payload).unwrap();
                #[cfg(unix)]
                let status = std::os::unix::process::ExitStatusExt::from_raw(0);
                #[cfg(windows)]
                let status = std::os::windows::process::ExitStatusExt::from_raw(0);
                Ok(Output {
                    status,
                    stdout: b"Broadcast completed: result=0\n".to_vec(),
                    stderr: Vec::new(),
                })
            })
        }
    }

    #[tokio::test]
    async fn normal_completion_delivers_payload_and_clears_pending() {
        let hub = BootStubCallbackHub::new();
        let (req_id, rx) = hub.register().unwrap();
        assert_eq!(req_id.len(), 32);
        assert_eq!(hub.pending_count(), 1);
        assert!(hub.complete(&req_id, "{\"ok\":true}".into()));
        assert_eq!(hub.pending_count(), 0);
        assert_eq!(rx.await.unwrap(), "{\"ok\":true}");
    }

    #[tokio::test]
    async fn timeout_and_cancel_cleanup_pending_entries() {
        let hub = BootStubCallbackHub::new();
        let (req_id, rx) = hub.register().unwrap();
        assert_eq!(hub.pending_count(), 1);
        hub.cancel(&req_id);
        assert_eq!(hub.pending_count(), 0);
        assert!(rx.await.is_err());

        let (req_id2, rx2) = hub.register().unwrap();
        drop(rx2);
        assert!(!hub.complete(&req_id2, "late".into()));
        assert_eq!(hub.pending_count(), 0);
    }

    #[test]
    fn unknown_and_duplicate_completions_return_false() {
        let hub = BootStubCallbackHub::new();
        assert!(!hub.complete("does-not-exist", "x".into()));
        let (req_id, _rx) = hub.register().unwrap();
        assert!(hub.complete(&req_id, "first".into()));
        assert!(!hub.complete(&req_id, "second".into()));
        assert_eq!(hub.pending_count(), 0);
    }

    #[test]
    fn capacity_cap_enforced_at_64() {
        let hub = BootStubCallbackHub::new();
        let mut entries = Vec::with_capacity(MAX_PENDING_CALLBACKS);
        for _ in 0..MAX_PENDING_CALLBACKS {
            entries.push(hub.register().expect("slot should be available"));
        }
        assert_eq!(hub.pending_count(), MAX_PENDING_CALLBACKS);
        assert!(hub.register().is_none());

        let (freed_id, _rx) = entries.pop().unwrap();
        hub.cancel(&freed_id);
        assert_eq!(hub.pending_count(), MAX_PENDING_CALLBACKS - 1);
        let replacement = hub.register().expect("slot should reopen after cancel");
        assert_eq!(hub.pending_count(), MAX_PENDING_CALLBACKS);
        hub.cancel(&replacement.0);
        for (id, _) in entries {
            hub.cancel(&id);
        }
        assert_eq!(hub.pending_count(), 0);
    }

    #[tokio::test]
    async fn run_boot_stub_ipc_prefers_callback_during_and_after_am() {
        let tmp = tempfile::tempdir().unwrap();
        for delay in [None, Some(Duration::from_millis(10))] {
            let hub = Arc::new(BootStubCallbackHub::new());
            let runner = BinRunner::new("/nonexistent/bin")
                .with_callback_hub(hub.clone(), REPLY_URL)
                .with_runner(Arc::new(CallbackTestRunner {
                    hub: hub.clone(),
                    delay_before_complete: delay,
                    payload: "{\"via\":\"callback\"}".into(),
                }));
            let got = runner
                .run_boot_stub_ipc(tmp.path(), "cb", "com.openlinklan.bootstub.TEST", &[])
                .await;
            assert_eq!(got.as_deref(), Some("{\"via\":\"callback\"}"));
            assert_eq!(hub.pending_count(), 0);
        }
    }

    #[tokio::test]
    async fn run_boot_stub_ipc_falls_back_to_out_file_and_cleans_up_on_drop() {
        let tmp = tempfile::tempdir().unwrap();
        let hub = Arc::new(BootStubCallbackHub::new());
        let file_runner = BinRunner::new("/nonexistent/bin")
            .with_callback_hub(hub.clone(), REPLY_URL)
            .with_runner(Arc::new(FileFallbackRunner {
                payload: "{\"via\":\"file\"}".into(),
            }));
        let got = file_runner
            .run_boot_stub_ipc(tmp.path(), "fb", "com.openlinklan.bootstub.TEST", &[])
            .await;
        assert_eq!(got.as_deref(), Some("{\"via\":\"file\"}"));
        assert_eq!(hub.pending_count(), 0);

        let fake = Arc::new(FakeCommandRunner::new());
        fake.push_delayed_ok("am", Duration::from_millis(250), "Broadcast completed");
        let slow_runner = BinRunner::new("/nonexistent/bin")
            .with_callback_hub(hub.clone(), REPLY_URL)
            .with_runner(fake);
        let timed = tokio::time::timeout(
            Duration::from_millis(30),
            slow_runner.run_boot_stub_ipc(tmp.path(), "to", "com.openlinklan.bootstub.TEST", &[]),
        )
        .await;
        assert!(timed.is_err());
        assert_eq!(hub.pending_count(), 0);
    }

    #[tokio::test]
    async fn run_boot_stub_ipc_omits_callback_extras_when_hub_is_full() {
        let tmp = tempfile::tempdir().unwrap();
        let hub = Arc::new(BootStubCallbackHub::new());
        let held: Vec<_> = (0..MAX_PENDING_CALLBACKS)
            .map(|_| hub.register().unwrap())
            .collect();
        let fake = Arc::new(FakeCommandRunner::new());
        fake.push_ok("am", "done");
        let runner = BinRunner::new("/nonexistent/bin")
            .with_callback_hub(hub.clone(), REPLY_URL)
            .with_runner(fake.clone());
        let _ = runner
            .run_boot_stub_ipc(tmp.path(), "full", "com.openlinklan.bootstub.TEST", &[])
            .await;
        let args = &fake.calls()[0].args;
        assert!(flag_value(args, "out_file").is_some());
        assert!(flag_value(args, "request_id").is_none());
        assert!(flag_value(args, "reply_url").is_none());
        for (id, _) in held {
            hub.cancel(&id);
        }
    }
}
