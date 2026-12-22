use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::process::Child;
use tokio::sync::{Mutex, Notify, OnceCell, RwLock};

use crate::cache::TtlCache;
use crate::config::AgentConfig;
use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{
    TailscaleLoginResponse, TailscaleState, TailscaleStatus, TailscaleUpdateRequest,
};

use super::tailscale_daemon::{
    build_up_args, fetch_localapi_status, is_sim_tailscaled, localapi_down,
    localapi_login_interactive, localapi_up, socket_ready, spawn_tailscaled_daemon,
};
#[cfg(target_os = "linux")]
use super::tailscale_netlink::open_netlink_route_socket;
use super::tailscale_netlink::{extract_auth_url, parse_tailscale_status};
use super::tailscale_rules::{
    apply_rules_with_eth_lan_locked, read_offload_disabled, teardown_rules_locked,
};
use super::util::{
    ensure_private_dir, find_in_path, save_agent_config, snapshot_tether_offload_and_disable,
    stop_child_gracefully, wait_wake_or_netlink, WakeOutcome,
};

#[cfg(target_os = "linux")]
pub const WATCHDOG_NETLINK_FALLBACK_INTERVAL: Duration = Duration::from_secs(300);
pub const WATCHDOG_POLL_FALLBACK_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub struct TailscaleManager {
    runner: BinRunner,
    config: Arc<RwLock<AgentConfig>>,
    config_path: PathBuf,
    data_dir: PathBuf,
    logs: LogRing,
    apply_lock: Arc<Mutex<()>>,
    daemon: Arc<Mutex<Option<Child>>>,
    watchdog_active: Arc<AtomicBool>,
    watchdog_wake: Arc<Notify>,
    reapply_requested: Arc<AtomicBool>,
    eth_lan_tether: Arc<AtomicBool>,
    status_cache: Arc<TtlCache<TailscaleStatus>>,
    summary_cache: Arc<TtlCache<(bool, Option<String>)>>,
    offload_cache: Arc<TtlCache<bool>>,
    is_sim_cache: Arc<OnceCell<bool>>,
    routing: Option<crate::net_plane::RoutingCoordinator>,
    sysfs_root: PathBuf,
    tuner: Option<super::tuner::DataPlaneTuner>,
}

impl TailscaleManager {
    pub fn new(
        runner: BinRunner,
        config: Arc<RwLock<AgentConfig>>,
        data_dir: PathBuf,
        logs: LogRing,
    ) -> Self {
        Self {
            runner,
            config,
            config_path: data_dir.join("config.toml"),
            data_dir,
            logs,
            apply_lock: Arc::new(Mutex::new(())),
            daemon: Arc::new(Mutex::new(None)),
            watchdog_active: Arc::new(AtomicBool::new(false)),
            watchdog_wake: Arc::new(Notify::new()),
            reapply_requested: Arc::new(AtomicBool::new(false)),
            eth_lan_tether: Arc::new(AtomicBool::new(false)),
            status_cache: Arc::new(TtlCache::new()),
            summary_cache: Arc::new(TtlCache::new()),
            offload_cache: Arc::new(TtlCache::new()),
            is_sim_cache: Arc::new(OnceCell::new()),
            routing: None,
            sysfs_root: PathBuf::from("/sys"),
            tuner: None,
        }
    }

    pub fn with_routing(mut self, routing: crate::net_plane::RoutingCoordinator) -> Self {
        self.routing = Some(routing);
        self
    }

    pub fn with_sysfs_root(mut self, sysfs_root: PathBuf) -> Self {
        self.sysfs_root = sysfs_root;
        self
    }

    pub fn with_tuner(mut self, tuner: super::tuner::DataPlaneTuner) -> Self {
        self.tuner = Some(tuner);
        self
    }

    async fn apply_tailscale_iface_rps_xps(&self) {
        if let Some(ref tuner) = self.tuner {
            let _ = tuner.apply_iface_rps_xps("tailscale0").await;
            return;
        }
        let default_sysfs = self.sysfs_root == std::path::Path::new("/sys");
        if default_sysfs && self.runner.bin_dir() != std::path::Path::new("/system/bin") {
            return;
        }
        let sysfs_root = self.sysfs_root.clone();
        let warnings = tokio::task::spawn_blocking(move || {
            let mut warns = Vec::new();
            let _ =
                super::tuner::apply_iface_rps_xps_for_sysfs(&sysfs_root, "tailscale0", &mut warns);
            warns
        })
        .await
        .unwrap_or_default();
        for w in &warnings {
            self.logs.push(
                "WARN",
                "net::tailscale",
                &format!("tailscale0 rps/xps: {w}"),
            );
        }
    }

    pub fn wake_reapply(&self) {
        self.reapply_requested.store(true, Ordering::Release);
        self.watchdog_wake.notify_one();
    }

    pub async fn set_lan_eth_tether(&self, enabled: bool) {
        let changed = self.eth_lan_tether.swap(enabled, Ordering::AcqRel) != enabled;
        if changed && self.watchdog_active.load(Ordering::Acquire) {
            let ipv6_leak = self.config.read().await.tailscale_ipv6_leak_protection;
            let _guard = self.apply_lock.lock().await;
            if self.watchdog_active.load(Ordering::Acquire) {
                let eth_lan = self.eth_lan_tether.load(Ordering::Acquire);
                if let Err(e) =
                    apply_rules_with_eth_lan_locked(&self.runner, ipv6_leak, eth_lan).await
                {
                    self.logs.push(
                        "WARN",
                        "net::tailscale",
                        &format!("failed updating eth0 tether rules: {e}"),
                    );
                    self.wake_reapply();
                }
            }
        }
    }

    pub fn invalidate_caches(&self) {
        self.status_cache.invalidate();
        self.summary_cache.invalidate();
        self.offload_cache.invalidate();
    }

    async fn sim_and_cli(&self) -> (bool, bool) {
        let has_cli = self.resolve_cli().is_some();
        let sim = is_sim_tailscaled(&self.runner, &self.data_dir, has_cli).await;
        (sim, has_cli)
    }

    async fn is_sim(&self) -> bool {
        let has_cli = self.resolve_cli().is_some();
        *self
            .is_sim_cache
            .get_or_init(|| is_sim_tailscaled(&self.runner, &self.data_dir, has_cli))
            .await
    }

    async fn read_tailscale_json(&self) -> String {
        let sim = self.is_sim().await;
        if !sim {
            let sock = self.socket_path();
            if socket_ready(&sock) {
                if let Some(json) = fetch_localapi_status(&sock).await {
                    return json;
                }
            }
            if self.resolve_cli().is_none() {
                return String::new();
            }
        }
        let status_args = if sim {
            ["status"].as_slice()
        } else {
            ["status", "--json"].as_slice()
        };
        self.run_ts(status_args.iter().copied())
            .await
            .unwrap_or_default()
    }

    async fn read_offload_disabled(&self) -> bool {
        let runner = self.runner.clone();
        self.offload_cache
            .get_or_load(Duration::from_secs(30), || async move {
                read_offload_disabled(&runner).await
            })
            .await
    }

    pub async fn get_summary(&self) -> (bool, Option<String>) {
        if let Some(s) = self.status_cache.get_fresh(Duration::from_secs(3)) {
            return (s.running, s.tailnet_ip);
        }
        let this = self.clone();
        self.summary_cache
            .get_or_load(Duration::from_secs(3), || async move {
                let status_out = this.read_tailscale_json().await;
                let parsed = parse_tailscale_status(&status_out);
                (parsed.running, parsed.tailnet_ip)
            })
            .await
    }

    pub fn spawn_watchdog(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            this.watchdog_loop().await;
        });
    }

    pub async fn start_if_enabled(&self) {
        if self.config.read().await.tailscale_enabled {
            // Keep watchdog armed on cold boot even if initial up() races early cellular/settings init.
            self.watchdog_active.store(true, Ordering::Release);
            self.watchdog_wake.notify_one();
            if let Err(e) = self.up().await {
                self.logs.push(
                    "WARN",
                    "net::tailscale",
                    &format!("failed to autostart tailscale: {e}"),
                );
            }
        }
    }

    async fn watchdog_loop(&self) {
        #[cfg(target_os = "linux")]
        let netlink_fd = open_netlink_route_socket();

        loop {
            if !self.watchdog_active.load(Ordering::Acquire) {
                self.watchdog_wake.notified().await;
                continue;
            }
            if !self.reapply_requested.swap(false, Ordering::AcqRel) {
                #[cfg(target_os = "linux")]
                let interval = if netlink_fd.is_some() {
                    WATCHDOG_NETLINK_FALLBACK_INTERVAL
                } else {
                    WATCHDOG_POLL_FALLBACK_INTERVAL
                };
                #[cfg(not(target_os = "linux"))]
                let interval = WATCHDOG_POLL_FALLBACK_INTERVAL;

                let outcome = wait_wake_or_netlink(
                    &self.watchdog_wake,
                    #[cfg(target_os = "linux")]
                    netlink_fd.as_ref(),
                    interval,
                )
                .await;
                if outcome == WakeOutcome::Notified
                    && (!self.reapply_requested.swap(false, Ordering::AcqRel)
                        || !self.watchdog_active.load(Ordering::Acquire))
                {
                    continue;
                }
            }

            if self.watchdog_active.load(Ordering::Acquire) {
                let ipv6_leak = self.config.read().await.tailscale_ipv6_leak_protection;
                let _guard = self.apply_lock.lock().await;
                if self.watchdog_active.load(Ordering::Acquire) {
                    if let Err(e) = self.ensure_daemon_running().await {
                        self.logs.push(
                            "WARN",
                            "net::tailscale",
                            &format!("watchdog tailscaled respawn failed: {e}"),
                        );
                    }
                    let eth_lan = self.eth_lan_tether.load(Ordering::Acquire);
                    if let Err(e) =
                        apply_rules_with_eth_lan_locked(&self.runner, ipv6_leak, eth_lan).await
                    {
                        self.logs.push(
                            "WARN",
                            "net::tailscale",
                            &format!("watchdog reapply failed: {e}"),
                        );
                    }
                    self.apply_tailscale_iface_rps_xps().await;
                    self.invalidate_caches();
                }
            }
        }
    }

    pub async fn get_status(&self) -> AppResult<TailscaleStatus> {
        let this = self.clone();
        self.status_cache
            .get_or_try_load(Duration::from_secs(3), || async move {
                let (cfg, status_out, offload_disabled) = tokio::join!(
                    async { this.config.read().await.clone() },
                    this.read_tailscale_json(),
                    this.read_offload_disabled(),
                );
                let parsed = parse_tailscale_status(&status_out);
                let state = match (parsed.running, parsed.logged_in) {
                    (false, _) => TailscaleState::Stopped,
                    (true, false) => TailscaleState::NeedsLogin,
                    (true, true) => TailscaleState::Running,
                };
                let login_server = cfg.tailscale_login_server.clone();
                let status = TailscaleStatus {
                    enabled: cfg.tailscale_enabled,
                    running: parsed.running,
                    state,
                    tailnet_ip: parsed.tailnet_ip,
                    magic_dns_name: parsed.magic_dns_name,
                    exit_node_enabled: cfg.tailscale_exit_node,
                    exit_node_id: cfg.tailscale_exit_node_id,
                    advertise_routes: cfg.tailscale_advertise_routes,
                    ipv6_leak_protection: cfg.tailscale_ipv6_leak_protection,
                    tether_offload_disabled: offload_disabled,
                    peers_online: parsed.peers_online,
                    auth_url: parsed.auth_url,
                    login_server,
                    tailnet_name: parsed.tailnet_name,
                    peers: parsed.peers,
                };
                this.summary_cache
                    .set((status.running, status.tailnet_ip.clone()));
                Ok(status)
            })
            .await
    }

    pub async fn update(&self, req: TailscaleUpdateRequest) -> AppResult<TailscaleStatus> {
        let validated_server =
            super::tailscale_netlink::validate_login_server(req.login_server.as_deref())?;
        save_agent_config(&self.config, &self.config_path, move |cfg| {
            cfg.tailscale_enabled = req.enabled;
            cfg.tailscale_exit_node = req.exit_node_enabled;
            cfg.tailscale_exit_node_id = req.exit_node_id.filter(|s| !s.trim().is_empty());
            cfg.tailscale_advertise_routes = req.advertise_routes;
            cfg.tailscale_ipv6_leak_protection = req.ipv6_leak_protection;
            if req.login_server.is_some() {
                cfg.tailscale_login_server = validated_server;
            }
        })
        .await?;
        if req.enabled {
            self.up().await
        } else {
            self.down().await
        }
    }

    pub async fn login(&self, login_server: Option<String>) -> AppResult<TailscaleLoginResponse> {
        self.ensure_tailscale_dir().await?;
        if let Some(raw) = login_server {
            let validated = super::tailscale_netlink::validate_login_server(Some(&raw))?;
            save_agent_config(&self.config, &self.config_path, move |cfg| {
                cfg.tailscale_login_server = validated;
            })
            .await?;
        }
        let server = self.login_server().await;
        self.ensure_daemon_running().await?;
        let fallback_base = server.as_deref().unwrap_or("https://login.tailscale.com");
        let (sim, has_cli) = self.sim_and_cli().await;
        let maybe_url = if !sim && !has_cli {
            localapi_login_interactive(&self.socket_path(), server.as_deref()).await?
        } else {
            let mut login_args = vec!["login".to_string()];
            if let Some(ref s) = server {
                login_args.push(format!("--login-server={s}"));
            }
            let refs: Vec<&str> = login_args.iter().map(String::as_str).collect();
            let out = self.run_ts(refs).await?;
            extract_auth_url(&out)
        };
        let url = match maybe_url {
            Some(url) => url,
            None if sim => format!("{}/a/linklan-device", fallback_base.trim_end_matches('/')),
            None => {
                return Err(AppError::internal(
                    "tailscale login did not return an authentication URL",
                ));
            }
        };
        self.invalidate_caches();
        Ok(TailscaleLoginResponse {
            auth_url: url,
            qr_supported: true,
        })
    }

    pub async fn up(&self) -> AppResult<TailscaleStatus> {
        self.ensure_tailscale_dir().await?;
        if !self.config.read().await.tailscale_enabled {
            save_agent_config(&self.config, &self.config_path, |cfg| {
                cfg.tailscale_enabled = true;
            })
            .await?;
        }
        let (ipv6_leak, exit_node, exit_id, routes, login_server) = {
            let cfg = self.config.read().await;
            (
                cfg.tailscale_ipv6_leak_protection,
                cfg.tailscale_exit_node,
                cfg.tailscale_exit_node_id.clone(),
                cfg.tailscale_advertise_routes.clone(),
                cfg.tailscale_login_server
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            )
        };

        let _guard = self.apply_lock.lock().await;
        self.ensure_daemon_running().await?;
        self.watchdog_active.store(true, Ordering::Release);
        self.watchdog_wake.notify_one();
        let offload_res = if let Some(ref routing) = self.routing {
            routing.acquire_offload_bypass("tailscale").await
        } else {
            snapshot_tether_offload_and_disable(&self.runner, &self.data_dir)
                .await
                .map(|_| ())
        };
        if let Err(e) = offload_res {
            self.logs.push(
                "WARN",
                "net::tailscale",
                &format!("tether offload bypass skipped: {e}"),
            );
        }
        let eth_lan = self.eth_lan_tether.load(Ordering::Acquire);
        apply_rules_with_eth_lan_locked(&self.runner, ipv6_leak, eth_lan).await?;

        let (sim, has_cli) = self.sim_and_cli().await;
        if !sim && !has_cli {
            localapi_up(
                &self.socket_path(),
                login_server.as_deref(),
                exit_node,
                exit_id.as_deref(),
                &routes,
            )
            .await?;
        } else {
            let args = build_up_args(
                sim,
                login_server.as_deref(),
                exit_node,
                exit_id.as_deref(),
                &routes,
            );
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            self.run_ts(refs).await?;
            if !sim {
                if let Some(ref server) = login_server {
                    let flag = format!("--login-server={server}");
                    if let Err(err) = self.run_ts(["up", flag.as_str()]).await {
                        // Existing devices carry persisted non-default prefs like --hostname; plain `up` preserves them.
                        if err.to_string().contains("non-default flags") {
                            self.run_ts(["up"]).await?;
                        } else {
                            return Err(err);
                        }
                    }
                } else {
                    self.run_ts(["up"]).await?;
                }
            }
        }

        if let Some(ref routing) = self.routing {
            let _ = routing.set_vpn_active("tailscale", true).await;
        }
        self.apply_tailscale_iface_rps_xps().await;
        drop(_guard);

        self.invalidate_caches();
        self.logs.push("INFO", "net::tailscale", "tailscale up");
        self.get_status().await
    }

    pub async fn down(&self) -> AppResult<TailscaleStatus> {
        if self.config.read().await.tailscale_enabled {
            save_agent_config(&self.config, &self.config_path, |cfg| {
                cfg.tailscale_enabled = false;
            })
            .await?;
        }

        self.watchdog_active.store(false, Ordering::Release);
        self.watchdog_wake.notify_one();

        let _guard = self.apply_lock.lock().await;
        if let Some(ref routing) = self.routing {
            let _ = routing.set_vpn_active("tailscale", false).await;
        }
        let (sim, has_cli) = self.sim_and_cli().await;
        if !sim && !has_cli {
            let sock = self.socket_path();
            if socket_ready(&sock) {
                let _ = localapi_down(&sock).await;
            }
        } else {
            let _ = self.run_ts(["down"]).await;
        }
        let child = self.daemon.lock().await.take();
        stop_child_gracefully(
            child,
            &self.pid_path(),
            Some(&self.socket_path()),
            30,
            Duration::from_millis(50),
            true,
        )
        .await;
        teardown_rules_locked(&self.runner).await;
        if let Some(ref routing) = self.routing {
            let _ = routing.release_offload_bypass("tailscale").await;
        }
        drop(_guard);

        self.invalidate_caches();
        self.logs.push("INFO", "net::tailscale", "tailscale down");
        self.get_status().await
    }

    async fn login_server(&self) -> Option<String> {
        self.config
            .read()
            .await
            .tailscale_login_server
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    fn ts_dir(&self) -> PathBuf {
        self.data_dir.join("tailscale")
    }
    fn socket_path(&self) -> PathBuf {
        self.ts_dir().join("tailscaled.sock")
    }
    fn state_path(&self) -> PathBuf {
        self.ts_dir().join("tailscaled.state")
    }
    pub fn pid_path(&self) -> PathBuf {
        self.ts_dir().join("tailscaled.pid")
    }

    fn resolve_bin(&self, name: &str) -> Option<PathBuf> {
        let local = self.ts_dir().join(name);
        if local.is_file() {
            Some(local)
        } else {
            find_in_path(self.runner.bin_dir(), name)
        }
    }

    fn resolve_cli(&self) -> Option<PathBuf> {
        self.resolve_bin("tailscale")
    }

    fn resolve_daemon(&self) -> Option<PathBuf> {
        self.resolve_bin("tailscaled")
    }

    async fn ensure_daemon_running(&self) -> AppResult<()> {
        if self.sim_and_cli().await.0 {
            return Ok(());
        }
        let sock = self.socket_path();
        {
            let mut guard = self.daemon.lock().await;
            if let Some(ref mut ch) = *guard {
                if matches!(ch.try_wait(), Ok(None)) && socket_ready(&sock) {
                    return Ok(());
                }
            }
            if socket_ready(&sock) {
                return Ok(());
            }
            let daemon_bin = self
                .resolve_daemon()
                .ok_or_else(|| AppError::internal("tailscaled daemon binary not found"))?;
            self.ensure_tailscale_dir().await?;
            let child = spawn_tailscaled_daemon(
                &daemon_bin,
                &self.ts_dir(),
                &sock,
                &self.state_path(),
                &self.pid_path(),
            )
            .await?;
            *guard = Some(child);
        }
        Ok(())
    }

    async fn ensure_tailscale_dir(&self) -> AppResult<()> {
        ensure_private_dir(self.ts_dir()).await
    }

    async fn run_ts<I, S>(&self, args: I) -> AppResult<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        if is_sim_tailscaled(&self.runner, &self.data_dir, false).await {
            return self.runner.run_ok("tailscaled", args).await;
        }
        if let Some(cli) = self.resolve_cli() {
            let sock_flag = format!("--socket={}", self.socket_path().display());
            let mut full = vec![std::ffi::OsString::from(sock_flag)];
            full.extend(args.into_iter().map(|a| a.as_ref().to_os_string()));
            return self.runner.run_ok(&cli.to_string_lossy(), full).await;
        }
        Err(AppError::internal(
            "tailscale CLI binary not found (refusing to pass CLI subcommands to tailscaled)",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn wake_reapply_triggers_immediate_rule_reconcile() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let ip_log = dir.path().join("ip.log");
        let ip_script = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nif [ \"$2\" = \"rule\" ] && [ \"$3\" = \"show\" ]; then\n  printf '22000:\\tfrom all fwmark 0x0/0xffff iif lo lookup wlan0\\n'\nfi\nexit 0\n",
            ip_log.display()
        );
        crate::test_support::write_sh_stubs(
            &bin,
            &[
                ("ip", &ip_script),
                ("iptables", "#!/bin/sh\nexit 0\n"),
                ("ip6tables", "#!/bin/sh\nexit 0\n"),
                (
                    "tailscaled",
                    "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '1.0-sim'; fi\nexit 0\n",
                ),
            ],
        );
        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let mgr = TailscaleManager::new(
            BinRunner::new(&bin),
            cfg,
            dir.path().to_path_buf(),
            LogRing::new(),
        );
        mgr.watchdog_active.store(true, Ordering::Release);
        let handle = tokio::spawn({
            let m = mgr.clone();
            async move { m.watchdog_loop().await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        mgr.wake_reapply();

        let mut applied = false;
        for _ in 0..40 {
            if let Ok(calls) = std::fs::read_to_string(&ip_log) {
                if calls.contains("-4 rule add pref 5240 fwmark 0x80000/0xff0000 lookup wlan0") {
                    applied = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        handle.abort();
        assert!(applied, "expected immediate wake_reapply rule add");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn non_sim_status_and_login_never_fabricate_placeholders() {
        let dir = tempfile::tempdir().unwrap();
        let ts_dir = dir.path().join("tailscale");
        let bin_dir = dir.path().join("bin");
        let cli_script = "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = \"status\" ]; then echo '{\"BackendState\":\"Running\",\"Self\":{\"TailscaleIPs\":[]},\"Peer\":{}}'; exit 0; fi\n  if [ \"$a\" = \"login\" ]; then echo 'no url emitted'; exit 0; fi\ndone\nexit 0\n";
        let daemon_script = "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '1.106.6'; exit 0; fi\nfor a in \"$@\"; do case \"$a\" in --socket=*) SOCK=\"${a#--socket=}\" ;; esac; done\nexec python3 -c \"import signal,socket,sys,time; signal.signal(signal.SIGTERM, lambda *_: sys.exit(0)); s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(1); time.sleep(30)\" \"$SOCK\"\n";
        crate::test_support::write_sh_stubs(
            &ts_dir,
            &[("tailscale", cli_script), ("tailscaled", daemon_script)],
        );
        crate::test_support::write_sh_stubs(
            &bin_dir,
            &[
                ("settings", "#!/bin/sh\necho null\n"),
                ("dumpsys", "#!/bin/sh\nexit 0\n"),
                ("tc", "#!/bin/sh\nexit 0\n"),
            ],
        );

        let mgr = TailscaleManager::new(
            BinRunner::new(&bin_dir),
            Arc::new(RwLock::new(AgentConfig::default())),
            dir.path().to_path_buf(),
            LogRing::new(),
        );
        let st = mgr.get_status().await.unwrap();
        assert!(st.running);
        assert_eq!(st.tailnet_ip, None);
        assert_eq!(st.tailnet_name, None);
        assert_eq!(mgr.get_summary().await, (true, None));

        let err = mgr.login(None).await.unwrap_err();
        assert!(err.to_string().contains("authentication URL"));
        let _ = mgr.down().await;
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn netlink_watchdog_fallback_uses_300s_backoff() {
        assert_eq!(WATCHDOG_NETLINK_FALLBACK_INTERVAL, Duration::from_secs(300));
        assert_eq!(WATCHDOG_POLL_FALLBACK_INTERVAL, Duration::from_secs(15));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn localapi_only_mode_runs_up_login_status_and_down_without_cli() {
        use std::sync::atomic::{AtomicBool, Ordering as AtomicOrd};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = tempfile::tempdir().unwrap();
        let ts_dir = dir.path().join("tailscale");
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&ts_dir).unwrap();
        let sock = ts_dir.join("tailscaled.sock");
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();

        let ipt = "#!/bin/sh\nfor a in \"$@\"; do if [ \"$a\" = \"-C\" ]; then exit 1; fi; done\nexit 0\n";
        let ip = "#!/bin/sh\nif [ \"$2\" = \"rule\" ] && [ \"$3\" = \"show\" ]; then printf '5240:\\tfrom all fwmark 0x80000/0xff0000 lookup ccmni1\\n'; fi\n";
        crate::test_support::write_sh_stubs(
            &bin_dir,
            &[
                ("settings", "#!/bin/sh\necho null\n"),
                ("dumpsys", ipt),
                ("ip", ip),
                ("iptables", ipt),
                ("ip6tables", ipt),
            ],
        );

        let running = Arc::new(AtomicBool::new(false));
        let running_srv = running.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut conn, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 4096];
                let n = conn.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let resp = if first_line.starts_with("PATCH /localapi/v0/prefs ") {
                    if req.contains("\"WantRunning\":true") {
                        running_srv.store(true, AtomicOrd::SeqCst);
                    } else if req.contains("\"WantRunning\":false") {
                        running_srv.store(false, AtomicOrd::SeqCst);
                    }
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}".to_string()
                } else if first_line.starts_with("POST /localapi/v0/login-interactive ") {
                    "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_string()
                } else if first_line.starts_with("GET /localapi/v0/status ") {
                    let body = if running_srv.load(AtomicOrd::SeqCst) {
                        r#"{"BackendState":"Running","Self":{"TailscaleIPs":["100.64.0.88"],"DNSName":"la7.ts.net."},"AuthURL":"https://login.localapi.test/a/ok","Peer":{}}"#
                    } else {
                        r#"{"BackendState":"Stopped","Peer":{}}"#
                    };
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}")
                } else {
                    "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = conn.write_all(resp.as_bytes()).await;
                let _ = conn.shutdown().await;
            }
        });

        let cfg = AgentConfig {
            tailscale_advertise_routes: vec!["192.168.43.0/24".into()],
            ..Default::default()
        };
        let sysfs = dir.path().join("sys");
        let rx = sysfs.join("class/net/tailscale0/queues/rx-0");
        let tx = sysfs.join("class/net/tailscale0/queues/tx-0");
        std::fs::create_dir_all(&rx).unwrap();
        std::fs::create_dir_all(&tx).unwrap();
        std::fs::write(rx.join("rps_cpus"), "00\n").unwrap();
        std::fs::write(rx.join("rps_flow_cnt"), "0\n").unwrap();
        std::fs::write(tx.join("xps_cpus"), "00\n").unwrap();

        let mgr = TailscaleManager::new(
            BinRunner::new(&bin_dir),
            Arc::new(RwLock::new(cfg)),
            dir.path().to_path_buf(),
            LogRing::new(),
        )
        .with_sysfs_root(sysfs.clone());
        // No `tailscale` CLI binary exists anywhere in ts_dir or bin_dir.
        assert!(mgr.resolve_cli().is_none());

        let up_st = mgr.up().await.unwrap();
        assert!(up_st.running);
        assert_eq!(up_st.tailnet_ip.as_deref(), Some("100.64.0.88"));
        assert_eq!(
            std::fs::read_to_string(rx.join("rps_cpus")).unwrap().trim(),
            "fc"
        );
        assert_eq!(
            std::fs::read_to_string(rx.join("rps_flow_cnt"))
                .unwrap()
                .trim(),
            "1024"
        );
        assert_eq!(
            std::fs::read_to_string(tx.join("xps_cpus")).unwrap().trim(),
            "fc"
        );

        let login_res = mgr
            .login(Some("https://login.localapi.test".into()))
            .await
            .unwrap();
        assert_eq!(login_res.auth_url, "https://login.localapi.test/a/ok");

        let down_st = mgr.down().await.unwrap();
        assert!(!down_st.running);
        assert!(!running.load(AtomicOrd::SeqCst));
        server.abort();
    }
}
