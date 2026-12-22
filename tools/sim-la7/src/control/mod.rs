pub mod routes;
pub mod state;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::Notify;

use self::routes::build_router;
use self::state::{seed_serve_defaults, ControlState};
use crate::euicc::{EuiccConfig, VirtualEuicc};
use crate::fixtures::Fixtures;
use crate::ota::{MockOtaServer, OtaBehavior, OtaConfig};
use crate::rild::{FakeRild, RildState};
use crate::shims::{
    acquire_lock, install_shims_with_paths, write_dnsmasq_leases_atomic, write_softap_xml_atomic,
    ShimLedger,
};
use crate::smdp::{MockSmdp, SmdpConfig};
use crate::sysfs::FakeSysfs;
use crate::Result;

pub const DEFAULT_AGENT_URL: &str = "http://127.0.0.1:9090";

#[derive(Debug, Clone, clap::Args)]
pub struct ServeConfig {
    #[arg(
        long,
        default_value = "/tmp/sim-la7/rild-atci.sock",
        env = "SIM_LA7_RILD_SOCKET"
    )]
    pub rild_socket: PathBuf,
    #[arg(long, default_value = "/tmp/sim-la7/sysfs", env = "SIM_LA7_SYSFS_ROOT")]
    pub sysfs_root: PathBuf,
    #[arg(long, default_value = "/tmp/sim-la7/bin", env = "SIM_LA7_BIN_DIR")]
    pub bin_dir: PathBuf,
    #[arg(
        long,
        default_value = "/tmp/sim-la7/shims-state.json",
        env = "SIM_LA7_STATE_FILE"
    )]
    pub state_file: PathBuf,
    #[arg(
        long,
        default_value = "/tmp/sim-la7/dnsmasq.leases",
        env = "SIM_LA7_DNSMASQ_LEASES"
    )]
    pub dnsmasq_leases: PathBuf,
    #[arg(
        long,
        default_value = "/tmp/sim-la7/WifiConfigStoreSoftAp.xml",
        env = "SIM_LA7_SOFTAP_XML"
    )]
    pub softap_xml: PathBuf,
    #[arg(
        long,
        default_value = "/tmp/sim-la7/hostapd-ctrl",
        env = "SIM_LA7_HOSTAPD_CTRL_DIR"
    )]
    pub hostapd_ctrl_dir: PathBuf,
    #[arg(long, default_value = "127.0.0.1:8443", env = "SIM_LA7_SMDP_LISTEN")]
    pub smdp_listen: SocketAddr,
    #[arg(long)]
    pub ca_der_out: Option<PathBuf>,
    #[arg(long, default_value = "127.0.0.1:8088", env = "SIM_LA7_OTA_LISTEN")]
    pub ota_listen: SocketAddr,
    #[arg(long, value_enum, default_value_t = OtaBehavior::Valid)]
    pub ota_behavior: OtaBehavior,
    #[arg(long)]
    pub pubkey_out: Option<PathBuf>,
    #[arg(long, default_value = "127.0.0.1:9191", env = "SIM_LA7_CONTROL_LISTEN")]
    pub control_listen: SocketAddr,
    #[arg(long, env = "SIM_LA7_AGENT_URL")]
    pub agent_url: Option<String>,
    #[arg(long, env = "SIM_LA7_DATA_DIR")]
    pub data_dir: Option<PathBuf>,
    #[arg(long, default_value_t = 1, env = "SIM_LA7_SIM_SLOT")]
    pub sim_slot: u8,
    #[arg(long, default_value_t = 1000, env = "SIM_LA7_TICK_MS")]
    pub tick_ms: u64,
}

pub async fn run_serve_cli(cfg: ServeConfig, fixtures: Fixtures) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let (rild_sock, sysfs_root, bin_dir) = (
        cfg.rild_socket.clone(),
        cfg.sysfs_root.clone(),
        cfg.bin_dir.clone(),
    );
    let running = start_serve(cfg, fixtures, &exe).await?;
    tracing::info!(
        "sim-la7 serve active: control=http://{}, smdp={}, ota={}, rild={}, sysfs={}, bin={}",
        running.control_addr,
        running.smdp_url,
        running.ota_url,
        rild_sock.display(),
        sysfs_root.display(),
        bin_dir.display()
    );
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
    running.shutdown();
    running.wait().await;
    Ok(())
}

pub struct RunningServe {
    pub control_addr: SocketAddr,
    pub smdp_url: String,
    pub ota_url: String,
    pub control_state: ControlState,
    shutdown: Arc<Notify>,
    join_handles: Vec<tokio::task::JoinHandle<()>>,
}

impl RunningServe {
    pub fn shutdown(&self) {
        self.shutdown.notify_waiters();
    }

    pub async fn wait(self) {
        for h in self.join_handles {
            let _ = h.await;
        }
    }
}

pub async fn start_serve(
    cfg: ServeConfig,
    fixtures: Fixtures,
    sim_exe: &std::path::Path,
) -> Result<RunningServe> {
    let sysfs_lock = Arc::new(Mutex::new(()));
    {
        let _g = sysfs_lock.lock().expect("sysfs lock");
        FakeSysfs::populate(&cfg.sysfs_root, &fixtures)?;
    }
    std::fs::create_dir_all(&cfg.hostapd_ctrl_dir)?;
    install_shims_with_paths(
        &cfg.bin_dir,
        &cfg.state_file,
        sim_exe,
        &fixtures,
        true,
        Some(&cfg.softap_xml),
        Some(&cfg.sysfs_root),
    )?;

    let seeded_ledger = {
        let _guard = acquire_lock(&cfg.state_file)?;
        let mut ledger = ShimLedger::load(&cfg.state_file)?;
        seed_serve_defaults(&mut ledger, cfg.sim_slot);
        ledger.save_atomic(&cfg.state_file)?;
        write_softap_xml_atomic(&cfg.softap_xml, &ledger.current.softap)?;
        write_dnsmasq_leases_atomic(&cfg.dnsmasq_leases, &ledger.current.softap_clients)?;
        ledger
    };

    let euicc = VirtualEuicc::new(EuiccConfig::default());
    let shared_euicc = Arc::clone(&euicc.state);
    let mut rild_state_val = RildState::new(fixtures.clone(), euicc);
    rild_state_val.attach_shim_state(cfg.state_file.clone());
    rild_state_val.set_sim_slot(cfg.sim_slot)?;
    let rild_state = Arc::new(Mutex::new(rild_state_val));

    let rild = FakeRild::bind(&cfg.rild_socket, Arc::clone(&rild_state))?;
    let ota = MockOtaServer::bind(
        cfg.ota_listen,
        OtaConfig {
            behavior: cfg.ota_behavior,
            ..OtaConfig::default()
        },
    )
    .await?;
    if let Some(ref pub_out) = cfg.pubkey_out {
        if let Some(p) = pub_out.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(pub_out, ota.pubkey_hex())?;
    }

    let smdp = MockSmdp::bind(
        cfg.smdp_listen,
        SmdpConfig {
            test_ca: true,
            ..SmdpConfig::default()
        },
        shared_euicc,
    )
    .await?;
    if let Some(ref ca_out) = cfg.ca_der_out {
        if let Some(p) = ca_out.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(ca_out, &smdp.ca_cert_der)?;
    }

    let ctrl_listener = TcpListener::bind(cfg.control_listen).await?;
    let control_addr = ctrl_listener.local_addr()?;
    let smdp_url = smdp.base_url();
    let ota_url = ota.base_url().to_string();

    let control_state = {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        ControlState {
            rild: Arc::clone(&rild_state),
            shims: Arc::new(Mutex::new(seeded_ledger)),
            sysfs_lock: Arc::clone(&sysfs_lock),
            ota: ota.state.clone(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            fixtures,
            sysfs_root: cfg.sysfs_root.clone(),
            state_file: cfg.state_file.clone(),
            dnsmasq_leases: cfg.dnsmasq_leases.clone(),
            softap_xml: cfg.softap_xml.clone(),
            default_agent_url: cfg.agent_url.clone(),
            default_data_dir: cfg.data_dir.clone(),
            initial_sim_slot: cfg.sim_slot,
        }
    };

    let shutdown = Arc::new(Notify::new());
    let rild_sd = rild.shutdown_handle();
    let ota_sd = ota.shutdown_handle();
    let smdp_sd = smdp.shutdown_handle();
    let ctrl_sd = Arc::clone(&shutdown);
    let ticker_sd = Arc::clone(&shutdown);

    let sd_fanout = Arc::clone(&shutdown);
    tokio::spawn(async move {
        sd_fanout.notified().await;
        rild_sd.notify_waiters();
        ota_sd.notify_waiters();
        smdp_sd.notify_waiters();
    });

    let sysfs_root = cfg.sysfs_root.clone();
    let tick_ms = cfg.tick_ms.max(50);
    let ticker_rild = Arc::clone(&rild_state);
    let ticker_sysfs_lock = Arc::clone(&sysfs_lock);
    let router = build_router(control_state.clone());

    let h_rild = tokio::spawn(async move {
        let _ = rild.run().await;
    });
    let h_ota = tokio::spawn(async move {
        let _ = ota.run().await;
    });
    let h_smdp = tokio::spawn(async move {
        let _ = smdp.run().await;
    });
    let h_tick = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = ticker_sd.notified() => break,
                _ = tokio::time::sleep(Duration::from_millis(tick_ms)) => {
                    let cellular_active = ticker_rild
                        .lock()
                        .map(|r| r.cfun == 1 && r.signal.connected)
                        .unwrap_or(true);
                    if let Ok(_g) = ticker_sysfs_lock.lock() {
                        let _ = FakeSysfs::tick_once_with_cellular(&sysfs_root, 16_384, cellular_active);
                    }
                }
            }
        }
    });
    let h_ctrl = tokio::spawn(async move {
        let _ = axum::serve(ctrl_listener, router)
            .with_graceful_shutdown(async move {
                ctrl_sd.notified().await;
            })
            .await;
    });

    Ok(RunningServe {
        control_addr,
        smdp_url,
        ota_url,
        control_state,
        shutdown,
        join_handles: vec![h_rild, h_ota, h_smdp, h_tick, h_ctrl],
    })
}
