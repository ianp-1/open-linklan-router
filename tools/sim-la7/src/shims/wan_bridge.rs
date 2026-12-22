use std::path::Path;

use super::ledger::write_atomic_bytes;
use super::ledger::ShimLedger;
use super::wan::{
    connect_wifi, default_scan_results, sync_wan_network_state, SimWanState,
    CELLULAR_DEFAULT_IFACE, CELLULAR_DNS, CELLULAR_GW, CELLULAR_IP_CIDR, CELLULAR_PROXY,
    ETH_DHCP_CIDR, ETH_DHCP_GW, ETH_DNS, ETH_IFACE, NET_ID_CELLULAR, NET_ID_ETH, NET_ID_WIFI,
    SCORE_CELLULAR, SCORE_ETH, WIFI_DNS, WIFI_GW, WIFI_IFACE,
};

const LEGACY_DHCP_RANGES: &str = "[192.168.42.2, 192.168.42.254, 192.168.43.2, 192.168.43.254, 192.168.44.2, 192.168.44.254, 192.168.45.2, 192.168.45.254, 192.168.46.2, 192.168.46.254, 192.168.47.2, 192.168.47.254, 192.168.48.2, 192.168.48.254, 192.168.49.2, 192.168.49.254]";

fn eth_effective_network(wan: &SimWanState) -> (String, String, Vec<String>) {
    if wan.eth_ip_mode == "static" {
        if let (Some(cidr), Some(gw)) = (&wan.eth_ipv4_cidr, &wan.eth_gateway) {
            let dns = if wan.eth_dns_servers.is_empty() {
                ETH_DNS.iter().map(|s| (*s).to_string()).collect()
            } else {
                wan.eth_dns_servers.clone()
            };
            return (cidr.clone(), gw.clone(), dns);
        }
    }
    (
        ETH_DHCP_CIDR.to_string(),
        ETH_DHCP_GW.to_string(),
        ETH_DNS.iter().map(|s| (*s).to_string()).collect(),
    )
}

pub(crate) fn format_dumpsys_connectivity(wan: &SimWanState) -> String {
    let active_id = wan.active_default_net_id();
    let mut out = format!(
        "NetworkFactories for: Telephony Ethernet Wifi\nActive default network: {active_id}\n\nCurrent Networks:\n"
    );
    if wan.eth_wan_eligible() {
        let (eth_cidr, eth_gw, eth_dns) = eth_effective_network(wan);
        let eth_dns_refs: Vec<&str> = eth_dns.iter().map(String::as_str).collect();
        out.push_str(&format_network_agent(
            NET_ID_ETH,
            "ETHERNET[]",
            "ETHERNET",
            ETH_IFACE,
            &eth_cidr,
            &eth_gw,
            &eth_dns_refs,
            None,
            SCORE_ETH,
            wan.eth_inet_ok,
            wan.eth_captive,
        ));
    }
    if let Some(c) = wan.wifi_connected.as_ref().filter(|_| wan.wifi_enabled) {
        out.push_str(&format_network_agent(
            NET_ID_WIFI,
            &format!("WIFI[] extra: \"{}\"", c.ssid),
            "WIFI",
            WIFI_IFACE,
            &format!("{}/24", c.ip),
            WIFI_GW,
            WIFI_DNS,
            None,
            wan.wifi_score,
            wan.wifi_inet_ok,
            wan.wifi_captive,
        ));
    }
    out.push_str(&format_network_agent(
        NET_ID_CELLULAR,
        "MOBILE[NR]",
        "CELLULAR",
        CELLULAR_DEFAULT_IFACE,
        CELLULAR_IP_CIDR,
        CELLULAR_GW,
        CELLULAR_DNS,
        Some(CELLULAR_PROXY),
        SCORE_CELLULAR,
        wan.cellular_inet_ok,
        false,
    ));
    out
}

#[allow(clippy::too_many_arguments)]
fn format_network_agent(
    net_id: u32,
    ni_type: &str,
    transport: &str,
    iface: &str,
    link_addr: &str,
    gw: &str,
    dns: &[&str],
    http_proxy: Option<&str>,
    score: u8,
    inet_ok: bool,
    captive: bool,
) -> String {
    let mut caps = vec!["INTERNET", "NOT_RESTRICTED", "TRUSTED", "NOT_VPN"];
    if transport != "CELLULAR" {
        caps.insert(0, "NOT_METERED");
    }
    if captive {
        caps.push("CAPTIVE_PORTAL");
    } else if inet_ok {
        caps.push("VALIDATED");
    }
    let dns_fmt = dns
        .iter()
        .map(|ip| format!("/{ip}"))
        .collect::<Vec<_>>()
        .join(",");
    let proxy_part = http_proxy
        .map(|p| format!(" HttpProxy: {p}"))
        .unwrap_or_default();
    let validated = !captive && inet_ok;
    let portal_part = if captive {
        " RedirectUrl: http://192.0.2.254/portal"
    } else {
        ""
    };
    format!(
        "  NetworkAgentInfo{{ ni{{[type: {ni_type}, state: CONNECTED/CONNECTED, available: true]}}  network{{{net_id}}}  lp{{{{InterfaceName: {iface} LinkAddresses: [ {link_addr} ] DnsAddresses: [ {dns_fmt} ] Domains: null MTU: 1500{proxy_part} Routes: [ 0.0.0.0/0 -> {gw} {iface} mtu 0 ]}}}}  nc{{[ Transports: {transport} Capabilities: {} ]}}  Score{{{score}}}  everValidated{{{validated}}}  lastValidated{{{validated}}}  everCaptivePortalDetected{{{captive}}}  lastCaptivePortalDetected{{{captive}}}{portal_part} }}\n",
        caps.join("&")
    )
}

pub(crate) fn format_dumpsys_tethering(ledger: &ShimLedger) -> String {
    let disabled = ledger
        .current
        .settings_global
        .get("tether_offload_disabled")
        .is_some_and(|v| v == "1");
    let bpf = !disabled;
    let upstream = ledger.current.wan.active_default_iface();
    let mut tethered = String::new();
    if ledger.current.softap.enabled {
        tethered.push_str("    ap0 - TetheredState\n");
    }
    if ledger.current.wan.rndis_up {
        tethered.push_str("    rndis0 - TetheredState\n");
    }
    if ledger.current.wan.tether_eth_enabled {
        tethered.push_str("    eth0 - TetheredState\n");
    }
    format!(
        "  enableBpfOffload: {bpf}\n  mIsBpfEnabled: {bpf}\n  Upstream wanted: true\n  Current upstream interface(s): [{upstream}]\n  legacyDhcpRanges: {LEGACY_DHCP_RANGES}\n  mTetherStates:\n{tethered}"
    )
}

pub(crate) fn format_dumpsys_ethernet(wan: &SimWanState) -> String {
    let mut out = String::from("EthernetServiceImpl\n  mStarted: true\n  Tracking interfaces:\n");
    if wan.eth_plugged {
        out.push_str(&format!(
            "    eth0: Tracking (role={}, carrier={}, speed={}, duplex={}, mode={})\n",
            wan.eth_role, wan.eth_carrier, wan.eth_speed_mbps, wan.eth_duplex, wan.eth_ip_mode
        ));
    } else {
        out.push_str("    (none)\n");
    }
    out
}

pub(crate) fn handle_am_wan(ledger: &mut ShimLedger, refs: &[&str], action: &str) -> bool {
    let get_str = |key: &str| -> Option<String> {
        refs.windows(3)
            .find(|w| w[0] == "--es" && w[1] == key)
            .map(|w| w[2].to_string())
    };
    let get_bool = |key: &str| -> Option<bool> {
        refs.windows(3)
            .find(|w| w[0] == "--ez" && w[1] == key)
            .and_then(|w| w[2].parse::<bool>().ok())
    };
    let get_int = |key: &str| -> Option<i64> {
        refs.windows(3)
            .find(|w| w[0] == "--ei" && w[1] == key)
            .and_then(|w| w[2].parse::<i64>().ok())
    };
    let out_file = get_str("out_file");

    match action {
        "com.openlinklan.bootstub.ACTION_WIFI_SCAN" => {
            if ledger.current.wan.wifi_enabled {
                ledger.current.wan.wifi_scan_cache = default_scan_results();
            }
            if let Some(path) = out_file {
                let results: Vec<serde_json::Value> = if ledger.current.wan.wifi_enabled {
                    ledger
                        .current
                        .wan
                        .wifi_scan_cache
                        .iter()
                        .map(|ap| {
                            serde_json::json!({
                                "ssid": ap.ssid,
                                "bssid": ap.bssid,
                                "frequency": ap.freq_mhz,
                                "level": ap.rssi_dbm,
                                "capabilities": ap.flags,
                            })
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let body = serde_json::json!({
                    "started": ledger.current.wan.wifi_enabled,
                    "results": results,
                });
                let _ = write_json_out(&path, &body);
            }
            true
        }
        "com.openlinklan.bootstub.ACTION_WIFI_CONNECT" => {
            let ssid = get_str("ssid").unwrap_or_default();
            let security = get_str("security").unwrap_or_else(|| "open".to_string());
            let pass = get_str("passphrase");
            let bssid = get_str("bssid");
            let hidden = get_bool("hidden").unwrap_or(false);
            let disable_mac_rand = get_bool("disable_mac_rand").unwrap_or(false);
            let res = if ssid.is_empty() {
                Err(super::ledger::ShimOutput::err(1, "missing ssid"))
            } else {
                connect_wifi(ledger, &ssid, &security, pass, bssid, hidden).inspect(|&id| {
                    ledger.current.wan.wifi_disable_mac_rand = disable_mac_rand;
                    if let Some(n) = ledger
                        .current
                        .wan
                        .wifi_saved_networks
                        .iter_mut()
                        .find(|n| n.id == id)
                    {
                        n.disable_mac_rand = disable_mac_rand;
                    }
                })
            };
            if let Some(path) = out_file {
                let body = match res {
                    Ok(id) => serde_json::json!({ "ok": true, "network_id": id }),
                    Err(_) => serde_json::json!({ "ok": false, "network_id": -1 }),
                };
                let _ = write_json_out(&path, &body);
            }
            true
        }
        "com.openlinklan.bootstub.ACTION_WIFI_DISCONNECT" => {
            ledger.current.wan.wifi_connected = None;
            sync_wan_network_state(ledger);
            if let Some(path) = out_file {
                let _ = write_json_out(&path, &serde_json::json!({ "ok": true }));
            }
            true
        }
        "com.openlinklan.bootstub.ACTION_WIFI_FORGET" => {
            let target_id = get_int("network_id").and_then(|i| u32::try_from(i).ok());
            let target_ssid = get_str("ssid");
            let before = ledger.current.wan.wifi_saved_networks.len();
            ledger.current.wan.wifi_saved_networks.retain(|n| {
                let match_id = target_id.is_some_and(|id| n.id == id);
                let match_ssid = target_ssid.as_deref().is_some_and(|s| n.ssid == s);
                !(match_id || match_ssid)
            });
            let removed = ledger.current.wan.wifi_saved_networks.len() < before;
            if removed {
                let disconnect = ledger.current.wan.wifi_connected.as_ref().is_some_and(|c| {
                    target_id.is_some_and(|id| c.network_id == id)
                        || target_ssid.as_deref().is_some_and(|s| c.ssid == s)
                });
                if disconnect {
                    ledger.current.wan.wifi_connected = None;
                    sync_wan_network_state(ledger);
                }
            }
            if let Some(path) = out_file {
                let _ = write_json_out(&path, &serde_json::json!({ "ok": removed }));
            }
            true
        }
        "com.openlinklan.bootstub.ACTION_SET_ETH_TETHER" => {
            if let Some(enabled) = get_bool("enabled") {
                ledger.current.wan.tether_eth_enabled = enabled;
                ledger.current.wan.eth_role =
                    if enabled { "lan_tether" } else { "wan" }.to_string();
                sync_wan_network_state(ledger);
                if let Some(path) = out_file {
                    let _ = write_json_out(
                        &path,
                        &serde_json::json!({ "ok": true, "enabled": enabled }),
                    );
                }
            }
            true
        }
        "com.openlinklan.bootstub.ACTION_SET_ETH_IP_CONFIG" => {
            let mode = get_str("mode").unwrap_or_default().to_ascii_lowercase();
            let body = match mode.as_str() {
                "dhcp" => {
                    let w = &mut ledger.current.wan;
                    w.eth_ip_mode = "dhcp".to_string();
                    w.eth_ipv4_cidr = None;
                    w.eth_gateway = None;
                    w.eth_dns_servers.clear();
                    w.eth_domains = None;
                    sync_wan_network_state(ledger);
                    serde_json::json!({ "ok": true, "mode": "dhcp" })
                }
                "static" => {
                    let cidr = get_str("ipv4_cidr").filter(|s| !s.trim().is_empty());
                    let gw = get_str("gateway").filter(|s| !s.trim().is_empty());
                    let dns: Vec<String> = get_str("dns_servers")
                        .unwrap_or_default()
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    let domains = get_str("domains").filter(|s| !s.trim().is_empty());
                    if let (Some(c), Some(g)) = (cidr, gw) {
                        if !dns.is_empty() {
                            let w = &mut ledger.current.wan;
                            w.eth_ip_mode = "static".to_string();
                            w.eth_ipv4_cidr = Some(c);
                            w.eth_gateway = Some(g);
                            w.eth_dns_servers = dns;
                            w.eth_domains = domains;
                            sync_wan_network_state(ledger);
                            serde_json::json!({ "ok": true, "mode": "static" })
                        } else {
                            serde_json::json!({ "ok": false, "mode": "static", "error": "missing dns_servers" })
                        }
                    } else {
                        serde_json::json!({ "ok": false, "mode": "static", "error": "missing ipv4_cidr or gateway" })
                    }
                }
                _ => {
                    serde_json::json!({ "ok": false, "mode": mode, "error": "invalid mode" })
                }
            };
            if let Some(path) = out_file {
                let _ = write_json_out(&path, &body);
            }
            true
        }
        "com.openlinklan.bootstub.ACTION_GET_CONNECTIVITY" => {
            if let Some(path) = out_file {
                let body = connectivity_json(&ledger.current.wan);
                let _ = write_json_out(&path, &body);
            }
            true
        }
        _ => false,
    }
}

fn connectivity_json(wan: &SimWanState) -> serde_json::Value {
    let mut networks = Vec::new();
    let active_iface = wan.active_default_iface();
    let mut active_summary = None;

    if wan.eth_wan_eligible() {
        let (_, _, eth_dns) = eth_effective_network(wan);
        let entry = serde_json::json!({
            "iface": ETH_IFACE,
            "transports": ["ETHERNET"],
            "validated": !wan.eth_captive && wan.eth_inet_ok,
            "captive_portal": wan.eth_captive,
            "has_http_proxy": false,
            "dns_servers": eth_dns,
            "score": SCORE_ETH,
        });
        if active_iface == ETH_IFACE {
            active_summary = Some(entry.clone());
        }
        networks.push(entry);
    }
    if wan.wifi_wan_eligible() {
        let entry = serde_json::json!({
            "iface": WIFI_IFACE,
            "transports": ["WIFI"],
            "validated": !wan.wifi_captive && wan.wifi_inet_ok,
            "captive_portal": wan.wifi_captive,
            "has_http_proxy": false,
            "dns_servers": WIFI_DNS,
            "score": wan.wifi_score,
        });
        if active_iface == WIFI_IFACE {
            active_summary = Some(entry.clone());
        }
        networks.push(entry);
    }
    let cell = serde_json::json!({
        "iface": CELLULAR_DEFAULT_IFACE,
        "transports": ["CELLULAR"],
        "validated": wan.cellular_inet_ok,
        "captive_portal": false,
        "has_http_proxy": true,
        "dns_servers": CELLULAR_DNS,
        "score": SCORE_CELLULAR,
    });
    if active_iface == CELLULAR_DEFAULT_IFACE {
        active_summary = Some(cell.clone());
    }
    networks.push(cell);

    let act = active_summary.unwrap_or_else(|| serde_json::json!({}));
    serde_json::json!({
        "active_iface": active_iface,
        "validated": act.get("validated").and_then(|v| v.as_bool()).unwrap_or(false),
        "captive_portal": act.get("captive_portal").and_then(|v| v.as_bool()).unwrap_or(false),
        "has_http_proxy": act.get("has_http_proxy").and_then(|v| v.as_bool()).unwrap_or(false),
        "dns_servers": act.get("dns_servers").cloned().unwrap_or_else(|| serde_json::json!([])),
        "transports": act.get("transports").cloned().unwrap_or_else(|| serde_json::json!([])),
        "networks": networks,
    })
}

fn write_json_out(path: &str, value: &serde_json::Value) -> crate::Result<()> {
    let raw = serde_json::to_vec(value)?;
    write_atomic_bytes(Path::new(path), &raw)
}
