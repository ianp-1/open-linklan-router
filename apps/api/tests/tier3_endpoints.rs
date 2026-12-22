#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::sync::Arc;

use axum::routing::get;
use axum::Router;
use clap::Parser;
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::sync::RwLock;

use linklan_agent::config::{AgentConfig, CliArgs};
use linklan_agent::config_store::ConfigStore;
use linklan_agent::esim::{EsimConfig, EsimService};
use linklan_agent::events::EventHub;
use linklan_agent::httpd::{build_router, HttpContext};
use linklan_agent::lifecycle::{ShutdownController, SubsystemRegistry};
use linklan_agent::modem::ModemService;
use linklan_agent::net::NetManager;
use linklan_agent::otel::OtelExporter;
use linklan_agent::plugins::PluginRegistry;
use linklan_agent::redact::LogRing;
use linklan_agent::services::ServicesManager;
use linklan_agent::shim_exec::BinRunner;
use linklan_agent::state::{AppState, AuthTokens};
use linklan_agent::sysfs::SysfsAdapter;
use linklan_agent::telemetry_history::{HistoryIngestSample, TelemetryHistoryStore};
use linklan_agent::updater::OtaUpdater;

fn build_state(dir: &Path) -> AppState {
    fs::create_dir_all(dir.join("state")).unwrap();
    fs::create_dir_all(dir.join("bin")).unwrap();
    let sysfs_root = dir.join("sys");
    fs::create_dir_all(&sysfs_root).unwrap();

    let args = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        dir.to_str().unwrap(),
        "--bin-dir",
        dir.join("bin").to_str().unwrap(),
        "--rild-socket",
        dir.join("rild.sock").to_str().unwrap(),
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
            lcd_token: "lcd_test_tok_tier3".into(),
            stub_token: "stub_test_tok_tier3".into(),
        }),
    }
}

async fn spawn_mock_speedtest_server() -> (String, tokio::task::JoinHandle<()>) {
    let payload = Arc::new(vec![0x55u8; 64 * 1024]);
    let p_get = Arc::clone(&payload);
    let app = Router::new().route(
        "/speedtest",
        get(move || {
            let p = Arc::clone(&p_get);
            async move { (*p).clone() }
        })
        .post(|_body: axum::body::Bytes| async move { "ok" }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/speedtest"), handle)
}

#[tokio::test]
async fn tier3_endpoints_work_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let app = build_state(tmp.path());
    app.net.wan.spawn_actor();
    app.rf_history.record(&HistoryIngestSample {
        unix_secs: 1_766_000_000,
        rsrp: -88.0,
        sinr: 15.0,
        rf_score: 82,
        ca_bandwidth_mhz: 100.0,
        rtt_ms: Some(22.5),
        loss_pct: Some(0.0),
        dl_mbps: 120.0,
        ul_mbps: 28.0,
        ca_summary: "n78 100 MHz".into(),
        primary_band: "n78".into(),
        event_marker: None,
    });

    let ctx = HttpContext::new(app).unwrap();
    let router = build_router(ctx);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await;
    });
    let base = format!("http://{addr}");

    let client = reqwest::Client::new();

    // Setup admin password and mint a bearer token.
    let setup = client
        .post(format!("{base}/api/auth/setup"))
        .json(&serde_json::json!({ "password": "Tier3TestPassword123!" }))
        .send()
        .await
        .unwrap();
    assert_eq!(setup.status(), 201);
    let cookie = setup
        .headers()
        .get(reqwest::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let tok_resp: Value = client
        .post(format!("{base}/api/auth/tokens"))
        .header(reqwest::header::COOKIE, &cookie)
        .header("Origin", &base)
        .json(&serde_json::json!({ "label": "tier3-test" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let bearer = format!("Bearer {}", tok_resp["token"].as_str().unwrap());
    let lcd_hdr = ("Authorization", "Bearer lcd_test_tok_tier3");

    // 1. Bootstrap capabilities expose all 4 Wave 3 features.
    let boot: Value = client
        .get(format!("{base}/api/bootstrap"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let caps: Vec<&str> = boot["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for expected in [
        "auto_sim",
        "router_alerts",
        "telemetry_history",
        "speedtest",
    ] {
        assert!(caps.contains(&expected), "missing capability {expected}");
    }

    // 2. Auto-SIM policy & metadata CRUD + PII rejection.
    let pol_lcd = client
        .get(format!("{base}/api/esim/auto-policy"))
        .header(lcd_hdr.0, lcd_hdr.1)
        .send()
        .await
        .unwrap();
    assert_eq!(pol_lcd.status(), 200);

    let pol_put: Value = client
        .put(format!("{base}/api/esim/auto-policy"))
        .header("Authorization", &bearer)
        .json(&serde_json::json!({
            "enabled": true,
            "failover_on_dead_wan": true,
            "failover_on_quota_pct": 95,
            "failover_on_poor_rf": true,
            "poor_rf_rsrp_dbm": -118.0,
            "poor_rf_sinr_db": -3.0,
            "poor_rf_dwell_s": 300,
            "country_mcc_auto_switch": true,
            "country_mcc_dwell_s": 900,
            "roaming_guard_enabled": true,
            "dwell_s": 1800,
            "max_switches_per_hour": 2
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pol_put["config"]["enabled"], true);
    assert_eq!(pol_put["config"]["max_switches_per_hour"], 2);

    // Reject raw 19-digit ICCID as profile_key.
    let bad_key = client
        .put(format!("{base}/api/esim/metadata/8901234567890123456"))
        .header("Authorization", &bearer)
        .json(&serde_json::json!({ "label": "RawICCID" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_key.status(), 400);

    let put_meta = client
        .put(format!("{base}/api/esim/metadata/p_home_01"))
        .header("Authorization", &bearer)
        .json(&serde_json::json!({
            "label": "Home 5G",
            "carrier": "TestCarrier",
            "country_mcc": "310",
            "roaming_allowed": false,
            "monthly_quota_mb": 51200,
            "billing_day": 1,
            "priority": 10,
            "bound_apn": "internet",
            "slot": 1
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(put_meta.status(), 200);
    let meta_list: Value = client
        .get(format!("{base}/api/esim/metadata"))
        .header(lcd_hdr.0, lcd_hdr.1)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(meta_list["profiles"].as_array().unwrap().len(), 1);
    let del_meta = client
        .delete(format!("{base}/api/esim/metadata/p_home_01"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap();
    assert_eq!(del_meta.status(), 200);

    // 3. Multi-Rule Scheduler.
    let sched_put: Value = client
        .put(format!("{base}/api/services/scheduler"))
        .header("Authorization", &bearer)
        .json(&serde_json::json!({
            "nightly_reboot_enabled": false,
            "nightly_reboot_time": "04:00",
            "rules": [
                {
                    "id": "r_night",
                    "name": "Night AP Off",
                    "enabled": true,
                    "days_of_week": [1, 2, 3, 4, 5],
                    "hour": 23,
                    "minute": 30,
                    "action": "toggle_ap",
                    "enabled_state": false
                }
            ]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sched_put["rules"].as_array().unwrap().len(), 1);

    // 4. Smart Wi-Fi Repeater client MAC clone endpoint (unknown client -> 404, unauth -> 401).
    let clone_unauth = client
        .post(format!("{base}/api/wan/wifi/clone-client-mac"))
        .json(&serde_json::json!({ "client_id": "cli_missing" }))
        .send()
        .await
        .unwrap();
    assert_eq!(clone_unauth.status(), 401);
    let clone_missing = client
        .post(format!("{base}/api/wan/wifi/clone-client-mac"))
        .header("Authorization", &bearer)
        .json(&serde_json::json!({ "client_id": "cli_missing" }))
        .send()
        .await
        .unwrap();
    assert_eq!(clone_missing.status(), 404);

    // 5. Unified Router Alert Bus.
    let alerts_put: Value = client
        .put(format!("{base}/api/services/alerts"))
        .header("Authorization", &bearer)
        .json(&serde_json::json!({
            "enabled": true,
            "cooldown_s": 120,
            "low_battery_pct": 20,
            "quota_warn_pct": 85,
            "enabled_events": ["wan_failover", "captive_portal", "quota_warn"],
            "sinks": []
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(alerts_put["config"]["cooldown_s"], 120);

    let alert_test: Value = client
        .post(format!("{base}/api/services/alerts/test"))
        .header("Authorization", &bearer)
        .json(&serde_json::json!({ "kind": "captive_portal" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(alert_test["ok"], true);
    assert_eq!(alert_test["kind"], "captive_portal");

    // 6. 24h / 7d Telemetry History.
    let hist_24: Value = client
        .get(format!("{base}/api/telemetry/history?window=24h"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(hist_24["window"], "24h");
    assert_eq!(hist_24["capacity"], 288);
    assert_eq!(hist_24["buckets"].as_array().unwrap().len(), 1);

    let hist_7d: Value = client
        .get(format!("{base}/api/telemetry/history?window=7d"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(hist_7d["window"], "7d");
    assert_eq!(hist_7d["capacity"], 168);

    let hist_bad = client
        .get(format!("{base}/api/telemetry/history?window=30d"))
        .header("Authorization", &bearer)
        .send()
        .await
        .unwrap();
    assert_eq!(hist_bad.status(), 400);

    // 7. On-demand Speedtest & Bufferbloat against local mock server.
    let (mock_url, mock_srv) = spawn_mock_speedtest_server().await;
    let speed: Value = client
        .post(format!("{base}/api/diagnostics/speedtest"))
        .header("Authorization", &bearer)
        .json(&serde_json::json!({
            "target_url": mock_url,
            "duration_s": 1
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(speed["ok"], true);
    assert!(speed["bytes_downloaded"].as_u64().unwrap() > 0);
    assert!(speed["bytes_uploaded"].as_u64().unwrap() > 0);
    assert!(speed["grade"].as_str().is_some());

    mock_srv.abort();
    srv.abort();
}
