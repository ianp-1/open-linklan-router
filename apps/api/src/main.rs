mod poller;
mod poller_tier3;

use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ConnectInfo;
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use clap::Parser;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::RwLock;

use linklan_agent::boot_stub_ipc::BootStubCallbackHub;
use linklan_agent::clock::{boottime_secs, now_rfc3339};
use linklan_agent::config::{AgentConfig, CliArgs};
use linklan_agent::config_store::ConfigStore;
use linklan_agent::error::{AppError, AppResult};
use linklan_agent::esim::{EsimConfig, EsimService};
use linklan_agent::events::EventHub;
use linklan_agent::httpd;
use linklan_agent::httpd::auth::{ct_str_eq, extract_bearer};
use linklan_agent::lifecycle::{BoxFuture, ShutdownController, Subsystem, SubsystemRegistry};
use linklan_agent::modem::ModemService;
use linklan_agent::net::NetManager;
use linklan_agent::otel::OtelExporter;
use linklan_agent::plugins::{PluginRegistry, PluginState};
use linklan_agent::redact::{install_panic_hook, LogRing};
use linklan_agent::services::ServicesManager;
use linklan_agent::shim_exec::BinRunner;
use linklan_agent::state::{AppState, AuthTokens};
use linklan_agent::sysfs::SysfsAdapter;
use linklan_agent::telemetry_history::TelemetryHistoryStore;
use linklan_agent::telemetry_log::init_tracing;
use linklan_agent::types::{
    HealthRuntimeState, HealthStatus, PowerChargingUpdateRequest, ScheduleRuleAction,
};
use linklan_agent::updater::OtaUpdater;

struct VpnSubsystem {
    net: Arc<NetManager>,
    logs: LogRing,
}

impl Subsystem for VpnSubsystem {
    fn name(&self) -> &'static str {
        "vpn"
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            for (id, res) in self.net.vpn.stop_all().await {
                if let Err(e) = res {
                    self.logs
                        .push("WARN", "vpn", &format!("stop '{id}' failed: {e}"));
                }
            }
        })
    }

    fn health_snapshot(&self) -> serde_json::Value {
        json!({ "registered_backends": self.net.vpn.list().len() })
    }
}

struct PluginsSubsystem {
    plugins: Arc<PluginRegistry>,
    logs: LogRing,
}

impl Subsystem for PluginsSubsystem {
    fn name(&self) -> &'static str {
        "plugins"
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let ids: Vec<String> = self.plugins.summaries().into_iter().map(|s| s.id).collect();
            for id in ids {
                if let Err(e) = self.plugins.stop(&id).await {
                    self.logs
                        .push("WARN", "plugins", &format!("stop '{id}' failed: {e}"));
                }
            }
        })
    }

    fn health_snapshot(&self) -> serde_json::Value {
        let summaries = self.plugins.summaries();
        let running = summaries
            .iter()
            .filter(|s| s.state == PluginState::Running)
            .count();
        json!({ "total": summaries.len(), "running": running })
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = CliArgs::parse();
    if args.healthcheck {
        let code = run_healthcheck(args.listen.port(), &args.data_dir);
        std::process::exit(code);
    }
    if args.rf_restore_defaults {
        run_rf_restore_defaults(&args.rild_socket);
        std::process::exit(0);
    }

    install_panic_hook(&args.data_dir.join("state"));

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(4)
        .build()?;

    if args.mock {
        return rt.block_on(run_mock_health(args));
    }
    let local = tokio::task::LocalSet::new();
    rt.block_on(local.run_until(async_main(args)))
}

async fn run_mock_health(args: CliArgs) -> Result<(), Box<dyn std::error::Error>> {
    init_tracing(LogRing::new());
    ensure_data_dirs(&args.data_dir)?;
    let empty = AuthTokens {
        lcd_token: String::new(),
        stub_token: String::new(),
    };
    let tokens = httpd::ensure_loopback_tokens(&args.data_dir, &empty)?;
    let start_s = boottime_secs();
    let app = Router::new().route(
        "/api/health",
        get(
            move |ConnectInfo(peer): ConnectInfo<SocketAddr>,
                  headers: HeaderMap|
                  -> std::future::Ready<AppResult<Json<HealthStatus>>> {
                let ok = peer.ip().is_loopback()
                    && extract_bearer(&headers).is_some_and(|b| ct_str_eq(b, &tokens.lcd_token));
                let res = if ok {
                    Ok(Json(HealthStatus {
                        status: HealthRuntimeState::Ok,
                        rss_bytes: 0,
                        fd_count: 0,
                        uptime_s: boottime_secs().saturating_sub(start_s),
                        active_slot: "a".into(),
                        version: env!("CARGO_PKG_VERSION").into(),
                        build_seq: 1,
                        trial_active: false,
                        trial_seconds_remaining: 0,
                        rild_connected: false,
                        last_panic_summary: None,
                        last_rollback_reason: None,
                        timestamp: now_rfc3339(),
                    }))
                } else {
                    Err(AppError::unauthorized("invalid lcd.token"))
                };
                std::future::ready(res)
            },
        ),
    );
    let listener = TcpListener::bind(args.listen).await?;
    if let Ok(local) = listener.local_addr() {
        httpd::persist_agent_port(&args.data_dir, local.port());
    }
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(httpd::shutdown_signal())
    .await?;
    Ok(())
}

async fn async_main(args: CliArgs) -> Result<(), Box<dyn std::error::Error>> {
    ensure_data_dirs(&args.data_dir)?;

    let cfg_path = args.data_dir.join("config.toml");
    let loaded_cfg = AgentConfig::load_or_default(&cfg_path);
    let runner = BinRunner::new(&args.bin_dir);
    let otel = OtelExporter::new(&args, &loaded_cfg, runner.clone());
    let config = Arc::new(RwLock::new(loaded_cfg));
    let config_store = ConfigStore::new(args.data_dir.clone(), Arc::clone(&config));
    let events = Arc::new(EventHub::new());
    let rf_history = Arc::new(TelemetryHistoryStore::new(&args.data_dir));
    let logs = LogRing::new();
    let otel_sink = otel.clone();
    logs.set_sink(Arc::new(move |level, module, msg| {
        otel_sink.record_agent_log(level, module, msg);
    }));
    init_tracing(logs.clone());
    let runner = runner.with_logs(logs.clone());
    let runner = if args.listen.port() != 0 {
        let hub = Arc::new(BootStubCallbackHub::new());
        let reply_url = format!(
            "http://127.0.0.1:{}/_internal/boot-stub/reply",
            args.listen.port()
        );
        runner.with_callback_hub(hub, reply_url)
    } else {
        runner
    };
    logs.push("INFO", "main", "starting linklan-agent");
    let obs = otel.status();
    logs.push(
        "INFO",
        "main",
        &format!(
            "observability enabled={} log_level={:?} metrics_interval_s={}",
            obs.enabled, obs.log_level, obs.metrics_interval_s
        ),
    );
    if let Ok(panic_txt) = fs::read_to_string(args.data_dir.join("state/last_panic.txt")) {
        let trimmed = panic_txt.trim();
        if !trimmed.is_empty() {
            logs.push(
                "ERROR",
                "main",
                &format!("recovered from previous panic: {trimmed}"),
            );
        }
    }

    let sysfs = Arc::new(SysfsAdapter::new(&args.sysfs_root));
    let updater = Arc::new(OtaUpdater::new(
        &args,
        Arc::clone(&config),
        Arc::clone(&events),
    ));
    let modem = Arc::new(ModemService::new(
        args.rild_socket.clone(),
        runner.clone(),
        args.data_dir.clone(),
        logs.clone(),
    ));
    modem
        .rf_auto()
        .set_config(config.read().await.rf_auto.clone());
    if args.sysfs_root != Path::new("/sys") {
        modem
            .set_clmutt_dir(args.sysfs_root.join("proc_thermal"))
            .await;
    }
    let esim = Arc::new(EsimService::new(
        modem.rild_client(),
        runner.clone(),
        EsimConfig {
            data_dir: args.data_dir.clone(),
            ca_der: args.ca_der.clone(),
            smdp_url: args.smdp_url.clone(),
        },
        Arc::clone(&events),
        logs.clone(),
    ));
    let net = Arc::new(NetManager::new(
        &args,
        Arc::clone(&config),
        runner.clone(),
        logs.clone(),
    ));
    modem.rf_auto().attach_prober(net.wan.prober()).await;
    modem.rf_auto().startup_recovery(&modem).await;
    let services = Arc::new(ServicesManager::new(
        &args,
        Arc::clone(&config),
        runner.clone(),
        Arc::clone(&events),
        Arc::clone(&sysfs),
        logs.clone(),
    ));
    services.sms.set_sub_lookup(Arc::new({
        let m = Arc::clone(&modem);
        move || m.active_sub_and_slot()
    }));
    match sysfs.zero_hidden_chassis_leds().await {
        Ok(rep) => logs.push(
            "INFO",
            "power",
            &format!(
                "boot hidden LEDs zeroed={:?} missing={:?} failed={:?}",
                rep.zeroed, rep.missing, rep.failed
            ),
        ),
        Err(e) => logs.push(
            "WARN",
            "power",
            &format!("boot hidden LED zero failed: {e}"),
        ),
    }
    let boot_desk_cfg = config.read().await.power.to_desk_charge_config();
    match sysfs.reconcile_desk_charge_on_boot(&boot_desk_cfg).await {
        Ok(desk) => logs.push(
            "INFO",
            "power",
            &format!(
                "boot desk charge reconciled preset={:?} enable_sc={} sc_tuisoc={} sc_etime={}",
                desk.preset, desk.enable_sc, desk.sc_tuisoc, desk.sc_etime
            ),
        ),
        Err(e) => logs.push(
            "WARN",
            "power",
            &format!("boot desk charge reconcile failed: {e}"),
        ),
    }
    let plugins = Arc::new(PluginRegistry::new(args.data_dir.clone()));
    let shutdown = ShutdownController::new();
    let subsystems = Arc::new(SubsystemRegistry::with_default_timeout());

    let mut poller_handles = Vec::with_capacity(7);
    match plugins.discover().await {
        Ok(discovered) => {
            let autostart_ids: Vec<String> = discovered
                .into_iter()
                .filter(|p| p.autostart)
                .map(|p| p.id)
                .collect();
            if !autostart_ids.is_empty() {
                let plugins_auto = Arc::clone(&plugins);
                let logs_auto = logs.clone();
                let shutdown_auto = shutdown.signal();
                // Pre-existing supervisor::start_unlocked holds std::sync::MutexGuard across await.
                poller_handles.push(tokio::task::spawn_local(async move {
                    for id in autostart_ids {
                        if shutdown_auto.is_triggered() {
                            break;
                        }
                        if let Err(e) = plugins_auto.start(&id).await {
                            logs_auto.push(
                                "WARN",
                                "plugins",
                                &format!("autostart failed for '{id}': {e}"),
                            );
                        }
                    }
                }));
            }
        }
        Err(e) => logs.push("WARN", "plugins", &format!("plugin discovery failed: {e}")),
    }

    esim.startup_sweep().await;
    let esim_warm = Arc::clone(&esim);
    tokio::spawn(async move {
        esim_warm.warm_cache().await;
    });
    poller_handles.push(esim.spawn_notification_worker());
    poller_handles.push(poller::spawn_wan_listener(
        Arc::clone(&events),
        Arc::clone(&esim),
        Arc::clone(&sysfs),
        Arc::clone(&net),
        Arc::clone(&services),
        shutdown.signal(),
    ));
    {
        let net_s = Arc::clone(&net);
        let modem_s = Arc::clone(&modem);
        let sysfs_s = Arc::clone(&sysfs);
        services.scheduler.set_rule_executor(Arc::new(move |rule| {
            let net = Arc::clone(&net_s);
            let modem = Arc::clone(&modem_s);
            let sysfs = Arc::clone(&sysfs_s);
            Box::pin(async move {
                match rule.action {
                    ScheduleRuleAction::ModemReset => {
                        let _ = modem.reset_modem().await;
                    }
                    ScheduleRuleAction::ToggleAp => {
                        let en = rule.enabled_state.unwrap_or(true);
                        let _ = net.softap.set_enabled(en).await;
                    }
                    ScheduleRuleAction::ToggleVpn => {
                        let en = rule.enabled_state.unwrap_or(true);
                        if en {
                            let _ = net.tailscale.up().await;
                        } else {
                            let _ = net.tailscale.down().await;
                            let _ = net.vpn.stop_all().await;
                        }
                    }
                    ScheduleRuleAction::DeskCap => {
                        let en = rule.enabled_state.unwrap_or(true);
                        let _ = sysfs
                            .update_charging(PowerChargingUpdateRequest {
                                enable_sc: Some(en),
                                sc_tuisoc: rule.desk_cap_soc,
                                sc_ibat_limit: None,
                                desk_preset: None,
                            })
                            .await;
                    }
                    ScheduleRuleAction::Reboot => {}
                }
            })
        }));
    }
    net.start_background_tasks().await;
    services.start_background_tasks();

    let logs_shutdown = logs.clone();
    let state = AppState {
        args,
        config: Arc::clone(&config),
        config_store,
        runner,
        events: Arc::clone(&events),
        rf_history: Arc::clone(&rf_history),
        logs: logs.clone(),
        otel: otel.clone(),
        modem: modem.clone(),
        esim: Arc::clone(&esim),
        sysfs: sysfs.clone(),
        net: net.clone(),
        services: services.clone(),
        plugins: Arc::clone(&plugins),
        updater,
        shutdown: shutdown.clone(),
        subsystems: Arc::clone(&subsystems),
        auth_tokens: Arc::new(AuthTokens {
            lcd_token: String::new(),
            stub_token: String::new(),
        }),
    };

    otel.start_background_tasks(modem.clone(), sysfs.clone(), net.clone());
    poller_handles.push(
        state
            .services
            .controls
            .spawn_worker(state.clone(), shutdown.signal()),
    );
    poller_handles.extend(poller::spawn_telemetry_poller(
        poller::TelemetryPollerDeps {
            events,
            rf_history,
            modem,
            esim,
            sysfs,
            net: Arc::clone(&net),
            services,
            logs: logs.clone(),
        },
        shutdown.signal(),
    ));

    // Register in start order so reverse-order shutdown stops pollers, then plugins, then VPN.
    subsystems.register(Arc::new(VpnSubsystem {
        net: Arc::clone(&net),
        logs: logs.clone(),
    }));
    subsystems.register(Arc::new(PluginsSubsystem { plugins, logs }));
    subsystems.register(Arc::new(poller::PollersSubsystem::new(net, poller_handles)));

    let serve_res = httpd::serve_http(state).await;
    shutdown.trigger();
    let report = subsystems.shutdown_all().await;
    logs_shutdown.push(
        "INFO",
        "main",
        &format!(
            "shutdown complete stopped={:?} timed_out={:?}",
            report.stopped, report.timed_out
        ),
    );
    serve_res?;
    Ok(())
}

fn ensure_data_dirs(data_dir: &Path) -> std::io::Result<()> {
    for sub in [
        "state",
        "slots/a",
        "slots/b",
        "tailscale",
        "certs",
        "ipc",
        "plugins",
        "vpn",
    ] {
        fs::create_dir_all(data_dir.join(sub))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(data_dir, fs::Permissions::from_mode(0o755));
        for sub in ["state", "tailscale", "certs", "plugins", "vpn"] {
            let _ = fs::set_permissions(data_dir.join(sub), fs::Permissions::from_mode(0o700));
        }
        let _ = linklan_agent::config::ensure_group_system_perms(&data_dir.join("ipc"), 0o770);
    }
    Ok(())
}

fn run_healthcheck(port: u16, data_dir: &Path) -> i32 {
    let token = fs::read_to_string(data_dir.join("lcd.token"))
        .or_else(|_| fs::read_to_string(data_dir.join("stub.token")))
        .unwrap_or_default();
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(2)) else {
        return 1;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
        token.trim()
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return 1;
    }
    let mut buf = [0u8; 256];
    let Ok(n) = stream.read(&mut buf) else {
        return 1;
    };
    let head = String::from_utf8_lossy(&buf[..n]);
    if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200") {
        0
    } else {
        1
    }
}

#[cfg(unix)]
fn run_rf_restore_defaults(rild_socket: &Path) {
    use std::os::unix::net::UnixStream;
    let Ok(mut stream) = UnixStream::connect(rild_socket) else {
        return;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let mut buf = [0u8; 512];
    for cmd in ["AT+EMMCHLCK=0", "AT+EGMC=1,\"endc_deactivation\",0,0"] {
        if let Ok(frame) = linklan_agent::modem::rild::encode_rild_frame(cmd) {
            if stream.write_all(&frame).is_ok() {
                let _ = stream.flush();
                let _ = stream.read(&mut buf);
            }
        }
    }
}

#[cfg(not(unix))]
fn run_rf_restore_defaults(_rild_socket: &Path) {}
