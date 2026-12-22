use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::error::AppResult;
use crate::net::tuner::inspect_bpf_offload;
use crate::types::{
    AdblockStatus, AdblockUpdateRequest, DataplaneStatus, DataplaneUpdateRequest, WifiAcsRequest,
    WifiAcsResponse,
};

use super::auth::Authed;
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route("/api/net/dataplane", get(get_dataplane).put(put_dataplane))
        .route("/api/wifi/acs", post(post_wifi_acs))
        .route("/api/services/adblock", get(get_adblock).put(put_adblock))
}

async fn build_dataplane_status(ctx: &HttpContext) -> DataplaneStatus {
    let owners = ctx.app.net.routing.offload_owners().await;
    let (tuner, bpf_offload, qos, ttl) = tokio::join!(
        ctx.app.net.tuner.status(),
        inspect_bpf_offload(&ctx.app.runner, owners),
        ctx.app.net.qos.get_config(),
        ctx.app.net.ttl.get_config(),
    );
    DataplaneStatus {
        tuner,
        bpf_offload,
        qos,
        ttl,
    }
}

pub async fn get_dataplane(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<DataplaneStatus>> {
    Ok(Json(build_dataplane_status(&ctx).await))
}

pub async fn put_dataplane(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<DataplaneUpdateRequest>,
) -> AppResult<Json<DataplaneStatus>> {
    if req.reapply_tuner {
        let _ = ctx.app.net.tuner.apply_boot_tuning().await;
    }
    if let Some(qos_req) = req.qos {
        let _ = ctx.app.net.qos.update(qos_req).await?;
    }
    if let Some(ttl_req) = req.ttl {
        let _ = ctx.app.net.ttl.update(ttl_req).await?;
    }
    Ok(Json(build_dataplane_status(&ctx).await))
}

pub async fn post_wifi_acs(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    req: Option<Json<WifiAcsRequest>>,
) -> AppResult<Json<WifiAcsResponse>> {
    let body = req.map(|j| j.0).unwrap_or_default();
    let wan_status = ctx.app.net.wan.get_status().await?;
    let wlan0_5ghz_sta = wan_status.wifi.connected_ssid.is_some()
        && wan_status.wifi.freq_mhz.is_some_and(|f| f >= 5000);
    let resp = ctx.app.net.softap.run_acs(body, wlan0_5ghz_sta).await?;
    Ok(Json(resp))
}

pub async fn get_adblock(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<AdblockStatus>> {
    Ok(Json(ctx.app.net.doh.adblock().status()))
}

pub async fn put_adblock(
    _auth: Authed,
    State(ctx): State<HttpContext>,
    Json(req): Json<AdblockUpdateRequest>,
) -> AppResult<Json<AdblockStatus>> {
    Ok(Json(ctx.app.net.doh.adblock().update(req).await?))
}

#[cfg(all(test, unix))]
mod tests {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use reqwest::header::{COOKIE, HOST, ORIGIN, SET_COOKIE};
    use reqwest::StatusCode;
    use serde_json::{json, Value};

    use crate::httpd::spawn_test_server;
    use crate::test_support::{test_app_state, write_sh_stubs};

    async fn setup_cookie(client: &reqwest::Client, base: &str) -> String {
        let r = client
            .post(format!("{base}/api/auth/setup"))
            .json(&json!({ "password": "dataplane-test-pass-01" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::CREATED);
        r.headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }

    #[tokio::test]
    async fn dataplane_acs_adblock_wg_profiles_killswitch_and_client_policy_http_e2e() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _) = test_app_state(tmp.path());
        let xt_log = tmp.path().join("xt.log");
        let xt_stub = format!(
            "#!/bin/sh\necho \"$0 $*\" >> \"{}\"\nfor a in \"$@\"; do [ \"$a\" = \"-C\" ] && exit 1; done\nexit 0\n",
            xt_log.display()
        );
        write_sh_stubs(
            state.runner.bin_dir(),
            &[
                ("ip", "#!/bin/sh\nexit 0\n"),
                ("iptables", &xt_stub),
                ("ip6tables", &xt_stub),
                ("tc", "#!/bin/sh\nexit 0\n"),
                ("settings", "#!/bin/sh\necho 0\n"),
                ("dumpsys", "#!/bin/sh\nexit 0\n"),
                (
                    "iw",
                    "#!/bin/sh\nif [ \"$3\" = \"link\" ]; then echo 'Not connected.'; else printf 'BSS 02:00:00:00:00:01(on wlan0)\\n\\tfreq: 5745\\n\\tsignal: -44.00 dBm\\n'; fi\nexit 0\n",
                ),
                (
                    "hostapd_cli",
                    "#!/bin/sh\nif [ \"$5\" = \"status\" ]; then echo 'state=ENABLED\nchannel=149\nfreq=5745'; else echo OK; fi\nexit 0\n",
                ),
            ],
        );

        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let cookie = setup_cookie(&client, &base).await;

        // 1. GET & PUT /api/net/dataplane (QoS + TTL + Tuner)
        let dp_get: Value = client
            .get(format!("{base}/api/net/dataplane"))
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(dp_get["tuner"]["tcp_congestion"], "cubic");
        assert_eq!(dp_get["qos"]["enabled"], false);
        assert_eq!(dp_get["ttl"]["enabled"], false);

        let dp_put: Value = client
            .put(format!("{base}/api/net/dataplane"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({
                "reapply_tuner": true,
                "qos": {
                    "enabled": true,
                    "upload_mbps": 50,
                    "download_mbps": 200,
                    "wan_iface": "ccmni0",
                    "client_caps": []
                },
                "ttl": {
                    "enabled": true,
                    "ipv4_ttl": 65,
                    "ipv6_hl": 65
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(dp_put["tuner"]["applied"], true);
        assert_eq!(dp_put["qos"]["enabled"], true);
        assert_eq!(dp_put["ttl"]["enabled"], true);

        // 2. POST /api/wifi/acs
        let acs: Value = client
            .post(format!("{base}/api/wifi/acs"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({ "apply": true, "band": "5ghz" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(acs["suppressed"], false);
        assert_eq!(acs["switched"], true);

        // 3. GET & PUT /api/services/adblock
        let ab: Value = client
            .put(format!("{base}/api/services/adblock"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({
                "enabled": true,
                "local_lan_dns": true,
                "custom_deny": ["ads.example.test"],
                "custom_allow": ["ok.example.test"]
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ab["enabled"], true);
        assert!(ab["blocklist_entries"].as_u64().unwrap() > 0);

        // 4. WireGuard .conf import + profiles CRUD + secret redaction
        let priv_key = STANDARD.encode([0x41u8; 32]);
        let pub_key = STANDARD.encode([0x42u8; 32]);
        let conf = format!(
            "[Interface]\nPrivateKey = {priv_key}\nAddress = 10.66.0.2/32\nDNS = 1.1.1.1\nMTU = 1380\n\n[Peer]\nPublicKey = {pub_key}\nEndpoint = 198.51.100.55:51820\nAllowedIPs = 0.0.0.0/0, ::/0\nPersistentKeepalive = 25\n"
        );
        let imp_resp = client
            .post(format!("{base}/api/vpn/wireguard/import-conf"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({ "name": "Home WG", "conf": conf, "activate": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(imp_resp.status(), StatusCode::OK);
        let imp_txt = imp_resp.text().await.unwrap();
        assert!(!imp_txt.contains(&priv_key));
        let imp_val: Value = serde_json::from_str(&imp_txt).unwrap();
        assert_eq!(imp_val["active_profile_id"], "home-wg");
        assert_eq!(imp_val["profiles"].as_array().unwrap().len(), 1);

        // 5. PUT /api/vpn/kill-switch
        let ks_val: Value = client
            .put(format!("{base}/api/vpn/kill-switch"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({ "enabled": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ks_val["kill_switch"], true);
        let xt_calls = std::fs::read_to_string(&xt_log).unwrap();
        assert!(xt_calls.contains("LINKLAN_KILLSWITCH"));

        // 6. PUT /api/vpn/client-policy
        let pol: Value = client
            .put(format!("{base}/api/vpn/client-policy"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({
                "client_id": "ap0-aa",
                "mac": "02:aa:bb:cc:dd:ee",
                "ip": "192.168.43.25",
                "policy": "tailscale"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(pol["policy"], "tailscale");
        assert_eq!(pol["table"], "52");

        // 7. DELETE /api/vpn/wireguard/profiles/home-wg
        let del: Value = client
            .delete(format!("{base}/api/vpn/wireguard/profiles/home-wg"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(del["profiles"].as_array().unwrap().is_empty());

        handle.abort();
    }
}
