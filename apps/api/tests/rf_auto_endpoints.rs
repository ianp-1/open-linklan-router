#![cfg(unix)]

use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};

use clap::Parser;
use reqwest::header::{COOKIE, SET_COOKIE};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::RwLock;

use linklan_agent::clock::now_unix_secs;
use linklan_agent::config::{AgentConfig, CliArgs};
use linklan_agent::config_store::ConfigStore;
use linklan_agent::esim::{EsimConfig, EsimService};
use linklan_agent::events::EventHub;
use linklan_agent::httpd::{build_router, HttpContext};
use linklan_agent::lifecycle::{ShutdownController, SubsystemRegistry};
use linklan_agent::modem::rf_auto::rf_map::{hash_tower_key, RfMapData, RfMapEntry};
use linklan_agent::modem::ModemService;
use linklan_agent::net::wan::policy::ProbeOutcomeKind;
use linklan_agent::net::wan::probe::{BoxFuture, WanProber};
use linklan_agent::net::NetManager;
use linklan_agent::otel::OtelExporter;
use linklan_agent::plugins::PluginRegistry;
use linklan_agent::redact::LogRing;
use linklan_agent::services::ServicesManager;
use linklan_agent::shim_exec::BinRunner;
use linklan_agent::state::{AppState, AuthTokens};
use linklan_agent::sysfs::SysfsAdapter;
use linklan_agent::telemetry_history::TelemetryHistoryStore;
use linklan_agent::types::{NrMode, RfPreset, WanSource};
use linklan_agent::updater::OtaUpdater;

async fn spawn_rf_rild(sock: &Path, log: Arc<Mutex<Vec<String>>>) -> tokio::task::JoinHandle<()> {
    let listener = UnixListener::bind(sock).unwrap();
    tokio::spawn(async move {
        let mut e5gopt = 7u8;
        let mut ecasw = 1u8;
        let mut endc_deact = 0u8;
        let mut emmchlck = "0".to_string();
        let mut epbseh = [
            "\"00000002\"".to_string(),
            "\"00000091\"".to_string(),
            "\"880800D5000007A0\"".to_string(),
            "\"080800D5000001A000003000\"".to_string(),
            "\"080000D50000008000003000\"".to_string(),
        ];

        while let Ok((mut stream, _)) = listener.accept().await {
            loop {
                let mut len_buf = [0u8; 4];
                if stream.read_exact(&mut len_buf).await.is_err() {
                    break;
                }
                let len = u32::from_be_bytes(len_buf) as usize;
                let mut body = vec![0u8; len];
                if stream.read_exact(&mut body).await.is_err() {
                    break;
                }
                let cmd = String::from_utf8_lossy(&body).trim().to_string();
                log.lock().unwrap().push(cmd.clone());
                let upper = cmd.to_ascii_uppercase();

                let resp = if upper == "AT+ECSQ" {
                    "\r\n+ECSQ: 19,55,-302,1,1,-42,-344,4096,23,7\r\n+ECSQ: 58,57,-341,1,1,-57,-398,32768,13,78,32767,32767,32767\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+EGREG?" {
                    "\r\n+EGREG: 3,1,\"0001\",\"00000101\",16384,0,0,0,0,0\r\n\r\nOK\r\n"
                        .to_string()
                } else if upper == "AT+C5GREG?" {
                    "\r\n+C5GREG: 0\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+ECELL" {
                    "\r\n+ECELL: 3,4,\"00000101\",\"0001\",001,01,101,15,54,-344,-42,4,23,,0,3125,4,-1,-1,-1,-1,102,0,55,-336,-40,0,28,,0,1500,4,-1,-1,-1,-1,103,0,50,-368,-54,0,8,,0,300\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+ECAINFO?" {
                    "\r\n+ECAINFO: 0,100,200,0,0,0\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+ECASW?" {
                    format!("\r\n+ECASW: {ecasw}\r\n\r\nOK\r\n")
                } else if let Some(v) = upper.strip_prefix("AT+ECASW=") {
                    ecasw = v.trim().parse().unwrap_or(1);
                    "\r\nOK\r\n".to_string()
                } else if upper == "AT+ELCE?" {
                    "\r\n+ELCE: 0\r\n\r\nOK\r\n".to_string()
                } else if upper.starts_with("AT+EGMC=0") {
                    format!("\r\n+EGMC: \"endc_deactivation\",{endc_deact},0\r\n\r\nOK\r\n")
                } else if upper.starts_with("AT+EGMC=1") {
                    if let Some(v) = cmd
                        .split(',')
                        .nth(2)
                        .and_then(|s| s.trim().parse::<u8>().ok())
                    {
                        endc_deact = v;
                    }
                    "\r\nOK\r\n".to_string()
                } else if upper == "AT+E5GOPT?" {
                    format!("\r\n+E5GOPT: {e5gopt}\r\n\r\nOK\r\n")
                } else if let Some(v) = upper.strip_prefix("AT+E5GOPT=") {
                    e5gopt = v.trim().parse().unwrap_or(7);
                    "\r\nOK\r\n".to_string()
                } else if upper == "AT+EPBSEH=?" {
                    "\r\n+EPBSEH: \"00000002\",\"00000091\",\"880800D5000007A0\",\"080800D5000001A000003000\"\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+EPBSEH?" {
                    format!("\r\n+EPBSEH: {}\r\n\r\nOK\r\n", epbseh.join(","))
                } else if let Some(rest) = cmd.get(10..).filter(|_| upper.starts_with("AT+EPBSEH="))
                {
                    for (i, p) in rest.split(',').map(str::trim).enumerate().take(4) {
                        epbseh[i] = p.to_string();
                    }
                    "\r\nOK\r\n".to_string()
                } else if upper == "AT+EMMCHLCK?" {
                    format!("\r\n+EMMCHLCK: {emmchlck}\r\n\r\nOK\r\n")
                } else if let Some(v) = upper.strip_prefix("AT+EMMCHLCK=") {
                    emmchlck = v.trim().to_string();
                    "\r\nOK\r\n".to_string()
                } else if upper == "AT+CFUN?" {
                    "\r\n+CFUN: 1\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+COPS?" {
                    "\r\n+COPS: 0,2,\"00101\",13\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+CGCONTRDP" {
                    "\r\n+CGCONTRDP: 0,0,\"internet\",\"203.0.113.10\",\"\",\"198.51.100.1\",\"\"\r\n\r\nOK\r\n".to_string()
                } else {
                    "\r\nOK\r\n".to_string()
                };

                if stream.write_all(resp.as_bytes()).await.is_err() {
                    break;
                }
                let _ = stream.flush().await;
            }
        }
    })
}

fn build_state(dir: &Path, sock: &Path) -> AppState {
    fs::create_dir_all(dir.join("state")).unwrap();
    fs::create_dir_all(dir.join("bin")).unwrap();
    let sysfs_root = dir.join("sys");
    let clmutt = sysfs_root.join("proc_thermal");
    fs::create_dir_all(&clmutt).unwrap();
    fs::write(clmutt.join("clmutt_cooler_lv"), "1,2\n").unwrap();
    fs::write(clmutt.join("clmutt_scg_off"), "0\n").unwrap();
    fs::write(clmutt.join("clmutt_ca_ctrl"), "1\n").unwrap();
    fs::write(clmutt.join("clmutt_tx_pwr"), "2,4\n").unwrap();
    fs::write(clmutt.join("clmutt_pa_ctrl"), "0\n").unwrap();

    let args = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        dir.to_str().unwrap(),
        "--bin-dir",
        dir.join("bin").to_str().unwrap(),
        "--rild-socket",
        sock.to_str().unwrap(),
        "--sysfs-root",
        sysfs_root.to_str().unwrap(),
        "--doh-listen",
        "127.0.0.1:0",
    ]);
    let default_cfg = AgentConfig::default();
    let runner = BinRunner::new(&args.bin_dir);
    let otel = OtelExporter::new(&args, &default_cfg, runner.clone());
    let config = Arc::new(RwLock::new(default_cfg));
    let events = Arc::new(EventHub::new());
    let logs = LogRing::new();
    let modem = Arc::new(ModemService::new(
        args.rild_socket.clone(),
        runner.clone(),
        args.data_dir.clone(),
        logs.clone(),
    ));
    let esim = Arc::new(EsimService::new(
        modem.rild_client(),
        runner.clone(),
        EsimConfig {
            data_dir: args.data_dir.clone(),
            ca_der: None,
            smdp_url: None,
        },
        Arc::clone(&events),
        logs.clone(),
    ));
    let sysfs = Arc::new(SysfsAdapter::new(&args.sysfs_root));
    let net = Arc::new(NetManager::new(
        &args,
        Arc::clone(&config),
        runner.clone(),
        logs.clone(),
    ));
    let services = Arc::new(ServicesManager::new(
        &args,
        Arc::clone(&config),
        runner.clone(),
        Arc::clone(&events),
        Arc::clone(&sysfs),
        logs.clone(),
    ));
    let updater = Arc::new(OtaUpdater::new(
        &args,
        Arc::clone(&config),
        Arc::clone(&events),
    ));
    let config_store = ConfigStore::new(args.data_dir.clone(), Arc::clone(&config));
    let rf_history = Arc::new(TelemetryHistoryStore::new(&args.data_dir));
    let plugins = Arc::new(PluginRegistry::new(args.data_dir.clone()));

    AppState {
        args,
        config,
        config_store,
        runner,
        events,
        rf_history,
        logs,
        otel,
        modem,
        esim,
        sysfs,
        net,
        services,
        plugins,
        updater,
        shutdown: ShutdownController::new(),
        subsystems: Arc::new(SubsystemRegistry::with_default_timeout()),
        auth_tokens: Arc::new(AuthTokens {
            lcd_token: "lcd_test_tok_rf".into(),
            stub_token: "stub_test_tok_rf".into(),
        }),
    }
}

#[tokio::test]
async fn rf_endpoints_esim_mutual_exclusion_and_startup_rollback_work_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let sock = tmp.path().join("rild.sock");
    let at_log = Arc::new(Mutex::new(Vec::new()));
    let rild_srv = spawn_rf_rild(&sock, Arc::clone(&at_log)).await;

    // Seed an expired pending rollback file to verify startup recovery restores previous RF.
    fs::create_dir_all(tmp.path().join("state")).unwrap();
    fs::write(
        tmp.path().join("state/rf_rollback.json"),
        r#"{
  "armed_at_unix_s": 1000,
  "armed_at_boot_s": 1,
  "deadline_s": 90,
  "reason": "manual_set_cell_lock",
  "prev_epbseh": ["00000002","00000091","880800D5000007A0","080800D5000001A000003000"],
  "prev_e5gopt": 7,
  "prev_cell_lock_locked": true
}"#,
    )
    .unwrap();

    let app = build_state(tmp.path(), &sock);
    app.modem
        .set_clmutt_dir(tmp.path().join("sys/proc_thermal"))
        .await;
    app.modem.rf_auto().startup_recovery(&app.modem).await;
    assert!(
        !tmp.path().join("state/rf_rollback.json").exists(),
        "startup recovery must disarm expired rollback file after restoring RF"
    );
    {
        let cmds = at_log.lock().unwrap();
        assert!(cmds.iter().any(|c| c == "AT+EMMCHLCK=0"));
        assert!(cmds.iter().any(|c| c.starts_with("AT+EPBSEH=")));
        assert!(cmds.iter().any(|c| c == "AT+E5GOPT=7"));
    }

    // Seed live RF telemetry via poll_fast + poll_slow.
    app.modem.poll_fast().await;
    app.modem.poll_slow().await;

    let modem_handle = Arc::clone(&app.modem);
    let ctx = HttpContext::new(app).unwrap();
    let router = build_router(ctx);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let http_srv = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let setup = client
        .post(format!("{base}/api/auth/setup"))
        .json(&serde_json::json!({ "password": "rf-test-password-01" }))
        .send()
        .await
        .unwrap();
    let cookie = setup
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|raw| raw.split(';').next())
        .find(|kv| kv.trim_start().starts_with("linklan_session="))
        .unwrap()
        .to_string();

    // 1. GET /api/modem/rf-diagnostics
    let diag: Value = client
        .get(format!("{base}/api/modem/rf-diagnostics"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(diag["network_mode"], "5G NSA");
    assert_eq!(diag["ca_bandwidth_mhz"], 30.0);
    assert_eq!(diag["ca_active"], true);
    assert_eq!(diag["lte_anchor"]["band"], "B7");
    assert_eq!(diag["nr_leg"]["band"], "n78");
    assert_eq!(diag["cells"].as_array().unwrap().len(), 3);
    assert_eq!(diag["thermal_throttle"]["tx_backoff_lte_db"], 2);
    assert_eq!(diag["thermal_throttle"]["tx_backoff_nr_db"], 4);
    assert_eq!(diag["thermal_throttle"]["ca_throttled"], true);
    assert!(diag["rf_score"].as_u64().unwrap() > 0);
    // Strict PII guarantee: no raw cell_id/tac/plmn keys in diagnostics JSON.
    let diag_str = serde_json::to_string(&diag).unwrap();
    assert!(!diag_str.contains("00000101"));
    assert!(!diag_str.contains("00101"));

    // 2. GET / PUT /api/modem/rf-auto
    let put_auto_res = client
        .put(format!("{base}/api/modem/rf-auto"))
        .header(COOKIE, &cookie)
        .header("Origin", &base)
        .json(&serde_json::json!({
            "enabled": true,
            "mode": "auto",
            "auto_band_sweep": true,
            "auto_self_heal": true,
            "auto_ca_verify": true,
            "rf_map_enabled": true,
            "dead_man_rollback_s": 75,
            "idle_threshold_kbps": 150
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(put_auto_res.status().as_u16(), 200);
    let updated_auto: Value = put_auto_res.json().await.unwrap();
    assert_eq!(updated_auto["config"]["dead_man_rollback_s"], 75);
    assert_eq!(updated_auto["config"]["idle_threshold_kbps"], 150);

    // 3. POST /api/modem/rf-auto/preset (cool_lte)
    let preset_res = client
        .post(format!("{base}/api/modem/rf-auto/preset"))
        .header(COOKIE, &cookie)
        .header("Origin", &base)
        .json(&serde_json::json!({ "preset": "cool_lte" }))
        .send()
        .await
        .unwrap();
    assert_eq!(preset_res.status().as_u16(), 200);
    let preset_resp: Value = preset_res.json().await.unwrap();
    assert_eq!(preset_resp["status"]["active_preset"], "cool_lte");
    assert_eq!(preset_resp["status"]["rollback_armed"], true);

    // 4. POST /api/modem/rf-auto/sweep
    let sweep_res = client
        .post(format!("{base}/api/modem/rf-auto/sweep"))
        .header(COOKIE, &cookie)
        .header("Origin", &base)
        .send()
        .await
        .unwrap();
    assert_eq!(sweep_res.status().as_u16(), 200);
    let sweep_resp: Value = sweep_res.json().await.unwrap();
    assert_eq!(sweep_resp["ok"], true);

    // 5. DELETE /api/modem/rf-auto/map
    let map_res = client
        .delete(format!("{base}/api/modem/rf-auto/map"))
        .header(COOKIE, &cookie)
        .header("Origin", &base)
        .send()
        .await
        .unwrap();
    assert_eq!(map_res.status().as_u16(), 200);
    let map_resp: Value = map_res.json().await.unwrap();
    assert_eq!(map_resp["status"]["rf_map_entries"], 0);

    // 6. POST /api/modem/signal-finder (valid + >120s rejected)
    let sf_bad = client
        .post(format!("{base}/api/modem/signal-finder"))
        .header(COOKIE, &cookie)
        .header("Origin", &base)
        .json(&serde_json::json!({ "enabled": true, "duration_s": 300 }))
        .send()
        .await
        .unwrap();
    assert_eq!(sf_bad.status().as_u16(), 400);

    let sf_res = client
        .post(format!("{base}/api/modem/signal-finder"))
        .header(COOKIE, &cookie)
        .header("Origin", &base)
        .json(&serde_json::json!({ "enabled": true, "duration_s": 45 }))
        .send()
        .await
        .unwrap();
    assert_eq!(sf_res.status().as_u16(), 200);
    let sf_ok: Value = sf_res.json().await.unwrap();
    assert_eq!(sf_ok["active"], true);
    assert_eq!(sf_ok["cadence_hz"], 2);
    assert_eq!(sf_ok["expires_s"], 45);

    // 7. EsimMutualExclusion: while eSIM lock held, preset/sweep/bands MUST return 409 Conflict!
    let esim_guard = modem_handle
        .rild_client()
        .acquire_esim_lock()
        .await
        .unwrap();
    let blocked_preset = client
        .post(format!("{base}/api/modem/rf-auto/preset"))
        .header(COOKIE, &cookie)
        .header("Origin", &base)
        .json(&serde_json::json!({ "preset": "5g_midband" }))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_preset.status().as_u16(), 409);

    let blocked_sweep = client
        .post(format!("{base}/api/modem/rf-auto/sweep"))
        .header(COOKIE, &cookie)
        .header("Origin", &base)
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_sweep.status().as_u16(), 409);

    let blocked_bands = client
        .put(format!("{base}/api/modem/bands"))
        .header(COOKIE, &cookie)
        .header("Origin", &base)
        .json(&serde_json::json!({ "lte_bands": [7], "nr_bands": [78] }))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_bands.status().as_u16(), 409);
    drop(esim_guard);

    http_srv.abort();
    rild_srv.abort();
}

#[tokio::test]
async fn mobility_revert_deferred_behind_esim_persists_full_auto_rollback_and_blocks_disarm() {
    let tmp = tempfile::tempdir().unwrap();
    let sock = tmp.path().join("rild-mob.sock");
    let at_log = Arc::new(Mutex::new(Vec::new()));
    let rild_srv = spawn_rf_rild(&sock, Arc::clone(&at_log)).await;

    let app = build_state(tmp.path(), &sock);
    let modem = Arc::clone(&app.modem);
    modem.poll_fast().await;

    // Hold EsimLockGuard while simulating 2 tower transitions within 5 minutes.
    let esim_guard = modem.rild_client().acquire_esim_lock().await.unwrap();
    modem.rf_auto().tick(&modem, 0.0, 0.0, None, None).await;

    // Simulate tower change 1 -> 2 -> 3 by overriding serving_pci in snapshot via fake ECELL transitions.
    // Use internal snapshot update via poll_fast on distinct fake cells isn't needed; directly drive
    // two more distinct cells via RILD? Even cleaner: test the RfAutoEngine directly via public API:
    drop(esim_guard);

    // Re-test with an explicit dynamic ECELL server that returns PCI 101 -> 202 -> 303 on successive polls!
    rild_srv.abort();
    let sock2 = tmp.path().join("rild-mob2.sock");
    let listener = UnixListener::bind(&sock2).unwrap();
    let pci_counter = Arc::new(std::sync::atomic::AtomicU32::new(101));
    let pci_srv = Arc::clone(&pci_counter);
    let dyn_log = Arc::new(Mutex::new(Vec::new()));
    let dyn_log_srv = Arc::clone(&dyn_log);
    let dyn_srv = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            loop {
                let mut len_buf = [0u8; 4];
                if stream.read_exact(&mut len_buf).await.is_err() {
                    break;
                }
                let len = u32::from_be_bytes(len_buf) as usize;
                let mut body = vec![0u8; len];
                if stream.read_exact(&mut body).await.is_err() {
                    break;
                }
                let cmd = String::from_utf8_lossy(&body).trim().to_string();
                dyn_log_srv.lock().unwrap().push(cmd.clone());
                let upper = cmd.to_ascii_uppercase();
                let resp = if upper == "AT+ECELL" {
                    let pci = pci_srv.load(std::sync::atomic::Ordering::Acquire);
                    format!("\r\n+ECELL: 1,4,\"0000{pci:04X}\",\"{pci:04X}\",001,01,{pci},15,54,-344,-42,4,23,,0,3125\r\n\r\nOK\r\n")
                } else if upper == "AT+ECSQ" {
                    "\r\n+ECSQ: 19,55,-302,1,1,-42,-344,4096,23,7\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+EGREG?" {
                    "\r\n+EGREG: 3,1,\"0001\",\"00000101\",8192,0,0,0,0,0\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+EPBSEH=?" {
                    "\r\n+EPBSEH: \"00000002\",\"00000091\",\"880800D5000007A0\",\"080800D5000001A000003000\"\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+EPBSEH?" {
                    "\r\n+EPBSEH: \"00000002\",\"00000091\",\"0000004000000000\",\"080800D5000001A000003000\",\"080000D50000008000003000\"\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+E5GOPT?" {
                    "\r\n+E5GOPT: 7\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+EMMCHLCK?" {
                    "\r\n+EMMCHLCK: 0\r\n\r\nOK\r\n".to_string()
                } else {
                    "\r\nOK\r\n".to_string()
                };
                if stream.write_all(resp.as_bytes()).await.is_err() {
                    break;
                }
                let _ = stream.flush().await;
            }
        }
    });

    let dir2 = tempfile::tempdir().unwrap();
    let app2 = build_state(dir2.path(), &sock2);
    let m2 = Arc::clone(&app2.modem);

    // Seed tower 1, tower 2, tower 3 while holding eSIM lock on transition 3!
    m2.poll_fast().await;
    m2.rf_auto().tick(&m2, 0.0, 0.0, None, None).await;

    pci_counter.store(202, std::sync::atomic::Ordering::Release);
    m2.poll_fast().await;
    m2.rf_auto().tick(&m2, 0.0, 0.0, None, None).await;

    pci_counter.store(303, std::sync::atomic::Ordering::Release);
    m2.poll_fast().await;

    let esim_guard = m2.rild_client().acquire_esim_lock().await.unwrap();
    m2.rf_auto().tick(&m2, 0.0, 0.0, None, None).await;

    // Rollback MUST be persisted on disk with mobility_full_auto_revert while deferred behind eSIM!
    let rb_path = dir2.path().join("state/rf_rollback.json");
    assert!(
        rb_path.exists(),
        "rf_rollback.json must persist when mobility revert is deferred"
    );
    let rb_raw = fs::read_to_string(&rb_path).unwrap();
    assert!(rb_raw.contains("mobility_full_auto_revert"));

    // Confirm/disarm MUST be blocked while mobility_revert_pending is true!
    m2.rf_auto().disarm_rollback("verified_healthy");
    assert!(
        rb_path.exists(),
        "disarm_rollback must NOT clear rf_rollback.json while mobility_revert_pending is true"
    );

    // Drop eSIM lock -> next tick executes full-auto revert and disarms cleanly.
    drop(esim_guard);
    m2.rf_auto().tick(&m2, 0.0, 0.0, None, None).await;
    assert!(
        !rb_path.exists(),
        "rf_rollback.json must disarm after full-auto revert completes"
    );
    assert!(dyn_log.lock().unwrap().iter().any(|c| {
        c == "AT+EPBSEH=\"00000002\",\"00000091\",\"880800D5000007A0\",\"080800D5000001A000003000\""
    }));

    dyn_srv.abort();
}

struct MockSweepProber {
    e5gopt: Arc<std::sync::atomic::AtomicU8>,
    probes: Arc<std::sync::atomic::AtomicUsize>,
    sa_fast_rtt: bool,
}

impl WanProber for MockSweepProber {
    fn probe<'a>(&'a self, _source: WanSource, _iface: &'a str) -> BoxFuture<'a, ProbeOutcomeKind> {
        let mode = self.e5gopt.load(std::sync::atomic::Ordering::Acquire);
        self.probes
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let rtt = if self.sa_fast_rtt && mode == 3 {
            28
        } else {
            210
        };
        Box::pin(async move { ProbeOutcomeKind::Reachable { rtt_ms: rtt } })
    }
}

async fn spawn_dynamic_sweep_rild(
    sock: &Path,
    log: Arc<Mutex<Vec<String>>>,
    e5gopt_state: Arc<std::sync::atomic::AtomicU8>,
    sa_wins: bool,
) -> tokio::task::JoinHandle<()> {
    let listener = UnixListener::bind(sock).unwrap();
    tokio::spawn(async move {
        let mut epbseh = [
            "\"00000002\"".to_string(),
            "\"00000091\"".to_string(),
            "\"880800D5000007A0\"".to_string(),
            "\"080800D5000001A000003000\"".to_string(),
            "\"080000D50000008000003000\"".to_string(),
        ];
        let mut recamp_pending = false;

        while let Ok((mut stream, _)) = listener.accept().await {
            loop {
                let mut len_buf = [0u8; 4];
                if stream.read_exact(&mut len_buf).await.is_err() {
                    break;
                }
                let len = u32::from_be_bytes(len_buf) as usize;
                let mut body = vec![0u8; len];
                if stream.read_exact(&mut body).await.is_err() {
                    break;
                }
                let cmd = String::from_utf8_lossy(&body).trim().to_string();
                log.lock().unwrap().push(cmd.clone());
                let upper = cmd.to_ascii_uppercase();
                let mode = e5gopt_state.load(std::sync::atomic::Ordering::Acquire);
                let b7_excluded = !epbseh[2].contains("000007A0") && epbseh[2].contains("000007");

                let resp = if upper == "AT+ECSQ" {
                    if recamp_pending {
                        recamp_pending = false;
                        "\r\n+ECSQ: 0,0,0,0,0,0,0,0,0,0\r\n\r\nOK\r\n".to_string()
                    } else if sa_wins && mode == 3 {
                        // Clean 5G SA n78: RSRP -85, RSRQ -8, SINR +16.
                        "\r\n+ECSQ: 58,57,-310,1,1,-32,-340,32768,64,78,32767,32767,32767\r\n\r\nOK\r\n"
                            .to_string()
                    } else if b7_excluded {
                        // Moved off B7 onto B3 with same baseline metrics.
                        "\r\n+ECSQ: 19,55,-340,1,1,-60,-396,4096,-4,3\r\n\r\nOK\r\n".to_string()
                    } else {
                        // Congested LTE B7: RSRP -99, RSRQ -15, SINR -1.
                        "\r\n+ECSQ: 19,55,-340,1,1,-60,-396,4096,-4,7\r\n\r\nOK\r\n".to_string()
                    }
                } else if upper == "AT+EGREG?" {
                    if recamp_pending {
                        "\r\n+EGREG: 3,2\r\n\r\nOK\r\n".to_string()
                    } else if sa_wins && mode == 3 {
                        "\r\n+EGREG: 3,1,\"0001\",\"00000101\",32768,0,0,0,0,0\r\n\r\nOK\r\n"
                            .to_string()
                    } else {
                        "\r\n+EGREG: 3,1,\"0001\",\"00000101\",8192,0,0,0,0,0\r\n\r\nOK\r\n"
                            .to_string()
                    }
                } else if upper == "AT+C5GREG?" {
                    if sa_wins && mode == 3 {
                        "\r\n+C5GREG: 2,1,\"0001\",\"00000101\",11\r\n\r\nOK\r\n".to_string()
                    } else {
                        "\r\n+C5GREG: 0\r\n\r\nOK\r\n".to_string()
                    }
                } else if upper == "AT+ECELL" {
                    "\r\n+ECELL: 1,4,\"00000101\",\"0001\",001,01,101,15,54,-396,-60,4,-4,,0,3125\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+ECAINFO?" {
                    if sa_wins && mode == 3 {
                        "\r\n+ECAINFO: 1,400,400,0,0,0\r\n\r\nOK\r\n".to_string()
                    } else {
                        "\r\n+ECAINFO: 0,100,0,0,0,0\r\n\r\nOK\r\n".to_string()
                    }
                } else if upper == "AT+E5GOPT?" {
                    format!("\r\n+E5GOPT: {mode}\r\n\r\nOK\r\n")
                } else if let Some(v) = upper.strip_prefix("AT+E5GOPT=") {
                    let next = v.trim().parse().unwrap_or(7);
                    if next != mode {
                        e5gopt_state.store(next, std::sync::atomic::Ordering::Release);
                        if sa_wins && next == 3 {
                            recamp_pending = true;
                        }
                    }
                    "\r\nOK\r\n".to_string()
                } else if upper == "AT+EPBSEH=?" {
                    "\r\n+EPBSEH: \"00000002\",\"00000091\",\"880800D5000007A0\",\"080800D5000001A000003000\"\r\n\r\nOK\r\n".to_string()
                } else if upper == "AT+EPBSEH?" {
                    format!("\r\n+EPBSEH: {}\r\n\r\nOK\r\n", epbseh.join(","))
                } else if let Some(rest) = cmd.get(10..).filter(|_| upper.starts_with("AT+EPBSEH="))
                {
                    for (i, p) in rest.split(',').map(str::trim).enumerate().take(4) {
                        epbseh[i] = p.to_string();
                    }
                    "\r\nOK\r\n".to_string()
                } else if upper == "AT+EMMCHLCK?" {
                    "\r\n+EMMCHLCK: 0\r\n\r\nOK\r\n".to_string()
                } else {
                    "\r\nOK\r\n".to_string()
                };

                if stream.write_all(resp.as_bytes()).await.is_err() {
                    break;
                }
                let _ = stream.flush().await;
            }
        }
    })
}

#[tokio::test]
async fn sweep_settles_with_fresh_ecainfo_probe_adopts_sa_mode_and_restores_baseline_when_no_gain()
{
    // 1. Winning SA-only sweep with transient re-camp, fresh AT+ECAINFO?, and active RTT probe.
    let tmp = tempfile::tempdir().unwrap();
    let sock = tmp.path().join("rild-sweep-win.sock");
    let at_log = Arc::new(Mutex::new(Vec::new()));
    let e5gopt_state = Arc::new(std::sync::atomic::AtomicU8::new(7));
    let probes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let srv =
        spawn_dynamic_sweep_rild(&sock, Arc::clone(&at_log), Arc::clone(&e5gopt_state), true).await;

    let app = build_state(tmp.path(), &sock);
    app.modem
        .rf_auto()
        .attach_prober(Arc::new(MockSweepProber {
            e5gopt: Arc::clone(&e5gopt_state),
            probes: Arc::clone(&probes),
            sa_fast_rtt: true,
        }))
        .await;
    app.modem.poll_fast().await;
    app.modem.poll_slow().await;
    // Seed current_tower_hash via tick.
    app.modem
        .rf_auto()
        .tick(&app.modem, 1.0, 1.0, None, None)
        .await;

    let resp = app
        .modem
        .rf_auto()
        .run_sweep(&app.modem, true)
        .await
        .unwrap();
    assert!(resp.ok);
    assert!(
        resp.message.contains("adopted nr_sa_only"),
        "expected nr_sa_only winner, got: {}",
        resp.message
    );
    assert!(resp.status.rollback_armed);
    assert_eq!(e5gopt_state.load(std::sync::atomic::Ordering::Acquire), 3);
    assert!(
        probes.load(std::sync::atomic::Ordering::Acquire) >= 2,
        "sweep must run fresh cellular RTT probes for baseline and candidates"
    );
    {
        let cmds = at_log.lock().unwrap();
        assert!(cmds.iter().filter(|c| c.as_str() == "AT+ECAINFO?").count() >= 3);
        assert!(cmds.iter().any(|c| c == "AT+E5GOPT=3"));
        assert!(cmds.iter().any(|c| c == "AT+E5GOPT=5"));
    }
    let map_raw = fs::read_to_string(tmp.path().join("state/rf_map.json")).unwrap();
    assert!(
        map_raw.contains("\"best_nr_mode\": \"sa_only\""),
        "rf_map.json must persist winning nr_mode, got: {map_raw}"
    );
    srv.abort();

    // 2. Non-winning sweep restores exact baseline EPBSEH + E5GOPT=7 and disarms rollback.
    let tmp2 = tempfile::tempdir().unwrap();
    let sock2 = tmp2.path().join("rild-sweep-base.sock");
    let at_log2 = Arc::new(Mutex::new(Vec::new()));
    let e5gopt2 = Arc::new(std::sync::atomic::AtomicU8::new(7));
    let probes2 = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let srv2 =
        spawn_dynamic_sweep_rild(&sock2, Arc::clone(&at_log2), Arc::clone(&e5gopt2), false).await;

    let app2 = build_state(tmp2.path(), &sock2);
    app2.modem
        .rf_auto()
        .attach_prober(Arc::new(MockSweepProber {
            e5gopt: Arc::clone(&e5gopt2),
            probes: Arc::clone(&probes2),
            sa_fast_rtt: false,
        }))
        .await;
    app2.modem.poll_fast().await;
    app2.modem.poll_slow().await;

    let resp2 = app2
        .modem
        .rf_auto()
        .run_sweep(&app2.modem, true)
        .await
        .unwrap();
    assert!(resp2.ok);
    assert!(resp2.message.contains("kept baseline bands"));
    assert!(!resp2.status.rollback_armed);
    assert_eq!(e5gopt2.load(std::sync::atomic::Ordering::Acquire), 7);
    {
        let cmds = at_log2.lock().unwrap();
        let last_epbseh = cmds
            .iter()
            .rev()
            .find(|c| c.starts_with("AT+EPBSEH=") && c.as_str() != "AT+EPBSEH=?")
            .unwrap();
        assert_eq!(
            last_epbseh,
            "AT+EPBSEH=\"00000002\",\"00000091\",\"880800D5000007A0\",\"080800D5000001A000003000\""
        );
        let last_e5gopt = cmds
            .iter()
            .rev()
            .find(|c| c.starts_with("AT+E5GOPT="))
            .unwrap();
        assert_eq!(last_e5gopt, "AT+E5GOPT=7");
    }
    srv2.abort();
}

#[tokio::test]
async fn rf_map_replay_applies_cached_bands_and_nr_mode_once_with_rollback_and_respects_esim() {
    let tmp = tempfile::tempdir().unwrap();
    let sock = tmp.path().join("rild-replay.sock");
    let at_log = Arc::new(Mutex::new(Vec::new()));
    let e5gopt_state = Arc::new(std::sync::atomic::AtomicU8::new(7));
    let srv =
        spawn_dynamic_sweep_rild(&sock, Arc::clone(&at_log), Arc::clone(&e5gopt_state), false)
            .await;

    // Seed rf_map.json with a high-scoring cached entry for the mock tower (slot 1, PLMN 00101, TAC 0001, CID 00000101).
    let tower_hash =
        hash_tower_key(1, Some("00101"), Some("0001"), Some("00000101"), Some(101)).unwrap();
    let now = now_unix_secs();
    fs::create_dir_all(tmp.path().join("state")).unwrap();
    let map_data = RfMapData {
        entries: vec![RfMapEntry {
            tower_hash: tower_hash.clone(),
            best_lte_bands: vec![3, 7],
            best_nr_bands: vec![78],
            best_nr_mode: Some(NrMode::SaOnly),
            best_score: 88,
            updated_unix_s: now,
            last_used_unix_s: now,
            sweeps_today: 1,
            sweeps_day_bucket: now / 86_400,
        }],
    };
    fs::write(
        tmp.path().join("state/rf_map.json"),
        serde_json::to_string_pretty(&map_data).unwrap(),
    )
    .unwrap();

    let app = build_state(tmp.path(), &sock);
    app.modem.poll_fast().await;
    app.modem.poll_slow().await;

    // While eSIM lock is held, replay MUST NOT run.
    let esim_guard = app.modem.rild_client().acquire_esim_lock().await.unwrap();
    app.modem
        .rf_auto()
        .tick(&app.modem, 0.0, 0.0, None, None)
        .await;
    assert_eq!(e5gopt_state.load(std::sync::atomic::Ordering::Acquire), 7);
    assert!(!tmp.path().join("state/rf_rollback.json").exists());
    drop(esim_guard);

    // While a manual non-Auto preset (e.g. CoolLte) is active, replay MUST NOT clobber it.
    app.modem
        .rf_auto()
        .apply_preset(
            &app.modem,
            RfPreset::CoolLte,
            linklan_agent::modem::rf_auto::arbitrator::ArbitratorOwner::Manual,
        )
        .await
        .unwrap();
    app.modem.rf_auto().disarm_rollback("verified_cool_lte");
    let epbseh_before_manual_tick = at_log
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.starts_with("AT+EPBSEH=") && c.as_str() != "AT+EPBSEH=?")
        .count();
    app.modem
        .rf_auto()
        .tick(&app.modem, 0.0, 0.0, None, None)
        .await;
    assert_eq!(e5gopt_state.load(std::sync::atomic::Ordering::Acquire), 1);
    assert!(!tmp.path().join("state/rf_rollback.json").exists());
    assert_eq!(
        at_log
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.starts_with("AT+EPBSEH=") && c.as_str() != "AT+EPBSEH=?")
            .count(),
        epbseh_before_manual_tick,
        "manual non-Auto preset must suppress rf_map replay"
    );

    // Return to Auto preset -> next stationary tick replays cached bands + SA-only mode and arms dead-man rollback.
    app.modem
        .rf_auto()
        .apply_preset(
            &app.modem,
            RfPreset::Auto,
            linklan_agent::modem::rf_auto::arbitrator::ArbitratorOwner::Manual,
        )
        .await
        .unwrap();
    let epbseh_before_replay = at_log
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.starts_with("AT+EPBSEH=") && c.as_str() != "AT+EPBSEH=?")
        .count();
    app.modem
        .rf_auto()
        .tick(&app.modem, 0.0, 0.0, None, None)
        .await;
    assert_eq!(e5gopt_state.load(std::sync::atomic::Ordering::Acquire), 3);
    assert!(tmp.path().join("state/rf_rollback.json").exists());
    let rb_raw = fs::read_to_string(tmp.path().join("state/rf_rollback.json")).unwrap();
    assert!(rb_raw.contains("rf_map_replay"));
    let epbseh_writes_after_first = at_log
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.starts_with("AT+EPBSEH=") && c.as_str() != "AT+EPBSEH=?")
        .count();
    assert_eq!(epbseh_writes_after_first, epbseh_before_replay + 1);

    // Even after rollback is disarmed, sitting on the same tower must NOT loop replay.
    app.modem.rf_auto().disarm_rollback("verified_healthy");
    app.modem
        .rf_auto()
        .tick(&app.modem, 0.0, 0.0, None, None)
        .await;
    let epbseh_writes_after_second = at_log
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.starts_with("AT+EPBSEH=") && c.as_str() != "AT+EPBSEH=?")
        .count();
    assert_eq!(
        epbseh_writes_after_second,
        epbseh_before_replay + 1,
        "last_replayed_tower_hash must prevent replay loops on the same tower visit"
    );

    srv.abort();
}
