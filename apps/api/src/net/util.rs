use std::fs;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use tokio::process::Child;
use tokio::sync::{Notify, RwLock};

use crate::config::{write_atomic_bytes, AgentConfig};
use crate::error::{AppError, AppResult};
use crate::shim_exec::BinRunner;

pub(crate) fn lan_ifaces(eth_lan: bool) -> &'static [&'static str] {
    if eth_lan {
        &["ap0", "rndis0", "eth0"]
    } else {
        &["ap0", "rndis0"]
    }
}

pub(crate) fn load_json_opt<T: DeserializeOwned>(path: &Path) -> Option<T> {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
}

pub(crate) fn load_json_or_default<T: DeserializeOwned + Default>(path: &Path) -> T {
    load_json_opt(path).unwrap_or_default()
}

pub(crate) async fn block_io<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> AppResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| AppError::internal(e.to_string()))
}

pub(crate) async fn write_atomic_async(path: PathBuf, bytes: Vec<u8>, mode: u32) -> AppResult<()> {
    block_io(move || write_atomic_bytes(&path, &bytes, mode)).await?
}

pub(crate) async fn save_agent_config(
    config: &Arc<RwLock<AgentConfig>>,
    path: &Path,
    update: impl FnOnce(&mut AgentConfig) + Send,
) -> AppResult<()> {
    crate::services::save_agent_config(config, path, update).await
}

pub(crate) async fn ensure_private_dir(dir: PathBuf) -> AppResult<()> {
    block_io(move || -> AppResult<()> {
        fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
        Ok(())
    })
    .await?
}

pub(crate) fn find_in_path(bin_dir: &Path, name: &str) -> Option<PathBuf> {
    let in_bin = bin_dir.join(name);
    if in_bin.is_file() {
        return Some(in_bin);
    }
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var)
        .map(|d| d.join(name))
        .find(|cand| cand.is_file())
}

pub(crate) async fn stop_child_gracefully(
    child_opt: Option<Child>,
    pid_path: &Path,
    extra_remove: Option<&Path>,
    max_polls: usize,
    poll_interval: Duration,
    kill_pidfile: bool,
) {
    if let Some(mut child) = child_opt {
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            // SAFETY: valid child PID owned by this process.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
            for _ in 0..max_polls {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    break;
                }
                tokio::time::sleep(poll_interval).await;
            }
        }
        if matches!(child.try_wait(), Ok(None)) {
            let _ = child.kill().await;
        }
    }
    if kill_pidfile {
        if let Ok(raw) = fs::read_to_string(pid_path) {
            if let Ok(pid) = raw.trim().parse::<i32>() {
                if pid > 1 {
                    #[cfg(unix)]
                    // SAFETY: PID read from our own daemon pidfile (> 1).
                    unsafe {
                        libc::kill(pid as libc::pid_t, libc::SIGTERM);
                    }
                }
            }
        }
    }
    let _ = fs::remove_file(pid_path);
    if let Some(p) = extra_remove {
        let _ = fs::remove_file(p);
    }
}

#[derive(Clone)]
pub(crate) struct HostapdCliProbe {
    cache: Arc<std::sync::Mutex<Option<(Instant, bool)>>>,
}

impl HostapdCliProbe {
    pub(crate) fn new() -> Self {
        Self {
            cache: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub(crate) fn invalidate(&self) {
        if let Ok(mut guard) = self.cache.lock() {
            *guard = None;
        }
    }

    pub(crate) fn check_sync(&self, runner: &BinRunner, ctrl_dir: &str) -> bool {
        if let Some((at, val)) = *self.cache.lock().unwrap_or_else(|e| e.into_inner()) {
            if at.elapsed() < Duration::from_secs(5) {
                return val;
            }
        }
        let val = runner.bin_dir().join("hostapd_cli").is_file()
            || fs::read_dir(ctrl_dir)
                .ok()
                .and_then(|mut rd| rd.next())
                .is_some();
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), val));
        val
    }

    pub(crate) async fn check_async(&self, runner: &BinRunner, ctrl_dir: &str) -> bool {
        if let Some((at, val)) = *self.cache.lock().unwrap_or_else(|e| e.into_inner()) {
            if at.elapsed() < Duration::from_secs(5) {
                return val;
            }
        }
        let probe = self.clone();
        let runner = runner.clone();
        let ctrl_dir = ctrl_dir.to_string();
        tokio::task::spawn_blocking(move || probe.check_sync(&runner, &ctrl_dir))
            .await
            .unwrap_or(false)
    }
}

pub(crate) fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub(crate) fn read_trimmed(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub(crate) fn read_u64_file(path: &Path) -> u64 {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

pub(crate) fn is_valid_unicast_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast() && !ip.is_broadcast()
}

pub(crate) async fn resolve_wan_table(
    runner: &BinRunner,
    family: &str,
    exclude_eth0: bool,
) -> Option<String> {
    if let Ok(rules) = runner.run_ok("ip", [family, "rule", "show"]).await {
        for line in rules
            .lines()
            .filter(|l| l.trim_start().starts_with("22000:"))
        {
            if let Some(table) = line
                .split_whitespace()
                .skip_while(|x| *x != "lookup")
                .nth(1)
            {
                if linklan_net::vpn_config::is_allowed_wan_table(table)
                    && !(exclude_eth0 && table == "eth0")
                {
                    return Some(table.to_string());
                }
            }
        }
    }
    let candidates = if family == "-4" {
        crate::net_plane::WAN_CANDIDATES
    } else {
        crate::net_plane::WAN_CANDIDATES_V6
    };
    for &table in candidates
        .iter()
        .filter(|c| !(exclude_eth0 && **c == "eth0"))
    {
        if runner
            .run_ok("ip", [family, "route", "show", "table", table])
            .await
            .is_ok_and(|o| o.lines().any(|l| l.trim_start().starts_with("default")))
        {
            return Some(table.to_string());
        }
    }
    None
}

/// Snapshots `tether_offload_disabled` into `state/tether_offload_base` (if absent),
/// disables tether offload via `settings put`, and tears down active BPF offload filters.
/// Returns `Ok(true)` if the base snapshot file was newly created by this call.
pub(crate) async fn snapshot_tether_offload_and_disable(
    runner: &BinRunner,
    data_dir: &Path,
) -> AppResult<bool> {
    let base = data_dir.join("state/tether_offload_base");
    let check_path = base.clone();
    let mut created = false;
    if !block_io(move || check_path.exists()).await? {
        let cur = runner
            .run_ok("settings", ["get", "global", "tether_offload_disabled"])
            .await
            .unwrap_or_default();
        let trimmed = cur.trim();
        let val = if trimmed.is_empty() { "null" } else { trimmed }.to_string();
        write_atomic_async(base.clone(), val.into_bytes(), 0o600).await?;
        created = true;
    }
    if let Err(e) = runner
        .run_ok(
            "settings",
            ["put", "global", "tether_offload_disabled", "1"],
        )
        .await
    {
        if created {
            let _ = block_io(move || fs::remove_file(base)).await;
        }
        return Err(e);
    }
    let _ = super::tuner::teardown_bpf_offload_filters(runner).await;
    Ok(created)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WakeOutcome {
    Notified,
    Netlink,
    Timeout,
}

pub(crate) async fn wait_wake_or_netlink(
    wake: &Notify,
    #[cfg(target_os = "linux")] netlink_fd: Option<
        &tokio::io::unix::AsyncFd<std::os::unix::io::OwnedFd>,
    >,
    interval: Duration,
) -> WakeOutcome {
    #[cfg(target_os = "linux")]
    if let Some(afd) = netlink_fd {
        tokio::select! {
            _ = wake.notified() => return WakeOutcome::Notified,
            ready = afd.readable() => {
                if let Ok(mut guard) = ready {
                    super::tailscale_netlink::drain_netlink(guard.get_inner());
                    guard.clear_ready();
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
                return WakeOutcome::Netlink;
            }
            _ = tokio::time::sleep(interval) => return WakeOutcome::Timeout,
        }
    }
    tokio::select! {
        _ = wake.notified() => WakeOutcome::Notified,
        _ = tokio::time::sleep(interval) => WakeOutcome::Timeout,
    }
}

pub(crate) fn normalize_ws(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) async fn reconcile_fwmark_bypass(
    runner: &BinRunner,
    family: &str,
    pref: &str,
    fwmark: &str,
    table: &str,
) -> AppResult<()> {
    let prefix = format!("{pref}: from all fwmark {fwmark} lookup ");
    let expected = format!("{prefix}{table}");
    let rules = runner
        .run_ok("ip", [family, "rule", "show"])
        .await
        .unwrap_or_default();
    let mut found = false;
    for line in rules.lines() {
        let norm = normalize_ws(line);
        if norm == expected {
            found = true;
        } else if let Some(existing) = norm
            .strip_prefix(&prefix)
            .and_then(|rest| rest.split_whitespace().next())
            .filter(|t| !t.is_empty())
        {
            let _ = runner
                .run(
                    "ip",
                    [
                        family, "rule", "del", "pref", pref, "fwmark", fwmark, "lookup", existing,
                    ],
                )
                .await;
        }
    }
    if !found {
        runner
            .run_ok(
                "ip",
                [
                    family, "rule", "add", "pref", pref, "fwmark", fwmark, "lookup", table,
                ],
            )
            .await?;
    }
    Ok(())
}

pub(crate) async fn cleanup_fwmark_bypass(
    runner: &BinRunner,
    family: &str,
    prefs: &[&str],
    fwmark: &str,
    fallback_tables: &[&str],
) {
    let mut targets: std::collections::BTreeSet<(String, String)> =
        std::collections::BTreeSet::new();
    if let Ok(rules) = runner.run_ok("ip", [family, "rule", "show"]).await {
        for line in rules.lines() {
            let norm = normalize_ws(line);
            for &pref in prefs {
                let prefix = format!("{pref}: from all fwmark {fwmark} lookup ");
                if let Some(tbl) = norm
                    .strip_prefix(&prefix)
                    .and_then(|rest| rest.split_whitespace().next())
                    .filter(|t| linklan_net::vpn_config::is_safe_token(t))
                {
                    targets.insert((pref.to_string(), tbl.to_string()));
                }
            }
        }
    }
    for &pref in prefs {
        for &tbl in fallback_tables {
            targets.insert((pref.to_string(), tbl.to_string()));
        }
    }
    for (pref, tbl) in targets {
        let _ = runner
            .run(
                "ip",
                [
                    family, "rule", "del", "pref", &pref, "fwmark", fwmark, "lookup", &tbl,
                ],
            )
            .await;
    }
}
