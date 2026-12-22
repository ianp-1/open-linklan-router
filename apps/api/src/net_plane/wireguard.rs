use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::sync::{Mutex, RwLock as AsyncRwLock};

use crate::config::write_atomic_bytes;
use crate::error::{AppError, AppResult};
use crate::net::util::{
    ensure_private_dir, find_in_path, stop_child_gracefully, write_atomic_async,
};
use crate::shim_exec::BinRunner;

use super::routing::RoutingCoordinator;
use super::vpn::{VpnBackend, VpnFuture, VpnStatus, WireGuardConfig};
use super::{block_io, validate_owner_id};

pub const WG_DEFAULT_ID: &str = "wireguard";
pub const WG_DEFAULT_IFACE: &str = "wg0";
pub const WG_BYPASS_PREF: u16 = 5241;
// Bit 20 (0x100000) under mask 0xff0000: disjoint from Tailscale (0x80000/0xff0000)
// and above Android 11 netd fwmark bits 0..19 (0x000fffff).
pub const WG_BYPASS_FWMARK_VAL: u32 = 0x0010_0000;
pub const WG_BYPASS_FWMARK: &str = "0x100000/0xff0000";
pub const WG_ROUTE_TABLE: &str = "5241";

#[derive(Clone)]
pub struct WireGuardBackend {
    id: String,
    iface: String,
    config: Arc<AsyncRwLock<WireGuardConfig>>,
    runner: BinRunner,
    routing: RoutingCoordinator,
    data_dir: PathBuf,
    tun_path: PathBuf,
    op_lock: Arc<Mutex<()>>,
    child: Arc<Mutex<Option<Child>>>,
    running: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl WireGuardBackend {
    pub fn new(
        id: impl Into<String>,
        cfg: WireGuardConfig,
        runner: BinRunner,
        routing: RoutingCoordinator,
        data_dir: PathBuf,
    ) -> AppResult<Self> {
        let id = id.into();
        validate_owner_id(&id)?;
        cfg.validate()?;
        let iface = cfg.interface_name.clone();
        Ok(Self {
            id,
            iface,
            config: Arc::new(AsyncRwLock::new(cfg)),
            runner,
            routing,
            data_dir,
            tun_path: "/dev/net/tun".into(),
            op_lock: Arc::new(Mutex::new(())),
            child: Arc::new(Mutex::new(None)),
            running: Arc::new(AtomicBool::new(false)),
            last_error: Arc::new(Mutex::new(None)),
        })
    }

    pub fn with_tun_path(mut self, p: impl Into<PathBuf>) -> Self {
        self.tun_path = p.into();
        self
    }

    fn wg_path(&self, ext: &str) -> PathBuf {
        self.data_dir
            .join("wireguard")
            .join(format!("{}.{ext}", self.id))
    }

    fn find_bin(&self) -> Option<(&'static str, PathBuf)> {
        ["boringtun", "wireguard-go"]
            .into_iter()
            .find_map(|n| find_in_path(self.runner.bin_dir(), n).map(|p| (n, p)))
    }

    async fn build_status(&self) -> VpnStatus {
        let alive = self
            .child
            .lock()
            .await
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !alive {
            self.running.store(false, Ordering::Release);
        }
        let running = alive && self.running.load(Ordering::Acquire);
        VpnStatus {
            id: self.id.clone(),
            kind: "wireguard".into(),
            running,
            connected: running,
            tunnel_iface: self.iface.clone(),
            bypass_pref: WG_BYPASS_PREF,
            bypass_fwmark: WG_BYPASS_FWMARK.into(),
            endpoint: Some(self.config.read().await.endpoint.clone()),
            last_error: self.last_error.lock().await.clone(),
        }
    }

    async fn rollback(&self) {
        let _ = self.routing.set_vpn_active(&self.id, false).await;
        let _ = self.routing.unregister_bypass_owner(&self.id).await;
        let _ = self.routing.set_v6_leak_guard(&self.id, false).await;
        let _ = self.routing.release_offload_bypass(&self.id).await;
    }

    async fn start_inner(&self) -> AppResult<VpnStatus> {
        let _op = self.op_lock.lock().await;
        let cur = self.build_status().await;
        if cur.running {
            return Ok(cur);
        }
        let cfg = self.config.read().await.clone();
        cfg.validate()?;
        let tp = self.tun_path.clone();
        if !block_io(move || tp.exists()).await? {
            return Err(AppError::internal(format!(
                "tun device missing: {}",
                self.tun_path.display()
            )));
        }
        let (kind, bin) = self
            .find_bin()
            .ok_or_else(|| AppError::internal("neither boringtun nor wireguard-go found"))?;
        let r = &self.routing;
        r.acquire_offload_bypass(&self.id).await?;
        let up = async {
            r.set_v6_leak_guard(&self.id, true).await?;
            r.register_bypass_owner(&self.id, WG_BYPASS_PREF, WG_BYPASS_FWMARK)
                .await?;
            r.set_owner_tunnel_iface(&self.id, Some(&self.iface))
                .await?;
            r.apply_rules().await
        }
        .await;
        if let Err(e) = up {
            self.rollback().await;
            return Err(e);
        }
        let (conf, pid) = (self.wg_path("conf"), self.wg_path("pid"));
        let ch = match spawn_wg(
            kind,
            &bin,
            &self.iface,
            &self.data_dir.join("wireguard"),
            &conf,
            &pid,
            cfg.render_wg_conf_with_fwmark(Some(WG_BYPASS_FWMARK_VAL))
                .into_bytes(),
        )
        .await
        {
            Ok(c) => c,
            Err(e) => {
                self.rollback().await;
                rm_files(vec![conf, pid]).await;
                return Err(e);
            }
        };
        let cs = conf.to_string_lossy().into_owned();
        let mtu_str = cfg.mtu.to_string();
        let cfg_res = async {
            self.runner
                .run_ok("wg", ["setconf", &self.iface, &cs])
                .await?;
            for addr in &cfg.addresses {
                let fam = if addr.contains(':') { "-6" } else { "-4" };
                self.runner
                    .run_ok("ip", [fam, "addr", "replace", addr, "dev", &self.iface])
                    .await?;
            }
            self.runner
                .run_ok(
                    "ip",
                    ["link", "set", "dev", &self.iface, "mtu", &mtu_str, "up"],
                )
                .await?;
            self.runner
                .run_ok(
                    "ip",
                    [
                        "route",
                        "replace",
                        "default",
                        "dev",
                        &self.iface,
                        "table",
                        WG_ROUTE_TABLE,
                    ],
                )
                .await?;
            if cfg.allowed_ips.iter().any(|ip| ip.contains(':')) {
                let _ = self
                    .runner
                    .run(
                        "ip",
                        [
                            "-6",
                            "route",
                            "replace",
                            "default",
                            "dev",
                            &self.iface,
                            "table",
                            WG_ROUTE_TABLE,
                        ],
                    )
                    .await;
            }
            Ok::<(), AppError>(())
        }
        .await;
        if let Err(e) = cfg_res {
            stop_proc(Some(ch), pid).await;
            self.rollback().await;
            rm_files(vec![conf]).await;
            return Err(e);
        }
        *self.child.lock().await = Some(ch);
        self.running.store(true, Ordering::Release);
        *self.last_error.lock().await = None;
        self.routing.set_reconcile_active(true);
        let _ = self.routing.set_vpn_active(&self.id, true).await;
        Ok(self.build_status().await)
    }

    async fn stop_inner(&self) -> AppResult<VpnStatus> {
        let _op = self.op_lock.lock().await;
        // Engage kill-switch drop rules before tearing down tunnel routes.
        let _ = self.routing.set_vpn_active(&self.id, false).await;
        stop_proc(self.child.lock().await.take(), self.wg_path("pid")).await;
        for args in [
            &[
                "route",
                "del",
                "default",
                "dev",
                &self.iface,
                "table",
                WG_ROUTE_TABLE,
            ][..],
            &[
                "-6",
                "route",
                "del",
                "default",
                "dev",
                &self.iface,
                "table",
                WG_ROUTE_TABLE,
            ][..],
            &["link", "set", "dev", &self.iface, "down"][..],
        ] {
            let _ = self.runner.run("ip", args).await;
        }
        self.rollback().await;
        rm_files(vec![self.wg_path("conf")]).await;
        self.running.store(false, Ordering::Release);
        Ok(self.build_status().await)
    }
}

impl VpnBackend for WireGuardBackend {
    fn id(&self) -> &str {
        &self.id
    }
    fn kind(&self) -> &str {
        "wireguard"
    }
    fn tunnel_iface(&self) -> &str {
        &self.iface
    }
    fn bypass_pref(&self) -> u16 {
        WG_BYPASS_PREF
    }
    fn bypass_fwmark(&self) -> &str {
        WG_BYPASS_FWMARK
    }
    fn start(&self) -> VpnFuture<'_, VpnStatus> {
        Box::pin(async move {
            let r = self.start_inner().await;
            if let Err(ref e) = r {
                *self.last_error.lock().await = Some(e.to_string());
            }
            r
        })
    }
    fn stop(&self) -> VpnFuture<'_, VpnStatus> {
        Box::pin(async move { self.stop_inner().await })
    }
    fn status(&self) -> VpnFuture<'_, VpnStatus> {
        Box::pin(async move { Ok(self.build_status().await) })
    }
}

async fn spawn_wg(
    kind: &str,
    bin: &Path,
    iface: &str,
    wg_dir: &Path,
    conf: &Path,
    pid: &Path,
    bytes: Vec<u8>,
) -> AppResult<Child> {
    ensure_private_dir(wg_dir.to_path_buf()).await?;
    let (cp, lp) = (conf.to_path_buf(), wg_dir.join(format!("{iface}.log")));
    let log = block_io(move || -> AppResult<fs::File> {
        write_atomic_bytes(&cp, &bytes, 0o600)?;
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let f = opts.open(&lp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&lp, fs::Permissions::from_mode(0o600));
        }
        Ok(f)
    })
    .await??;
    let flag = if kind == "boringtun" {
        "--foreground"
    } else {
        "-f"
    };
    let mut ch = Command::new(bin)
        .arg(flag)
        .arg(iface)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()
        .map_err(|e| AppError::internal(format!("spawn {kind}: {e}")))?;
    if let Some(p) = ch.id() {
        let _ = write_atomic_async(pid.to_path_buf(), format!("{p}\n").into_bytes(), 0o600).await;
    }
    tokio::time::sleep(Duration::from_millis(25)).await;
    if let Ok(Some(st)) = ch.try_wait() {
        return Err(AppError::internal(format!("{kind} exited early: {st}")));
    }
    Ok(ch)
}

async fn stop_proc(ch_opt: Option<Child>, pid_path: PathBuf) {
    stop_child_gracefully(
        ch_opt,
        &pid_path,
        None,
        20,
        Duration::from_millis(25),
        false,
    )
    .await;
}

async fn rm_files(paths: Vec<PathBuf>) {
    let _ = block_io(move || {
        for p in paths {
            let _ = fs::remove_file(p);
        }
    })
    .await;
}
