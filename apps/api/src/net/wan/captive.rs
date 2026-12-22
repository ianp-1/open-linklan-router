use std::net::IpAddr;
use std::path::Path;

use serde_json::Value;

use crate::shim_exec::BinRunner;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectivityNetwork {
    pub iface: String,
    pub score: Option<u32>,
    pub validated: bool,
    pub captive_portal: bool,
    pub dns_servers: Vec<IpAddr>,
    pub has_http_proxy: bool,
    pub portal_url: Option<String>,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectivitySnapshot {
    pub active_iface: Option<String>,
    pub networks: Vec<ConnectivityNetwork>,
}

impl ConnectivitySnapshot {
    pub fn find_iface(&self, iface: &str) -> Option<&ConnectivityNetwork> {
        self.networks.iter().find(|n| n.iface == iface)
    }

    pub fn active(&self) -> Option<&ConnectivityNetwork> {
        if let Some(ref iface) = self.active_iface {
            if let Some(net) = self.find_iface(iface) {
                return Some(net);
            }
        }
        self.networks.iter().find(|n| n.is_default)
    }
}

pub async fn fetch_connectivity(runner: &BinRunner, data_dir: &Path) -> ConnectivitySnapshot {
    if let Some(raw) = runner
        .run_boot_stub_ipc(
            data_dir,
            "wan_conn",
            "com.openlinklan.bootstub.ACTION_GET_CONNECTIVITY",
            &[],
        )
        .await
    {
        if let Some(snap) = parse_boot_stub_connectivity(&raw) {
            return snap;
        }
    }
    if let Ok(text) = runner.run_ok("dumpsys", ["connectivity"]).await {
        return parse_dumpsys_connectivity(&text);
    }
    ConnectivitySnapshot::default()
}

fn json_str(obj: &Value, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn json_bool(obj: &Value, key: &str) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn parse_json_network(obj: &Value, iface: String, is_default: bool) -> ConnectivityNetwork {
    ConnectivityNetwork {
        iface,
        score: obj
            .get("score")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok()),
        validated: json_bool(obj, "validated"),
        captive_portal: json_bool(obj, "captive_portal"),
        dns_servers: parse_ip_array(obj.get("dns_servers")),
        has_http_proxy: json_bool(obj, "has_http_proxy"),
        portal_url: json_str(obj, "portal_url"),
        is_default,
    }
}

pub fn parse_boot_stub_connectivity(raw: &str) -> Option<ConnectivitySnapshot> {
    let val: Value = serde_json::from_str(raw.trim()).ok()?;
    let active_iface = json_str(&val, "active_iface");

    let mut networks = Vec::new();
    if let Some(arr) = val.get("networks").and_then(Value::as_array) {
        for item in arr {
            let Some(iface) = json_str(item, "iface") else {
                continue;
            };
            let is_default = active_iface.as_deref() == Some(iface.as_str())
                || json_bool(item, "is_default")
                || json_bool(item, "active");
            networks.push(parse_json_network(item, iface, is_default));
        }
    }

    if let Some(ref active) = active_iface {
        if !networks.iter().any(|n| &n.iface == active) {
            networks.push(parse_json_network(&val, active.clone(), true));
        }
    }

    Some(ConnectivitySnapshot {
        active_iface,
        networks,
    })
}

pub fn parse_dumpsys_connectivity(text: &str) -> ConnectivitySnapshot {
    let default_net_id = text.lines().find_map(|line| {
        let id = line.trim().strip_prefix("Active default network:")?.trim();
        (!id.is_empty() && !id.eq_ignore_ascii_case("none") && id != "null").then(|| id.to_string())
    });

    let mut networks: Vec<ConnectivityNetwork> = Vec::new();
    let mut active_iface: Option<String> = None;
    let mut current_block = String::new();
    let mut in_agent = false;

    let mut flush_block = |block: &mut String| {
        if let Some(net) = parse_agent_info(block, default_net_id.as_deref()) {
            if net.is_default {
                active_iface = Some(net.iface.clone());
            }
            upsert_network(&mut networks, net);
        }
        block.clear();
    };

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("NetworkAgentInfo{") {
            if in_agent {
                flush_block(&mut current_block);
            }
            in_agent = true;
            current_block.push_str(trimmed);
            current_block.push(' ');
        } else if in_agent {
            if trimmed.is_empty()
                || trimmed.starts_with("Requests:")
                || trimmed.starts_with("NetworkFactory")
            {
                flush_block(&mut current_block);
                in_agent = false;
            } else {
                current_block.push_str(trimmed);
                current_block.push(' ');
            }
        }
    }
    if in_agent && !current_block.is_empty() {
        flush_block(&mut current_block);
    }

    if active_iface.is_none() {
        active_iface = networks
            .iter()
            .max_by_key(|n| n.score.unwrap_or(0))
            .map(|n| n.iface.clone());
    }

    ConnectivitySnapshot {
        active_iface,
        networks,
    }
}

fn upsert_network(list: &mut Vec<ConnectivityNetwork>, net: ConnectivityNetwork) {
    if let Some(existing) = list.iter_mut().find(|n| n.iface == net.iface) {
        let replace = net.is_default
            || (!existing.is_default && net.score.unwrap_or(0) >= existing.score.unwrap_or(0));
        if replace {
            *existing = net;
        }
    } else {
        list.push(net);
    }
}

fn parse_agent_info(block: &str, default_net_id: Option<&str>) -> Option<ConnectivityNetwork> {
    let iface = extract_after_token(block, "InterfaceName:")?
        .split_whitespace()
        .next()?
        .trim_end_matches([',', '}', ']'])
        .to_string();
    if iface.is_empty() {
        return None;
    }

    let net_id = extract_braced(block, "network{");
    let is_default = default_net_id.is_some() && net_id.as_deref() == default_net_id;

    let score = extract_braced(block, "Score{")
        .and_then(|s| {
            s.split_whitespace()
                .next()
                .and_then(|n| n.parse::<u32>().ok())
        })
        .or_else(|| {
            extract_after_token(block, "score=")
                .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
        });

    let caps_upper = extract_after_token(block, "Capabilities:")
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_default();
    let validated = has_cap_token(&caps_upper, "VALIDATED");
    let captive_portal = has_cap_token(&caps_upper, "CAPTIVE_PORTAL");

    let dns_servers = extract_bracket_list(block, "DnsAddresses:")
        .map(|list| {
            list.split([',', ' ', '\t'])
                .filter_map(|tok| {
                    let clean = tok.trim().trim_start_matches('/');
                    clean.parse::<IpAddr>().ok()
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let has_http_proxy = parse_http_proxy_present(block);
    let portal_url = extract_after_token(block, "RedirectUrl:")
        .or_else(|| extract_after_token(block, "mRedirectUrl="))
        .and_then(|rest| {
            let tok = rest
                .split_whitespace()
                .next()?
                .trim_end_matches([',', '}', ']']);
            if tok.starts_with("http://") || tok.starts_with("https://") {
                Some(tok.to_string())
            } else {
                None
            }
        });

    Some(ConnectivityNetwork {
        iface,
        score,
        validated,
        captive_portal,
        dns_servers,
        has_http_proxy,
        portal_url,
        is_default,
    })
}

fn has_cap_token(caps_upper: &str, token: &str) -> bool {
    let section = caps_upper
        .split([']', '}', ' '])
        .next()
        .unwrap_or(caps_upper);
    section.split('&').any(|part| part.trim() == token)
}

fn extract_after_token<'a>(haystack: &'a str, token: &str) -> Option<&'a str> {
    let idx = haystack.find(token)?;
    Some(haystack[idx + token.len()..].trim_start())
}

fn extract_braced(haystack: &str, prefix: &str) -> Option<String> {
    let rest = extract_after_token(haystack, prefix)?;
    let end = rest.find('}')?;
    Some(rest[..end].trim().to_string())
}

fn extract_bracket_list(haystack: &str, key: &str) -> Option<String> {
    let rest = extract_after_token(haystack, key)?;
    let open = rest.find('[')?;
    let after_open = &rest[open + 1..];
    let close = after_open.find(']')?;
    Some(after_open[..close].trim().to_string())
}

fn parse_http_proxy_present(block: &str) -> bool {
    let Some(rest) = extract_after_token(block, "HttpProxy:") else {
        return false;
    };
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("null") || lower.starts_with("none") {
        return false;
    }
    if let Some(after_open) = rest.strip_prefix('[') {
        let Some(close) = after_open.find(']') else {
            return false;
        };
        let host = after_open[..close].trim();
        return !host.is_empty() && !host.eq_ignore_ascii_case("null");
    }
    let first = rest.split_whitespace().next().unwrap_or("");
    !first.is_empty() && !first.starts_with("xl=") && first != "}" && first != "}}"
}

fn parse_ip_array(val: Option<&Value>) -> Vec<IpAddr> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(Value::as_str)
        .filter_map(|s| s.trim().trim_start_matches('/').parse::<IpAddr>().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hil1_ccmni0_and_wlan0_dumpsys_connectivity() {
        let sample = r#"
Active default network: 105
NetworkAgentInfo{ ni{[type: MOBILE[NR], state: CONNECTED/CONNECTED]}  network{102}  nethandle{438}  lp{{InterfaceName: ccmni0 LinkAddresses: [ 203.0.113.10/32 ] DnsAddresses: [ /192.0.2.53,/198.51.100.53 ] Domains: null MTU: 1500 HttpProxy: [proxy.example.net] 8080 xl=}}  nc{[ Transports: CELLULAR Capabilities: INTERNET&NOT_RESTRICTED&TRUSTED&NOT_VPN&VALIDATED&NOT_ROAMING ]}  Score{50} }
NetworkAgentInfo{ ni{[type: WIFI[], state: CONNECTED/CONNECTED]}  network{105}  nethandle{451}  lp{{InterfaceName: wlan0 LinkAddresses: [ 198.51.100.24/24 ] DnsAddresses: [ /192.0.2.1 ] Domains: null MTU: 1500 }}  nc{[ Transports: WIFI Capabilities: INTERNET&NOT_RESTRICTED&TRUSTED&NOT_VPN&VALIDATED ]}  Score{60} }
"#;
        let snap = parse_dumpsys_connectivity(sample);
        assert_eq!(snap.active_iface.as_deref(), Some("wlan0"));

        let ccmni = snap.find_iface("ccmni0").unwrap();
        assert_eq!(ccmni.score, Some(50));
        assert!(ccmni.validated);
        assert!(!ccmni.captive_portal);
        assert_eq!(ccmni.dns_servers.len(), 2);
        assert!(ccmni.has_http_proxy);
        assert!(!ccmni.is_default);

        let wlan = snap.find_iface("wlan0").unwrap();
        assert_eq!(wlan.score, Some(60));
        assert!(wlan.validated);
        assert!(!wlan.captive_portal);
        assert_eq!(wlan.dns_servers.len(), 1);
        assert!(!wlan.has_http_proxy);
        assert!(wlan.is_default);
    }

    #[test]
    fn parses_captive_portal_and_empty_proxy_in_dumpsys() {
        let sample = r#"
Active default network: 109
NetworkAgentInfo{ ni{[type: WIFI[]]}  network{109}  lp{{InterfaceName: wlan0 DnsAddresses: [ /192.0.2.53 ] HttpProxy: []}}  nc{[ Transports: WIFI Capabilities: INTERNET&CAPTIVE_PORTAL ]}  Score{60} RedirectUrl: http://portal.example.net/login }
"#;
        let snap = parse_dumpsys_connectivity(sample);
        let wlan = snap.active().unwrap();
        assert_eq!(wlan.iface, "wlan0");
        assert!(wlan.captive_portal);
        assert!(!wlan.validated);
        assert!(!wlan.has_http_proxy);
        assert_eq!(
            wlan.portal_url.as_deref(),
            Some("http://portal.example.net/login")
        );
    }

    #[test]
    fn parses_boot_stub_json_connectivity() {
        let raw = r#"{
            "active_iface": "wlan0",
            "validated": true,
            "captive_portal": false,
            "has_http_proxy": false,
            "dns_servers": ["192.0.2.53"],
            "networks": [
                {"iface": "ccmni0", "score": 50, "validated": false, "captive_portal": false, "has_http_proxy": true, "dns_servers": ["192.0.2.10", "198.51.100.10"]},
                {"iface": "wlan0", "is_default": true, "score": 60, "validated": true, "captive_portal": false, "has_http_proxy": false, "dns_servers": ["192.0.2.53"]}
            ]
        }"#;
        let snap = parse_boot_stub_connectivity(raw).unwrap();
        assert_eq!(snap.active_iface.as_deref(), Some("wlan0"));
        assert!(snap.find_iface("ccmni0").unwrap().has_http_proxy);
        assert!(!snap.find_iface("ccmni0").unwrap().validated);
        assert!(!snap.find_iface("ccmni0").unwrap().is_default);
        assert!(snap.find_iface("wlan0").unwrap().validated);
        assert!(snap.find_iface("wlan0").unwrap().is_default);

        // Legacy boot-stub emits "active" without "is_default" and newer APKs emit "portal_url".
        let legacy = r#"{
            "active_iface": null,
            "validated": false,
            "captive_portal": true,
            "has_http_proxy": false,
            "portal_url": "http://portal.example.net/login",
            "dns_servers": ["192.0.2.53"],
            "networks": [
                {"iface": "wlan0", "active": true, "validated": false, "captive_portal": true, "has_http_proxy": false, "portal_url": "http://portal.example.net/login", "dns_servers": ["192.0.2.53"]}
            ]
        }"#;
        let snap2 = parse_boot_stub_connectivity(legacy).unwrap();
        let wlan = snap2.find_iface("wlan0").unwrap();
        assert!(wlan.is_default);
        assert_eq!(
            wlan.portal_url.as_deref(),
            Some("http://portal.example.net/login")
        );
    }
}
