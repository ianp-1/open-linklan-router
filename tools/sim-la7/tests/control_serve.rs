use std::fs;
use std::process::Command;
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::Value;
use sim_la7::control::{start_serve, ServeConfig};
use sim_la7::fixtures::Fixtures;
use sim_la7::ota::OtaBehavior;
use sim_la7::rild::encode_rild_frame;
use sim_la7::sysfs::FakeSysfs;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UnixStream};

async fn send_at(sock: &std::path::Path, cmd: &str) -> String {
    let mut stream = UnixStream::connect(sock).await.expect("connect rild");
    stream
        .write_all(&encode_rild_frame(cmd).unwrap())
        .await
        .unwrap();
    let mut acc = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf))
            .await
            .expect("at timeout")
            .expect("at read");
        assert!(n > 0, "unexpected EOF for {cmd}");
        acc.extend_from_slice(&buf[..n]);
        let s = String::from_utf8_lossy(&acc);
        if s.ends_with("\r\nOK\r\n") || (s.contains("+CME ERROR:") && s.ends_with("\r\n")) {
            return s.to_string();
        }
    }
}

#[tokio::test]
async fn serve_control_api_scenarios_coupled_physics_and_reset() {
    let dir = tempfile::tempdir().unwrap();
    let rild_sock = dir.path().join("rild.sock");
    let sysfs_root = dir.path().join("sysfs");
    let bin_dir = dir.path().join("bin");
    let state_file = dir.path().join("shims.json");
    let leases_file = dir.path().join("dnsmasq.leases");
    let softap_xml = dir.path().join("WifiConfigStoreSoftAp.xml");
    let ctrl_dir = dir.path().join("hostapd-ctrl");
    let data_dir = dir.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(data_dir.join("stub.token"), "test-stub-token-123\n").unwrap();

    // Mock /_internal/boot-stub/sms receiver to verify sms_inject payload & Bearer auth
    type CapturedSms = std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>;
    let captured_sms: CapturedSms = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let cap_clone = std::sync::Arc::clone(&captured_sms);
    let sms_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sms_port = sms_listener.local_addr().unwrap().port();
    let sms_app =
        Router::new()
            .route(
                "/_internal/boot-stub/sms",
                post(
                    |State(cap): State<CapturedSms>,
                     headers: HeaderMap,
                     Json(body): Json<Value>| async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        cap.lock().unwrap().push((auth, body));
                        StatusCode::NO_CONTENT
                    },
                ),
            )
            .with_state(cap_clone);
    tokio::spawn(async move {
        let _ = axum::serve(sms_listener, sms_app).await;
    });

    let cfg = ServeConfig {
        rild_socket: rild_sock.clone(),
        sysfs_root: sysfs_root.clone(),
        bin_dir: bin_dir.clone(),
        state_file: state_file.clone(),
        dnsmasq_leases: leases_file.clone(),
        softap_xml: softap_xml.clone(),
        hostapd_ctrl_dir: ctrl_dir,
        smdp_listen: "127.0.0.1:0".parse().unwrap(),
        ca_der_out: Some(dir.path().join("ca.der")),
        ota_listen: "127.0.0.1:0".parse().unwrap(),
        ota_behavior: OtaBehavior::Valid,
        pubkey_out: Some(dir.path().join("ota.pub")),
        control_listen: "127.0.0.1:0".parse().unwrap(),
        agent_url: Some(format!("http://127.0.0.1:{sms_port}")),
        data_dir: Some(data_dir.clone()),
        sim_slot: 1,
        tick_ms: 80,
    };

    let sim_exe = std::path::PathBuf::from(env!("CARGO_BIN_EXE_sim-la7"));
    let running = start_serve(cfg, Fixtures::bundled().unwrap(), &sim_exe)
        .await
        .unwrap();
    let ctrl_url = format!("http://{}", running.control_addr);
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let http = reqwest::Client::new();

    // 1. /_sim/health & initial /_sim/state
    let health: Value = http
        .get(format!("{ctrl_url}/_sim/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ok"], true);

    let s0: Value = http
        .get(format!("{ctrl_url}/_sim/state"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(s0["rild"]["sim_slot"], 1);
    assert_eq!(s0["rild"]["signal"]["connected"], true);
    assert_eq!(s0["rild"]["fault_mode"], "none");
    assert_eq!(s0["sysfs"]["enable_sc"], false);
    assert!(send_at(&rild_sock, "AT+CGMI").await.contains("OK"));

    // 2. Coupled physics: AT+CFUN=0 disconnects signal (+CREG: 0,0, pauses ccmni1 ticks)
    assert!(send_at(&rild_sock, "AT+CFUN=0").await.contains("OK"));
    assert!(send_at(&rild_sock, "AT+CREG?").await.contains("+CREG: 0,0"));
    let rx_paused_0: u64 =
        fs::read_to_string(sysfs_root.join("class/net/ccmni1/statistics/rx_bytes"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let rx_paused_1: u64 =
        fs::read_to_string(sysfs_root.join("class/net/ccmni1/statistics/rx_bytes"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
    assert_eq!(
        rx_paused_0, rx_paused_1,
        "ccmni1 ticks must pause at CFUN=0"
    );

    assert!(send_at(&rild_sock, "AT+CFUN=1").await.contains("OK"));
    assert!(send_at(&rild_sock, "AT+CREG?").await.contains("+CREG: 0,1"));

    // 3. signal_loss & signal_restore
    let res: Value = http
        .post(format!("{ctrl_url}/_sim/scenario"))
        .json(&serde_json::json!({"action": "signal_loss"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res["ok"], true);
    assert!(send_at(&rild_sock, "AT+ECSQ")
        .await
        .contains("+ECSQ: 0,0,0"));

    http.post(format!("{ctrl_url}/_sim/scenario"))
        .json(&serde_json::json!({"action": "signal_restore", "rsrp": -82.0, "sinr": 18.0, "rat": "5G SA"}))
        .send()
        .await
        .unwrap();
    let ecsq = send_at(&rild_sock, "AT+ECSQ").await;
    assert!(ecsq.contains(",32768,"));
    assert!(send_at(&rild_sock, "AT+EGREG?").await.contains(",32768,"));
    assert!(send_at(&rild_sock, "AT+C5GREG?").await.contains(",1,"));

    http.post(format!("{ctrl_url}/_sim/scenario"))
        .json(&serde_json::json!({"action": "signal_restore", "rsrp": -90.0, "sinr": 12.0, "rat": "5G NSA"}))
        .send()
        .await
        .unwrap();
    assert!(send_at(&rild_sock, "AT+EGREG?").await.contains(",16384,"));

    http.post(format!("{ctrl_url}/_sim/scenario"))
        .json(&serde_json::json!({"action": "signal_restore", "rsrp": -85.0, "sinr": 20.0, "rat": "LTE"}))
        .send()
        .await
        .unwrap();
    assert!(send_at(&rild_sock, "AT+EGREG?").await.contains(",8192,"));

    // 4. thermal_spike & thermal_normal
    http.post(format!("{ctrl_url}/_sim/scenario"))
        .json(&serde_json::json!({"action": "thermal_spike"}))
        .send()
        .await
        .unwrap();
    let st_hot: Value = http
        .get(format!("{ctrl_url}/_sim/state"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_hot["sysfs"]["thermals"]["mtktsbtsnrpa"], 84000);
    assert_eq!(st_hot["sysfs"]["thermals"]["mtktspa"], 84000);

    http.post(format!("{ctrl_url}/_sim/scenario"))
        .json(&serde_json::json!({"action": "thermal_normal"}))
        .send()
        .await
        .unwrap();

    // 5. Smart Charging physics via FakeSysfs (battery_set scenario removed)
    fs::write(sysfs_root.join("devices/platform/charger/enable_sc"), "1\n").unwrap();
    fs::write(
        sysfs_root.join("devices/platform/charger/sc_tuisoc"),
        "80\n",
    )
    .unwrap();
    FakeSysfs::set_battery_capacity(&sysfs_root, 80).unwrap();
    let st_bat: Value = http
        .get(format!("{ctrl_url}/_sim/state"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_bat["sysfs"]["capacity"], 80);
    assert_eq!(st_bat["sysfs"]["status"], "Not charging");
    assert_eq!(st_bat["sysfs"]["enable_sc"], true);

    // 6. client_join & client_leave syncs hostapd_cli + dnsmasq.leases
    http.post(format!("{ctrl_url}/_sim/scenario"))
        .json(&serde_json::json!({
            "action": "client_join",
            "mac": "02:aa:bb:cc:dd:ee",
            "ip": "192.168.43.77",
            "hostname": "Laptop-Test"
        }))
        .send()
        .await
        .unwrap();
    let leases_raw = fs::read_to_string(&leases_file).unwrap();
    assert!(leases_raw.contains("02:aa:bb:cc:dd:ee 192.168.43.77 Laptop-Test"));
    let all_sta = Command::new(bin_dir.join("hostapd_cli"))
        .arg("ALL_STA")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&all_sta.stdout).contains("02:aa:bb:cc:dd:ee"));

    http.post(format!("{ctrl_url}/_sim/scenario"))
        .json(&serde_json::json!({"action": "client_leave", "mac": "02:aa:bb:cc:dd:ee"}))
        .send()
        .await
        .unwrap();
    assert!(!fs::read_to_string(&leases_file)
        .unwrap()
        .contains("02:aa:bb:cc:dd:ee"));

    // 7. SoftAP shim sync (am broadcast ACTION_SET_SOFTAP -> XML + hostapd_cli + /_sim/state)
    let am_out = Command::new(bin_dir.join("am"))
        .args([
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_SET_SOFTAP",
            "--es",
            "ssid",
            "OpenLinklan_Sync",
            "--es",
            "passphrase",
            "SyncPass1234",
            "--es",
            "band",
            "2.4ghz",
            "--ei",
            "channel",
            "6",
            "--ez",
            "hidden",
            "true",
            "--ei",
            "max_clients",
            "12",
        ])
        .output()
        .unwrap();
    assert!(am_out.status.success());
    let xml_now = fs::read_to_string(&softap_xml).unwrap();
    assert!(xml_now.contains("<string name=\"SSID\">OpenLinklan_Sync</string>"));
    let st_sap: Value = http
        .get(format!("{ctrl_url}/_sim/state"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_sap["shims"]["softap"]["ssid"], "OpenLinklan_Sync");
    assert_eq!(st_sap["shims"]["softap"]["channel"], 6);

    // 8. sms_inject posts to /_internal/boot-stub/sms with Bearer stub.token
    let sms_res = http
        .post(format!("{ctrl_url}/_sim/scenario"))
        .json(&serde_json::json!({
            "action": "sms_inject",
            "sender": "+15550199",
            "body": "Code is 482910"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(sms_res.status().as_u16(), 200);
    {
        let got = captured_sms.lock().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "Bearer test-stub-token-123");
        assert_eq!(got[0].1["address"], "+15550199");
        assert_eq!(got[0].1["body"], "Code is 482910");
    }

    // 9. pruned unknown action rejected with 400 + reset restores defaults
    let bad = http
        .post(format!("{ctrl_url}/_sim/scenario"))
        .json(&serde_json::json!({"action": "battery_set", "capacity": 50}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status().as_u16(), 400);

    let rst: Value = http
        .post(format!("{ctrl_url}/_sim/reset"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rst["ok"], true);
    let st_reset: Value = http
        .get(format!("{ctrl_url}/_sim/state"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_reset["shims"]["softap"]["ssid"], "OpenLinklan_Test");
    assert_eq!(st_reset["rild"]["fault_mode"], "none");
    assert_eq!(st_reset["rild"]["sim_slot"], 1);
    let ledger = sim_la7::shims::ShimLedger::load(&state_file).unwrap();
    assert_eq!(
        ledger
            .baseline
            .props
            .get("persist.vendor.service.atci.sim")
            .map(String::as_str),
        Some("0")
    );
    assert_eq!(
        ledger
            .current
            .props
            .get("persist.vendor.service.atci.sim")
            .map(String::as_str),
        Some("1")
    );

    running.shutdown();
    running.wait().await;
}

#[test]
fn iptables_verbose_list_emits_softap_client_bytes_and_preserves_clean_diff() {
    let dir = tempfile::tempdir().unwrap();
    let bin_dir = dir.path().join("bin");
    let state_file = dir.path().join("shims.json");
    let fixtures = Fixtures::bundled().unwrap();
    let sim_bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_sim-la7"));
    sim_la7::shims::install_shims(&bin_dir, &state_file, &sim_bin, &fixtures, true).unwrap();
    let run_ipt = |args: &[&str]| {
        Command::new(&sim_bin)
            .env("SIM_LA7_STATE_FILE", &state_file)
            .args(["shim", "iptables"])
            .args(args)
            .output()
            .unwrap()
    };
    assert!(run_ipt(&["-w", "5", "-N", "LINKLAN_CLIENT_ACCT"])
        .status
        .success());
    assert!(
        run_ipt(&["-w", "5", "-I", "FORWARD", "1", "-j", "LINKLAN_CLIENT_ACCT"])
            .status
            .success()
    );
    assert!(run_ipt(&[
        "-w",
        "5",
        "-A",
        "LINKLAN_CLIENT_ACCT",
        "-o",
        "ap0",
        "-d",
        "192.168.43.10/32"
    ])
    .status
    .success());
    assert!(run_ipt(&[
        "-w",
        "5",
        "-A",
        "LINKLAN_CLIENT_ACCT",
        "-i",
        "ap0",
        "-s",
        "192.168.43.10/32"
    ])
    .status
    .success());
    let listed = run_ipt(&["-w", "5", "-L", "LINKLAN_CLIENT_ACCT", "-v", "-n", "-x"]);
    assert!(listed.status.success());
    let out = String::from_utf8_lossy(&listed.stdout);
    assert!(
        out.contains("Chain LINKLAN_CLIENT_ACCT (1 references)"),
        "{out}"
    );
    assert!(out.contains("102400") && out.contains("204800"), "{out}");

    assert!(
        run_ipt(&["-w", "5", "-D", "FORWARD", "-j", "LINKLAN_CLIENT_ACCT"])
            .status
            .success()
    );
    assert!(run_ipt(&["-w", "5", "-F", "LINKLAN_CLIENT_ACCT"])
        .status
        .success());
    assert!(run_ipt(&["-w", "5", "-X", "LINKLAN_CLIENT_ACCT"])
        .status
        .success());
    let ledger = sim_la7::shims::ShimLedger::load(&state_file).unwrap();
    assert!(ledger.diff_baseline(None).is_clean());
}
