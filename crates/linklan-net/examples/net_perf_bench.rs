use std::hint::black_box;
use std::time::Instant;

use linklan_net::client_identity::{
    resolve_client_identity, ClientIdentityInput, DiscoveredDevice,
};
use linklan_net::clients_parse::{
    parse_dnsmasq_leases, parse_hostapd_all_sta, parse_ip_neigh, parse_network_stack_dhcp,
};
use linklan_net::oui::lookup_oui_vendor;

fn build_ip_neigh_sample() -> String {
    let mut s = String::new();
    for i in 10..34u8 {
        let state = match i % 4 {
            0 => "REACHABLE",
            1 => "DELAY",
            2 => "STALE",
            _ => "REACHABLE",
        };
        let iface = if i == 10 { "rndis0" } else { "ap0" };
        s.push_str(&format!(
            "192.168.43.{i} dev {iface} lladdr 02:11:22:33:44:{i:02x} {state}\n"
        ));
        s.push_str(&format!(
            "fe80::10:{i:x} dev {iface} lladdr 02:11:22:33:44:{i:02x} REACHABLE\n"
        ));
        s.push_str(&format!(
            "2001:db8:43::{i:x} dev {iface} lladdr 02:11:22:33:44:{i:02x} STALE\n"
        ));
    }
    for i in 1..12u8 {
        s.push_str(&format!(
            "10.0.0.{i} dev ccmni1 lladdr aa:bb:cc:dd:ee:{i:02x} REACHABLE\n"
        ));
    }
    s
}

fn build_hostapd_all_sta_sample() -> String {
    let mut s = String::new();
    for i in 0..16u8 {
        s.push_str(&format!(
            "02:11:22:33:44:{i:02x}\n\
             flags=[AUTH][ASSOC][AUTHORIZED][WMM][SHORT_PREAMBLE][MFP]\n\
             aid={aid}\n\
             capability=0x1431\n\
             listen_interval=10\n\
             supported_rates=82 84 8b 96 0c 12 18 24 30 48 60 6c\n\
             timeout_next=NULLFUNC POLL\n\
             rx_packets={rxp}\n\
             tx_packets={txp}\n\
             rx_bytes={rxb}\n\
             tx_bytes={txb}\n\
             rx_airtime=0\n\
             tx_airtime=0\n\
             inactive_msec=120\n\
             signal={sig}\n\
             rx_rate_info=8667\n\
             tx_rate_info=8667\n\
             connected_time={ct}\n\
             sae_group=19\n\
             ext_capab=0000080400000040\n",
            aid = i + 1,
            rxp = 1000 * (u64::from(i) + 1),
            txp = 2000 * (u64::from(i) + 1),
            rxb = 1_048_576 * (u64::from(i) + 1),
            txb = 2_097_152 * (u64::from(i) + 1),
            sig = -42 - i32::from(i % 25),
            ct = 300 + u64::from(i) * 45,
        ));
    }
    s
}

fn build_dhcp_log_sample() -> String {
    let mut s = String::new();
    for i in 10..50u8 {
        let host = match i % 5 {
            0 => "Travel-Laptop",
            1 => "Travel-iPhone",
            2 => "Pixel-9-Pro",
            3 => "null",
            _ => "ThinkPad-X1",
        };
        s.push_str(&format!(
            "2026-12-17T19:49:{sec:02}.933 - [ap0.DHCP.Repository] DHCPREQUEST assignedLease hwAddr: 02:11:22:33:44:{i:02x}, netAddr: 192.168.43.{i}/24, expTime: 3600,hostname: {host}, reqAddr=192.168.43.{i}\n",
            sec = i % 60,
        ));
    }
    s
}

fn build_dnsmasq_leases_sample() -> String {
    let mut s = String::new();
    for i in 10..50u8 {
        s.push_str(&format!(
            "1797603600 02:11:22:33:44:{i:02x} 192.168.43.{i} client-{i} 01:02:11:22:33:44:{i:02x}\n"
        ));
    }
    s
}

const SAMPLE_MACS: &[&str] = &[
    "00:03:93:aa:bb:01",
    "7c:bb:8a:11:22:02",
    "dc:a6:32:33:44:03",
    "f0:9f:c2:55:66:04",
    "94:fc:03:77:88:05",
    "24:0a:c4:99:aa:06",
    "b6:00:00:00:00:07",
    "02:11:22:33:44:08",
    "00:1a:2b:3c:4d:09",
    "ff:ee:dd:cc:bb:0a",
    "a4:83:e7:12:34:0b",
    "3c:22:fb:56:78:0c",
    "b8:27:eb:9a:bc:0d",
    "e4:5f:01:de:f0:0e",
    "18:fe:34:11:22:0f",
    "ac:de:48:33:44:10",
];

fn build_identity_cases() -> Vec<(
    &'static str,
    &'static str,
    Option<&'static str>,
    Option<DiscoveredDevice>,
)> {
    vec![
        (
            "ap0",
            "b6:00:00:00:00:10",
            Some("iPhone"),
            Some(DiscoveredDevice {
                friendly_name: Some("Travel-iPhone".into()),
                mdns_host: Some("Travel-iPhone.local".into()),
                model_code: Some("iPhone17,1".into()),
                vendor_hint: Some("Apple".into()),
                services: vec!["_companion-link".into()],
                ..Default::default()
            }),
        ),
        ("ap0", "a4:83:e7:00:00:11", Some("Work-MacBook-Pro"), None),
        ("ap0", "02:00:00:00:00:12", Some("Galaxy-S25-Ultra"), None),
        ("ap0", "7c:bb:8a:00:00:13", None, None),
        (
            "ap0",
            "dc:a6:32:00:00:14",
            Some("linux-node"),
            Some(DiscoveredDevice {
                mdns_host: Some("raspberrypi.local".into()),
                services: vec!["_smb".into()],
                ..Default::default()
            }),
        ),
        ("ap0", "24:0a:c4:00:00:15", Some("esp-sensor-01"), None),
        ("ap0", "02:00:00:00:00:16", Some("SimClient-16"), None),
        (
            "rndis0",
            "02:00:00:00:00:17",
            Some("Field-Workstation-USB"),
            None,
        ),
        ("ap0", "f0:9f:c2:00:00:18", Some("Office-AP"), None),
        (
            "ap0",
            "02:00:00:00:00:19",
            Some("LivingRoom-Speaker"),
            Some(DiscoveredDevice {
                services: vec!["_raop".into(), "_airplay".into()],
                ..Default::default()
            }),
        ),
        ("ap0", "02:00:00:00:00:1a", Some("SteamDeck-OLED"), None),
        ("ap0", "02:00:00:00:00:1b", Some("UnknownHost-99"), None),
    ]
}

fn run_bench<F: FnMut() -> u64>(name: &str, iters: u64, mut f: F) {
    let mut warm = 0u64;
    for _ in 0..(iters / 10).max(1) {
        warm = warm.wrapping_add(black_box(f()));
    }
    black_box(warm);

    let start = Instant::now();
    let mut acc = 0u64;
    for _ in 0..iters {
        acc = acc.wrapping_add(black_box(f()));
    }
    let elapsed = start.elapsed();
    let total_ns = elapsed.as_nanos() as u64;
    let ns_per_op = total_ns as f64 / iters as f64;
    println!("BENCH {name} iters={iters} total_ns={total_ns} ns_per_op={ns_per_op:.2} checksum={acc} errors=0");
}

fn main() {
    let neigh = build_ip_neigh_sample();
    let hostapd = build_hostapd_all_sta_sample();
    let dhcp_log = build_dhcp_log_sample();
    let dnsmasq = build_dnsmasq_leases_sample();
    let id_cases = build_identity_cases();

    run_bench("net_parse_ip_neigh_83", 10_000, || {
        let p = parse_ip_neigh(black_box(&neigh));
        (p.active_v4.len() as u64) * 100
            + (p.stale_v4_by_mac.len() as u64) * 10
            + (p.ipv6_by_mac.len() as u64)
    });

    run_bench("net_parse_hostapd_16sta", 10_000, || {
        let m = parse_hostapd_all_sta(black_box(&hostapd));
        m.values().map(|v| v.rx_bytes + v.tx_bytes).sum()
    });

    run_bench("net_parse_dhcp_log_40", 10_000, || {
        let p = parse_network_stack_dhcp(black_box(&dhcp_log));
        (p.by_mac.len() as u64) * 100 + p.name_by_ip.len() as u64
    });

    run_bench("net_parse_dnsmasq_40", 10_000, || {
        let p = parse_dnsmasq_leases(black_box(&dnsmasq));
        (p.by_mac.len() as u64) * 100 + p.name_by_ip.len() as u64
    });

    run_bench("net_lookup_oui_16macs", 100_000, || {
        let mut h = 0u64;
        for mac in SAMPLE_MACS {
            if let Some(v) = lookup_oui_vendor(black_box(mac)) {
                h = h.wrapping_add(v.len() as u64);
            }
        }
        h
    });

    run_bench("net_resolve_identity_12", 10_000, || {
        let mut h = 0u64;
        for (iface, mac, dhcp, disc) in &id_cases {
            let r = resolve_client_identity(ClientIdentityInput {
                interface: black_box(iface),
                mac: black_box(mac),
                dhcp_hostname: black_box(*dhcp),
                discovery: black_box(disc.as_ref()),
                override_cfg: None,
            });
            h = h
                .wrapping_add(r.name.len() as u64)
                .wrapping_add(r.icon.len() as u64)
                .wrapping_add(r.vendor.as_deref().map_or(0, str::len) as u64)
                .wrapping_add(r.model.as_deref().map_or(0, str::len) as u64);
        }
        h
    });
}
