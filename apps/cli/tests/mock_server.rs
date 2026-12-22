use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use linklan_cli::client::Client;
use linklan_cli::config::{ResolvedTarget, TokenSource, TransportKind};
use linklan_cli::error::{EXIT_ERROR, EXIT_UNREACHABLE};
use linklan_cli::mcp::McpServer;
use linklan_cli::sse::{self, SseItem, SseStreamOptions, StreamNotification};
use linklan_types::{
    AuthTokenRevokedResponse, EsimActionResponse, EsimDownloadAcceptedResponse,
    EsimDownloadRequest, HealthStatus, PowerChargingStatus, SendSmsRequest, SmsMessage, SseEvent,
    TokenScope,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone)]
struct RecordedReq {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

async fn spawn_mock_server<F>(handler: F) -> (String, Arc<Mutex<Vec<RecordedReq>>>)
where
    F: Fn(&RecordedReq) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = recorded.clone();
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let rec = recorded_clone.clone();
            let h = handler.clone();
            tokio::spawn(async move {
                let Some(req) = read_http_request(&mut stream).await else {
                    return;
                };
                rec.lock().unwrap().push(req.clone());
                let (status, extra_headers, body) = h(&req);
                let mut resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                let has_ct = extra_headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("content-type"));
                if !has_ct {
                    resp.push_str("Content-Type: application/json\r\n");
                }
                for (k, v) in extra_headers {
                    resp.push_str(&format!("{k}: {v}\r\n"));
                }
                resp.push_str("\r\n");
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            });
        }
    });

    (format!("http://127.0.0.1:{}", addr.port()), recorded)
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Option<RecordedReq> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = HashMap::new();
    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_len = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }
    while buf.len() < header_end + content_len {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = String::from_utf8_lossy(&buf[header_end..buf.len().min(header_end + content_len)])
        .to_string();
    Some(RecordedReq {
        method,
        path,
        headers,
        body,
    })
}

fn make_client(base_url: String, token: Option<&str>, read_only: bool) -> Client {
    Client::from_target(
        ResolvedTarget {
            profile_name: "test".into(),
            base_url,
            transport: TransportKind::Sim,
            token: token.map(str::to_string),
            read_only,
            token_source: TokenSource::Env,
        },
        false,
    )
    .unwrap()
}

#[tokio::test]
async fn client_cookie_bootstrap_origin_and_logout_flow() {
    let (url, recorded) = spawn_mock_server(|req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/api/auth/login") => (
            200,
            vec![(
                "Set-Cookie".into(),
                "linklan_session=sess_xyz; HttpOnly; SameSite=Strict".into(),
            )],
            serde_json::to_vec(&json!({ "authenticated": true, "expires_at": null })).unwrap(),
        ),
        ("POST", "/api/auth/tokens") => (
            201,
            vec![],
            serde_json::to_vec(&json!({
                "id": "tok_99",
                "label": "cli-test",
                "token": "llk_aaaa_bbbb_cccc_dddd",
                "qr_payload": "openlinklan://pair?token=llk_aaaa_bbbb_cccc_dddd",
                "created_at": "2026-12-20T12:00:00Z",
                "expires_at": null,
                "scope": "read_only"
            }))
            .unwrap(),
        ),
        ("POST", "/api/auth/logout") => (
            200,
            vec![],
            serde_json::to_vec(&json!({ "authenticated": false, "expires_at": null })).unwrap(),
        ),
        ("DELETE", "/api/auth/tokens/tok_99") => (
            200,
            vec![],
            serde_json::to_vec(&AuthTokenRevokedResponse {
                id: "tok_99".into(),
                revoked: true,
            })
            .unwrap(),
        ),
        _ => (404, vec![], b"{}".to_vec()),
    })
    .await;

    let client = make_client(url.clone(), Some("llk_admin_1234567890"), false);
    let created = client
        .login_and_mint_token(
            "admin-pass-123",
            "cli-test",
            Some(30),
            Some(TokenScope::ReadOnly),
        )
        .await
        .unwrap();
    assert_eq!(created.id, "tok_99");
    assert_eq!(created.scope, TokenScope::ReadOnly);

    let revoked = client.delete_auth_token("tok_99").await.unwrap();
    assert_eq!(
        revoked,
        AuthTokenRevokedResponse {
            id: "tok_99".into(),
            revoked: true,
        }
    );

    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 4);
    assert_eq!(reqs[0].path, "/api/auth/login");
    assert_eq!(reqs[1].path, "/api/auth/tokens");
    assert_eq!(
        reqs[1].headers.get("cookie").map(String::as_str),
        Some("linklan_session=sess_xyz")
    );
    assert_eq!(
        reqs[1].headers.get("origin").map(String::as_str),
        Some(url.as_str())
    );
    let body_json: Value = serde_json::from_str(&reqs[1].body).unwrap();
    assert_eq!(body_json["scope"], "read_only");
    assert_eq!(body_json["expires_in_days"], 30);

    assert_eq!(reqs[2].path, "/api/auth/logout");
    assert_eq!(
        reqs[2].headers.get("cookie").map(String::as_str),
        Some("linklan_session=sess_xyz")
    );
    assert_eq!(reqs[3].method, "DELETE");
    assert_eq!(reqs[3].path, "/api/auth/tokens/tok_99");
}

#[tokio::test]
async fn client_sends_exact_idempotency_headers_and_never_retries_500() {
    let at_hits = Arc::new(AtomicUsize::new(0));
    let at_hits_srv = at_hits.clone();

    let (url, recorded) =
        spawn_mock_server(move |req| match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/sms") => (
                201,
                vec![],
                serde_json::to_vec(&json!({
                    "id": "sms_1", "thread_id": "t1", "address": "+15550101234",
                    "body": "hi", "direction": "outgoing", "slot": 1, "subscription_id": 1,
                    "timestamp": "2026-12-20T12:00:00Z", "unread": false, "is_flash": false,
                    "otp_code": null, "delivery_status": "queued", "segments": 1, "encoding": "gsm7"
                }))
                .unwrap(),
            ),
            ("POST", "/api/esim/download") => (
                202,
                vec![],
                serde_json::to_vec(&json!({
                    "session_id": "dl_1", "phase": "authenticating",
                    "iccid_masked": null, "ppr_required": false, "confirmation_code_required": false
                }))
                .unwrap(),
            ),
            ("DELETE", "/api/esim/profiles/8901000000000000099F") => (
                200,
                vec![],
                serde_json::to_vec(&json!({
                    "ok": true, "iccid": "8901000000000000099F",
                    "refresh_required": false, "message": "deleted"
                }))
                .unwrap(),
            ),
            ("POST", "/api/modem/at") => {
                at_hits_srv.fetch_add(1, Ordering::SeqCst);
                (
                    500,
                    vec![],
                    serde_json::to_vec(&json!({
                        "code": "internal_error",
                        "message": "rild timeout",
                        "retryable": true,
                        "details": null,
                        "request_id": "req-at-1"
                    }))
                    .unwrap(),
                )
            }
            ("GET", "/api/health") => (200, vec![], vec![]),
            ("GET", "/api/status") => (421, vec![], b"misdirected".to_vec()),
            _ => (404, vec![], b"{}".to_vec()),
        })
        .await;

    let client = make_client(url, Some("llk_test_0123456789abcdef"), false);

    let _: SmsMessage = client
        .post_json_with_idempotency(
            "/api/sms",
            Some(&SendSmsRequest {
                recipient: "+15550101234".into(),
                body: "hi".into(),
                slot: None,
            }),
            None,
        )
        .await
        .unwrap();

    let _: EsimDownloadAcceptedResponse = client
        .post_json_with_idempotency(
            "/api/esim/download",
            Some(&EsimDownloadRequest {
                activation_code: "LPA:1$smdp.example$CODE".into(),
                confirmation_code: None,
                ppr_confirmed: false,
            }),
            None,
        )
        .await
        .unwrap();

    let _: EsimActionResponse = client
        .delete_json("/api/esim/profiles/8901000000000000099F", None)
        .await
        .unwrap();

    // Non-idempotent 500 with retryable:true MUST NOT retry!
    let at_err = client
        .post_json::<_, Value>("/api/modem/at", Some(&json!({ "command": "ATI" })))
        .await
        .unwrap_err();
    assert_eq!(at_err.exit_code(), EXIT_ERROR);
    assert_eq!(
        at_hits.load(Ordering::SeqCst),
        1,
        "CLI must never auto-retry"
    );

    // Empty-body 200 OK guard
    let empty_err = client
        .get_json::<HealthStatus>("/api/health")
        .await
        .unwrap_err();
    assert!(empty_err.to_string().contains("512 KiB"));

    // 421 Misdirected hint
    let m421 = client.get_json::<Value>("/api/status").await.unwrap_err();
    assert_eq!(m421.exit_code(), EXIT_UNREACHABLE);
    assert!(m421.to_string().contains("tailscale_magic_dns_suffix"));

    let reqs = recorded.lock().unwrap();
    assert!(reqs[0].headers.contains_key("x-idempotency-key"));
    assert!(!reqs[0].headers.contains_key("idempotency-key"));
    assert!(reqs[1].headers.contains_key("idempotency-key"));
    assert!(!reqs[1].headers.contains_key("x-idempotency-key"));
    assert!(reqs[2].headers.contains_key("idempotency-key"));
}

#[tokio::test]
async fn sse_stream_and_mcp_server_curated_surface() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://127.0.0.1:{}", addr.port());

    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let Some(req) = read_http_request(&mut stream).await else {
                    return;
                };
                match (req.method.as_str(), req.path.as_str()) {
                    ("GET", "/api/events") => {
                        let sse_body = concat!(
                            ": ping\n\n",
                            "id: 10\nevent: SmsReceived\ndata: {\"type\":\"SmsReceived\",\"data\":{\"timestamp\":\"2026-12-20T12:00:00Z\",\"otp_code\":\"482910\",\"unread_count\":1,\"message\":{\"id\":\"m1\",\"thread_id\":\"t1\",\"address\":\"+15550148820\",\"body\":\"Your OTP is 482910\",\"direction\":\"incoming\",\"slot\":1,\"subscription_id\":1,\"timestamp\":\"2026-12-20T12:00:00Z\",\"unread\":true,\"is_flash\":false,\"otp_code\":\"482910\",\"delivery_status\":\"received\",\"segments\":1,\"encoding\":\"gsm7\"}}}\n\n"
                        );
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{sse_body}"
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.shutdown().await;
                    }
                    ("GET", "/api/esim/euicc") => {
                        let body = serde_json::to_vec(&json!({
                            "slot": 1,
                            "eid": "89049032000000000000000000009012",
                            "eid_masked": "8904...9012",
                            "active_iccid": "8901000000000000099F",
                            "single_flight_locked": false,
                            "pending_notifications_count": 0,
                            "profiles": [{
                                "iccid": "8901000000000000099F",
                                "iccidMasked": "8901...099F",
                                "slot": 1,
                                "state": "enabled",
                                "serviceProviderName": "DemoTel",
                                "profileClass": "operational",
                                "nickname": "Travel"
                            }]
                        }))
                        .unwrap();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.write_all(&body).await;
                    }
                    ("PUT", "/api/power/charging") => {
                        let body = serde_json::to_vec(&PowerChargingStatus {
                            enable_sc: true,
                            sc_tuisoc: 80,
                            sc_ibat_limit: 1500,
                            battery_pct: 75,
                            charging_state: linklan_types::ChargingState::Charging,
                            voltage_mv: 4100,
                            current_ma: 900,
                            charging_watts: 3.7,
                            pdc_max_watts: 15.0,
                            temp_c: 32.0,
                            cycle_count: 10,
                            health: "Good".into(),
                            charge_full_uah: 4_000_000,
                            charge_full_design: 4_000_000,
                            charge_full_design_anomaly: false,
                            design_ratio_pct: Some(100.0),
                            desk_preset: Some(linklan_types::DeskChargePreset::Daily80),
                            top_up_active: Some(false),
                            top_up_remaining_s: Some(0),
                            vbus_mv: None,
                            vsys_mv: None,
                            ibus_ma: None,
                            router_watts: None,
                            underpowered_hub: None,
                            underpowered_hub_reason: None,
                            pd_ready: None,
                            thermal_cap_active: None,
                        })
                        .unwrap();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.write_all(&body).await;
                    }
                    _ => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\n\r\n{}")
                            .await;
                    }
                }
            });
        }
    });

    // 1. Direct SSE stream --once verification
    let client = make_client(url.clone(), Some("llk_test_0123456789abcdef"), false);
    let mut got_otp = None;
    let opts = SseStreamOptions {
        path: "/api/events".into(),
        types: vec!["sms".into()],
        once: true,
        timeout: Some(Duration::from_secs(5)),
        reconnect: false,
        ..Default::default()
    };
    sse::stream_events(&client, opts, |notif| {
        if let StreamNotification::Item(SseItem::Event {
            parsed: Some(ev), ..
        }) = notif
        {
            if let SseEvent::SmsReceived(sms) = *ev {
                got_otp = sms.otp_code;
            }
        }
        ControlFlow::Continue(())
    })
    .await
    .unwrap();
    assert_eq!(got_otp.as_deref(), Some("482910"));

    // 2. MCP read-only server (default: 10 tools, writes refused)
    let mcp_ro = McpServer::new(client.clone(), false);
    let init = mcp_ro
        .handle_message(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }))
        .await
        .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");

    assert!(mcp_ro
        .handle_message(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await
        .is_none());

    let list_ro = mcp_ro
        .handle_message(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await
        .unwrap();
    let ro_tools = list_ro["result"]["tools"].as_array().unwrap();
    assert_eq!(ro_tools.len(), 10);

    // Calling a write tool on read-only MCP returns isError: true
    let blocked = mcp_ro
        .handle_message(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "power_set_charging", "arguments": { "enable_sc": true, "sc_tuisoc": 80 } }
        }))
        .await
        .unwrap();
    assert_eq!(blocked["result"]["isError"], true);

    // esim_list always masks EID and ICCID
    let esim_resp = mcp_ro
        .handle_message(&json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": { "name": "esim_list", "arguments": {} }
        }))
        .await
        .unwrap();
    assert_eq!(esim_resp["result"]["isError"], false);
    let esim_sc = &esim_resp["result"]["structuredContent"];
    assert_eq!(esim_sc["eid"], "8904...9012");
    assert_eq!(esim_sc["profiles"][0]["iccid"], "8901...099F");

    // sms_wait_otp reads bounded SSE and returns masked phone + OTP
    let otp_resp = mcp_ro
        .handle_message(&json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": { "name": "sms_wait_otp", "arguments": { "timeout_s": 5 } }
        }))
        .await
        .unwrap();
    assert_eq!(otp_resp["result"]["isError"], false);
    assert_eq!(
        otp_resp["result"]["structuredContent"]["otp_code"],
        "482910"
    );
    assert!(!otp_resp["result"]["structuredContent"]["from"]
        .as_str()
        .unwrap()
        .contains("555014"));

    // 3. MCP with --allow-writes exposes 14 tools and executes safe writes, while hard-excluding dangerous ops
    let mcp_rw = McpServer::new(client.clone(), true);
    let list_rw = mcp_rw
        .handle_message(&json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/list" }))
        .await
        .unwrap();
    assert_eq!(list_rw["result"]["tools"].as_array().unwrap().len(), 14);

    let ok_write = mcp_rw
        .handle_message(&json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": "power_set_charging", "arguments": { "enable_sc": true, "sc_tuisoc": 80 } }
        }))
        .await
        .unwrap();
    assert_eq!(ok_write["result"]["isError"], false);
    assert_eq!(ok_write["result"]["structuredContent"]["sc_tuisoc"], 80);

    // Hard-excluded dangerous tool always refused even with --allow-writes
    for forbidden in [
        "modem_at",
        "esim_delete",
        "system_reboot",
        "sms_send",
        "tailscale_down",
    ] {
        let res = mcp_rw
            .handle_message(&json!({
                "jsonrpc": "2.0", "id": 8, "method": "tools/call",
                "params": { "name": forbidden, "arguments": {} }
            }))
            .await
            .unwrap();
        assert_eq!(
            res["result"]["isError"], true,
            "{forbidden} must be refused"
        );
    }

    // Read-only profile overrides --allow-writes back to 10 tools
    let ro_client = make_client(url, Some("llk_test_0123456789abcdef"), true);
    let mcp_ro_profile = McpServer::new(ro_client, true);
    assert!(!mcp_ro_profile.writes_enabled());
    assert_eq!(mcp_ro_profile.tool_definitions().len(), 10);
}

#[tokio::test]
async fn cli_dispatch_offline_api_list_dry_run_and_guard_exit_codes() {
    let code_list = linklan_cli::run_cli_from_args(["linklan", "api", "--list", "--json"]).await;
    assert_eq!(code_list, 0);

    let code_desc =
        linklan_cli::run_cli_from_args(["linklan", "api", "--describe", "/api/sms", "--json"])
            .await;
    assert_eq!(code_desc, 0);

    let (url, recorded) = spawn_mock_server(|req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/api/system/reboot") => (
            202,
            vec![],
            serde_json::to_vec(&json!({ "ok": true, "delay_s": 2, "message": "rebooting" }))
                .unwrap(),
        ),
        _ => (404, vec![], b"{}".to_vec()),
    })
    .await;

    // --dry-run must succeed with exit 0 and send ZERO requests
    let dry_code = linklan_cli::run_cli_from_args([
        "linklan",
        "--url",
        &url,
        "--dry-run",
        "--json",
        "system",
        "reboot",
    ])
    .await;
    assert_eq!(dry_code, 0);
    assert_eq!(recorded.lock().unwrap().len(), 0);

    // Non-TTY destructive command without --yes must exit 6 and send ZERO requests
    let guard_code =
        linklan_cli::run_cli_from_args(["linklan", "--url", &url, "--json", "system", "reboot"])
            .await;
    assert_eq!(guard_code, 6);
    assert_eq!(recorded.lock().unwrap().len(), 0);

    // With --yes it executes cleanly and returns 0
    let ok_code = linklan_cli::run_cli_from_args([
        "linklan", "--url", &url, "--yes", "--json", "system", "reboot",
    ])
    .await;
    assert_eq!(ok_code, 0);
    assert_eq!(recorded.lock().unwrap().len(), 1);
}
