use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;
use sim_la7::control::{start_serve, ServeConfig};
use sim_la7::fixtures::Fixtures;
use sim_la7::ota::OtaBehavior;
use sim_la7::shims::ShimLedger;

fn run_shim(bin_dir: &Path, tool: &str, args: &[&str]) -> Output {
    Command::new(bin_dir.join(tool))
        .args(args)
        .output()
        .expect("run shim")
}

fn stdout_str(out: &Output) -> String {
    assert!(
        out.status.success(),
        "shim failed (rc={:?}): stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

async fn spawn_sim() -> (
    tempfile::TempDir,
    sim_la7::control::RunningServe,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    String,
) {
    let dir = tempfile::tempdir().unwrap();
    let sysfs_root = dir.path().join("sysfs");
    let bin_dir = dir.path().join("bin");
    let state_file = dir.path().join("shims.json");
    let cfg = ServeConfig {
        rild_socket: dir.path().join("rild.sock"),
        sysfs_root: sysfs_root.clone(),
        bin_dir: bin_dir.clone(),
        state_file: state_file.clone(),
        dnsmasq_leases: dir.path().join("dnsmasq.leases"),
        softap_xml: dir.path().join("WifiConfigStoreSoftAp.xml"),
        hostapd_ctrl_dir: dir.path().join("hostapd-ctrl"),
        smdp_listen: "127.0.0.1:0".parse().unwrap(),
        ca_der_out: None,
        ota_listen: "127.0.0.1:0".parse().unwrap(),
        ota_behavior: OtaBehavior::Valid,
        pubkey_out: None,
        control_listen: "127.0.0.1:0".parse().unwrap(),
        agent_url: None,
        data_dir: None,
        sim_slot: 1,
        tick_ms: 250,
    };
    let sim_exe = std::path::PathBuf::from(env!("CARGO_BIN_EXE_sim-la7"));
    let running = start_serve(cfg, Fixtures::bundled().unwrap(), &sim_exe)
        .await
        .unwrap();
    let ctrl_url = format!("http://{}", running.control_addr);
    (dir, running, sysfs_root, bin_dir, state_file, ctrl_url)
}

#[tokio::test]
async fn cmd_wifi_score_csa_and_ip_rules_mirror_hil1() {
    let (_dir, running, sysfs_root, bin, state_file, ctrl_url) = spawn_sim().await;
    let http = reqwest::Client::new();

    // Baseline: wifi enabled/disconnected, ap0 ch 149, active default ccmni1.
    assert_eq!(
        stdout_str(&run_shim(&bin, "settings", &["get", "global", "wifi_on"])).trim(),
        "1"
    );
    assert!(
        stdout_str(&run_shim(&bin, "cmd", &["wifi", "status"])).contains("Wifi is not connected")
    );
    assert_eq!(
        stdout_str(&run_shim(&bin, "cmd", &["wifi", "list-networks"])).trim(),
        "No networks"
    );
    let scan0 = stdout_str(&run_shim(&bin, "cmd", &["wifi", "list-scan-results"]));
    assert!(scan0.contains("BSSID") && scan0.contains("Frequency") && scan0.contains("Flags"));
    assert!(scan0.contains("SimHotel_24G") && scan0.contains("SimHotel_5G"));

    // Disable -> ap0 untouched; re-enable -> scan cache wiped until start-scan.
    stdout_str(&run_shim(
        &bin,
        "cmd",
        &["wifi", "set-wifi-enabled", "disabled"],
    ));
    assert_eq!(
        stdout_str(&run_shim(&bin, "settings", &["get", "global", "wifi_on"])).trim(),
        "0"
    );
    let ap_status = stdout_str(&run_shim(&bin, "hostapd_cli", &["status"]));
    assert!(ap_status.contains("state=ENABLED") && ap_status.contains("channel=149"));
    assert_eq!(
        fs::read_to_string(sysfs_root.join("class/net/ap0/operstate"))
            .unwrap()
            .trim(),
        "up"
    );

    stdout_str(&run_shim(
        &bin,
        "cmd",
        &["wifi", "set-wifi-enabled", "enabled"],
    ));
    let wiped = stdout_str(&run_shim(&bin, "cmd", &["wifi", "list-scan-results"]));
    assert!(
        !wiped.contains("SimHotel_24G"),
        "expected wiped scan cache: {wiped}"
    );
    stdout_str(&run_shim(&bin, "cmd", &["wifi", "start-scan"]));
    let rescanned = stdout_str(&run_shim(&bin, "cmd", &["wifi", "list-scan-results"]));
    assert!(rescanned.contains("SimHotel_24G") && rescanned.contains("SimHotel_5G"));

    // add-network + list-networks never prints passphrase.
    let added = stdout_str(&run_shim(
        &bin,
        "cmd",
        &["wifi", "add-network", "SimHotel_24G", "wpa2", "SecretPass1"],
    ));
    assert!(added.contains("id=0"));
    let nets = stdout_str(&run_shim(&bin, "cmd", &["wifi", "list-networks"]));
    assert!(nets.contains("SimHotel_24G") && !nets.contains("SecretPass1"));

    // 2.4 GHz STA join keeps ap0 on ch 149 (DBDC) and moves default route/rules to wlan0.
    stdout_str(&run_shim(
        &bin,
        "cmd",
        &[
            "wifi",
            "connect-network",
            "SimHotel_24G",
            "wpa2",
            "SecretPass1",
            "-b",
            "02:aa:bb:00:00:11",
        ],
    ));
    assert!(stdout_str(&run_shim(&bin, "hostapd_cli", &["status"])).contains("channel=149"));
    let rules4 = stdout_str(&run_shim(&bin, "ip", &["-4", "rule", "show"]));
    assert!(rules4.contains("18000: from all iif ap0 lookup wlan0"));
    assert!(rules4.contains("22000: from all fwmark 0x0/0xffff iif lo lookup wlan0"));
    let rules6 = stdout_str(&run_shim(&bin, "ip", &["-6", "rule", "show"]));
    assert!(rules6.contains("22000: from all fwmark 0x0/0xffff iif lo lookup wlan0"));
    assert!(stdout_str(&run_shim(
        &bin,
        "ip",
        &["-4", "route", "show", "table", "wlan0"]
    ))
    .contains("dev wlan0 table wlan0"));
    let conn_wifi = stdout_str(&run_shim(&bin, "dumpsys", &["connectivity"]));
    assert!(conn_wifi.contains("Active default network: 107"));
    assert!(conn_wifi.contains("DnsAddresses: [ /192.0.2.53 ]"));
    assert!(conn_wifi.contains("HttpProxy: [198.51.100.80] 8080"));
    assert!(!conn_wifi
        .lines()
        .find(|l| l.contains("InterfaceName: wlan0"))
        .unwrap()
        .contains("HttpProxy"));

    // Score demotion to 40 drops back to ccmni1; reset-connected-score keeps 40 (HIL-1 gotcha).
    stdout_str(&run_shim(
        &bin,
        "cmd",
        &["wifi", "set-connected-score", "40"],
    ));
    assert!(stdout_str(&run_shim(&bin, "dumpsys", &["connectivity"]))
        .contains("Active default network: 104"));
    assert!(stdout_str(&run_shim(&bin, "dumpsys", &["tethering"]))
        .contains("Current upstream interface(s): [ccmni1]"));
    let reset_out = stdout_str(&run_shim(&bin, "cmd", &["wifi", "reset-connected-score"]));
    assert!(reset_out.contains("VelocityBasedConnectedScore"));
    let wan_after_reset: Value = http
        .get(format!("{ctrl_url}/_sim/wan"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(wan_after_reset["wifi_score"], 40);
    assert_eq!(wan_after_reset["active_default_iface"], "ccmni1");

    // Explicit promotion to 60 moves back to wlan0.
    stdout_str(&run_shim(
        &bin,
        "cmd",
        &["wifi", "set-connected-score", "60"],
    ));
    assert!(stdout_str(&run_shim(&bin, "dumpsys", &["tethering"]))
        .contains("Current upstream interface(s): [wlan0]"));

    // Tailscale pref 5240 rule add/del works for wlan0.
    stdout_str(&run_shim(
        &bin,
        "ip",
        &[
            "-4",
            "rule",
            "add",
            "pref",
            "5240",
            "fwmark",
            "0x80000/0xff0000",
            "lookup",
            "wlan0",
        ],
    ));
    assert!(stdout_str(&run_shim(&bin, "ip", &["-4", "rule", "show"]))
        .contains("5240: from all fwmark 0x80000/0xff0000 lookup wlan0"));
    stdout_str(&run_shim(
        &bin,
        "ip",
        &["-4", "rule", "del", "pref", "5240"],
    ));

    // 5 GHz STA join triggers HIL-1 CSA shift ap0 ch 149 -> 36.
    stdout_str(&run_shim(
        &bin,
        "cmd",
        &[
            "wifi",
            "connect-network",
            "SimHotel_5G",
            "wpa2",
            "SecretPass2",
            "-b",
            "02:aa:bb:00:00:12",
        ],
    ));
    assert!(stdout_str(&run_shim(&bin, "hostapd_cli", &["status"])).contains("channel=36"));
    let wan_csa: Value = http
        .get(format!("{ctrl_url}/_sim/wan"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(wan_csa["ap_channel"], 36);
    assert!(wan_csa["wifi_saved_networks"]
        .to_string()
        .contains("psk_saved"));
    assert!(!wan_csa.to_string().contains("SecretPass"));

    // Forget both networks -> Wi-Fi rules & settings return to baseline (only serve sim_slot=1 prop differs).
    stdout_str(&run_shim(&bin, "cmd", &["wifi", "forget-network", "0"]));
    stdout_str(&run_shim(&bin, "cmd", &["wifi", "forget-network", "1"]));
    assert_eq!(
        stdout_str(&run_shim(&bin, "cmd", &["wifi", "list-networks"])).trim(),
        "No networks"
    );
    let diff = ShimLedger::load(&state_file).unwrap().diff_baseline(None);
    assert!(!diff.ip_rules_v4_changed, "diff={diff:?}");
    assert!(!diff.ip_rules_v6_changed, "diff={diff:?}");
    assert!(diff.settings_changed.is_empty(), "diff={diff:?}");
    assert!(!diff.iptables_changed, "diff={diff:?}");
    assert!(!diff.ip6tables_changed, "diff={diff:?}");
    assert_eq!(
        diff.props_changed.keys().cloned().collect::<Vec<_>>(),
        vec!["persist.vendor.service.atci.sim".to_string()]
    );

    running.shutdown();
    running.wait().await;
}

#[tokio::test]
async fn am_wan_bridges_eth_sysfs_and_control_api_work_end_to_end() {
    let (dir, running, sysfs_root, bin, _state_file, ctrl_url) = spawn_sim().await;
    let http = reqwest::Client::new();

    // Baseline sysfs: dual_role_usb=ufp, rndis0=up, eth0 absent.
    assert_eq!(
        fs::read_to_string(sysfs_root.join("class/dual_role_usb/dual-role-type_c_port0/mode"))
            .unwrap()
            .trim(),
        "ufp"
    );
    assert_eq!(
        fs::read_to_string(sysfs_root.join("class/net/rndis0/operstate"))
            .unwrap()
            .trim(),
        "up"
    );
    assert!(!sysfs_root.join("class/net/eth0").exists());

    // Zero-data cellular PDN removes VALIDATED without dropping ccmni1 link.
    let z: Value = http
        .post(format!("{ctrl_url}/_sim/wan"))
        .json(&serde_json::json!({"cellular_inet_ok": false}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(z["cellular_inet_ok"], false);
    assert_eq!(z["active_default_iface"], "ccmni1");
    let conn_zero = stdout_str(&run_shim(&bin, "dumpsys", &["connectivity"]));
    assert!(!conn_zero.contains("VALIDATED"));

    // AM Wi-Fi scan/connect/get-connectivity writes atomic JSON out_file.
    let scan_out = dir.path().join("scan.json");
    stdout_str(&run_shim(
        &bin,
        "am",
        &[
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_WIFI_SCAN",
            "--es",
            "out_file",
            scan_out.to_str().unwrap(),
        ],
    ));
    let scan_json: Value = serde_json::from_str(&fs::read_to_string(&scan_out).unwrap()).unwrap();
    assert_eq!(scan_json["started"], true);
    assert!(scan_json["results"].as_array().unwrap().len() >= 4);

    let conn_res_file = dir.path().join("connect.json");
    stdout_str(&run_shim(
        &bin,
        "am",
        &[
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_WIFI_CONNECT",
            "--es",
            "ssid",
            "SimHotel_24G",
            "--es",
            "security",
            "wpa2",
            "--es",
            "passphrase",
            "AmSecret99",
            "--ez",
            "hidden",
            "true",
            "--es",
            "out_file",
            conn_res_file.to_str().unwrap(),
        ],
    ));
    let conn_res: Value =
        serde_json::from_str(&fs::read_to_string(&conn_res_file).unwrap()).unwrap();
    assert_eq!(conn_res["ok"], true);
    let wan_hidden: Value = http
        .get(format!("{ctrl_url}/_sim/wan"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(wan_hidden["wifi_saved_networks"][0]["hidden"], true);

    // Captive portal flag on Wi-Fi appears in ACTION_GET_CONNECTIVITY JSON.
    http.post(format!("{ctrl_url}/_sim/wan"))
        .json(&serde_json::json!({"wifi_captive": true, "wifi_inet_ok": false}))
        .send()
        .await
        .unwrap();
    let get_conn_file = dir.path().join("connectivity.json");
    stdout_str(&run_shim(
        &bin,
        "am",
        &[
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_GET_CONNECTIVITY",
            "--es",
            "out_file",
            get_conn_file.to_str().unwrap(),
        ],
    ));
    let conn_json: Value =
        serde_json::from_str(&fs::read_to_string(&get_conn_file).unwrap()).unwrap();
    assert_eq!(conn_json["active_iface"], "wlan0");
    assert_eq!(conn_json["captive_portal"], true);
    assert_eq!(conn_json["has_http_proxy"], false);
    assert_eq!(conn_json["dns_servers"][0], "192.0.2.53");

    // Hot-plug eth0 as DFP 2.5G WAN -> beats wlan0 (score 70 > 60) + creates sysfs nodes.
    let eth_on: Value = http
        .post(format!("{ctrl_url}/_sim/wan"))
        .json(&serde_json::json!({
            "eth_plugged": true,
            "usb_role": "dfp",
            "eth_speed_mbps": 2500,
            "eth_duplex": "full",
            "eth_captive": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(eth_on["active_default_iface"], "eth0");
    assert_eq!(
        fs::read_to_string(sysfs_root.join("class/dual_role_usb/dual-role-type_c_port0/mode"))
            .unwrap()
            .trim(),
        "dfp"
    );
    assert_eq!(
        fs::read_to_string(sysfs_root.join("class/net/eth0/speed"))
            .unwrap()
            .trim(),
        "2500"
    );
    assert!(sysfs_root
        .join("class/net/eth0/statistics/rx_bytes")
        .is_file());
    assert!(stdout_str(&run_shim(&bin, "dumpsys", &["ethernet"])).contains("eth0: Tracking"));
    assert!(stdout_str(&run_shim(&bin, "dumpsys", &["connectivity"]))
        .contains("Active default network: 108"));

    // Switch eth0 to LAN tether via AM -> drops from WAN upstream, adds TetheredState + rule 18000.
    stdout_str(&run_shim(
        &bin,
        "am",
        &[
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_SET_ETH_TETHER",
            "--ez",
            "enabled",
            "true",
        ],
    ));
    let tether = stdout_str(&run_shim(&bin, "dumpsys", &["tethering"]));
    assert!(tether.contains("eth0 - TetheredState"));
    assert!(tether.contains("Current upstream interface(s): [wlan0]"));
    assert!(stdout_str(&run_shim(&bin, "ip", &["-4", "rule", "show"]))
        .contains("18000: from all iif eth0 lookup wlan0"));

    // Quiet AP via ACTION_SET_SOFTAP --ez enabled false updates ap0 operstate=down.
    stdout_str(&run_shim(
        &bin,
        "am",
        &[
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_SET_SOFTAP",
            "--ez",
            "enabled",
            "false",
        ],
    ));
    assert_eq!(
        fs::read_to_string(sysfs_root.join("class/net/ap0/operstate"))
            .unwrap()
            .trim(),
        "down"
    );
    assert!(stdout_str(&run_shim(&bin, "hostapd_cli", &["status"])).contains("state=DISABLED"));

    // Reject invalid /_sim/wan patches with 400.
    for bad in [
        serde_json::json!({"wifi_score": 70}),
        serde_json::json!({"eth_role": "bridge"}),
        serde_json::json!({"usb_role": "otg"}),
        serde_json::json!({"eth_role": "wan", "tether_eth_enabled": true}),
    ] {
        let resp = http
            .post(format!("{ctrl_url}/_sim/wan"))
            .json(&bad)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 400, "expected 400 for {bad}");
    }

    // Disconnect + forget + rndis down + unplug removes eth0.
    stdout_str(&run_shim(
        &bin,
        "am",
        &[
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_WIFI_DISCONNECT",
        ],
    ));
    stdout_str(&run_shim(
        &bin,
        "am",
        &[
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_WIFI_FORGET",
            "--es",
            "ssid",
            "SimHotel_24G",
        ],
    ));
    http.post(format!("{ctrl_url}/_sim/wan"))
        .json(&serde_json::json!({"eth_plugged": false, "rndis_up": false}))
        .send()
        .await
        .unwrap();
    assert!(!sysfs_root.join("class/net/eth0").exists());
    assert_eq!(
        fs::read_to_string(sysfs_root.join("class/net/rndis0/operstate"))
            .unwrap()
            .trim(),
        "down"
    );

    // /_sim/reset restores clean defaults.
    let rst = http
        .post(format!("{ctrl_url}/_sim/reset"))
        .send()
        .await
        .unwrap();
    assert_eq!(rst.status().as_u16(), 200);
    let after: Value = http
        .get(format!("{ctrl_url}/_sim/wan"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after["cellular_inet_ok"], true);
    assert_eq!(after["eth_plugged"], false);
    assert_eq!(after["rndis_up"], true);
    assert_eq!(after["ap_channel"], 149);
    assert_eq!(after["ap_enabled"], true);
    assert_eq!(after["active_default_iface"], "ccmni1");

    running.shutdown();
    running.wait().await;
}

#[tokio::test]
async fn eth_static_ip_and_mac_clone_shims_and_disable_mac_rand() {
    let (dir, running, sysfs_root, bin, _state_file, ctrl_url) = spawn_sim().await;
    let http = reqwest::Client::new();

    http.post(format!("{ctrl_url}/_sim/wan"))
        .json(&serde_json::json!({ "eth_plugged": true, "usb_role": "dfp" }))
        .send()
        .await
        .unwrap();

    // Clone eth0 and wlan0 MACs via ip link set dev <iface> address <mac>.
    stdout_str(&run_shim(
        &bin,
        "ip",
        &["link", "set", "dev", "eth0", "address", "02:00:00:00:00:ab"],
    ));
    stdout_str(&run_shim(
        &bin,
        "ip",
        &[
            "link",
            "set",
            "dev",
            "wlan0",
            "address",
            "02:00:00:00:00:cd",
        ],
    ));
    assert_eq!(
        fs::read_to_string(sysfs_root.join("class/net/eth0/address"))
            .unwrap()
            .trim(),
        "02:00:00:00:00:ab"
    );
    assert_eq!(
        fs::read_to_string(sysfs_root.join("class/net/wlan0/address"))
            .unwrap()
            .trim(),
        "02:00:00:00:00:cd"
    );

    // Apply static IP on eth0 via ACTION_SET_ETH_IP_CONFIG and verify connectivity + ip addr.
    let ip_out = dir.path().join("eth_ip.json");
    stdout_str(&run_shim(
        &bin,
        "am",
        &[
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_SET_ETH_IP_CONFIG",
            "--es",
            "iface",
            "eth0",
            "--es",
            "mode",
            "static",
            "--es",
            "ipv4_cidr",
            "192.168.10.2/24",
            "--es",
            "gateway",
            "192.168.10.1",
            "--es",
            "dns_servers",
            "1.1.1.1,9.9.9.9",
            "--es",
            "domains",
            "home.arpa",
            "--es",
            "out_file",
            ip_out.to_str().unwrap(),
        ],
    ));
    let ip_res: Value = serde_json::from_str(&fs::read_to_string(&ip_out).unwrap()).unwrap();
    assert_eq!(ip_res["ok"], true);
    assert_eq!(ip_res["mode"], "static");
    assert!(stdout_str(&run_shim(
        &bin,
        "ip",
        &["-4", "-o", "addr", "show", "dev", "eth0"]
    ))
    .contains("192.168.10.2/24"));
    let conn_dump = stdout_str(&run_shim(&bin, "dumpsys", &["connectivity"]));
    assert!(conn_dump.contains("192.168.10.2/24"));
    assert!(conn_dump.contains("/1.1.1.1,/9.9.9.9"));

    // Restore DHCP.
    let dhcp_out = dir.path().join("eth_dhcp.json");
    stdout_str(&run_shim(
        &bin,
        "am",
        &[
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_SET_ETH_IP_CONFIG",
            "--es",
            "iface",
            "eth0",
            "--es",
            "mode",
            "dhcp",
            "--es",
            "out_file",
            dhcp_out.to_str().unwrap(),
        ],
    ));
    let dhcp_res: Value = serde_json::from_str(&fs::read_to_string(&dhcp_out).unwrap()).unwrap();
    assert_eq!(dhcp_res["ok"], true);
    assert!(stdout_str(&run_shim(
        &bin,
        "ip",
        &["-4", "-o", "addr", "show", "dev", "eth0"]
    ))
    .contains("192.0.2.40/24"));

    // ACTION_WIFI_CONNECT records disable_mac_rand in ledger.
    let wc_out = dir.path().join("wc.json");
    stdout_str(&run_shim(
        &bin,
        "am",
        &[
            "broadcast",
            "-a",
            "com.openlinklan.bootstub.ACTION_WIFI_CONNECT",
            "--es",
            "ssid",
            "SimHotel_24G",
            "--es",
            "security",
            "wpa2",
            "--es",
            "passphrase",
            "MacRandKey99",
            "--ez",
            "disable_mac_rand",
            "true",
            "--es",
            "out_file",
            wc_out.to_str().unwrap(),
        ],
    ));
    let wan_state: Value = http
        .get(format!("{ctrl_url}/_sim/wan"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(wan_state["wifi_disable_mac_rand"], true);
    assert_eq!(
        wan_state["wifi_saved_networks"][0]["disable_mac_rand"],
        true
    );
    assert_eq!(wan_state["eth_mac"], "02:00:00:00:00:ab");
    assert_eq!(wan_state["wifi_mac"], "02:00:00:00:00:cd");

    running.shutdown();
    running.wait().await;
}
