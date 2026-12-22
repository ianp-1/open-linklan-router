use std::collections::BTreeMap;

use serde::Deserialize;

use crate::types::TailscalePeer;

#[derive(Debug, Default)]
pub struct ParsedTsStatus {
    pub running: bool,
    pub logged_in: bool,
    pub tailnet_ip: Option<String>,
    pub magic_dns_name: Option<String>,
    pub tailnet_name: Option<String>,
    pub peers_online: u32,
    pub auth_url: Option<String>,
    pub peers: Vec<TailscalePeer>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct RawTsStatus {
    backend_state: String,
    current_tailnet: Option<RawTailnet>,
    #[serde(rename = "Self")]
    self_node: Option<RawTsSelf>,
    #[serde(rename = "AuthURL")]
    auth_url: String,
    peer: BTreeMap<String, RawTsPeer>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawTailnet {
    #[serde(rename = "MagicDNSSuffix")]
    magic_dns_suffix: String,
    #[serde(rename = "Name")]
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawTsSelf {
    #[serde(rename = "TailscaleIPs")]
    tailscale_ips: Vec<String>,
    #[serde(rename = "DNSName")]
    dns_name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct RawTsPeer {
    #[serde(rename = "ID")]
    id: String,
    host_name: String,
    #[serde(rename = "DNSName")]
    dns_name: String,
    #[serde(rename = "TailscaleIPs")]
    tailscale_ips: Vec<String>,
    #[serde(rename = "OS")]
    os: String,
    online: bool,
    active: bool,
    exit_node: bool,
    exit_node_option: bool,
    relay: String,
    tags: Vec<String>,
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

fn trim_dns(s: String) -> Option<String> {
    non_empty(s.trim_end_matches('.').to_string())
}

pub fn parse_tailscale_status(raw: &str) -> ParsedTsStatus {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<RawTsStatus>(trimmed) {
            let tailnet_name = v
                .current_tailnet
                .and_then(|t| trim_dns(t.magic_dns_suffix).or_else(|| trim_dns(t.name)));
            let mut peers_online = 0u32;
            let mut peers: Vec<TailscalePeer> = v
                .peer
                .into_iter()
                .map(|(key, p)| {
                    if p.online {
                        peers_online += 1;
                    }
                    let dns_name = trim_dns(p.dns_name);
                    let hostname = non_empty(p.host_name)
                        .or_else(|| {
                            dns_name
                                .as_deref()
                                .and_then(|d| d.split('.').next())
                                .map(str::to_string)
                        })
                        .unwrap_or_else(|| key.clone());
                    TailscalePeer {
                        id: non_empty(p.id).unwrap_or(key),
                        hostname,
                        dns_name,
                        tailscale_ip: p.tailscale_ips.into_iter().next().unwrap_or_default(),
                        os: non_empty(p.os),
                        online: p.online,
                        active: p.active,
                        is_exit_node: p.exit_node,
                        exit_node_option: p.exit_node_option,
                        relay: non_empty(p.relay),
                        tags: p.tags,
                    }
                })
                .collect();
            peers.sort_by(|a, b| {
                (
                    !a.is_exit_node,
                    !(a.online && a.exit_node_option),
                    !a.online,
                    a.hostname.to_ascii_lowercase(),
                )
                    .cmp(&(
                        !b.is_exit_node,
                        !(b.online && b.exit_node_option),
                        !b.online,
                        b.hostname.to_ascii_lowercase(),
                    ))
            });
            let (tailnet_ip, magic_dns_name) = match v.self_node {
                Some(s) => (s.tailscale_ips.into_iter().next(), trim_dns(s.dns_name)),
                None => (None, None),
            };
            return ParsedTsStatus {
                running: matches!(
                    v.backend_state.as_str(),
                    "Running" | "NeedsLogin" | "Starting"
                ),
                logged_in: v.backend_state == "Running",
                tailnet_ip,
                magic_dns_name,
                tailnet_name,
                peers_online,
                auth_url: non_empty(v.auth_url),
                peers,
            };
        }
    }
    let mut out = ParsedTsStatus::default();
    for tok in trimmed.split_whitespace() {
        if let Some((k, v)) = tok.split_once('=') {
            match k {
                "running" => out.running = v == "true",
                "logged_in" => out.logged_in = v == "true",
                "up" if v == "true" => out.running = true,
                _ => {}
            }
        }
    }
    out
}

pub fn extract_auth_url(raw: &str) -> Option<String> {
    raw.split_whitespace()
        .find(|w| w.starts_with("https://") || w.starts_with("http://"))
        .map(str::to_string)
}

pub fn validate_login_server(raw: Option<&str>) -> crate::error::AppResult<Option<String>> {
    let Some(s) = raw else {
        return Ok(None);
    };
    let trimmed = s.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 256 || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(crate::error::AppError::bad_request(
            "invalid login_server URL",
        ));
    }
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err(crate::error::AppError::bad_request(
            "login_server must start with https:// or http://",
        ));
    }
    Ok(Some(trimmed.to_string()))
}

#[cfg(target_os = "linux")]
pub fn open_netlink_route_socket() -> Option<tokio::io::unix::AsyncFd<std::os::unix::io::OwnedFd>> {
    use std::os::unix::io::{FromRawFd, OwnedFd};
    // SAFETY: standard AF_NETLINK NETLINK_ROUTE socket creation and bind; wrapped in OwnedFd for I/O safety.
    unsafe {
        let fd = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        );
        if fd < 0 {
            return None;
        }
        let owned = OwnedFd::from_raw_fd(fd);
        let mut addr: libc::sockaddr_nl = std::mem::zeroed();
        addr.nl_family = libc::AF_NETLINK as u16;
        let v6_rule_grp = 1u32 << (libc::RTNLGRP_IPV6_RULE - 1);
        addr.nl_groups = (libc::RTMGRP_LINK as u32) | (libc::RTMGRP_IPV4_RULE as u32) | v6_rule_grp;
        if libc::bind(
            fd,
            (&addr as *const libc::sockaddr_nl).cast::<libc::sockaddr>(),
            std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        ) < 0
        {
            return None;
        }
        tokio::io::unix::AsyncFd::register(owned).ok()
    }
}

#[cfg(target_os = "linux")]
pub fn drain_netlink(fd: &std::os::unix::io::OwnedFd) {
    use std::os::unix::io::AsRawFd;
    let mut buf = [0u8; 4096];
    loop {
        // SAFETY: valid non-blocking netlink fd and stack buffer.
        if unsafe { libc::recv(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) } <= 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sim_and_json_tailscale_status() {
        let sim = parse_tailscale_status("running=true logged_in=true up=true\n");
        assert!(sim.running && sim.logged_in);

        let json = r#"{"BackendState":"Running","CurrentTailnet":{"Name":"example.ts.net"},"Self":{"TailscaleIPs":["100.64.0.9"],"DNSName":"la7.ts.net."},"Peer":{"a":{"ID":"n1","HostName":"exit-us","DNSName":"exit-us.example.ts.net.","TailscaleIPs":["100.64.0.2"],"OS":"linux","Online":true,"Active":true,"ExitNode":true,"ExitNodeOption":true,"Relay":"ord"},"b":{"ID":"n2","HostName":"macbook","DNSName":"macbook.example.ts.net.","TailscaleIPs":["100.64.0.3"],"OS":"macOS","Online":false,"ExitNodeOption":false}}}"#;
        let parsed = parse_tailscale_status(json);
        assert!(parsed.running && parsed.logged_in);
        assert_eq!(parsed.tailnet_ip.as_deref(), Some("100.64.0.9"));
        assert_eq!(parsed.magic_dns_name.as_deref(), Some("la7.ts.net"));
        assert_eq!(parsed.tailnet_name.as_deref(), Some("example.ts.net"));
        assert_eq!(parsed.peers_online, 1);
        assert_eq!(parsed.peers.len(), 2);
        assert!(parsed.peers[0].is_exit_node);
        assert_eq!(parsed.peers[0].hostname, "exit-us");
        assert!(!parsed.peers[1].online);
    }

    #[test]
    fn rule_matching_handles_tabs_and_extra_whitespace() {
        use super::super::util::normalize_ws;
        let expected = "5240: from all fwmark 0x80000/0xff0000 lookup ccmni1";
        assert_eq!(
            normalize_ws("5240:\tfrom all fwmark 0x80000/0xff0000 lookup ccmni1 "),
            expected
        );
        assert_ne!(
            normalize_ws("5240:\tfrom all fwmark 0x10000/0xff0000 lookup ccmni1"),
            expected
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tailscale_spawns_daemon_preserves_hostname_and_never_calls_tailscaled_as_cli() {
        use super::super::tailscale::TailscaleManager;
        use crate::config::AgentConfig;
        use crate::redact::LogRing;
        use crate::shim_exec::BinRunner;
        use crate::test_support::write_sh_stubs;
        use std::sync::Arc;
        use tokio::sync::RwLock;

        let dir = tempfile::tempdir().unwrap();
        let ts_dir = dir.path().join("tailscale");
        let bin_dir = dir.path().join("bin");
        let daemon_log = dir.path().join("daemon_args.log");
        let cli_log = dir.path().join("cli_args.log");

        let daemon_script = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\necho \"HOME=$HOME XDG_CACHE_HOME=$XDG_CACHE_HOME TS_LOGS_DIR=$TS_LOGS_DIR\" >> \"{}\"\nif [ \"$1\" = \"--version\" ]; then echo \"1.106.6\"; exit 0; fi\nfor a in \"$@\"; do\n  case \"$a\" in --socket=*) SOCK=\"${{a#--socket=}}\" ;; esac\ndone\nexec python3 -c \"import signal,socket,sys,time; signal.signal(signal.SIGTERM, lambda *_: sys.exit(0)); s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(1); time.sleep(30)\" \"$SOCK\"\n",
            daemon_log.display(),
            daemon_log.display()
        );
        write_sh_stubs(&ts_dir, &[("tailscaled", &daemon_script)]);

        let cfg = AgentConfig {
            tailscale_login_server: Some("https://scale.example.test".to_string()),
            ..Default::default()
        };
        let mgr = TailscaleManager::new(
            BinRunner::new(&bin_dir),
            Arc::new(RwLock::new(cfg)),
            dir.path().to_path_buf(),
            LogRing::new(),
        );
        assert!(mgr.login(None).await.is_err());
        assert!(!std::fs::read_to_string(&daemon_log)
            .unwrap_or_default()
            .contains("login"));

        let ipt = "#!/bin/sh\nfor a in \"$@\"; do if [ \"$a\" = \"-C\" ]; then exit 1; fi; done\nexit 0\n";
        let ip = "#!/bin/sh\nif [ \"$2\" = \"rule\" ] && [ \"$3\" = \"show\" ]; then printf '5240:\\tfrom all fwmark 0x80000/0xff0000 lookup ccmni1\\n'; fi\n";
        write_sh_stubs(
            &bin_dir,
            &[
                ("settings", "#!/bin/sh\necho null\n"),
                ("dumpsys", ipt),
                ("ip", ip),
                ("iptables", ipt),
                ("ip6tables", ipt),
            ],
        );
        let cli_script = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nhas_up=0; has_login=0\nfor a in \"$@\"; do\n  if [ \"$a\" = \"up\" ]; then has_up=1; fi\n  case \"$a\" in --login-server=*) has_login=1 ;; esac\n  if [ \"$a\" = \"status\" ]; then echo '{{\"BackendState\":\"Running\",\"Self\":{{\"TailscaleIPs\":[\"100.64.0.77\"],\"DNSName\":\"test.ts.net.\"}},\"Peer\":{{}}}}'; exit 0; fi\ndone\nif [ \"$has_up\" -eq 1 ] && [ \"$has_login\" -eq 1 ]; then\n  echo \"Error: changing settings via 'tailscale up' requires mentioning all non-default flags --hostname=la7-5g\" >&2\n  exit 1\nfi\nexit 0\n",
            cli_log.display()
        );
        write_sh_stubs(&ts_dir, &[("tailscale", &cli_script)]);

        let st = mgr.up().await.unwrap();
        assert!(st.running);
        assert_eq!(st.tailnet_ip.as_deref(), Some("100.64.0.77"));
        let cli_calls = std::fs::read_to_string(&cli_log).unwrap();
        assert!(cli_calls.contains(&format!(
            "--socket={}",
            ts_dir.join("tailscaled.sock").display()
        )));
        assert!(cli_calls.contains("set --accept-dns=false --accept-routes=true"));
        assert!(cli_calls.contains("tailscaled.sock up\n"));
        assert!(cli_calls.contains("status --json"));
        let d_calls = std::fs::read_to_string(&daemon_log).unwrap();
        assert!(d_calls.contains(&format!("HOME={}", ts_dir.display())));
        assert!(d_calls.contains(&format!("XDG_CACHE_HOME={}", ts_dir.join("logs").display())));
        assert!(d_calls.contains(&format!("TS_LOGS_DIR={}", ts_dir.join("logs").display())));
        let _ = mgr.down().await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn apply_rules_resolves_default_wan_and_handles_missing_tables() {
        use super::super::tailscale_rules::apply_rules_locked;
        use crate::shim_exec::BinRunner;
        use crate::test_support::write_sh_stubs;

        let dir = tempfile::tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        let ip_log = dir.path().join("ip_calls.log");
        let ip_script = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nif [ \"$2\" = \"rule\" ] && [ \"$3\" = \"show\" ]; then\n  if [ \"$1\" = \"-4\" ]; then\n    printf '5240:\\tfrom all fwmark 0x80000/0xff0000 lookup ccmni1\\n22000:\\tfrom all fwmark 0x0/0xffff iif lo lookup ccmni0\\n'\n  elif [ \"$1\" = \"-6\" ]; then\n    printf '22000:\\tfrom all fwmark 0x0/0xffff iif lo lookup ccmni1\\n'\n  fi\nfi\nexit 0\n",
            ip_log.display()
        );
        write_sh_stubs(
            &bin_dir,
            &[
                ("ip", &ip_script),
                ("iptables", "#!/bin/sh\nexit 0\n"),
                ("ip6tables", "#!/bin/sh\nexit 0\n"),
            ],
        );
        let runner = BinRunner::new(&bin_dir);
        apply_rules_locked(&runner, true).await.unwrap();
        let calls = std::fs::read_to_string(&ip_log).unwrap();
        assert!(calls.contains("-4 rule del pref 5240 fwmark 0x80000/0xff0000 lookup ccmni1"));
        assert!(calls.contains("-4 rule add pref 5240 fwmark 0x80000/0xff0000 lookup ccmni0"));
        assert!(calls.contains("-6 rule add pref 5240 fwmark 0x80000/0xff0000 lookup ccmni1"));

        std::fs::write(&ip_log, "").unwrap();
        let empty_ip = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
            ip_log.display()
        );
        write_sh_stubs(&bin_dir, &[("ip", &empty_ip)]);
        apply_rules_locked(&runner, false).await.unwrap();
        assert!(!std::fs::read_to_string(&ip_log)
            .unwrap()
            .contains("rule add"));
    }
}
