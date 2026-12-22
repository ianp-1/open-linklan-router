#![allow(dead_code)]

use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use reqwest::{
    header::{COOKIE, ORIGIN, SET_COOKIE},
    Method, Response, StatusCode,
};
use serde_json::{json, Value};
use sim_la7::control::{start_serve, RunningServe, ServeConfig};
use sim_la7::{fixtures::Fixtures, ota::OtaBehavior};

pub struct TestStack {
    pub dir: tempfile::TempDir,
    pub sim: RunningServe,
    pub agent: Option<Child>,
    pub base_url: String,
    pub ctrl_url: String,
    pub bin_dir: PathBuf,
    pub sysfs_root: PathBuf,
    pub cookie: String,
    pub token: String,
    pub ports: [u16; 2],
    pub http: reqwest::Client,
}

impl TestStack {
    pub fn p(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn stop_agent(&mut self) {
        if let Some(mut child) = self.agent.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub async fn req(&self, method: Method, path: &str, body: Option<Value>) -> Response {
        let mut r = self
            .http
            .request(method, format!("{}{path}", self.base_url))
            .bearer_auth(&self.token);
        if let Some(v) = body {
            r = r.json(&v);
        }
        r.send().await.unwrap()
    }

    pub async fn get_json(&self, path: &str) -> Value {
        let resp = self.req(Method::GET, path, None).await;
        assert!(
            resp.status().is_success(),
            "GET {path} failed: {}",
            resp.status()
        );
        resp.json().await.unwrap()
    }

    pub async fn sim_wan(&self, patch: Value) {
        let resp = self
            .http
            .post(format!("{}/_sim/wan", self.ctrl_url))
            .json(&patch)
            .send()
            .await
            .unwrap();
        assert!(
            resp.status().is_success(),
            "POST /_sim/wan failed: {}",
            resp.status()
        );
    }
}

impl Drop for TestStack {
    fn drop(&mut self) {
        self.stop_agent();
        if std::thread::panicking() {
            let err = fs::read_to_string(self.p("agent.stderr")).unwrap_or_default();
            if !err.trim().is_empty() {
                eprintln!("=== linklan-agent stderr ===\n{err}=== end stderr ===");
            }
        }
        self.sim.shutdown();
    }
}

pub fn pick_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .unwrap()
        .port()
}

pub fn find_agent_bin() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LINKLAN_AGENT_BIN")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(p);
    }
    let target_dir = std::env::current_exe().ok()?.parent()?.parent()?.to_owned();
    let up = target_dir.parent()?;
    [
        target_dir.join("linklan-agent"),
        up.join("debug/linklan-agent"),
        up.join("release/linklan-agent"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

pub async fn spawn_stack(
    suite: &str,
    password: &str,
    wan_probe_ms: &str,
    no_redirect: bool,
) -> Option<TestStack> {
    spawn_stack_with_env(suite, password, wan_probe_ms, no_redirect, &[]).await
}

pub async fn spawn_stack_with_env(
    suite: &str,
    password: &str,
    wan_probe_ms: &str,
    no_redirect: bool,
    extra_env: &[(&str, &str)],
) -> Option<TestStack> {
    let Some(agent_bin) = find_agent_bin() else {
        eprintln!("skipping {suite}: linklan-agent binary not built");
        return None;
    };
    let dir = tempfile::tempdir().unwrap();
    let r = |n: &str| dir.path().join(n);
    let (sysfs_root, bin_dir, state_file, data_dir) =
        (r("sysfs"), r("bin"), r("shims.json"), r("data"));
    let (rild_socket, dnsmasq_leases, softap_xml) = (
        r("rild.sock"),
        r("dnsmasq.leases"),
        r("WifiConfigStoreSoftAp.xml"),
    );
    let (hostapd_ctrl_dir, ca_der, pubkey_out, stderr_path) = (
        r("hostapd-ctrl"),
        r("smdp-ca.der"),
        r("ota-pubkey.hex"),
        r("agent.stderr"),
    );
    fs::create_dir_all(&data_dir).unwrap();

    let (agent_port, doh_port) = (pick_port(), pick_port());
    let base_url = format!("http://127.0.0.1:{agent_port}");
    let cfg = ServeConfig {
        rild_socket: rild_socket.clone(),
        sysfs_root: sysfs_root.clone(),
        bin_dir: bin_dir.clone(),
        state_file: state_file.clone(),
        dnsmasq_leases: dnsmasq_leases.clone(),
        softap_xml: softap_xml.clone(),
        hostapd_ctrl_dir: hostapd_ctrl_dir.clone(),
        smdp_listen: "127.0.0.1:0".parse().unwrap(),
        ca_der_out: Some(ca_der.clone()),
        ota_listen: "127.0.0.1:0".parse().unwrap(),
        ota_behavior: OtaBehavior::Valid,
        pubkey_out: Some(pubkey_out),
        control_listen: "127.0.0.1:0".parse().unwrap(),
        agent_url: Some(base_url.clone()),
        data_dir: Some(data_dir.clone()),
        sim_slot: 1,
        tick_ms: 100,
    };
    let sim = start_serve(
        cfg,
        Fixtures::bundled().unwrap(),
        Path::new(env!("CARGO_BIN_EXE_sim-la7")),
    )
    .await
    .unwrap();
    let ctrl_url = format!("http://{}", sim.control_addr);

    let mut cmd = Command::new(&agent_bin);
    for (k, v) in [
        ("--listen", format!("127.0.0.1:{agent_port}")),
        ("--doh-listen", format!("127.0.0.1:{doh_port}")),
        ("--rild-socket", rild_socket.display().to_string()),
        ("--sysfs-root", sysfs_root.display().to_string()),
        ("--bin-dir", bin_dir.display().to_string()),
        ("--data-dir", data_dir.display().to_string()),
        ("--dnsmasq-leases", dnsmasq_leases.display().to_string()),
        ("--softap-xml", softap_xml.display().to_string()),
        ("--hostapd-ctrl-dir", hostapd_ctrl_dir.display().to_string()),
        ("--smdp-url", sim.smdp_url.clone()),
        ("--ca-der", ca_der.display().to_string()),
        ("--wan-probe-interval-ms", wan_probe_ms.to_owned()),
        ("--otlp-endpoint", "off".to_owned()),
    ] {
        cmd.args([k, &v]);
    }
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    cmd.arg("--allow-lan-hosts")
        .env("PATH", path_env)
        .env("LINKLAN_FAST_SYNC", "1")
        .env("SIM_LA7_STATE_FILE", &state_file)
        .env("SIM_LA7_SOFTAP_XML", &softap_xml)
        .env("SIM_LA7_SYSFS_ROOT", &sysfs_root);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut agent = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::from(fs::File::create(&stderr_path).unwrap()))
        .spawn()
        .expect("spawn linklan-agent");

    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10));
    if no_redirect {
        builder = builder.redirect(reqwest::redirect::Policy::none());
    }
    let http = builder.build().unwrap();

    let deadline = Instant::now() + Duration::from_secs(15);
    let health_url = format!("{base_url}/api/health");
    loop {
        if let Ok(Some(st)) = agent.try_wait() {
            sim.shutdown();
            let log = fs::read_to_string(&stderr_path).unwrap_or_default();
            panic!("linklan-agent exited early ({st})\nstderr:\n{log}");
        }
        if let Ok(tok) = fs::read_to_string(data_dir.join("lcd.token")) {
            let tok = tok.trim();
            if !tok.is_empty()
                && http
                    .get(&health_url)
                    .timeout(Duration::from_secs(3))
                    .bearer_auth(tok)
                    .send()
                    .await
                    .is_ok_and(|x| x.status().is_success())
            {
                break;
            }
        }
        if Instant::now() >= deadline {
            let _ = agent.kill();
            let _ = agent.wait();
            sim.shutdown();
            let log = fs::read_to_string(&stderr_path).unwrap_or_default();
            panic!("linklan-agent health timeout\nstderr:\n{log}");
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    let pw = json!({ "password": password });
    let s = http
        .post(format!("{base_url}/api/auth/setup"))
        .json(&pw)
        .send()
        .await
        .unwrap();
    assert_eq!(s.status(), StatusCode::CREATED);
    let l = http
        .post(format!("{base_url}/api/auth/login"))
        .json(&pw)
        .send()
        .await
        .unwrap();
    assert_eq!(l.status(), StatusCode::OK);
    let cookie = l.headers()[SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let tv: Value = http
        .post(format!("{base_url}/api/auth/tokens"))
        .header(COOKIE, &cookie)
        .header(ORIGIN, &base_url)
        .json(&json!({ "label": suite }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = tv["token"].as_str().unwrap().to_string();

    Some(TestStack {
        dir,
        sim,
        agent: Some(agent),
        base_url,
        ctrl_url,
        bin_dir,
        sysfs_root,
        cookie,
        token,
        ports: [agent_port, doh_port],
        http,
    })
}
