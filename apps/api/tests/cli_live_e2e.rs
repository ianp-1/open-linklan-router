use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use clap::Parser;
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
use linklan_agent::telemetry_history::TelemetryHistoryStore;
use linklan_agent::updater::OtaUpdater;
use linklan_cli::client::Client;
use linklan_cli::config::{ResolvedTarget, TokenSource, TransportKind};
use linklan_cli::error::{EXIT_AUTH, EXIT_OK};
use linklan_cli::mcp::run_mcp_io;
use linklan_cli::openapi;
use linklan_types::{AuthTokenRevokedResponse, TokenScope};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::RwLock;

fn write_node(root: &Path, rel: &str, val: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, format!("{val}\n")).unwrap();
}

fn seed_sysfs(sysfs_root: &Path) {
    for (rel, val) in [
        ("class/power_supply/battery/capacity", "82"),
        ("class/power_supply/battery/status", "Not charging"),
        ("class/power_supply/battery/voltage_now", "4300000"),
        ("class/power_supply/battery/current_now", "0"),
        ("class/power_supply/battery/temp", "322"),
        ("class/power_supply/battery/cycle_count", "7"),
        ("class/power_supply/battery/health", "Good"),
        ("class/power_supply/battery/charge_full", "2946000"),
        ("class/power_supply/battery/charge_full_design", "2940000"),
        ("devices/platform/charger/enable_sc", "1"),
        ("devices/platform/charger/sc_tuisoc", "80"),
        ("devices/platform/charger/sc_ibat_limit", "2000"),
        ("devices/platform/charger/chg1_current", "0"),
        ("devices/platform/charger/input_current", "0"),
        ("devices/platform/charger/pdc_max_watt", "13113000"),
        ("class/net/ccmni1/statistics/rx_bytes", "1000000"),
        ("class/net/ccmni1/statistics/tx_bytes", "200000"),
        ("class/net/ccmni1/statistics/rx_packets", "1000"),
        ("class/net/ccmni1/statistics/tx_packets", "400"),
    ] {
        write_node(sysfs_root, rel, val);
    }

    for (id, ty, temp) in [
        (0, "mtktsbattery", "32000"),
        (1, "mtktsAP", "35343"),
        (4, "mtktscpu", "37872"),
    ] {
        write_node(
            sysfs_root,
            &format!("class/thermal/thermal_zone{id}/type"),
            ty,
        );
        write_node(
            sysfs_root,
            &format!("class/thermal/thermal_zone{id}/temp"),
            temp,
        );
    }
}

fn build_live_app_state(dir: &Path) -> AppState {
    fs::create_dir_all(dir.join("state")).unwrap();
    fs::create_dir_all(dir.join("bin")).unwrap();
    let sysfs_root = dir.join("sys");
    seed_sysfs(&sysfs_root);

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
        "--dnsmasq-leases",
        dir.join("dnsmasq.leases").to_str().unwrap(),
        "--softap-xml",
        dir.join("softap.xml").to_str().unwrap(),
        "--hostapd-ctrl-dir",
        dir.join("hostapd-ctrl").to_str().unwrap(),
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
    let shutdown = ShutdownController::new();
    let subsystems = Arc::new(SubsystemRegistry::with_default_timeout());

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
        shutdown,
        subsystems,
        auth_tokens: Arc::new(AuthTokens {
            lcd_token: "lcd_test_tok_cli_e2e".into(),
            stub_token: "stub_test_tok_cli_e2e".into(),
        }),
    }
}

fn make_cli_client(base_url: &str, token: Option<&str>) -> Client {
    Client::from_target(
        ResolvedTarget {
            profile_name: "sim".into(),
            base_url: base_url.to_string(),
            transport: TransportKind::Sim,
            token: token.map(str::to_string),
            read_only: false,
            token_source: if token.is_some() {
                TokenSource::Env
            } else {
                TokenSource::None
            },
        },
        false,
    )
    .unwrap()
}

async fn run_mcp_session(client: Client, allow_writes: bool) -> (Vec<Value>, Value) {
    let (mut client_to_srv, srv_stdin) = tokio::io::duplex(64 * 1024);
    let (srv_stdout, client_from_srv) = tokio::io::duplex(64 * 1024);

    let srv_task = tokio::spawn(async move {
        run_mcp_io(client, allow_writes, srv_stdin, srv_stdout)
            .await
            .unwrap();
    });

    let requests = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "router_status", "arguments": {} }
        }),
    ];

    for req in &requests {
        let mut line = serde_json::to_string(req).unwrap();
        line.push('\n');
        client_to_srv.write_all(line.as_bytes()).await.unwrap();
    }
    client_to_srv.shutdown().await.unwrap();

    let mut lines = BufReader::new(client_from_srv).lines();
    let mut responses = Vec::new();
    while let Some(line) = lines.next_line().await.unwrap() {
        if !line.trim().is_empty() {
            responses.push(serde_json::from_str::<Value>(&line).unwrap());
        }
    }
    srv_task.await.unwrap();

    assert_eq!(
        responses.len(),
        3,
        "expected 3 JSON-RPC responses (notification omitted)"
    );
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(responses[1]["id"], 2);
    let tools = responses[1]["result"]["tools"].as_array().unwrap().clone();
    assert_eq!(responses[2]["id"], 3);
    (tools, responses[2].clone())
}

#[tokio::test]
async fn live_axum_router_cli_scopes_revocation_openapi_and_mcp_e2e() {
    let tmp = tempfile::tempdir().unwrap();
    let state = build_live_app_state(tmp.path());
    let ctx = HttpContext::new(state).unwrap();
    let app = build_router(ctx);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let server_handle = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    // Isolate CLI config/cache in tempdir so host config is untouched.
    std::env::set_var("LINKLAN_CONFIG_DIR", tmp.path().join("cli-cfg"));
    std::env::set_var("LINKLAN_CACHE_DIR", tmp.path().join("cli-cache"));
    std::env::remove_var("LINKLAN_TOKEN");
    std::env::remove_var("LINKLAN_TOKEN_FILE");
    std::env::remove_var("LINKLAN_PROFILE");
    std::env::remove_var("LINKLAN_URL");

    let unauth_client = make_cli_client(&base_url, None);

    // 1. First-boot setup + login -> POST /api/auth/tokens for both admin and read_only scopes
    let (setup_resp, _bootstrap_tok) = unauth_client
        .setup_and_mint_token("live-admin-pass-123", "cli-setup", Some(7), None)
        .await
        .unwrap();
    assert!(setup_resp.setup_complete);

    let admin_tok = unauth_client
        .login_and_mint_token(
            "live-admin-pass-123",
            "cli-admin",
            Some(30),
            Some(TokenScope::Admin),
        )
        .await
        .unwrap();
    assert_eq!(admin_tok.scope, TokenScope::Admin);
    assert!(admin_tok.token.starts_with("llk_"));

    let ro_tok = unauth_client
        .login_and_mint_token(
            "live-admin-pass-123",
            "cli-readonly",
            Some(30),
            Some(TokenScope::ReadOnly),
        )
        .await
        .unwrap();
    assert_eq!(ro_tok.scope, TokenScope::ReadOnly);
    assert!(ro_tok.token.starts_with("llk_"));

    let admin_client = make_cli_client(&base_url, Some(&admin_tok.token));
    let listed = admin_client.list_auth_tokens().await.unwrap();
    assert!(listed
        .tokens
        .iter()
        .any(|t| t.id == admin_tok.id && t.scope == TokenScope::Admin));
    assert!(listed
        .tokens
        .iter()
        .any(|t| t.id == ro_tok.id && t.scope == TokenScope::ReadOnly));

    // 2. read_only token succeeds on `linklan status --json` and fails with exit code 3 (403) on mutations
    std::env::set_var("LINKLAN_TOKEN", &ro_tok.token);
    let status_rc =
        linklan_cli::run_cli_from_args(["linklan", "--url", &base_url, "status", "--json"]).await;
    assert_eq!(
        status_rc, EXIT_OK,
        "read_only token must succeed on GET /api/status"
    );

    let lcd_write_rc = linklan_cli::run_cli_from_args([
        "linklan",
        "--url",
        &base_url,
        "system",
        "lcd",
        "set",
        "--stealth",
        "true",
        "--json",
    ])
    .await;
    assert_eq!(
        lcd_write_rc, EXIT_AUTH,
        "read_only token must fail with exit code 3 (403 Forbidden) on mutation"
    );

    let mint_write_rc = linklan_cli::run_cli_from_args([
        "linklan",
        "--url",
        &base_url,
        "auth",
        "tokens",
        "create",
        "--label",
        "should-fail",
        "--json",
    ])
    .await;
    assert_eq!(
        mint_write_rc, EXIT_AUTH,
        "read_only token must fail with exit code 3 (403 Forbidden) on POST /api/auth/tokens"
    );

    // 3. DELETE /api/auth/tokens/{id} revokes the token and subsequent CLI call fails with 401 (exit code 3)
    std::env::set_var("LINKLAN_TOKEN", &admin_tok.token);
    let revoke_rc = linklan_cli::run_cli_from_args([
        "linklan", "--url", &base_url, "--yes", "--json", "auth", "tokens", "revoke", &ro_tok.id,
    ])
    .await;
    assert_eq!(revoke_rc, EXIT_OK);

    // Also verify typed Client::delete_auth_token returns canonical AuthTokenRevokedResponse
    let extra_tok = admin_client
        .create_auth_token("cli-temp", Some(1), Some(TokenScope::ReadOnly))
        .await
        .unwrap();
    let revoked_resp = admin_client.delete_auth_token(&extra_tok.id).await.unwrap();
    assert_eq!(
        revoked_resp,
        AuthTokenRevokedResponse {
            id: extra_tok.id,
            revoked: true,
        }
    );

    // Subsequent call with revoked read_only token fails with 401 -> exit code 3
    std::env::set_var("LINKLAN_TOKEN", &ro_tok.token);
    let after_revoke_rc =
        linklan_cli::run_cli_from_args(["linklan", "--url", &base_url, "status", "--json"]).await;
    assert_eq!(
        after_revoke_rc, EXIT_AUTH,
        "revoked token must fail with exit code 3 (401 Unauthorized)"
    );

    // 4. `linklan api --list` includes DELETE /api/auth/tokens/{id} from build.rs
    let has_delete_token_ep = openapi::all_endpoints()
        .iter()
        .any(|ep| ep.method == "DELETE" && ep.path == "/api/auth/tokens/{id}");
    assert!(
        has_delete_token_ep,
        "build.rs OpenAPI index must include DELETE /api/auth/tokens/{{id}}"
    );
    let api_list_rc = linklan_cli::run_cli_from_args(["linklan", "api", "--list", "--json"]).await;
    assert_eq!(api_list_rc, EXIT_OK);

    // 5. `linklan mcp` over stdio JSON-RPC: 10 read-only tools by default, 14 with --allow-writes,
    //    and `router_status` executes cleanly against the live Axum server.
    let (ro_tools, ro_status_resp) = run_mcp_session(admin_client.clone(), false).await;
    assert_eq!(ro_tools.len(), 10);
    assert_eq!(ro_status_resp["result"]["isError"], false);
    assert!(ro_status_resp["result"]["structuredContent"]["device_name"].is_string());

    let (rw_tools, rw_status_resp) = run_mcp_session(admin_client, true).await;
    assert_eq!(rw_tools.len(), 14);
    assert_eq!(rw_status_resp["result"]["isError"], false);
    assert!(rw_status_resp["result"]["structuredContent"]["battery_pct"].is_number());

    std::env::remove_var("LINKLAN_TOKEN");
    server_handle.abort();
}
