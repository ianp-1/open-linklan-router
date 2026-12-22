#![cfg(unix)]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use common::{spawn_stack_with_env, TestStack};
use reqwest::Method;
use serde_json::{json, Value};

fn shim_stdout(bin_dir: &Path, tool: &str, args: &[&str]) -> String {
    let out = Command::new(bin_dir.join(tool))
        .args(args)
        .output()
        .expect("run shim");
    String::from_utf8_lossy(&out.stdout).to_string()
}

async fn spawn_full_stack() -> Option<TestStack> {
    spawn_stack_with_env(
        "wan-e2e",
        "WanE2ePassword123!",
        "250",
        false,
        &[("LINKLAN_WAN_COOLDOWN_S", "1")],
    )
    .await
}

async fn wait_json<F>(st: &TestStack, path: &str, timeout: Duration, label: &str, pred: F) -> Value
where
    F: Fn(&Value) -> bool,
{
    let deadline = Instant::now() + timeout;
    let mut last = Value::Null;
    while Instant::now() < deadline {
        last = st.get_json(path).await;
        if pred(&last) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for {path} ({label}); last={last}");
}

async fn wait_shim<F>(
    st: &TestStack,
    timeout: Duration,
    tool: &str,
    args: &[&str],
    pred: F,
) -> String
where
    F: Fn(&str) -> bool,
{
    let deadline = Instant::now() + timeout;
    let mut last = String::new();
    while Instant::now() < deadline {
        last = shim_stdout(&st.bin_dir, tool, args);
        if pred(&last) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for shim {tool} {args:?}; last={last}");
}

#[tokio::test]
async fn scenario_a_zero_data_failover_tailscale_esim_and_failback() {
    let Some(st) = spawn_full_stack().await else {
        return;
    };

    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(5),
        "initial cellular",
        |w| w["active_wan"] == "cellular" && w["active_iface"] == "ccmni1",
    )
    .await;

    // Enable Tailscale so pref 5240 rule tracks active WAN table.
    let ts = st
        .req(
            Method::PUT,
            "/api/services/tailscale",
            Some(json!({
                "enabled": true,
                "exit_node_enabled": false,
                "advertise_routes": [],
                "ipv6_leak_protection": true
            })),
        )
        .await;
    assert!(ts.status().is_success(), "enable tailscale failed");
    wait_shim(
        &st,
        Duration::from_secs(5),
        "ip",
        &["-4", "rule", "show"],
        |out| out.contains("5240: from all fwmark 0x80000/0xff0000 lookup ccmni1"),
    )
    .await;

    // Scan and save SimHotel_24G; while cellular is healthy, wlan0 returns to sleep.
    let scan: Value = st
        .req(Method::POST, "/api/wan/wifi/scan", None)
        .await
        .json()
        .await
        .unwrap();
    assert!(scan["networks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["ssid"] == "SimHotel_24G"));

    let conn = st
        .req(
            Method::POST,
            "/api/wan/wifi/connect",
            Some(json!({
                "ssid": "SimHotel_24G",
                "security": "wpa2",
                "passphrase": "TestPassword99",
                "save_profile": true
            })),
        )
        .await;
    assert!(
        conn.status().is_success(),
        "connect wifi failed: {}",
        conn.status()
    );
    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(5),
        "wlan0 slept while cellular ok",
        |w| w["active_wan"] == "cellular" && w["wifi"]["radio_enabled"] == false,
    )
    .await;

    // Subscribe to /api/events SSE to verify WanState emissions.
    let sse_url = format!("{}/api/events", st.base_url);
    let sse_tok = st.token.clone();
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let sse_task = tokio::spawn(async move {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let mut resp = client
            .get(&sse_url)
            .bearer_auth(&sse_tok)
            .send()
            .await
            .unwrap();
        let _ = ready_tx.send(());
        let mut seen_wifi = false;
        let mut seen_cell_back = false;
        let mut buf = String::new();
        let deadline = Instant::now() + Duration::from_secs(42);
        while Instant::now() < deadline && !(seen_wifi && seen_cell_back) {
            let rem = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(rem, resp.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    buf.push_str(&String::from_utf8_lossy(&chunk));
                    if buf.contains("\"active_wan\":\"wifi\"") {
                        seen_wifi = true;
                    }
                    if seen_wifi
                        && buf
                            .split("event: WanState")
                            .skip(1)
                            .any(|seg| seg.contains("\"active_wan\":\"cellular\""))
                    {
                        seen_cell_back = true;
                    }
                }
                _ => break,
            }
        }
        (seen_wifi, seen_cell_back)
    });
    let _ = ready_rx.await;

    // Zero-data cellular -> failover to wlan0 (score 60) + Tailscale pref 5240 moves to wlan0.
    st.sim_wan(json!({ "cellular_inet_ok": false })).await;
    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(8),
        "failover to wifi",
        |w| {
            w["active_wan"] == "wifi"
                && w["active_iface"] == "wlan0"
                && w["failover_active"] == true
                && w["wifi"]["score"] == 60
        },
    )
    .await;
    wait_json(
        &st,
        "/api/status",
        Duration::from_secs(5),
        "status reflects wifi",
        |s| {
            s["active_wan"] == "wifi"
                && s["wan_failover_active"] == true
                && s["wifi_wan_ssid"] == "SimHotel_24G"
        },
    )
    .await;
    wait_shim(
        &st,
        Duration::from_secs(5),
        "ip",
        &["-4", "rule", "show"],
        |out| out.contains("5240: from all fwmark 0x80000/0xff0000 lookup wlan0"),
    )
    .await;

    // Direct SM-DP+ eSIM download succeeds over Wi-Fi WAN.
    let before_profiles = st.get_json("/api/esim/euicc").await["profiles"]
        .as_array()
        .unwrap()
        .len();
    let dl = st
        .http
        .post(format!("{}/api/esim/download", st.base_url))
        .bearer_auth(&st.token)
        .header("Idempotency-Key", "wan-e2e-esim-0001")
        .json(&json!({ "activation_code": "LPA:1$smdp.sim-la7.local$TEST-MATCH-01" }))
        .send()
        .await
        .unwrap();
    assert!(
        dl.status().is_success(),
        "esim download failed: {}",
        dl.status()
    );
    wait_json(
        &st,
        "/api/esim/euicc",
        Duration::from_secs(15),
        "esim download finish",
        |euicc| {
            euicc["single_flight_locked"] == false
                && euicc["profiles"].as_array().unwrap().len() > before_profiles
        },
    )
    .await;

    // Recover cellular -> after real 30s cooldown, fail back to cellular and sleep wlan0.
    st.sim_wan(json!({ "cellular_inet_ok": true })).await;
    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(38),
        "failback to cellular",
        |w| {
            w["active_wan"] == "cellular"
                && w["active_iface"] == "ccmni1"
                && w["failover_active"] == false
                && w["wifi"]["radio_enabled"] == false
        },
    )
    .await;
    wait_shim(
        &st,
        Duration::from_secs(5),
        "ip",
        &["-4", "rule", "show"],
        |out| out.contains("5240: from all fwmark 0x80000/0xff0000 lookup ccmni1"),
    )
    .await;

    let (seen_wifi, seen_cell_back) = sse_task.await.unwrap();
    assert!(
        seen_wifi && seen_cell_back,
        "SSE WanState missing transitions: wifi={seen_wifi}, back={seen_cell_back}"
    );
}

#[tokio::test]
async fn scenario_b_usb_eth_hotplug_and_priority_switch() {
    let Some(st) = spawn_full_stack().await else {
        return;
    };

    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(5),
        "initial cellular",
        |w| w["active_wan"] == "cellular",
    )
    .await;

    st.sim_wan(json!({
        "eth_plugged": true,
        "usb_role": "dfp",
        "eth_speed_mbps": 1000,
        "eth_duplex": "full",
        "eth_inet_ok": true
    }))
    .await;

    let pol = st
        .req(
            Method::PUT,
            "/api/wan/policy",
            Some(json!({
                "mode": "auto_failover",
                "priority": ["ethernet", "cellular", "wifi"]
            })),
        )
        .await;
    assert!(pol.status().is_success(), "policy update failed");

    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(6),
        "ethernet active",
        |w| {
            w["active_wan"] == "ethernet"
                && w["active_iface"] == "eth0"
                && w["ethernet"]["carrier"] == true
                && w["ethernet"]["usb_role"] == "dfp"
                && w["ethernet"]["speed_mbps"] == 1000
        },
    )
    .await;
    wait_json(
        &st,
        "/api/status",
        Duration::from_secs(5),
        "status ethernet",
        |s| s["active_wan"] == "ethernet" && s["ethernet_role"] == "wan",
    )
    .await;
}

#[tokio::test]
async fn scenario_c_eth_lan_tether_mutual_exclusion_rndis_and_quiet_ap() {
    let Some(st) = spawn_full_stack().await else {
        return;
    };

    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(5),
        "initial cellular",
        |w| w["active_wan"] == "cellular",
    )
    .await;

    // Switch eth0 to lan_tether with Quiet AP enabled alongside active rndis0.
    assert!(st
        .req(
            Method::PUT,
            "/api/wan/ethernet/role",
            Some(json!({ "role": "lan_tether", "quiet_ap": true })),
        )
        .await
        .status()
        .is_success());

    let wan = wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(5),
        "lan_tether + quiet_ap",
        |w| {
            w["ethernet"]["role"] == "lan_tether"
                && w["ethernet"]["quiet_ap"] == true
                && w["ethernet"]["rndis_up"] == true
        },
    )
    .await;
    assert_eq!(wan["active_wan"], "cellular");

    // Mutual exclusion: ethernet_only is rejected with 409 Conflict while lan_tether is active.
    let eth_only = json!({
        "mode": "ethernet_only",
        "priority": ["ethernet", "cellular", "wifi"]
    });
    assert_eq!(
        st.req(Method::PUT, "/api/wan/policy", Some(eth_only.clone()))
            .await
            .status()
            .as_u16(),
        409
    );

    wait_shim(
        &st,
        Duration::from_secs(5),
        "dumpsys",
        &["tethering"],
        |out| out.contains("eth0 - TetheredState"),
    )
    .await;
    wait_shim(
        &st,
        Duration::from_secs(5),
        "ip",
        &["-4", "rule", "show"],
        |out| out.contains("18000: from all iif eth0 lookup ccmni1"),
    )
    .await;
    assert_eq!(
        fs::read_to_string(st.sysfs_root.join("class/net/ap0/operstate"))
            .unwrap()
            .trim(),
        "down"
    );
    assert!(shim_stdout(&st.bin_dir, "hostapd_cli", &["status"]).contains("state=DISABLED"));

    // Restore role=wan, quiet_ap=false -> ap0 returns up; locking ethernet_only now succeeds
    // and switching back to lan_tether is rejected with 409.
    assert!(st
        .req(
            Method::PUT,
            "/api/wan/ethernet/role",
            Some(json!({ "role": "wan", "quiet_ap": false })),
        )
        .await
        .status()
        .is_success());
    assert_eq!(
        fs::read_to_string(st.sysfs_root.join("class/net/ap0/operstate"))
            .unwrap()
            .trim(),
        "up"
    );
    assert!(st
        .req(Method::PUT, "/api/wan/policy", Some(eth_only))
        .await
        .status()
        .is_success());
    assert_eq!(
        st.req(
            Method::PUT,
            "/api/wan/ethernet/role",
            Some(json!({ "role": "lan_tether" })),
        )
        .await
        .status()
        .as_u16(),
        409
    );
}

#[tokio::test]
async fn scenario_d_captive_portal_detection_and_assist() {
    let Some(st) = spawn_full_stack().await else {
        return;
    };

    // Enable DoH so :53 redirect rule is installed.
    assert!(st
        .req(
            Method::PUT,
            "/api/services/doh",
            Some(json!({ "enabled": true, "provider": "cloudflare" })),
        )
        .await
        .status()
        .is_success());
    wait_shim(
        &st,
        Duration::from_secs(5),
        "iptables",
        &["-w", "5", "-t", "nat", "-S", "PREROUTING"],
        |out| out.contains("--dport 53") && out.contains("REDIRECT"),
    )
    .await;

    // Lock wifi_only and connect SimHotel_24G.
    assert!(st
        .req(
            Method::PUT,
            "/api/wan/policy",
            Some(json!({
                "mode": "wifi_only",
                "priority": ["wifi", "ethernet", "cellular"]
            })),
        )
        .await
        .status()
        .is_success());
    assert!(st
        .req(
            Method::POST,
            "/api/wan/wifi/connect",
            Some(json!({
                "ssid": "SimHotel_24G",
                "security": "wpa2",
                "passphrase": "TestPassword99",
                "save_profile": true
            })),
        )
        .await
        .status()
        .is_success());
    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(5),
        "wifi active",
        |w| w["active_wan"] == "wifi",
    )
    .await;

    // Trigger captive portal -> pauses DoH :53 redirect while preserving doh_enabled=true.
    st.sim_wan(json!({ "wifi_captive": true, "wifi_inet_ok": false }))
        .await;
    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(5),
        "captive detected",
        |w| w["captive_portal"]["state"] == "detected",
    )
    .await;
    wait_json(
        &st,
        "/api/status",
        Duration::from_secs(5),
        "status captive active",
        |s| s["captive_portal_active"] == true,
    )
    .await;
    wait_shim(
        &st,
        Duration::from_secs(5),
        "iptables",
        &["-w", "5", "-t", "nat", "-S", "PREROUTING"],
        |out| !out.contains("REDIRECT"),
    )
    .await;
    assert_eq!(st.get_json("/api/services/doh").await["enabled"], true);

    // Explicit Captive Portal Assist activates countdown timer.
    let assist = st
        .req(
            Method::POST,
            "/api/wan/captive-portal/assist",
            Some(json!({ "enabled": true, "ttl_s": 60 })),
        )
        .await;
    assert!(assist.status().is_success());
    let assist_body: Value = assist.json().await.unwrap();
    assert_eq!(assist_body["captive_portal"]["state"], "assist_active");
    assert!(
        assist_body["captive_portal"]["assist_remaining_s"]
            .as_u64()
            .unwrap()
            > 0
    );

    // Clear captive portal -> restores DoH :53 redirect while preserving doh_enabled=true.
    st.sim_wan(json!({ "wifi_captive": false, "wifi_inet_ok": true }))
        .await;
    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(5),
        "captive cleared",
        |w| w["captive_portal"]["state"] == "clear",
    )
    .await;
    wait_json(
        &st,
        "/api/status",
        Duration::from_secs(5),
        "status captive cleared",
        |s| s["captive_portal_active"] == false,
    )
    .await;
    wait_shim(
        &st,
        Duration::from_secs(5),
        "iptables",
        &["-w", "5", "-t", "nat", "-S", "PREROUTING"],
        |out| out.contains("--dport 53") && out.contains("REDIRECT"),
    )
    .await;
    assert_eq!(st.get_json("/api/services/doh").await["enabled"], true);
}

#[tokio::test]
async fn scenario_e_eth_static_ip_and_wan_mac_clone() {
    let Some(st) = spawn_full_stack().await else {
        return;
    };

    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(5),
        "initial cellular",
        |w| w["active_wan"] == "cellular",
    )
    .await;
    st.sim_wan(json!({ "eth_plugged": true, "usb_role": "dfp", "eth_inet_ok": true }))
        .await;
    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(6),
        "eth0 plugged",
        |w| w["ethernet"]["carrier"] == true,
    )
    .await;

    // Static IP on eth0 -> updates status, ip addr, and connectivity; then restore DHCP.
    let static_resp = st
        .req(
            Method::PUT,
            "/api/wan/ethernet/ip",
            Some(json!({
                "mode": "static",
                "ipv4_cidr": "192.168.10.2/24",
                "gateway": "192.168.10.1",
                "dns_servers": ["1.1.1.1", "9.9.9.9"],
                "domains": "home.arpa"
            })),
        )
        .await;
    assert!(static_resp.status().is_success());
    let static_wan: Value = static_resp.json().await.unwrap();
    assert_eq!(static_wan["ethernet"]["ip_config"]["mode"], "static");
    assert_eq!(
        static_wan["ethernet"]["ip_config"]["ipv4_cidr"],
        "192.168.10.2/24"
    );

    wait_json(
        &st,
        "/api/wan",
        Duration::from_secs(5),
        "eth0 reports static ip",
        |w| {
            w["sources"]["ethernet"]["ip"] == "192.168.10.2"
                && w["sources"]["ethernet"]["dns_count"] == 2
        },
    )
    .await;

    let dhcp_resp = st
        .req(
            Method::PUT,
            "/api/wan/ethernet/ip",
            Some(json!({ "mode": "dhcp" })),
        )
        .await;
    assert!(dhcp_resp.status().is_success());
    assert_eq!(
        dhcp_resp.json::<Value>().await.unwrap()["ethernet"]["ip_config"]["mode"],
        "dhcp"
    );

    // Clone eth0 MAC, verify sysfs, then restore factory MAC.
    let eth_clone = st
        .req(
            Method::PUT,
            "/api/wan/mac",
            Some(json!({ "source": "ethernet", "mac": "02:00:00:00:00:ab" })),
        )
        .await;
    assert!(eth_clone.status().is_success());
    assert_eq!(
        eth_clone.json::<Value>().await.unwrap()["ethernet"]["mac_clone"],
        "02:00:00:00:00:ab"
    );
    assert_eq!(
        fs::read_to_string(st.sysfs_root.join("class/net/eth0/address"))
            .unwrap()
            .trim(),
        "02:00:00:00:00:ab"
    );

    let eth_restore = st
        .req(
            Method::PUT,
            "/api/wan/mac",
            Some(json!({ "source": "ethernet", "mac": null })),
        )
        .await;
    assert!(eth_restore.status().is_success());
    assert!(eth_restore.json::<Value>().await.unwrap()["ethernet"]["mac_clone"].is_null());
    assert_eq!(
        fs::read_to_string(st.sysfs_root.join("class/net/eth0/address"))
            .unwrap()
            .trim(),
        "02:00:00:00:00:21"
    );

    // Clone wlan0 MAC -> connect Wi-Fi records disable_mac_rand -> restore factory MAC.
    assert!(st
        .req(
            Method::PUT,
            "/api/wan/mac",
            Some(json!({ "source": "wifi", "mac": "02:00:00:00:00:cd" })),
        )
        .await
        .status()
        .is_success());
    assert_eq!(
        fs::read_to_string(st.sysfs_root.join("class/net/wlan0/address"))
            .unwrap()
            .trim(),
        "02:00:00:00:00:cd"
    );
    assert!(st
        .req(
            Method::POST,
            "/api/wan/wifi/connect",
            Some(json!({
                "ssid": "SimHotel_24G",
                "security": "wpa2",
                "passphrase": "TestPassword99",
                "save_profile": true
            })),
        )
        .await
        .status()
        .is_success());
    let sim_wan: Value = st
        .http
        .get(format!("{}/_sim/wan", st.ctrl_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sim_wan["wifi_disable_mac_rand"], true);

    assert!(st
        .req(
            Method::PUT,
            "/api/wan/mac",
            Some(json!({ "source": "wifi", "mac": null })),
        )
        .await
        .status()
        .is_success());
    assert_eq!(
        fs::read_to_string(st.sysfs_root.join("class/net/wlan0/address"))
            .unwrap()
            .trim(),
        "02:00:00:00:00:22"
    );
}
