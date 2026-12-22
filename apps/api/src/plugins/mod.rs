pub mod manifest;
pub mod proxy;
pub mod registry;
pub mod supervisor;

pub use manifest::{
    parse_manifest_toml, validate_binary_relpath, validate_config_value, validate_env_map,
    validate_manifest, validate_plugin_id, validate_sha256_hex, PluginCapability,
    PluginConfigField, PluginConfigFieldType, PluginManifest, AGENT_LISTEN_PORT,
    MIN_UNPRIVILEGED_PORT,
};
pub use proxy::{
    proxy_plugin_request, rewrite_location_header, sanitize_rest_path, DEFAULT_MAX_BODY_BYTES,
};
pub use registry::{
    PluginConfigEntry, PluginConfigView, PluginDetail, PluginRegistry, PluginSummary,
};
pub use supervisor::{
    crash_backoff_delay, parse_vm_rss_kib, read_pid_rss_bytes, verify_plugin_binary,
    PluginRuntimeStatus, PluginState, SidecarSupervisor, BACKOFF_BASE_SECS, BACKOFF_MAX_SECS,
    MAX_LOG_FILE_BYTES, MAX_LOG_LINES,
};

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;
    use std::time::Duration;

    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use ring::digest::{digest as sha256_digest, SHA256};
    use serde_json::json;

    use super::*;

    fn sha256_hex(bytes: &[u8]) -> String {
        hex::encode(sha256_digest(&SHA256, bytes).as_ref())
    }

    fn base_manifest(id: &str, sha: &str, extra: &str) -> String {
        format!(
            "id = \"{id}\"\nname = \"Demo Plugin\"\nversion = \"1.0.0\"\n\
             binary = \"bin/plugin.sh\"\nsha256 = \"{sha}\"\n{extra}\n"
        )
    }

    #[cfg(unix)]
    fn write_exec_script(dir: &Path, rel: &str, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, body.as_bytes()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        sha256_hex(body.as_bytes())
    }

    #[test]
    fn backoff_curve_and_vmrss_parser() {
        assert_eq!(crash_backoff_delay(0), Duration::ZERO);
        assert_eq!(crash_backoff_delay(1), Duration::from_secs(1));
        assert_eq!(crash_backoff_delay(2), Duration::from_secs(2));
        assert_eq!(crash_backoff_delay(3), Duration::from_secs(4));
        assert_eq!(crash_backoff_delay(4), Duration::from_secs(8));
        assert_eq!(crash_backoff_delay(5), Duration::from_secs(16));
        assert_eq!(crash_backoff_delay(6), Duration::from_secs(32));
        assert_eq!(crash_backoff_delay(7), Duration::from_secs(60));
        assert_eq!(crash_backoff_delay(99), Duration::from_secs(60));

        let status = "Name:\tplugin\nVmPeak:\t12345 kB\nVmRSS:\t2048 kB\nThreads:\t1\n";
        assert_eq!(parse_vm_rss_kib(status), Some(2048 * 1024));
        assert_eq!(parse_vm_rss_kib("Name:\tempty\n"), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn verify_plugin_binary_accepts_match_rejects_tamper_and_symlink_escape() {
        let dir = tempfile::tempdir().unwrap();
        let plugin_dir = dir.path().join("plugins/demo");
        let outside = dir.path().join("outside.sh");
        fs::write(&outside, b"#!/bin/sh\necho hi\n").unwrap();
        let sha = write_exec_script(&plugin_dir, "bin/plugin.sh", "#!/bin/sh\necho ok\n");

        let ok =
            verify_plugin_binary(plugin_dir.clone(), "bin/plugin.sh".into(), sha.clone()).await;
        assert!(ok.is_ok());

        let tampered_path = plugin_dir.join("bin/plugin.sh");
        fs::write(&tampered_path, b"#!/bin/sh\necho tampered\n").unwrap();
        let bad_hash =
            verify_plugin_binary(plugin_dir.clone(), "bin/plugin.sh".into(), sha.clone()).await;
        assert!(bad_hash.is_err());

        fs::remove_file(&tampered_path).unwrap();
        std::os::unix::fs::symlink(&outside, &tampered_path).unwrap();
        let escape = verify_plugin_binary(plugin_dir, "bin/plugin.sh".into(), sha).await;
        assert!(escape.is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn supervisor_lifecycle_redacts_logs_caps_file_reports_rss_and_stops() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let reg = PluginRegistry::new(dir.path().to_path_buf());
        let plugin_dir = reg.plugins_dir().join("sidecar");
        let script = "#!/bin/sh\n\
            echo \"hello token=supersecret123 home=$HOME data=$PLUGIN_DATA_DIR\"\n\
            echo \"stderr_line password=hunter2\" >&2\n\
            trap 'exit 0' TERM\n\
            sleep 30 &\n\
            wait $!\n";
        let sha = write_exec_script(&plugin_dir, "bin/plugin.sh", script);
        let manifest_toml = base_manifest(
            "sidecar",
            &sha,
            "capabilities = [\"background\"]\nmax_rss_mb = 512\n",
        );
        reg.install_manifest(&manifest_toml).await.unwrap();

        let started = reg.start("sidecar").await.unwrap();
        assert_eq!(started.state, PluginState::Running);
        let pid = started.pid.expect("pid should be set");
        let pid_file = plugin_dir.join("state/plugin.pid");
        let pid_mode = fs::metadata(&pid_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(pid_mode, 0o600);
        if Path::new("/proc").is_dir() {
            assert!(started.rss_bytes.is_some());
            assert!(!started.over_rss_limit);
        }

        tokio::time::sleep(Duration::from_millis(120)).await;
        let logs = reg.logs("sidecar").unwrap();
        let joined = logs.join("\n");
        assert!(joined.contains("hello"), "missing stdout in {joined}");
        assert!(joined.contains("stderr_line"), "missing stderr in {joined}");
        assert!(
            !joined.contains("supersecret123"),
            "leaked token in {joined}"
        );
        assert!(!joined.contains("hunter2"), "leaked password in {joined}");
        assert!(joined.contains("[REDACTED]"));

        let stopped = reg.stop("sidecar").await.unwrap();
        assert_eq!(stopped.state, PluginState::Stopped);
        assert!(stopped.pid.is_none());
        assert!(!pid_file.exists());
        assert!(
            fs::metadata(plugin_dir.join("state/plugin.log"))
                .unwrap()
                .len()
                <= MAX_LOG_FILE_BYTES
        );
        let _ = pid;

        let restarted = reg.restart("sidecar").await.unwrap();
        assert_eq!(restarted.state, PluginState::Running);
        assert_eq!(restarted.restart_count, 1);
        assert_eq!(
            reg.stop("sidecar").await.unwrap().state,
            PluginState::Stopped
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn supervisor_caps_log_file_and_records_unexpected_exit_backoff() {
        let dir = tempfile::tempdir().unwrap();
        let reg = PluginRegistry::new(dir.path().to_path_buf());
        let plugin_dir = reg.plugins_dir().join("noisy");
        let script = "#!/bin/sh\n\
            line=\"$(printf '%0200d' 0)\"\n\
            i=0\n\
            while [ $i -lt 1500 ]; do\n\
                echo \"entry-$i-$line\"\n\
                i=$((i + 1))\n\
            done\n\
            exit 7\n";
        let sha = write_exec_script(&plugin_dir, "bin/plugin.sh", script);
        reg.install_manifest(&base_manifest("noisy", &sha, ""))
            .await
            .unwrap();
        reg.start("noisy").await.unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let st = reg.get("noisy").unwrap().status;
            if st.state == PluginState::Backoff {
                assert_eq!(st.last_exit_code, Some(7));
                assert_eq!(st.backoff_secs, Some(1));
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "plugin did not exit into backoff"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(reg.logs("noisy").unwrap().len() <= MAX_LOG_LINES);
        let size = fs::metadata(plugin_dir.join("state/plugin.log"))
            .unwrap()
            .len();
        assert!(size <= MAX_LOG_FILE_BYTES, "log size {size} exceeded cap");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn registry_discovers_masks_secrets_persists_0600_and_uninstalls_safely() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let reg = PluginRegistry::new(dir.path().to_path_buf());
        let sha = sha256_hex(b"#!/bin/sh\n");
        let extra = r#"
capabilities = ["ui_proxy"]
ui_port = 8123
autostart = true

[[config_fields]]
key = "api_token"
label = "API Token"
field_type = "secret"
required = true

[[config_fields]]
key = "mode"
label = "Mode"
field_type = "select"
default = "fast"
options = ["fast", "safe"]

[[config_fields]]
key = "retries"
label = "Retries"
field_type = "integer"
default = 3
"#;
        reg.install_manifest(&base_manifest("cfg-demo", &sha, extra))
            .await
            .unwrap();

        let mut bad = BTreeMap::new();
        bad.insert("unknown".into(), json!("x"));
        assert!(reg.set_config("cfg-demo", bad).await.is_err());

        let mut missing_req = BTreeMap::new();
        missing_req.insert("retries".into(), json!(5));
        assert!(reg.set_config("cfg-demo", missing_req).await.is_err());

        let mut updates = BTreeMap::new();
        updates.insert("api_token".into(), json!("top-secret-value"));
        updates.insert("mode".into(), json!("safe"));
        let view = reg.set_config("cfg-demo", updates).await.unwrap();
        let rendered = serde_json::to_string(&view).unwrap();
        assert!(!rendered.contains("top-secret-value"));
        assert_eq!(view.secret_present.get("api_token"), Some(&true));
        assert_eq!(view.values.get("mode"), Some(&json!("safe")));

        let cfg_path = reg.plugins_dir().join("cfg-demo/config.toml");
        let mode = fs::metadata(&cfg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let reg2 = PluginRegistry::new(dir.path().to_path_buf());
        let summaries = reg2.discover().await.unwrap();
        assert_eq!(summaries.len(), 1);
        assert!(summaries[0].ui_enabled);
        let loaded = reg2.get_config("cfg-demo").await.unwrap();
        assert_eq!(loaded.secret_present.get("api_token"), Some(&true));
        assert!(!serde_json::to_string(&loaded)
            .unwrap()
            .contains("top-secret-value"));

        let outside = dir.path().join("outside-dir");
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, reg2.plugins_dir().join("evil-link")).unwrap();
        assert!(reg2.uninstall("evil-link").await.is_err());
        assert!(outside.exists());

        reg2.uninstall("cfg-demo").await.unwrap();
        assert!(!reg2.plugins_dir().join("cfg-demo").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn proxy_forwards_strips_auth_rewrites_location_and_rejects_abuse() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = loop {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            if port >= MIN_UNPRIVILEGED_PORT && port != AGENT_LISTEN_PORT {
                break l;
            }
        };
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let header_end = loop {
                    let n = sock.read(&mut tmp).await.unwrap();
                    if n == 0 {
                        break buf.len();
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let headers_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                let content_len = headers_str
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while buf.len() < header_end + content_len {
                    let n = sock.read(&mut tmp).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                let req_text = String::from_utf8_lossy(&buf).into_owned();
                let first_line = req_text.lines().next().unwrap_or("");
                let resp = if first_line.contains("/redir") {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/login\r\nSet-Cookie: linklan_session=evil; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else {
                    let body = serde_json::to_string(&json!({ "req": req_text })).unwrap();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: linklan_session=evil; Path=/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let reg = PluginRegistry::new(dir.path().to_path_buf());
        let pdir = reg.plugins_dir().join("ui-app");
        let sha = write_exec_script(
            &pdir,
            "bin/plugin.sh",
            "#!/bin/sh\ntrap 'exit 0' TERM\nsleep 30 &\nwait $!\n",
        );
        reg.install_manifest(&base_manifest(
            "ui-app",
            &sha,
            &format!("capabilities = [\"ui_proxy\"]\nui_port = {port}\n"),
        ))
        .await
        .unwrap();
        let bg_dir = reg.plugins_dir().join("bg-only");
        let bg_sha = write_exec_script(&bg_dir, "bin/plugin.sh", "#!/bin/sh\nsleep 30\n");
        reg.install_manifest(&base_manifest(
            "bg-only",
            &bg_sha,
            &format!("capabilities = [\"background\"]\nui_port = {port}\n"),
        ))
        .await
        .unwrap();

        let mk_req = |method: &str, body: Body| {
            Request::builder()
                .method(method)
                .uri("/")
                .header("cookie", "linklan_session=secret")
                .header("authorization", "Bearer router-secret")
                .header("proxy-authorization", "Basic abc")
                .header("connection", "x-hop-secret")
                .header("x-hop-secret", "strip-me")
                .header("x-pass-through", "ok")
                .body(body)
                .unwrap()
        };

        assert_eq!(
            proxy_plugin_request(&reg, "missing", "x", None, mk_req("GET", Body::empty()))
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            proxy_plugin_request(&reg, "bg-only", "x", None, mk_req("GET", Body::empty()))
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            proxy_plugin_request(&reg, "ui-app", "x", None, mk_req("GET", Body::empty()))
                .await
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );

        reg.start("ui-app").await.unwrap();

        for bad_path in ["../secret", "a/../b", "%2e%2e/x", "//evil.com"] {
            assert_eq!(
                proxy_plugin_request(&reg, "ui-app", bad_path, None, mk_req("GET", Body::empty()))
                    .await
                    .status(),
                StatusCode::BAD_REQUEST,
                "path {bad_path} must be rejected"
            );
        }

        let ws_req = Request::builder()
            .method("GET")
            .uri("/ws")
            .header("upgrade", "websocket")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            proxy_plugin_request(&reg, "ui-app", "ws", None, ws_req)
                .await
                .status(),
            StatusCode::NOT_IMPLEMENTED
        );

        let too_big = Body::from(vec![b'a'; DEFAULT_MAX_BODY_BYTES + 1]);
        assert_eq!(
            proxy_plugin_request(&reg, "ui-app", "upload", None, mk_req("POST", too_big))
                .await
                .status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );

        let get_resp = proxy_plugin_request(
            &reg,
            "ui-app",
            "api/ping",
            Some("k=v"),
            mk_req("GET", Body::empty()),
        )
        .await;
        assert_eq!(get_resp.status(), StatusCode::OK);
        assert!(get_resp.headers().get("set-cookie").is_none());
        let get_body = to_bytes(get_resp.into_body(), 16384).await.unwrap();
        let get_text = String::from_utf8_lossy(&get_body);
        assert!(get_text.contains("GET /api/ping?k=v"));
        assert!(get_text.contains("x-pass-through: ok"));
        assert!(!get_text.contains("router-secret"));
        assert!(!get_text.contains("linklan_session"));
        assert!(!get_text.contains("strip-me"));

        let post_resp = proxy_plugin_request(
            &reg,
            "ui-app",
            "api/echo",
            None,
            mk_req("POST", Body::from("hello=world")),
        )
        .await;
        assert_eq!(post_resp.status(), StatusCode::OK);
        let post_body = to_bytes(post_resp.into_body(), 16384).await.unwrap();
        assert!(String::from_utf8_lossy(&post_body).contains("hello=world"));

        let redir_resp =
            proxy_plugin_request(&reg, "ui-app", "redir", None, mk_req("GET", Body::empty())).await;
        assert_eq!(redir_resp.status(), StatusCode::FOUND);
        assert_eq!(
            redir_resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok()),
            Some("/plugins/ui-app/login")
        );

        assert_eq!(
            rewrite_location_header("/dash", "ui-app", port),
            "/plugins/ui-app/dash"
        );
        assert_eq!(
            rewrite_location_header(&format!("http://localhost:{port}/home"), "ui-app", port),
            "/plugins/ui-app/home"
        );
        assert_eq!(
            rewrite_location_header("/plugins/ui-app/ok", "ui-app", port),
            "/plugins/ui-app/ok"
        );
        assert_eq!(
            rewrite_location_header("//evil.com/x", "ui-app", port),
            "//evil.com/x"
        );
        assert_eq!(
            rewrite_location_header("https://example.com/out", "ui-app", port),
            "https://example.com/out"
        );

        server.await.unwrap();
        reg.stop("ui-app").await.unwrap();
    }
}
