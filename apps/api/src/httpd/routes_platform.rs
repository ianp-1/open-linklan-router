use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};

use crate::clock::now_rfc3339;
use crate::error::AppResult;
use crate::types::{CommandAuditEntryDto, NetDiagnosticsResponse};

use super::auth::Authed;
use super::{routes_plugins, routes_vpn, HttpContext};

pub fn router() -> Router<HttpContext> {
    Router::new()
        .merge(routes_plugins::router())
        .merge(routes_vpn::router())
        .route("/api/diagnostics/net", get(get_net_diagnostics))
}

pub async fn get_net_diagnostics(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<NetDiagnosticsResponse>> {
    let (net_plane, dns) = tokio::join!(
        ctx.app.net.routing.inspect_net_plane(),
        ctx.app.net.dns_coord.snapshot(),
    );
    let recent_commands = ctx
        .app
        .runner
        .audit_snapshot()
        .into_iter()
        .map(CommandAuditEntryDto::from)
        .collect();
    let plugins = ctx.app.plugins.summaries();
    Ok(Json(NetDiagnosticsResponse {
        net_plane,
        dns,
        recent_commands,
        plugins,
        timestamp: now_rfc3339(),
    }))
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;

    use base64::{engine::general_purpose::STANDARD, Engine};
    use reqwest::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN, SET_COOKIE};
    use reqwest::StatusCode;
    use ring::digest::{digest as sha256_digest, SHA256};
    use serde_json::{json, Value};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::boot_stub_ipc::BootStubCallbackHub;
    use crate::httpd::spawn_test_server;
    use crate::plugins::{AGENT_LISTEN_PORT, DEFAULT_MAX_BODY_BYTES, MIN_UNPRIVILEGED_PORT};
    use crate::test_support::{test_app_state, write_sh_stubs};

    async fn setup_cookie(client: &reqwest::Client, base: &str) -> String {
        let r = client
            .post(format!("{base}/api/auth/setup"))
            .json(&json!({ "password": "correcthorsebattery" }))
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
    async fn boot_stub_reply_validates_auth_header_and_delivers_payload() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut state, tokens) = test_app_state(tmp.path());
        let hub = Arc::new(BootStubCallbackHub::new());
        state.runner = state.runner.with_callback_hub(
            hub.clone(),
            "http://127.0.0.1:9090/_internal/boot-stub/reply",
        );
        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("{base}/_internal/boot-stub/reply");

        assert_eq!(
            client.post(&url).body("{}").send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .post(&url)
                .header("x-test-peer", "192.168.43.25")
                .header(AUTHORIZATION, format!("Bearer {}", tokens.stub_token))
                .body("{}")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .post(&url)
                .header(AUTHORIZATION, format!("Bearer {}", tokens.stub_token))
                .body("{}")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            client
                .post(&url)
                .header(AUTHORIZATION, format!("Bearer {}", tokens.stub_token))
                .header("x-request-id", "unknown-id")
                .body("{}")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );

        let (req_id, rx) = hub.register().unwrap();
        let r = client
            .post(&url)
            .header(AUTHORIZATION, format!("Bearer {}", tokens.stub_token))
            .header("x-request-id", &req_id)
            .body(r#"{"ok":true}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::NO_CONTENT);
        assert_eq!(rx.await.unwrap(), r#"{"ok":true}"#);
        handle.abort();
    }

    #[tokio::test]
    async fn plugins_lifecycle_config_proxy_auth_and_body_limit() {
        let upstream = loop {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            if port >= MIN_UNPRIVILEGED_PORT && port != AGENT_LISTEN_PORT {
                break l;
            }
        };
        let port = upstream.local_addr().unwrap().port();
        let srv = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut s, _)) = upstream.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let line = String::from_utf8_lossy(&buf[..n])
                    .lines()
                    .next()
                    .unwrap_or("/")
                    .to_string();
                let body = json!({ "line": line }).to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let (state, _) = test_app_state(tmp.path());
        let pdir = state.plugins.plugins_dir().join("demo");
        fs::create_dir_all(pdir.join("bin")).unwrap();
        let script =
            b"#!/bin/sh\necho ready token=topsecret\ntrap 'exit 0' TERM\nsleep 30 &\nwait $!\n";
        let bin_path = pdir.join("bin/plugin.sh");
        fs::write(&bin_path, script).unwrap();
        fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).unwrap();
        let sha = hex::encode(sha256_digest(&SHA256, script).as_ref());

        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let cookie = setup_cookie(&client, &base).await;
        let manifest_toml = format!(
            "id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\nbinary = \"bin/plugin.sh\"\n\
             sha256 = \"{sha}\"\ncapabilities = [\"ui_proxy\"]\nui_port = {port}\n\
             [[config_fields]]\nkey = \"api_key\"\nlabel = \"Key\"\nfield_type = \"secret\"\n"
        );

        let r = client
            .post(format!("{base}/api/plugins"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({ "manifest_toml": manifest_toml }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::CREATED);

        let cfg_r = client
            .put(format!("{base}/api/plugins/demo/config"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({ "values": { "api_key": "raw-plugin-secret" } }))
            .send()
            .await
            .unwrap();
        assert_eq!(cfg_r.status(), StatusCode::OK);
        let cfg_txt = cfg_r.text().await.unwrap();
        assert!(!cfg_txt.contains("raw-plugin-secret"));
        assert!(cfg_txt.contains("\"api_key\":true"));

        let st = client
            .post(format!("{base}/api/plugins/demo/start"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(st.status(), StatusCode::OK);
        let detail: Value = st.json().await.unwrap();
        assert_eq!(detail["status"]["state"], "running");

        let boot: Value = client
            .get(format!("{base}/api/bootstrap"))
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(boot["status"]["active_plugin_count"], 1);
        assert!(boot["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "plugins"));

        assert_eq!(
            client
                .get(format!("{base}/plugins/demo"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .post(format!("{base}/plugins/demo/x"))
                .header(COOKIE, &cookie)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .get(format!("{base}/plugins/demo"))
                .header(COOKIE, &cookie)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        let sub: Value = client
            .get(format!("{base}/plugins/demo/ping?a=1"))
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(sub["line"].as_str().unwrap().contains("/ping?a=1"));
        assert_eq!(
            client
                .post(format!("{base}/plugins/demo/big"))
                .header(HOST, "127.0.0.1:9090")
                .header(ORIGIN, "http://127.0.0.1:9090")
                .header(COOKIE, &cookie)
                .body(vec![b'x'; DEFAULT_MAX_BODY_BYTES + 1])
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );

        let logs: Value = client
            .get(format!("{base}/api/plugins/demo/logs"))
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(logs["id"], "demo");
        assert_eq!(
            client
                .delete(format!("{base}/api/plugins/demo"))
                .header(HOST, "127.0.0.1:9090")
                .header(ORIGIN, "http://127.0.0.1:9090")
                .header(COOKIE, &cookie)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NO_CONTENT
        );
        srv.await.unwrap();
        handle.abort();
    }

    #[tokio::test]
    async fn vpn_wireguard_secret_masking_client_routes_and_net_diag() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _) = test_app_state(tmp.path());
        write_sh_stubs(state.runner.bin_dir(), &[("ip", "#!/bin/sh\nexit 0\n")]);
        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let cookie = setup_cookie(&client, &base).await;

        assert_eq!(
            client
                .post(format!("{base}/api/vpn/wireguard/up"))
                .header(HOST, "127.0.0.1:9090")
                .header(ORIGIN, "http://127.0.0.1:9090")
                .header(COOKIE, &cookie)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );

        let priv_key = STANDARD.encode([1u8; 32]);
        let pub_key = STANDARD.encode([2u8; 32]);
        let psk = STANDARD.encode([3u8; 32]);
        let r = client
            .put(format!("{base}/api/vpn/wireguard"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({
                "endpoint": "198.51.100.10:51820",
                "interface_address": "10.9.0.2/32",
                "peer_public_key": pub_key,
                "private_key": priv_key,
                "preshared_key": psk,
                "allowed_ips": ["0.0.0.0/0"],
                "mtu": 1420,
                "persistent_keepalive": 25,
                "enabled": true,
                "auto_start": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let body = r.text().await.unwrap();
        assert!(!body.contains(&priv_key) && !body.contains(&psk));
        let parsed: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["private_key_configured"], true);
        assert_eq!(parsed["preshared_key_configured"], true);

        let r2 = client
            .put(format!("{base}/api/vpn/wireguard"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({
                "endpoint": "198.51.100.11:51820",
                "interface_address": "10.9.0.2/32",
                "peer_public_key": pub_key,
                "allowed_ips": ["0.0.0.0/0"],
                "enabled": true,
                "auto_start": true
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::OK);
        let p2: Value = r2.json().await.unwrap();
        assert_eq!(p2["private_key_configured"], true);
        assert_eq!(p2["preshared_key_configured"], true);

        let cr = client
            .put(format!("{base}/api/vpn/client-routes"))
            .header(HOST, "127.0.0.1:9090")
            .header(ORIGIN, "http://127.0.0.1:9090")
            .header(COOKIE, &cookie)
            .json(&json!({ "ip": "192.168.43.20", "table": "5241" }))
            .send()
            .await
            .unwrap();
        assert_eq!(cr.status(), StatusCode::OK);
        assert_eq!(
            client
                .delete(format!("{base}/api/vpn/client-routes?ip=192.168.43.20"))
                .header(HOST, "127.0.0.1:9090")
                .header(ORIGIN, "http://127.0.0.1:9090")
                .header(COOKIE, &cookie)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            client
                .delete(format!("{base}/api/vpn/client-routes"))
                .header(HOST, "127.0.0.1:9090")
                .header(ORIGIN, "http://127.0.0.1:9090")
                .header(COOKIE, &cookie)
                .json(&json!({ "ip": "192.168.43.20", "table": "5241" }))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NO_CONTENT
        );

        let diag: Value = client
            .get(format!("{base}/api/diagnostics/net"))
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(diag["net_plane"].is_object() && diag["dns"].is_object());
        handle.abort();
    }
}
