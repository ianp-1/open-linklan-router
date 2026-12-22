use std::fs::{self, OpenOptions};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::{Child, Command};

use crate::error::{AppError, AppResult};
use crate::shim_exec::BinRunner;

use super::util::{block_io, ensure_private_dir, find_in_path, write_atomic_async};

fn big_cores_available() -> bool {
    Path::new("/sys/devices/system/cpu/cpu6/online").exists()
        && Path::new("/sys/devices/system/cpu/cpu7/online").exists()
}

pub(crate) async fn is_sim_tailscaled(runner: &BinRunner, data_dir: &Path, has_cli: bool) -> bool {
    let shim = runner.bin_dir().join("tailscaled");
    if std::env::var_os("SIM_LA7_STATE_FILE").is_some() && shim.is_file() {
        return true;
    }
    if has_cli || data_dir.join("tailscale/tailscaled").is_file() {
        return false;
    }
    if !shim.is_file() {
        return false;
    }
    runner
        .run_ok(&shim.to_string_lossy(), ["--version"])
        .await
        .is_ok_and(|out| out.trim().ends_with("-sim"))
}

pub(crate) fn socket_ready(sock_path: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::net::UnixStream::connect(sock_path).is_ok()
    }
    #[cfg(not(unix))]
    {
        sock_path.exists()
    }
}

#[cfg(unix)]
async fn localapi_request(
    sock_path: &Path,
    method: &str,
    path: &str,
    body: Option<&str>,
    timeout: Duration,
) -> AppResult<(u16, String)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: local-tailscaled.sock\r\n");
    if let Some(payload) = body {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", payload.len()));
        req.push_str("Connection: close\r\n\r\n");
        req.push_str(payload);
    } else {
        req.push_str("Connection: close\r\n\r\n");
    }
    let work = async {
        let mut stream = tokio::net::UnixStream::connect(sock_path)
            .await
            .map_err(|e| AppError::internal(format!("tailscale localapi connect: {e}")))?;
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(|e| AppError::internal(format!("tailscale localapi write: {e}")))?;
        let mut buf = Vec::with_capacity(8192);
        stream
            .read_to_end(&mut buf)
            .await
            .map_err(|e| AppError::internal(format!("tailscale localapi read: {e}")))?;
        decode_http_response(&buf)
            .ok_or_else(|| AppError::internal("tailscale localapi malformed HTTP response"))
    };
    tokio::time::timeout(timeout, work)
        .await
        .map_err(|_| AppError::internal(format!("tailscale localapi {method} {path} timed out")))?
}

#[cfg(not(unix))]
async fn localapi_request(
    _sock_path: &Path,
    _method: &str,
    _path: &str,
    _body: Option<&str>,
    _timeout: Duration,
) -> AppResult<(u16, String)> {
    Err(AppError::internal(
        "tailscale localapi requires unix sockets",
    ))
}

#[cfg(unix)]
pub(crate) async fn fetch_localapi_status(sock_path: &Path) -> Option<String> {
    let (status, body) = localapi_request(
        sock_path,
        "GET",
        "/localapi/v0/status",
        None,
        Duration::from_secs(2),
    )
    .await
    .ok()?;
    (status == 200 && body.trim_start().starts_with('{')).then_some(body)
}

#[cfg(not(unix))]
pub(crate) async fn fetch_localapi_status(_sock_path: &Path) -> Option<String> {
    None
}

pub(crate) fn build_localapi_prefs_payload(
    want_running: bool,
    login_server: Option<&str>,
    exit_node: bool,
    exit_id: Option<&str>,
    routes: &[String],
) -> serde_json::Value {
    let mut adv_routes: Vec<String> = routes.to_vec();
    let (exit_node_id, exit_node_ip) =
        match (exit_node, exit_id.map(str::trim).filter(|s| !s.is_empty())) {
            (true, Some(node)) if node.parse::<std::net::IpAddr>().is_ok() => ("", node),
            (true, Some(node)) => (node, ""),
            (true, None) => {
                for default_route in ["0.0.0.0/0", "::/0"] {
                    if !adv_routes.iter().any(|r| r == default_route) {
                        adv_routes.push(default_route.to_string());
                    }
                }
                ("", "")
            }
            (false, _) => ("", ""),
        };
    let mut val = serde_json::json!({
        "WantRunning": want_running, "WantRunningSet": true,
        "CorpDNS": false, "CorpDNSSet": true,
        "RouteAll": true, "RouteAllSet": true,
        "ExitNodeID": exit_node_id, "ExitNodeIDSet": true,
        "ExitNodeIP": exit_node_ip, "ExitNodeIPSet": true,
        "AdvertiseRoutes": adv_routes, "AdvertiseRoutesSet": true,
    });
    if let Some(server) = login_server.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(map) = val.as_object_mut() {
            map.insert(
                "ControlURL".into(),
                serde_json::Value::String(server.into()),
            );
            map.insert("ControlURLSet".into(), serde_json::Value::Bool(true));
        }
    }
    val
}

async fn localapi_expect_ok(
    sock_path: &Path,
    method: &str,
    path: &str,
    body: Option<&str>,
    label: &str,
) -> AppResult<String> {
    let (status, resp) =
        localapi_request(sock_path, method, path, body, Duration::from_secs(3)).await?;
    if !(200..300).contains(&status) {
        return Err(AppError::internal(format!(
            "tailscale localapi {label} failed ({status}): {}",
            resp.trim()
        )));
    }
    Ok(resp)
}

pub(crate) async fn patch_localapi_prefs(
    sock_path: &Path,
    payload: &serde_json::Value,
) -> AppResult<String> {
    let body = serde_json::to_string(payload)
        .map_err(|e| AppError::internal(format!("serialize tailscale prefs: {e}")))?;
    localapi_expect_ok(
        sock_path,
        "PATCH",
        "/localapi/v0/prefs",
        Some(&body),
        "prefs PATCH",
    )
    .await
}

pub(crate) async fn localapi_up(
    sock_path: &Path,
    login_server: Option<&str>,
    exit_node: bool,
    exit_id: Option<&str>,
    routes: &[String],
) -> AppResult<()> {
    let payload = build_localapi_prefs_payload(true, login_server, exit_node, exit_id, routes);
    patch_localapi_prefs(sock_path, &payload).await.map(|_| ())
}

pub(crate) async fn localapi_down(sock_path: &Path) -> AppResult<()> {
    let payload = serde_json::json!({ "WantRunning": false, "WantRunningSet": true });
    patch_localapi_prefs(sock_path, &payload).await.map(|_| ())
}

pub(crate) async fn localapi_login_interactive(
    sock_path: &Path,
    login_server: Option<&str>,
) -> AppResult<Option<String>> {
    if let Some(server) = login_server.map(str::trim).filter(|s| !s.is_empty()) {
        let payload = serde_json::json!({ "ControlURL": server, "ControlURLSet": true });
        patch_localapi_prefs(sock_path, &payload).await?;
    }
    let resp = localapi_expect_ok(
        sock_path,
        "POST",
        "/localapi/v0/login-interactive",
        None,
        "login-interactive",
    )
    .await?;
    if let Some(url) = super::tailscale_netlink::extract_auth_url(&resp) {
        return Ok(Some(url));
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&resp) {
        if let Some(url) = v
            .get("AuthURL")
            .and_then(|u| u.as_str())
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(url.to_string()));
        }
    }
    for _ in 0..10 {
        if let Some(status_json) = fetch_localapi_status(sock_path).await {
            let parsed = super::tailscale_netlink::parse_tailscale_status(&status_json);
            if let Some(url) = parsed.auth_url {
                return Ok(Some(url));
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(None)
}

#[cfg(unix)]
fn decode_http_response(raw: &[u8]) -> Option<(u16, String)> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split]).ok()?;
    let status_line = head.lines().next()?;
    let status_code = status_line.split_whitespace().nth(1)?.parse::<u16>().ok()?;
    let is_chunked = head.lines().any(|l| {
        let lower = l.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });
    let body = &raw[split + 4..];
    let plain = if is_chunked {
        decode_chunked(body)?
    } else {
        body.to_vec()
    };
    let text = String::from_utf8(plain).ok()?;
    Some((status_code, text))
}

#[cfg(unix)]
const MAX_LOCALAPI_CHUNKED_BODY_BYTES: usize = 8 * 1024 * 1024;

#[cfg(unix)]
fn decode_chunked(mut data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = data.windows(2).position(|w| w == b"\r\n")?;
        let size_str = std::str::from_utf8(&data[..line_end]).ok()?;
        let hex_part = size_str.split(';').next()?.trim();
        let size = usize::from_str_radix(hex_part, 16).ok()?;
        data = &data[line_end + 2..];
        if size == 0 {
            return Some(out);
        }
        let need = size.checked_add(2)?;
        if data.len() < need || &data[size..need] != b"\r\n" {
            return None;
        }
        if out.len().checked_add(size)? > MAX_LOCALAPI_CHUNKED_BODY_BYTES {
            return None;
        }
        out.extend_from_slice(&data[..size]);
        data = &data[need..];
    }
}

pub(crate) async fn spawn_tailscaled_daemon(
    daemon_bin: &Path,
    ts_dir: &Path,
    sock_path: &Path,
    state_path: &Path,
    pid_path: &Path,
) -> AppResult<Child> {
    let log_path = ts_dir.join("tailscaled.log");
    let logs_dir = ts_dir.join("logs");
    ensure_private_dir(logs_dir.clone()).await?;
    let log_file =
        block_io(move || OpenOptions::new().create(true).append(true).open(&log_path)).await??;
    let err_file = log_file.try_clone()?;

    let _ = fs::remove_file(sock_path);
    let use_cpu_pin =
        big_cores_available() && find_in_path(Path::new("/system/bin"), "taskset").is_some();
    let cpu_mask = super::tuner::tailscale_cpu_mask(Path::new("/sys"));
    let mut cmd = if use_cpu_pin {
        let mut c = Command::new("taskset");
        c.arg(cpu_mask).arg(daemon_bin);
        c
    } else {
        Command::new(daemon_bin)
    };
    // boot-stub launches start.sh without HOME/XDG_CACHE_HOME; without a writable dir tailscaled panics.
    cmd.env("HOME", ts_dir)
        .env("XDG_CACHE_HOME", &logs_dir)
        .env("TS_LOGS_DIR", &logs_dir)
        .env("TS_DEBUG_FIREWALL_MODE", "iptables")
        .env("GOMEMLIMIT", super::tuner::TAILSCALE_GOMEMLIMIT)
        .env("GOGC", super::tuner::TAILSCALE_GOGC.to_string())
        .arg(format!("--state={}", state_path.display()))
        .arg(format!("--socket={}", sock_path.display()))
        .arg("--tun=tailscale0")
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(err_file));

    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::internal(format!("spawn tailscaled: {e}")))?;

    if let Some(pid) = child.id() {
        let _ = write_atomic_async(
            pid_path.to_path_buf(),
            format!("{pid}\n").into_bytes(),
            0o600,
        )
        .await;
    }

    for _ in 0..100 {
        if socket_ready(sock_path) {
            return Ok(child);
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(AppError::internal(format!(
                "tailscaled exited early with {status}"
            )));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(child)
}

pub(crate) fn build_up_args(
    sim: bool,
    login_server: Option<&str>,
    exit_node: bool,
    exit_id: Option<&str>,
    routes: &[String],
) -> Vec<String> {
    if sim {
        let mut up_args = vec!["up".into()];
        if let Some(server) = login_server {
            up_args.push(format!("--login-server={server}"));
        }
        if exit_node {
            up_args.push(match exit_id {
                Some(node) => format!("--exit-node={node}"),
                None => "--advertise-exit-node".into(),
            });
        }
        if !routes.is_empty() {
            up_args.push(format!("--advertise-routes={}", routes.join(",")));
        }
        return up_args;
    }
    let (exit_flag, adv_flag) = match (exit_node, exit_id) {
        (true, Some(node)) => (format!("--exit-node={node}"), "--advertise-exit-node=false"),
        (true, None) => ("--exit-node=".into(), "--advertise-exit-node=true"),
        (false, _) => ("--exit-node=".into(), "--advertise-exit-node=false"),
    };
    vec![
        "set".into(),
        "--accept-dns=false".into(),
        "--accept-routes=true".into(),
        exit_flag,
        adv_flag.into(),
        format!("--advertise-routes={}", routes.join(",")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_localapi_prefs_for_exit_node_routes_and_login_server() {
        let p = build_localapi_prefs_payload(
            true,
            Some("https://headscale.example"),
            true,
            Some("n123"),
            &["192.168.43.0/24".to_string()],
        );
        assert_eq!(p["WantRunning"], true);
        assert_eq!(p["WantRunningSet"], true);
        assert_eq!(p["CorpDNS"], false);
        assert_eq!(p["RouteAll"], true);
        assert_eq!(p["ControlURL"], "https://headscale.example");
        assert_eq!(p["ControlURLSet"], true);
        assert_eq!(p["ExitNodeID"], "n123");
        assert_eq!(p["ExitNodeIP"], "");
        assert_eq!(p["AdvertiseRoutes"], serde_json::json!(["192.168.43.0/24"]));

        let p_ip = build_localapi_prefs_payload(true, None, true, Some("100.64.0.9"), &[]);
        assert_eq!(p_ip["ExitNodeIP"], "100.64.0.9");
        assert_eq!(p_ip["ExitNodeID"], "");
        assert!(p_ip.get("ControlURLSet").is_none());

        let p_adv =
            build_localapi_prefs_payload(true, None, true, None, &["192.168.43.0/24".to_string()]);
        assert_eq!(
            p_adv["AdvertiseRoutes"],
            serde_json::json!(["192.168.43.0/24", "0.0.0.0/0", "::/0"])
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn localapi_client_handles_up_down_login_and_chunked_status() {
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("tailscaled.sock");
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();
        let seen = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let seen_srv = seen.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut conn, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 4096];
                let n = conn.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("").to_string();
                let body = req
                    .split_once("\r\n\r\n")
                    .map(|(_, b)| b.to_string())
                    .unwrap_or_default();
                seen_srv.lock().unwrap().push((first_line.clone(), body));

                let resp = if first_line.starts_with("PATCH /localapi/v0/prefs ") {
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"WantRunning\":true}".to_string()
                } else if first_line.starts_with("POST /localapi/v0/login-interactive ") {
                    "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_string()
                } else if first_line.starts_with("GET /localapi/v0/status ") {
                    let json = r#"{"BackendState":"NeedsLogin","AuthURL":"https://login.example/a/xyz","Peer":{}}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                        json.len(),
                        json
                    )
                } else {
                    "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = conn.write_all(resp.as_bytes()).await;
                let _ = conn.shutdown().await;
            }
        });

        localapi_up(
            &sock,
            Some("https://login.example"),
            false,
            None,
            &["192.168.43.0/24".to_string()],
        )
        .await
        .unwrap();

        let auth = localapi_login_interactive(&sock, Some("https://login.example"))
            .await
            .unwrap();
        assert_eq!(auth.as_deref(), Some("https://login.example/a/xyz"));

        localapi_down(&sock).await.unwrap();

        server.abort();
        let reqs = seen.lock().unwrap();
        assert!(reqs
            .iter()
            .any(|(l, b)| l.starts_with("PATCH /localapi/v0/prefs")
                && b.contains("\"WantRunning\":true")
                && b.contains("\"CorpDNS\":false")));
        assert!(reqs
            .iter()
            .any(|(l, _)| l.starts_with("POST /localapi/v0/login-interactive")));
        assert!(reqs
            .iter()
            .any(|(l, b)| l.starts_with("PATCH /localapi/v0/prefs")
                && b.contains("\"WantRunning\":false")));
    }

    #[cfg(unix)]
    #[test]
    fn decode_chunked_rejects_usize_overflow_and_oversized_body() {
        assert_eq!(
            decode_chunked(b"fffffffffffffffe\r\nhello\r\n0\r\n\r\n"),
            None
        );
        assert_eq!(
            decode_chunked(b"ffffffffffffffff\r\nhello\r\n0\r\n\r\n"),
            None
        );
        assert_eq!(decode_chunked(b"5\r\nhelloXX0\r\n\r\n"), None);
        // Oversized valid chunk exceeding 8 MiB cap must be rejected cleanly.
        let chunk_len = MAX_LOCALAPI_CHUNKED_BODY_BYTES + 1;
        let mut oversized = format!("{chunk_len:x}\r\n").into_bytes();
        oversized.resize(oversized.len() + chunk_len, b'a');
        oversized.extend_from_slice(b"\r\n0\r\n\r\n");
        assert_eq!(decode_chunked(&oversized), None);
        assert_eq!(
            decode_chunked(b"5\r\nhello\r\n0\r\n\r\n").as_deref(),
            Some(b"hello".as_slice())
        );
    }
}
