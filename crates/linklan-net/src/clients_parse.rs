use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use linklan_types::redact::LogRedactor;
use linklan_types::{ClientConnection, ConnectedClient};

use crate::client_identity::ResolvedIdentity;

pub const DEFAULT_DNSMASQ_LEASES: &str = "/data/misc/dhcp/dnsmasq.leases";

#[inline]
pub fn is_accountable_v6(ip: Ipv6Addr) -> bool {
    let seg0 = ip.segments()[0];
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
    !ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast() && !is_link_local
}

#[derive(Debug, Clone)]
pub struct NeighEntry {
    pub ip: String,
    pub interface: String,
    pub mac: String,
}

#[derive(Debug, Default)]
pub struct ParsedNeigh {
    pub active_v4: Vec<NeighEntry>,
    pub stale_v4_by_mac: HashMap<String, String>,
    pub ipv6_by_mac: HashMap<String, Vec<String>>,
}

#[derive(Debug, Default)]
pub struct HostapdStaInfo {
    pub signal_dbm: Option<f64>,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub connected_time: Option<u64>,
}

pub struct HostapdApMeta {
    pub connection: ClientConnection,
    pub channel_label: String,
}

#[derive(Debug, Clone)]
pub struct PrevSample {
    pub at: Duration,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

#[inline]
fn has_six_colon_parts(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() == 17
        && b[2] == b':'
        && b[5] == b':'
        && b[8] == b':'
        && b[11] == b':'
        && b[14] == b':'
    {
        return !b[0..2].contains(&b':')
            && !b[3..5].contains(&b':')
            && !b[6..8].contains(&b':')
            && !b[9..11].contains(&b':')
            && !b[12..14].contains(&b':')
            && !b[15..17].contains(&b':');
    }
    b.iter().filter(|&&c| c == b':').count() == 5
}

pub fn parse_ip_neigh(raw: &str) -> ParsedNeigh {
    let est = (raw.len() / 64).min(64);
    let mut out = ParsedNeigh {
        active_v4: Vec::with_capacity(est),
        stale_v4_by_mac: HashMap::with_capacity(est / 2),
        ipv6_by_mac: HashMap::with_capacity(est / 2),
    };
    for line in raw.lines() {
        let mut iter = line.split_whitespace();
        let Some(ip_tok) = iter.next() else {
            continue;
        };
        let mut dev: Option<&str> = None;
        let mut mac: Option<&str> = None;
        let mut state = ip_tok;
        while let Some(tok) = iter.next() {
            state = tok;
            if tok == "dev" {
                if let Some(d) = iter.next() {
                    dev = Some(d);
                    state = d;
                }
            } else if tok == "lladdr" {
                if let Some(m) = iter.next() {
                    mac = Some(m);
                    state = m;
                }
            }
        }
        let (Some(iface), Some(ll)) = (dev, mac) else {
            continue;
        };
        if iface != "ap0" && iface != "rndis0" {
            continue;
        }
        let is_active = matches!(state, "REACHABLE" | "DELAY" | "PROBE");
        let is_stale = !is_active && state == "STALE";
        if !is_active && !is_stale {
            continue;
        }
        if ip_tok.as_bytes().contains(&b':') {
            // Fast-reject link-local fe80:: before full Ipv6Addr::parse
            if ip_tok.len() >= 4 && ip_tok.as_bytes()[..4].eq_ignore_ascii_case(b"fe80") {
                continue;
            }
            let Ok(v6) = ip_tok.parse::<Ipv6Addr>() else {
                continue;
            };
            if is_accountable_v6(v6) {
                let mac_lower = ll.to_ascii_lowercase();
                let list = out.ipv6_by_mac.entry(mac_lower).or_default();
                let s = v6.to_string();
                if !list.contains(&s) {
                    list.push(s);
                }
            }
        } else {
            let Ok(v4) = ip_tok.parse::<Ipv4Addr>() else {
                continue;
            };
            if v4.is_unspecified() || v4.is_loopback() || v4.is_multicast() {
                continue;
            }
            let mac_lower = ll.to_ascii_lowercase();
            let ip_str = ip_tok.to_string();
            if is_active {
                out.active_v4.push(NeighEntry {
                    ip: ip_str,
                    interface: iface.to_string(),
                    mac: mac_lower,
                });
            } else {
                out.stale_v4_by_mac.insert(mac_lower, ip_str);
            }
        }
    }
    out
}

pub fn parse_hostapd_all_sta(raw: &str) -> HashMap<String, HostapdStaInfo> {
    let mut out = HashMap::with_capacity((raw.len() / 256).min(64));
    let mut cur_mac: Option<String> = None;
    let mut cur_info = HostapdStaInfo::default();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "signal" => {
                    cur_info.signal_dbm = v
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|s| s.is_finite() && *s < 0.0 && *s > -105.0);
                }
                "rx_bytes" => cur_info.rx_bytes = v.trim().parse().unwrap_or(0),
                "tx_bytes" => cur_info.tx_bytes = v.trim().parse().unwrap_or(0),
                "connected_time" => cur_info.connected_time = v.trim().parse().ok(),
                _ => {}
            }
        } else if has_six_colon_parts(line) {
            if let Some(mac) = cur_mac.take() {
                out.insert(mac, cur_info);
                cur_info = HostapdStaInfo::default();
            }
            cur_mac = Some(line.to_ascii_lowercase());
        }
    }
    if let Some(mac) = cur_mac {
        out.insert(mac, cur_info);
    }
    out
}

pub fn parse_hostapd_status(raw: &str) -> HostapdApMeta {
    let mut channel: Option<u16> = None;
    let mut freq: Option<u32> = None;
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "channel" => {
                    if let Ok(c) = v.trim().parse::<u16>() {
                        if c > 0 {
                            channel = Some(c);
                        }
                    }
                }
                "freq" => {
                    if let Ok(f) = v.trim().parse::<u32>() {
                        if f > 0 {
                            freq = Some(f);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let ch = channel.or_else(|| {
        freq.and_then(|f| match f {
            2412..=2472 if (f - 2407).is_multiple_of(5) => Some(((f - 2407) / 5) as u16),
            2484 => Some(14),
            5180..=5885 if (f - 5000).is_multiple_of(5) => Some(((f - 5000) / 5) as u16),
            _ => None,
        })
    });
    let is_5g = freq.is_some_and(|f| f >= 5000) || ch.is_some_and(|c| c > 14);
    match (ch, is_5g) {
        (Some(c), true) => HostapdApMeta {
            connection: ClientConnection::Wifi5g,
            channel_label: format!("{c} (5 GHz)"),
        },
        (Some(c), false) => HostapdApMeta {
            connection: ClientConnection::Wifi2g4,
            channel_label: format!("{c} (2.4 GHz)"),
        },
        (None, true) => HostapdApMeta {
            connection: ClientConnection::Wifi5g,
            channel_label: "5 GHz".to_string(),
        },
        (None, false) => HostapdApMeta {
            connection: ClientConnection::Wifi5g,
            channel_label: String::new(),
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsmasqLease {
    pub ip: String,
    pub hostname: Option<String>,
}

#[derive(Debug, Default)]
pub struct ParsedLeases {
    pub by_mac: HashMap<String, DnsmasqLease>,
    pub name_by_ip: HashMap<String, String>,
}

pub fn parse_network_stack_dhcp(raw: &str) -> ParsedLeases {
    let est = (raw.len() / 160).min(64);
    let mut out = ParsedLeases {
        by_mac: HashMap::with_capacity(est),
        name_by_ip: HashMap::with_capacity(est),
    };
    for line in raw.lines() {
        let Some(hw_pos) = line.find("hwAddr:") else {
            continue;
        };
        let after_hw = &line[hw_pos + 7..];
        let Some(net_pos) = after_hw
            .find("netAddr:")
            .map(|p| hw_pos + 7 + p)
            .or_else(|| line.find("netAddr:"))
        else {
            continue;
        };
        let after_net = &line[net_pos + 8..];
        let Some(host_pos) = after_net
            .find("hostname:")
            .map(|p| net_pos + 8 + p)
            .or_else(|| line.find("hostname:"))
        else {
            continue;
        };
        let mac_s = after_hw.trim_start();
        let mac_end = mac_s.find([',', ' ']).unwrap_or(mac_s.len());
        let mac_raw = &mac_s[..mac_end];
        if !has_six_colon_parts(mac_raw) {
            continue;
        }
        let net_s = after_net.trim_start();
        let net_end = net_s.find(['/', ',', ' ']).unwrap_or(net_s.len());
        let ip_raw = &net_s[..net_end];
        if ip_raw.is_empty() {
            continue;
        }
        let after_host = line[host_pos + 9..].trim_start();
        let host_end = after_host.find(',').unwrap_or(after_host.len());
        let host_part = after_host[..host_end].trim();
        let host_raw = match host_part.find(" reqAddr=") {
            Some(idx) => host_part[..idx].trim(),
            None => host_part,
        };
        let has_host =
            !host_raw.is_empty() && host_raw != "*" && !host_raw.eq_ignore_ascii_case("null");
        let mac = mac_raw.to_ascii_lowercase();
        let ip = ip_raw.to_string();
        let hostname = has_host.then(|| host_raw.to_string());
        if let Some(ref h) = hostname {
            out.name_by_ip.insert(ip.clone(), h.clone());
        }
        match out.by_mac.entry(mac) {
            std::collections::hash_map::Entry::Occupied(mut occ) => {
                let existing = occ.get_mut();
                existing.ip = ip;
                if hostname.is_some() {
                    existing.hostname = hostname;
                }
            }
            std::collections::hash_map::Entry::Vacant(vac) => {
                vac.insert(DnsmasqLease { ip, hostname });
            }
        }
    }
    out
}

pub fn parse_dnsmasq_leases(raw: &str) -> ParsedLeases {
    let est = (raw.len() / 64).min(64);
    let mut out = ParsedLeases {
        by_mac: HashMap::with_capacity(est),
        name_by_ip: HashMap::with_capacity(est),
    };
    for line in raw.lines() {
        let mut iter = line.split_whitespace();
        let (Some(_exp), Some(mac_raw), Some(ip_raw), Some(host_raw)) =
            (iter.next(), iter.next(), iter.next(), iter.next())
        else {
            continue;
        };
        let mac = mac_raw.to_ascii_lowercase();
        let ip = ip_raw.to_string();
        let hostname = (host_raw != "*" && !host_raw.is_empty()).then(|| host_raw.to_string());
        if let Some(ref h) = hostname {
            out.name_by_ip.insert(ip.clone(), h.clone());
        }
        match out.by_mac.entry(mac) {
            std::collections::hash_map::Entry::Occupied(mut occ) => {
                let existing = occ.get_mut();
                existing.ip = ip;
                if hostname.is_some() {
                    existing.hostname = hostname;
                }
            }
            std::collections::hash_map::Entry::Vacant(vac) => {
                vac.insert(DnsmasqLease { ip, hostname });
            }
        }
    }
    out
}

pub fn resolve_leases_path(configured: &Path, data_dir: &Path) -> PathBuf {
    if configured != Path::new(DEFAULT_DNSMASQ_LEASES) {
        return configured.to_path_buf();
    }
    let local = data_dir.join("dnsmasq.leases");
    if local.is_file() {
        local
    } else {
        PathBuf::from(DEFAULT_DNSMASQ_LEASES)
    }
}

pub fn compute_rate_mbps(prev: Option<&PrevSample>, now: Duration, rx: u64, tx: u64) -> (f64, f64) {
    if let Some(p) = prev {
        let dt = now.saturating_sub(p.at).as_secs_f64();
        if dt > 0.05 {
            let rx_m = (rx.saturating_sub(p.rx_bytes) as f64 * 8.0) / (dt * 1_000_000.0);
            let tx_m = (tx.saturating_sub(p.tx_bytes) as f64 * 8.0) / (dt * 1_000_000.0);
            return (
                (rx_m * 100.0).round() / 100.0,
                (tx_m * 100.0).round() / 100.0,
            );
        }
    }
    (0.0, 0.0)
}

pub struct ConnectedClientInput<'a> {
    pub id: &'a str,
    pub interface: &'a str,
    pub connection: ClientConnection,
    pub ip: &'a str,
    pub mac: &'a str,
    pub identity: ResolvedIdentity,
    pub channel: Option<String>,
    pub signal_dbm: Option<f64>,
    pub rx_mbps: Option<f64>,
    pub tx_mbps: Option<f64>,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub connected_s: u64,
    pub blocked: bool,
}

pub fn build_connected_client(input: ConnectedClientInput<'_>) -> ConnectedClient {
    ConnectedClient {
        id: input.id.to_string(),
        name: input.identity.name,
        category: input.identity.category,
        connection: input.connection,
        interface: input.interface.to_string(),
        ip: input.ip.to_string(),
        mac_masked: LogRedactor::mask_mac(input.mac),
        channel: input.channel,
        signal_dbm: input.signal_dbm,
        rx_mbps: input.rx_mbps,
        tx_mbps: input.tx_mbps,
        rx_bytes: input.rx_bytes,
        tx_bytes: input.tx_bytes,
        connected_s: input.connected_s,
        blocked: input.blocked,
        hostname: input.identity.hostname,
        vendor: input.identity.vendor,
        model: input.identity.model,
        icon: Some(input.identity.icon),
        mac_randomized: Some(input.identity.mac_randomized),
        custom_name: Some(input.identity.custom_name),
        rate_limit_mbps: None,
    }
}

pub fn client_id(iface: &str, mac: &str) -> String {
    let prefix = if iface == "rndis0" {
        "cli_usb_"
    } else {
        "cli_wifi_"
    };
    let mut out = String::with_capacity(prefix.len() + 12);
    out.push_str(prefix);
    for b in mac.bytes() {
        if b.is_ascii_hexdigit() {
            out.push(b as char);
        }
    }
    out
}

pub fn parse_ipv4(ip: &str) -> Option<Ipv4Addr> {
    ip.parse::<Ipv4Addr>()
        .ok()
        .filter(|v| !v.is_unspecified() && !v.is_loopback() && !v.is_multicast())
}

pub fn is_valid_mac(mac: &str) -> bool {
    let mut count = 0usize;
    for part in mac.split(':') {
        if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        count += 1;
    }
    count == 6
}

pub fn parse_wlan_sta_stats_rssi(raw: &str) -> Option<f64> {
    if raw.lines().any(|l| l.trim().starts_with("No STA Stat")) {
        return None;
    }
    for line in raw.lines().map(str::trim) {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case("rssi") {
                let tok = v.split_whitespace().next()?;
                return tok
                    .parse::<f64>()
                    .ok()
                    .filter(|val| val.is_finite() && *val < 0.0 && *val > -105.0);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ip_neigh_separating_v4_stale_and_global_v6() {
        let neigh = "\
192.168.43.10 dev ap0 lladdr 02:00:00:00:00:10 REACHABLE
fe80::1234 dev ap0 lladdr 02:00:00:00:00:10 REACHABLE
2001:db8::10 dev ap0 lladdr 02:00:00:00:00:10 STALE
192.168.43.11 dev ap0 lladdr 02:00:00:00:00:11 STALE
192.168.42.99 dev rndis0 lladdr 02:00:00:00:00:12 DELAY
10.0.0.1 dev ccmni1 lladdr aa:bb:cc:dd:ee:ff REACHABLE
";
        let parsed = parse_ip_neigh(neigh);
        assert_eq!(parsed.active_v4.len(), 2);
        assert_eq!(parsed.active_v4[0].ip, "192.168.43.10");
        assert_eq!(parsed.active_v4[1].interface, "rndis0");
        assert_eq!(
            parsed
                .stale_v4_by_mac
                .get("02:00:00:00:00:11")
                .map(String::as_str),
            Some("192.168.43.11")
        );
        assert_eq!(
            parsed.ipv6_by_mac.get("02:00:00:00:00:10"),
            Some(&vec!["2001:db8::10".to_string()])
        );
    }

    #[test]
    fn filters_mtk_sentinel_rssi_and_preserves_dhcp_hostname() {
        let sta = "\
02:00:00:00:00:10
signal=-110
rx_bytes=0
tx_bytes=0
tx_rate_info=5160
02:00:00:00:00:11
signal=-48
rx_bytes=102400
tx_bytes=204800
";
        let map = parse_hostapd_all_sta(sta);
        assert_eq!(map["02:00:00:00:00:10"].signal_dbm, None);
        assert_eq!(map["02:00:00:00:00:11"].signal_dbm, Some(-48.0));

        let log = "\
2026-12-17T19:49:54.933 - [ap0.DHCP.Repository] DHCPREQUEST assignedLease hwAddr: 02:00:00:00:00:10, netAddr: 192.168.43.10/24, expTime: 100,hostname: Work-Laptop, reqAddr=192.168.43.10
2026-12-17T19:50:00.000 - [ap0.DHCP.Repository] Offering new generated lease hwAddr: 02:00:00:00:00:10, netAddr: 192.168.43.10/24, expTime: 200,hostname: null
";
        let parsed = parse_network_stack_dhcp(log);
        assert_eq!(
            parsed.by_mac["02:00:00:00:00:10"].hostname.as_deref(),
            Some("Work-Laptop")
        );
    }

    #[test]
    fn compute_rate_mbps_uses_monotonic_duration_and_drops_first_sample() {
        assert_eq!(
            compute_rate_mbps(None, Duration::from_secs(10), 1000, 500),
            (0.0, 0.0)
        );
        let prev = PrevSample {
            at: Duration::from_millis(10_000),
            rx_bytes: 1_000_000,
            tx_bytes: 500_000,
        };
        let (rx, tx) = compute_rate_mbps(
            Some(&prev),
            Duration::from_millis(12_000),
            3_500_000,
            1_000_000,
        );
        assert_eq!(rx, 10.0);
        assert_eq!(tx, 2.0);
    }

    #[test]
    fn parses_wlan_sta_stats_rssi_safely() {
        assert!(is_valid_mac("02:aa:bb:cc:dd:10"));
        assert!(!is_valid_mac("02:aa:bb:cc:dd"));
        assert!(!is_valid_mac("02:aa:bb:cc:dd:zz"));

        let sta_stat = "\
STa Stat:
Tx total cnt           = 8849
Tx success\t       = 7152
Tx fail count\t       = 1697, PeR=19.1%
RSSI\t\t       = -41
LinkSpeed\t       = 458
";
        assert_eq!(parse_wlan_sta_stats_rssi(sta_stat), Some(-41.0));
        assert_eq!(parse_wlan_sta_stats_rssi("No STA Stat:\n"), None);
        assert_eq!(parse_wlan_sta_stats_rssi("STa Stat:\nRSSI = 0\n"), None);
        assert_eq!(parse_wlan_sta_stats_rssi("STa Stat:\nRSSI = -110\n"), None);
        assert_eq!(parse_wlan_sta_stats_rssi("STa Stat:\nRSSI = n/a\n"), None);
        assert_eq!(parse_wlan_sta_stats_rssi(""), None);
    }

    #[test]
    fn parse_hostapd_status_never_fabricates_channel_149() {
        let empty = parse_hostapd_status("");
        assert_eq!(empty.channel_label, "");

        let ch6 = parse_hostapd_status("channel=6\n");
        assert_eq!(ch6.connection, ClientConnection::Wifi2g4);
        assert_eq!(ch6.channel_label, "6 (2.4 GHz)");

        let f5180 = parse_hostapd_status("freq=5180\n");
        assert_eq!(f5180.connection, ClientConnection::Wifi5g);
        assert_eq!(f5180.channel_label, "36 (5 GHz)");

        let full = parse_hostapd_status("channel=149\nfreq=5745\n");
        assert_eq!(full.connection, ClientConnection::Wifi5g);
        assert_eq!(full.channel_label, "149 (5 GHz)");
    }
}
