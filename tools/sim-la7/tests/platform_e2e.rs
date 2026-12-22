#![cfg(unix)]

mod common;

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use common::{pick_port, spawn_stack, TestStack};
use linklan_types::{
    NetDiagnosticsResponse, PluginState, PluginsListResponse, VpnListResponse,
    WireGuardConfigStatus,
};
use reqwest::header::{AUTHORIZATION, COOKIE, LOCATION, SET_COOKIE};
use reqwest::{Method, Response, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sim_la7::shims::ShimLedger;

const PID: &str = "echo-demo";
const LOG_SECRET: &str = "supersecretvalue";
const CFG_SECRET: &str = "raw-plugin-cfg-secret-123";
const ADMIN_PW: &str = "PlatformE2ePass123!";

async fn proxy_get(st: &TestStack, sub: &str) -> Response {
    let u = format!("{}/plugins/{PID}/{sub}", st.base_url);
    let auth = format!("Bearer {}", st.token);
    st.http
        .get(u)
        .header(COOKIE, &st.cookie)
        .header(AUTHORIZATION, auth)
        .send()
        .await
        .unwrap()
}

fn write_plugin(data_dir: &Path) -> String {
    let dir = data_dir.join("plugins").join(PID).join("bin");
    fs::create_dir_all(&dir).unwrap();
    let py = format!(
        concat!(
            "import json,signal,sys\n",
            "from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer\n",
            "class H(BaseHTTPRequestHandler):\n",
            "    def log_message(self,*a): pass\n",
            "    def do_GET(self):\n",
            "        self.send_response(302 if self.path=='/redirect' else 200)\n",
            "        self.send_header('Set-Cookie','linklan_session=evil; Path=/')\n",
            "        if self.path=='/redirect':\n",
            "            self.send_header('Location','/next')\n",
            "            self.send_header('Content-Length','0')\n",
            "            return self.end_headers()\n",
            "        b=json.dumps({{'path':self.path,'headers':{{k.lower():v for k,v in self.headers.items()}}}}).encode()\n",
            "        self.send_header('Content-Type','application/json')\n",
            "        self.send_header('Content-Length',str(len(b)))\n",
            "        self.end_headers(); self.wfile.write(b)\n",
            "class S(ThreadingHTTPServer): allow_reuse_address=True\n",
            "signal.signal(signal.SIGTERM,lambda *_:sys.exit(0))\n",
            "srv=S(('127.0.0.1',int(sys.argv[1])),H)\n",
            "print('echo-demo ready token={}',flush=True)\n",
            "try: srv.serve_forever(poll_interval=0.02)\n",
            "except SystemExit: pass\n",
            "finally: srv.server_close()\n"
        ),
        LOG_SECRET
    );
    let script = format!("#!/bin/sh\nexec python3 -u - \"$1\" <<'PY'\n{py}PY\n");
    let bin = dir.join("plugin.sh");
    fs::write(&bin, &script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    hex::encode(Sha256::digest(script.as_bytes()))
}

async fn test_plugins(st: &TestStack) {
    let ui = loop {
        let p = pick_port();
        if p >= 1024 && p != 9090 && !st.ports.contains(&p) {
            break p;
        }
    };
    let sha = write_plugin(&st.p("data"));
    let toml = format!(
        "id = \"{PID}\"\nname = \"Echo Demo\"\nversion = \"1.0.0\"\nbinary = \"bin/plugin.sh\"\n\
         sha256 = \"{sha}\"\nargs = [\"{ui}\"]\ncapabilities = [\"ui_proxy\"]\nui_port = {ui}\n\
         [[config_fields]]\nkey = \"api_token\"\nlabel = \"API Token\"\nfield_type = \"secret\"\n\
         [[config_fields]]\nkey = \"greeting\"\nlabel = \"Greeting\"\nfield_type = \"string\"\n"
    );
    let api = format!("/api/plugins/{PID}");
    assert_eq!(
        st.req(
            Method::POST,
            "/api/plugins",
            Some(json!({ "manifest_toml": toml }))
        )
        .await
        .status(),
        StatusCode::CREATED
    );
    assert_eq!(
        st.req(Method::POST, &format!("{api}/start"), None)
            .await
            .status(),
        StatusCode::OK
    );
    let deadline = Instant::now() + Duration::from_secs(8);
    let (mut logs, mut rss) = (Vec::new(), None);
    while Instant::now() < deadline {
        let list: PluginsListResponse =
            serde_json::from_value(st.get_json("/api/plugins").await).unwrap();
        if let Some(p) = list.plugins.iter().find(|p| p.manifest.id == PID) {
            assert_eq!(p.status.state, PluginState::Running);
            rss = p.status.rss_bytes;
        }
        let body = st.get_json(&format!("{api}/logs")).await;
        let lines = body["lines"].as_array().unwrap();
        if lines
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s.contains("echo-demo ready")))
        {
            logs = lines
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(rss.is_some_and(|n| n > 0), "rss={rss:?}");
    assert!(!logs.is_empty() && logs.iter().all(|l| !l.contains(LOG_SECRET)));
    assert!(
        logs.iter().any(|l| l.contains("token=[REDACTED]")),
        "logs={logs:?}"
    );
    let cp = format!("{api}/config");
    let cv = json!({ "values": { "api_token": CFG_SECRET, "greeting": "hi" } });
    let put = st.req(Method::PUT, &cp, Some(cv)).await;
    assert_eq!(put.status(), StatusCode::OK);
    assert!(!put.text().await.unwrap().contains(CFG_SECRET));
    let raw = st.req(Method::GET, &cp, None).await.text().await.unwrap();
    let cfg: Value = serde_json::from_str(&raw).unwrap();
    assert!(!raw.contains(CFG_SECRET) && cfg["secret_present"]["api_token"] == true);
    assert!(cfg["values"]["greeting"] == "hi" && cfg["values"]["api_token"] != CFG_SECRET);
    let hu = format!("{}/plugins/{PID}/hello", st.base_url);
    assert_eq!(
        st.http.get(hu).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let h = proxy_get(st, "hello").await;
    assert!(h.status() == StatusCode::OK && h.headers().get(SET_COOKIE).is_none());
    let hj: Value = h.json().await.unwrap();
    assert!(hj["path"] == "/hello" && hj["headers"].get("cookie").is_none());
    assert!(hj["headers"].get("authorization").is_none());
    let rd = proxy_get(st, "redirect").await;
    assert!(rd.status() == StatusCode::FOUND && rd.headers().get(SET_COOKIE).is_none());
    let loc = rd.headers().get(LOCATION).and_then(|v| v.to_str().ok());
    assert_eq!(loc, Some("/plugins/echo-demo/next"));
    let stop: Value = st
        .req(Method::POST, &format!("{api}/stop"), None)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(stop["status"]["state"], "stopped");
    assert_eq!(
        st.req(Method::DELETE, &api, None).await.status(),
        StatusCode::NO_CONTENT
    );
    assert!(!st.p("data").join("plugins").join(PID).exists());
}

async fn test_vpn_diag_bootstrap(st: &TestStack) {
    let (pk, peer, psk) = (
        STANDARD.encode([0x11u8; 32]),
        STANDARD.encode([0x22u8; 32]),
        STANDARD.encode([0x33u8; 32]),
    );
    let wg = |k: Option<&str>, s: Option<&str>, mtu: u16| {
        let mut o = json!({
            "endpoint": "198.51.100.10:51820", "interface_address": "10.9.0.2/32",
            "peer_public_key": peer, "private_key": k, "allowed_ips": ["0.0.0.0/0"],
            "mtu": mtu, "persistent_keepalive": 25, "enabled": false, "auto_start": false
        });
        if let Some(v) = s {
            o["preshared_key"] = json!(v);
        }
        o
    };
    for (m, b, mtu) in [
        (Method::PUT, Some(wg(Some(&pk), Some(&psk), 1420)), 1420),
        (Method::GET, None, 1420),
        (Method::PUT, Some(wg(None, None, 1380)), 1380),
    ] {
        let r = st.req(m, "/api/vpn/wireguard", b).await;
        assert_eq!(r.status(), StatusCode::OK);
        let raw = r.text().await.unwrap();
        assert!(!raw.contains(&pk) && !raw.contains(&psk));
        let v: WireGuardConfigStatus = serde_json::from_str(&raw).unwrap();
        assert!(v.private_key_configured && v.preshared_key_configured);
        assert_eq!(v.mtu, Some(mtu));
    }
    let vpn: VpnListResponse = serde_json::from_value(st.get_json("/api/vpn").await).unwrap();
    assert!(vpn.backends.iter().any(|b| b.id == "wireguard"));
    let d: NetDiagnosticsResponse =
        serde_json::from_value(st.get_json("/api/diagnostics/net").await).unwrap();
    assert!(!d.timestamp.is_empty());
    let boot = st.get_json("/api/bootstrap").await;
    let caps = boot["capabilities"].as_array().expect("capabilities");
    for c in [
        "plugins",
        "vpn_wireguard",
        "dns_coordinator",
        "net_diagnostics",
        "boot_stub_callback_ipc",
    ] {
        assert!(caps.iter().any(|x| x == c), "missing {c}");
    }
}

async fn test_boot_stub_ipc(st: &TestStack) {
    let url = format!("{}/_internal/boot-stub/reply", st.base_url);
    let stub = fs::read_to_string(st.p("data").join("stub.token")).unwrap();
    let stub = stub.trim();
    assert!(!stub.is_empty());
    for (tok, id, expected) in [
        (None, None, &[StatusCode::UNAUTHORIZED][..]),
        (
            Some("wrong"),
            None,
            &[StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN],
        ),
        (Some(stub), None, &[StatusCode::BAD_REQUEST]),
        (Some(stub), Some("unknown-id"), &[StatusCode::NOT_FOUND]),
    ] {
        let mut r = st.http.post(&url).body("{}");
        if let Some(t) = tok {
            r = r.bearer_auth(t);
        }
        if let Some(i) = id {
            r = r.header("X-Request-Id", i);
        }
        let got = r.send().await.unwrap().status();
        assert!(expected.contains(&got), "got {got}, expected {expected:?}");
    }
}

#[tokio::test]
async fn platform_e2e_plugins_vpn_ipc_and_zero_diff_uninstall() {
    let Some(mut st) = spawn_stack("platform-e2e", ADMIN_PW, "400", true).await else {
        return;
    };
    test_plugins(&st).await;
    test_vpn_diag_bootstrap(&st).await;
    test_boot_stub_ipc(&st).await;
    let (data, sysfs, bin, state) = (st.p("data"), st.p("sysfs"), st.p("bin"), st.p("shims.json"));
    let leftover = data.join("plugins/leftover/state");
    fs::create_dir_all(&leftover).unwrap();
    let mut sleeper = Command::new("sleep").arg("60").spawn().unwrap();
    fs::write(leftover.join("plugin.pid"), format!("{}\n", sleeper.id())).unwrap();
    let debloat_deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let d = st.get_json("/api/system/debloat").await;
        let ready = d["targets"].as_array().is_some_and(|targets| {
            targets
                .iter()
                .filter(|t| t["tier"].as_u64().is_some_and(|tier| tier <= 2))
                .all(|t| t["disabled"] == true)
        });
        if ready {
            break;
        }
        assert!(
            Instant::now() < debloat_deadline,
            "debloat reconcile timeout: {d}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    st.stop_agent();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/api/scripts/uninstall.sh");
    let out = Command::new("bash")
        .arg(script)
        .args([
            "--data-dir",
            data.to_str().unwrap(),
            "--sysfs-root",
            sysfs.to_str().unwrap(),
            "--bin-dir",
            bin.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let killed_by_uninstall = sleeper.try_wait().ok().flatten().is_some();
    if !killed_by_uninstall {
        let _ = sleeper.kill();
    }
    let _ = sleeper.wait();
    assert!(
        out.status.success(),
        "uninstall.sh: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        killed_by_uninstall,
        "uninstall.sh did not stop leftover plugin.pid"
    );
    assert!(!data.exists(), "data_dir remained after uninstall");
    for (rel, expected) in [
        ("devices/platform/charger/enable_sc", "0"),
        ("devices/platform/charger/sc_etime", "80000"),
        ("devices/platform/charger/sc_tuisoc", "80"),
    ] {
        assert_eq!(
            fs::read_to_string(sysfs.join(rel)).unwrap().trim(),
            expected
        );
    }
    let diff = ShimLedger::load(&state)
        .unwrap()
        .diff_baseline(Some(&sysfs));
    assert!(diff.is_clean(), "non-clean baseline diff: {diff:?}");
}
