use serde::{Deserialize, Serialize};

use super::ledger::{ShimLedger, ShimOutput};
use super::softap::sync_softap_status_map;
pub(crate) use super::wan_bridge::{
    format_dumpsys_connectivity, format_dumpsys_ethernet, format_dumpsys_tethering, handle_am_wan,
};

pub const CELLULAR_DEFAULT_IFACE: &str = "ccmni1";
pub const WIFI_IFACE: &str = "wlan0";
pub const ETH_IFACE: &str = "eth0";

pub const NET_ID_CELLULAR: u32 = 104;
pub const NET_ID_WIFI: u32 = 107;
pub const NET_ID_ETH: u32 = 108;

pub const SCORE_CELLULAR: u8 = 50;
pub const SCORE_WIFI_DEFAULT: u8 = 60;
pub const SCORE_ETH: u8 = 70;

pub(crate) const CELLULAR_DNS: &[&str] = &["198.51.100.1", "198.51.100.2"];
pub(crate) const CELLULAR_IP_CIDR: &str = "198.51.100.10/24";
pub(crate) const CELLULAR_GW: &str = "203.0.113.10";
pub(crate) const WIFI_DNS: &[&str] = &["192.0.2.53"];
pub(crate) const WIFI_GW: &str = "192.0.2.1";
pub(crate) const WIFI_DHCP_IP: &str = "192.0.2.20";
pub(crate) const ETH_DNS: &[&str] = &["192.0.2.54"];
pub(crate) const ETH_DHCP_CIDR: &str = "192.0.2.40/24";
pub(crate) const ETH_DHCP_GW: &str = "192.0.2.33";
pub(crate) const CELLULAR_PROXY: &str = "[198.51.100.80] 8080";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimWifiAp {
    pub ssid: String,
    pub bssid: String,
    pub freq_mhz: u32,
    pub rssi_dbm: i32,
    pub flags: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimWifiNetwork {
    pub id: u32,
    pub ssid: String,
    pub security: String,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default)]
    pub bssid: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub disable_mac_rand: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimWifiNetworkView {
    pub id: u32,
    pub ssid: String,
    pub security: String,
    pub bssid: Option<String>,
    pub psk_saved: bool,
    pub hidden: bool,
    pub disable_mac_rand: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimWifiConnected {
    pub network_id: u32,
    pub ssid: String,
    pub bssid: String,
    pub freq_mhz: u32,
    pub rssi_dbm: i32,
    pub link_speed_mbps: u32,
    pub security: String,
    pub ip: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SimWanState {
    pub cellular_inet_ok: bool,
    pub wifi_enabled: bool,
    pub wifi_scan_cache: Vec<SimWifiAp>,
    pub wifi_saved_networks: Vec<SimWifiNetwork>,
    pub wifi_next_network_id: u32,
    pub wifi_connected: Option<SimWifiConnected>,
    pub wifi_score: u8,
    pub wifi_captive: bool,
    pub wifi_inet_ok: bool,
    pub eth_plugged: bool,
    pub eth_role: String,
    pub eth_carrier: bool,
    pub eth_speed_mbps: u32,
    pub eth_duplex: String,
    pub eth_inet_ok: bool,
    pub eth_captive: bool,
    pub usb_role: String,
    pub rndis_up: bool,
    pub ap_channel: u16,
    pub tether_eth_enabled: bool,
    pub eth_ip_mode: String,
    pub eth_ipv4_cidr: Option<String>,
    pub eth_gateway: Option<String>,
    pub eth_dns_servers: Vec<String>,
    pub eth_domains: Option<String>,
    pub eth_mac: String,
    pub wifi_mac: String,
    pub wifi_disable_mac_rand: bool,
}

impl Default for SimWanState {
    fn default() -> Self {
        Self {
            cellular_inet_ok: true,
            wifi_enabled: true,
            wifi_scan_cache: default_scan_results(),
            wifi_saved_networks: Vec::new(),
            wifi_next_network_id: 0,
            wifi_connected: None,
            wifi_score: SCORE_WIFI_DEFAULT,
            wifi_captive: false,
            wifi_inet_ok: true,
            eth_plugged: false,
            eth_role: "wan".to_string(),
            eth_carrier: false,
            eth_speed_mbps: 1000,
            eth_duplex: "full".to_string(),
            eth_inet_ok: true,
            eth_captive: false,
            usb_role: "ufp".to_string(),
            rndis_up: true,
            ap_channel: 149,
            tether_eth_enabled: false,
            eth_ip_mode: "dhcp".to_string(),
            eth_ipv4_cidr: None,
            eth_gateway: None,
            eth_dns_servers: Vec::new(),
            eth_domains: None,
            eth_mac: "02:00:00:00:00:21".to_string(),
            wifi_mac: "02:00:00:00:00:22".to_string(),
            wifi_disable_mac_rand: false,
        }
    }
}

pub fn default_scan_results() -> Vec<SimWifiAp> {
    vec![
        SimWifiAp {
            ssid: "SimHotel_24G".to_string(),
            bssid: "02:aa:bb:00:00:11".to_string(),
            freq_mhz: 2437,
            rssi_dbm: -48,
            flags: "[WPA2-PSK-CCMP][ESS]".to_string(),
        },
        SimWifiAp {
            ssid: "SimHotel_5G".to_string(),
            bssid: "02:aa:bb:00:00:12".to_string(),
            freq_mhz: 5180,
            rssi_dbm: -52,
            flags: "[WPA2-PSK-CCMP][ESS]".to_string(),
        },
        SimWifiAp {
            ssid: "SimCafe_Open".to_string(),
            bssid: "02:aa:bb:00:00:21".to_string(),
            freq_mhz: 2412,
            rssi_dbm: -64,
            flags: "[ESS]".to_string(),
        },
        SimWifiAp {
            ssid: "SimOffice_WPA3".to_string(),
            bssid: "02:aa:bb:00:00:31".to_string(),
            freq_mhz: 5745,
            rssi_dbm: -44,
            flags: "[WPA2-PSK+FT/SAE-CCMP][ESS]".to_string(),
        },
    ]
}

impl SimWanState {
    pub fn eth_wan_eligible(&self) -> bool {
        self.eth_plugged && self.eth_carrier && self.eth_role == "wan" && !self.tether_eth_enabled
    }

    pub fn wifi_wan_eligible(&self) -> bool {
        self.wifi_enabled && self.wifi_connected.is_some()
    }

    pub fn active_default_iface(&self) -> &'static str {
        let mut best = (SCORE_CELLULAR, 1u8, CELLULAR_DEFAULT_IFACE);
        if self.wifi_wan_eligible() {
            let cand = (self.wifi_score, 2u8, WIFI_IFACE);
            if cand.0 > best.0 || (cand.0 == best.0 && cand.1 > best.1) {
                best = cand;
            }
        }
        if self.eth_wan_eligible() {
            let cand = (SCORE_ETH, 3u8, ETH_IFACE);
            if cand.0 > best.0 || (cand.0 == best.0 && cand.1 > best.1) {
                best = cand;
            }
        }
        best.2
    }

    pub fn active_default_net_id(&self) -> u32 {
        match self.active_default_iface() {
            ETH_IFACE => NET_ID_ETH,
            WIFI_IFACE => NET_ID_WIFI,
            _ => NET_ID_CELLULAR,
        }
    }

    pub fn saved_network_views(&self) -> Vec<SimWifiNetworkView> {
        self.wifi_saved_networks
            .iter()
            .map(|n| SimWifiNetworkView {
                id: n.id,
                ssid: n.ssid.clone(),
                security: n.security.clone(),
                bssid: n.bssid.clone(),
                psk_saved: n.passphrase.as_deref().is_some_and(|p| !p.is_empty()),
                hidden: n.hidden,
                disable_mac_rand: n.disable_mac_rand,
            })
            .collect()
    }

    pub fn set_wifi_enabled(&mut self, enabled: bool) {
        if enabled {
            if !self.wifi_enabled {
                // Mirror LA7-5G HIL-1: re-enabling wlan0 wipes the scan cache until start-scan.
                self.wifi_scan_cache.clear();
            }
            self.wifi_enabled = true;
        } else {
            self.wifi_enabled = false;
            self.wifi_connected = None;
        }
    }
}

pub fn sync_wan_network_state(ledger: &mut ShimLedger) {
    let wifi_on_val = if ledger.current.wan.wifi_enabled {
        "1"
    } else {
        "0"
    };
    ledger
        .current
        .settings_global
        .insert("wifi_on".to_string(), wifi_on_val.to_string());

    let active = ledger.current.wan.active_default_iface().to_string();
    let tether_eth = ledger.current.wan.tether_eth_enabled;
    sync_default_rules(&mut ledger.current.ip_rules_v4, &active, tether_eth);
    sync_default_rules(&mut ledger.current.ip_rules_v6, &active, tether_eth);
    sync_wan_routes(&mut ledger.current.routes_v4, &ledger.current.wan, false);
    sync_wan_routes(&mut ledger.current.routes_v6, &ledger.current.wan, true);
}

fn sync_default_rules(rules: &mut Vec<String>, active: &str, tether_eth: bool) {
    rules.retain(|r| !r.starts_with("18000: from all iif eth0 lookup "));
    for rule in rules.iter_mut() {
        if rule.starts_with("18000: ") || rule.starts_with("22000: ") {
            if let Some((prefix, _)) = rule.rsplit_once(" lookup ") {
                *rule = format!("{prefix} lookup {active}");
            }
        }
    }
    if tether_eth {
        rules.push(format!("18000: from all iif eth0 lookup {active}"));
    }
    rules.sort_by_key(|r| {
        r.split(':')
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(u32::MAX)
    });
}

fn sync_wan_routes(routes: &mut Vec<String>, wan: &SimWanState, is_v6: bool) {
    routes.retain(|r| !r.contains(" table wlan0 ") && !r.contains(" table eth0 "));
    if wan.wifi_wan_eligible() {
        let line = if is_v6 {
            "default via fe80::2 dev wlan0 table wlan0 proto ra metric 1024".to_string()
        } else {
            format!("default via {WIFI_GW} dev wlan0 table wlan0 proto static")
        };
        routes.push(line);
    }
    if wan.eth_wan_eligible() {
        let line = if is_v6 {
            "default via fe80::3 dev eth0 table eth0 proto ra metric 1024".to_string()
        } else {
            let gw = if wan.eth_ip_mode == "static" {
                wan.eth_gateway.as_deref().unwrap_or(ETH_DHCP_GW)
            } else {
                ETH_DHCP_GW
            };
            format!("default via {gw} dev eth0 table eth0 proto static")
        };
        routes.push(line);
    }
}

pub fn apply_ap_channel(ledger: &mut ShimLedger, channel: u16) {
    ledger.current.wan.ap_channel = channel;
    ledger.current.softap.channel = channel;
    ledger.current.softap.band = if channel > 14 { "5ghz" } else { "2.4ghz" }.to_string();
    sync_softap_status_map(
        &ledger.current.softap,
        &mut ledger.softap_status,
        ledger.current.softap_clients.len(),
    );
}

fn upsert_network(
    wan: &mut SimWanState,
    ssid: &str,
    security: &str,
    passphrase: Option<String>,
    bssid: Option<String>,
    hidden: bool,
) -> u32 {
    if let Some(existing) = wan
        .wifi_saved_networks
        .iter_mut()
        .find(|n| n.ssid == ssid && n.security.eq_ignore_ascii_case(security))
    {
        if passphrase.is_some() {
            existing.passphrase = passphrase;
        }
        if bssid.is_some() {
            existing.bssid = bssid;
        }
        existing.hidden |= hidden;
        return existing.id;
    }
    let id = wan.wifi_next_network_id;
    wan.wifi_next_network_id += 1;
    wan.wifi_saved_networks.push(SimWifiNetwork {
        id,
        ssid: ssid.to_string(),
        security: security.to_ascii_lowercase(),
        passphrase,
        bssid,
        hidden,
        disable_mac_rand: false,
    });
    id
}

struct ParsedWifiConnectArgs {
    ssid: String,
    security: String,
    passphrase: Option<String>,
    bssid: Option<String>,
    hidden: bool,
}

fn parse_wifi_connect_args(
    args: &[&str],
) -> std::result::Result<ParsedWifiConnectArgs, ShimOutput> {
    if args.len() < 2 {
        return Err(ShimOutput::err(
            1,
            "usage: cmd wifi connect-network|add-network <ssid> <open|owe|wpa2|wpa3> [<pass>] [-b <bssid>]\n",
        ));
    }
    let ssid = args[0].to_string();
    let security = args[1].to_ascii_lowercase();
    if !matches!(security.as_str(), "open" | "owe" | "wpa2" | "wpa3") {
        return Err(ShimOutput::err(
            1,
            format!("unsupported Wi-Fi security type: {security}\n"),
        ));
    }
    let mut passphrase: Option<String> = None;
    let mut bssid: Option<String> = None;
    let mut hidden = false;
    let mut i = 2;
    while i < args.len() {
        match args[i] {
            "-b" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(ShimOutput::err(1, "missing BSSID after -b\n"));
                };
                bssid = Some((*val).to_string());
                i += 2;
            }
            "-h" => {
                hidden = true;
                i += 1;
            }
            "-r" => {
                i += 2;
            }
            tok if tok.starts_with('-') => {
                i += 1;
            }
            tok if passphrase.is_none() => {
                passphrase = Some(tok.to_string());
                i += 1;
            }
            _ => i += 1,
        }
    }
    Ok(ParsedWifiConnectArgs {
        ssid,
        security,
        passphrase,
        bssid,
        hidden,
    })
}

pub fn connect_wifi(
    ledger: &mut ShimLedger,
    ssid: &str,
    security: &str,
    passphrase: Option<String>,
    bssid: Option<String>,
    hidden: bool,
) -> std::result::Result<u32, ShimOutput> {
    let sec = security.to_ascii_lowercase();
    let has_saved_psk = ledger.current.wan.wifi_saved_networks.iter().any(|n| {
        n.ssid == ssid
            && n.security.eq_ignore_ascii_case(&sec)
            && n.passphrase.as_deref().is_some_and(|p| !p.is_empty())
    });
    if matches!(sec.as_str(), "wpa2" | "wpa3") && passphrase.is_none() && !has_saved_psk {
        return Err(ShimOutput::err(
            1,
            format!("passphrase required for {sec} network\n"),
        ));
    }

    if !ledger.current.wan.wifi_enabled {
        ledger.current.wan.set_wifi_enabled(true);
    }
    let matched_ap = bssid
        .as_deref()
        .and_then(|b| {
            ledger
                .current
                .wan
                .wifi_scan_cache
                .iter()
                .find(|ap| ap.bssid.eq_ignore_ascii_case(b))
        })
        .or_else(|| {
            ledger
                .current
                .wan
                .wifi_scan_cache
                .iter()
                .find(|ap| ap.ssid == ssid)
        })
        .cloned();
    let (ap_bssid, freq_mhz, rssi_dbm) = if let Some(ap) = matched_ap {
        (ap.bssid, ap.freq_mhz, ap.rssi_dbm)
    } else {
        let lower = ssid.to_ascii_lowercase();
        let freq = if lower.contains("24g") || lower.contains("2.4") {
            2437
        } else {
            5180
        };
        (
            bssid
                .clone()
                .unwrap_or_else(|| "02:aa:bb:00:00:99".to_string()),
            freq,
            -50,
        )
    };
    let net_id = upsert_network(
        &mut ledger.current.wan,
        ssid,
        &sec,
        passphrase,
        bssid,
        hidden,
    );
    ledger.current.wan.wifi_score = SCORE_WIFI_DEFAULT;
    ledger.current.wan.wifi_connected = Some(SimWifiConnected {
        network_id: net_id,
        ssid: ssid.to_string(),
        bssid: ap_bssid,
        freq_mhz,
        rssi_dbm,
        link_speed_mbps: if freq_mhz >= 5000 { 1201 } else { 286 },
        security: sec,
        ip: WIFI_DHCP_IP.to_string(),
    });
    // Mirror HIL-1 driver CSA: joining a 5 GHz STA shifts 5 GHz ap0 from ch 149 to ch 36.
    if freq_mhz >= 5000 && ledger.current.softap.enabled && ledger.current.softap.channel > 14 {
        apply_ap_channel(ledger, 36);
    }
    sync_wan_network_state(ledger);
    Ok(net_id)
}

pub(crate) fn handle_wifi_sta_cmd(
    ledger: &mut ShimLedger,
    action: &str,
    rest: &[&str],
) -> ShimOutput {
    match action {
        "status" => format_wifi_status(&ledger.current.wan),
        "set-wifi-enabled" => match rest.first().copied() {
            Some("enabled") => {
                let was_off = !ledger.current.wan.wifi_enabled;
                ledger.current.wan.set_wifi_enabled(true);
                // Mirror Android auto-join of saved Wi-Fi networks when wlan0 wakes.
                if was_off && ledger.current.wan.wifi_connected.is_none() {
                    if let Some(saved) = ledger.current.wan.wifi_saved_networks.last().cloned() {
                        let _ = connect_wifi(
                            ledger,
                            &saved.ssid,
                            &saved.security,
                            saved.passphrase,
                            saved.bssid,
                            saved.hidden,
                        );
                    }
                }
                sync_wan_network_state(ledger);
                ShimOutput::ok("")
            }
            Some("disabled") => {
                ledger.current.wan.set_wifi_enabled(false);
                sync_wan_network_state(ledger);
                ShimOutput::ok("")
            }
            _ => ShimOutput::err(1, "usage: cmd wifi set-wifi-enabled enabled|disabled\n"),
        },
        "start-scan" => {
            if !ledger.current.wan.wifi_enabled {
                return ShimOutput::err(1, "Wi-Fi is disabled\n");
            }
            ledger.current.wan.wifi_scan_cache = default_scan_results();
            ShimOutput::ok("")
        }
        "list-scan-results" => format_scan_results(&ledger.current.wan),
        "list-networks" => format_saved_networks(&ledger.current.wan),
        "add-network" => {
            let parsed = match parse_wifi_connect_args(rest) {
                Ok(parsed) => parsed,
                Err(e) => return e,
            };
            let id = upsert_network(
                &mut ledger.current.wan,
                &parsed.ssid,
                &parsed.security,
                parsed.passphrase,
                parsed.bssid,
                parsed.hidden,
            );
            ShimOutput::ok(format!("Network added with id={id}\n"))
        }
        "connect-network" => {
            let parsed = match parse_wifi_connect_args(rest) {
                Ok(parsed) => parsed,
                Err(e) => return e,
            };
            match connect_wifi(
                ledger,
                &parsed.ssid,
                &parsed.security,
                parsed.passphrase,
                parsed.bssid,
                parsed.hidden,
            ) {
                Ok(_) => ShimOutput::ok("Connection initiated\n"),
                Err(e) => e,
            }
        }
        "forget-network" => {
            let Some(id) = rest.first().and_then(|s| s.parse::<u32>().ok()) else {
                return ShimOutput::err(1, "usage: cmd wifi forget-network <network_id>\n");
            };
            let before = ledger.current.wan.wifi_saved_networks.len();
            ledger
                .current
                .wan
                .wifi_saved_networks
                .retain(|n| n.id != id);
            if ledger.current.wan.wifi_saved_networks.len() == before {
                return ShimOutput::err(1, "Forget network failed\n");
            }
            if ledger
                .current
                .wan
                .wifi_connected
                .as_ref()
                .is_some_and(|c| c.network_id == id)
            {
                ledger.current.wan.wifi_connected = None;
                sync_wan_network_state(ledger);
            }
            ShimOutput::ok("Forget successful\n")
        }
        "set-connected-score" => {
            let Some(score) = rest
                .first()
                .and_then(|s| s.parse::<u8>().ok())
                .filter(|s| *s <= SCORE_WIFI_DEFAULT)
            else {
                return ShimOutput::err(1, "usage: cmd wifi set-connected-score <0..60>\n");
            };
            ledger.current.wan.wifi_score = score;
            sync_wan_network_state(ledger);
            ShimOutput::ok("")
        }
        // Mirror HIL-1 gotcha: VelocityBasedConnectedScore leaves the cached score untouched.
        "reset-connected-score" => ShimOutput::ok("Using VelocityBasedConnectedScore\n"),
        _ => ShimOutput::ok(""),
    }
}

fn format_wifi_status(wan: &SimWanState) -> ShimOutput {
    if !wan.wifi_enabled {
        return ShimOutput::ok("Wifi is disabled\n");
    }
    let Some(c) = &wan.wifi_connected else {
        return ShimOutput::ok("Wifi is enabled\nWifi is not connected\n");
    };
    let out = format!(
        "Wifi is enabled\n\
         Wifi is connected to \"{}\"\n\
         WifiInfo: SSID: \"{}\", BSSID: {}, MAC: {}, Supplicant state: COMPLETED, Wi-Fi standard: 6, RSSI: {}, Link speed: {}Mbps, Tx Link speed: {}Mbps, Max Supported Tx Link speed: 1201Mbps, Rx Link speed: {}Mbps, Max Supported Rx Link speed: 1201Mbps, Frequency: {}MHz, Net ID: {}, Metered hint: false, score: {}\n",
        c.ssid,
        c.ssid,
        c.bssid,
        wan.wifi_mac,
        c.rssi_dbm,
        c.link_speed_mbps,
        c.link_speed_mbps,
        c.link_speed_mbps,
        c.freq_mhz,
        c.network_id,
        wan.wifi_score,
    );
    ShimOutput::ok(out)
}

fn format_scan_results(wan: &SimWanState) -> ShimOutput {
    let mut out = String::from(
        "    BSSID              Frequency      RSSI           Age(sec)     SSID                                 Flags\n",
    );
    if wan.wifi_enabled {
        for ap in &wan.wifi_scan_cache {
            out.push_str(&format!(
                "  {:<18} {:>6}        {:>4}         {:>8.3}    {:<36} {}\n",
                ap.bssid, ap.freq_mhz, ap.rssi_dbm, 0.5, ap.ssid, ap.flags
            ));
        }
    }
    ShimOutput::ok(out)
}

fn format_saved_networks(wan: &SimWanState) -> ShimOutput {
    if wan.wifi_saved_networks.is_empty() {
        return ShimOutput::ok("No networks\n");
    }
    let mut out = String::from("Network Id      SSID                         Security type\n");
    for n in &wan.wifi_saved_networks {
        out.push_str(&format!("{:<15} {:<28} {}\n", n.id, n.ssid, n.security));
    }
    ShimOutput::ok(out)
}
