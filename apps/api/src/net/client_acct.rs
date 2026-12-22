use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};

use crate::shim_exec::BinRunner;

use super::firewall::{chain_exists, check_rule, ensure_rule, remove_rule};
use super::util::lan_ifaces;

pub const ACCT_CHAIN: &str = "LINKLAN_CLIENT_ACCT";
pub(crate) const BLOCK_CHAIN: &str = "LINKLAN_CLIENT_BLOCK";
const MAX_ACCT_IPS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AcctDir {
    Down,
    Up,
}

#[derive(Debug, Default, Clone)]
pub struct AcctSnapshot {
    pub exists: bool,
    pub references: usize,
    pub existing_rules: HashSet<(String, String, AcctDir)>,
    pub by_ip: HashMap<String, (u64, u64)>,
}

#[derive(Debug, Clone)]
struct IpOwnerEntry {
    mac: String,
    rx_base: u64,
    tx_base: u64,
    last_raw_rx: u64,
    last_raw_tx: u64,
}

#[derive(Debug, Default)]
pub struct AcctState {
    owners: HashMap<String, IpOwnerEntry>,
    seen_order: HashMap<String, u64>,
    tick: u64,
}

impl AcctState {
    pub fn apply_counters(&mut self, ip: &str, mac: &str, raw_rx: u64, raw_tx: u64) -> (u64, u64) {
        self.tick = self.tick.wrapping_add(1);
        self.seen_order.insert(ip.to_string(), self.tick);
        let entry = self
            .owners
            .entry(ip.to_string())
            .or_insert_with(|| IpOwnerEntry {
                mac: mac.to_string(),
                rx_base: 0,
                tx_base: 0,
                last_raw_rx: raw_rx,
                last_raw_tx: raw_tx,
            });
        if entry.mac != mac {
            entry.mac = mac.to_string();
            entry.rx_base = raw_rx;
            entry.tx_base = raw_tx;
            entry.last_raw_rx = raw_rx;
            entry.last_raw_tx = raw_tx;
            return (0, 0);
        }
        if raw_rx < entry.rx_base || raw_rx < entry.last_raw_rx {
            entry.rx_base = 0;
        }
        if raw_tx < entry.tx_base || raw_tx < entry.last_raw_tx {
            entry.tx_base = 0;
        }
        entry.last_raw_rx = raw_rx;
        entry.last_raw_tx = raw_tx;
        (
            raw_rx.saturating_sub(entry.rx_base),
            raw_tx.saturating_sub(entry.tx_base),
        )
    }

    pub fn last_seen(&self, ip: &str) -> u64 {
        self.seen_order.get(ip).copied().unwrap_or(0)
    }

    pub fn remove_ip(&mut self, ip: &str) {
        self.owners.remove(ip);
        self.seen_order.remove(ip);
    }
}

pub fn is_accountable_ip(ip: &str) -> bool {
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => is_accountable_v4(v4),
        Ok(IpAddr::V6(v6)) => is_accountable_v6(v6),
        Err(_) => false,
    }
}

pub fn is_accountable_v4(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified()
        && !ip.is_loopback()
        && !ip.is_multicast()
        && !ip.is_broadcast()
        && !ip.is_link_local()
}

pub use linklan_net::clients_parse::is_accountable_v6;

pub fn format_cidr(ip: &str) -> Option<String> {
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) if is_accountable_v4(v4) => Some(format!("{v4}/32")),
        Ok(IpAddr::V6(v6)) if is_accountable_v6(v6) => Some(format!("{v6}/128")),
        _ => None,
    }
}

fn strip_host_prefix(raw: &str) -> &str {
    raw.strip_suffix("/32")
        .or_else(|| raw.strip_suffix("/128"))
        .unwrap_or(raw)
}

pub fn parse_acct_output(raw: &str, is_v6: bool) -> AcctSnapshot {
    let mut snap = AcctSnapshot::default();
    let any_ip = if is_v6 { "::/0" } else { "0.0.0.0/0" };
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(&format!("Chain {ACCT_CHAIN} (")) {
            snap.exists = true;
            if let Some(num) = rest.split_whitespace().next() {
                snap.references = num.parse().unwrap_or(0);
            }
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("pkts") {
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        if cols.len() < 7 {
            continue;
        }
        let Ok(_pkts) = cols[0].parse::<u64>() else {
            continue;
        };
        let Ok(bytes) = cols[1].parse::<u64>() else {
            continue;
        };
        let (in_if, out_if, src_raw, dst_raw) = if !is_v6 {
            let Some(opt_idx) = cols.iter().position(|c| *c == "--") else {
                continue;
            };
            if cols.len() < opt_idx + 5 {
                continue;
            }
            (
                cols[opt_idx + 1],
                cols[opt_idx + 2],
                cols[opt_idx + 3],
                cols[opt_idx + 4],
            )
        } else {
            let proto_idx = cols
                .iter()
                .enumerate()
                .skip(2)
                .find(|(_, c)| matches!(**c, "all" | "0"))
                .map(|(i, _)| i);
            let Some(idx) = proto_idx else {
                continue;
            };
            if cols.len() < idx + 5 {
                continue;
            }
            (cols[idx + 1], cols[idx + 2], cols[idx + 3], cols[idx + 4])
        };

        let (dir, iface, ip_raw) = if src_raw == any_ip && dst_raw != any_ip {
            (AcctDir::Down, out_if, dst_raw)
        } else if dst_raw == any_ip && src_raw != any_ip {
            (AcctDir::Up, in_if, src_raw)
        } else {
            continue;
        };
        let ip = strip_host_prefix(ip_raw);
        if is_accountable_ip(ip) && lan_ifaces(true).contains(&iface) {
            snap.existing_rules
                .insert((iface.to_string(), ip.to_string(), dir));
            let entry = snap.by_ip.entry(ip.to_string()).or_default();
            match dir {
                AcctDir::Down => entry.0 = entry.0.saturating_add(bytes),
                AcctDir::Up => entry.1 = entry.1.saturating_add(bytes),
            }
        }
    }
    snap
}

pub async fn read_acct_counters(runner: &BinRunner, tool: &str) -> AcctSnapshot {
    let is_v6 = tool == "ip6tables";
    match runner
        .run_ok(tool, ["-w", "5", "-L", ACCT_CHAIN, "-v", "-n", "-x"])
        .await
    {
        Ok(out) => parse_acct_output(&out, is_v6),
        Err(_) => AcctSnapshot::default(),
    }
}

pub async fn ensure_acct_chain(runner: &BinRunner, tool: &str) -> bool {
    if !chain_exists(runner, tool, None, ACCT_CHAIN).await
        && runner
            .run(tool, ["-w", "5", "-N", ACCT_CHAIN])
            .await
            .map(|o| !o.status.success())
            .unwrap_or(true)
    {
        return false;
    }
    let jump_rule = ["FORWARD", "-j", ACCT_CHAIN];
    if check_rule(runner, tool, None, &jump_rule).await {
        return true;
    }
    let pos = if check_rule(runner, tool, None, &["FORWARD", "-j", BLOCK_CHAIN]).await {
        "2"
    } else {
        "1"
    };
    runner
        .run(tool, ["-w", "5", "-I", "FORWARD", pos, "-j", ACCT_CHAIN])
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub async fn sync_acct_rules(
    runner: &BinRunner,
    tool: &str,
    snap: &AcctSnapshot,
    targets: &[(String, String)],
    state: &mut AcctState,
    eth_lan_enabled: bool,
) {
    let allowed_lan = lan_ifaces(eth_lan_enabled);
    let valid_targets: Vec<(String, String, String)> = targets
        .iter()
        .filter(|(iface, _)| allowed_lan.contains(&iface.as_str()))
        .filter_map(|(iface, ip)| format_cidr(ip).map(|cidr| (iface.clone(), ip.clone(), cidr)))
        .collect();
    if valid_targets.is_empty() {
        return;
    }
    if (!snap.exists || snap.references == 0) && !ensure_acct_chain(runner, tool).await {
        return;
    }

    let active_ips: HashSet<&str> = valid_targets.iter().map(|(_, ip, _)| ip.as_str()).collect();
    let mut tracked_ips: HashSet<String> = snap
        .existing_rules
        .iter()
        .map(|(_, ip, _)| ip.clone())
        .collect();

    let mut added = false;
    for (iface, ip, cidr) in &valid_targets {
        for (dir, if_flag, ip_flag) in [(AcctDir::Down, "-o", "-d"), (AcctDir::Up, "-i", "-s")] {
            if !snap
                .existing_rules
                .contains(&(iface.clone(), ip.clone(), dir))
            {
                let _ = ensure_rule(
                    runner,
                    tool,
                    None,
                    &[ACCT_CHAIN, if_flag, iface, ip_flag, cidr],
                    false,
                )
                .await;
                tracked_ips.insert(ip.clone());
                added = true;
            }
        }
    }

    if added && tracked_ips.len() > MAX_ACCT_IPS {
        let mut stale: Vec<(u64, String, String)> = snap
            .existing_rules
            .iter()
            .filter(|(_, ip, _)| !active_ips.contains(ip.as_str()))
            .map(|(iface, ip, _)| (state.last_seen(ip), iface.clone(), ip.clone()))
            .collect();
        stale.sort_by_key(|(seen, _, _)| *seen);
        stale.dedup_by(|a, b| a.1 == b.1 && a.2 == b.2);
        let mut excess = tracked_ips.len().saturating_sub(MAX_ACCT_IPS);
        for (_, iface, ip) in stale {
            if excess == 0 {
                break;
            }
            if let Some(cidr) = format_cidr(&ip) {
                remove_rule(runner, tool, None, &[ACCT_CHAIN, "-o", &iface, "-d", &cidr]).await;
                remove_rule(runner, tool, None, &[ACCT_CHAIN, "-i", &iface, "-s", &cidr]).await;
                state.remove_ip(&ip);
                excess = excess.saturating_sub(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_android_iptables_and_ip6tables_targetless_acct_rows() {
        let v4 = "\
Chain LINKLAN_CLIENT_ACCT (1 references)
    pkts      bytes target     prot opt in     out     source               destination
    1200  1500000            all  --  *      ap0     0.0.0.0/0            192.168.43.24
     400   250000            all  --  ap0    *       192.168.43.24        0.0.0.0/0
      10     1200 RETURN     all  --  *      rndis0  0.0.0.0/0            192.168.42.129
       5      800            all  --  rndis0 *       192.168.42.129       0.0.0.0/0
      30    64000            all  --  *      eth0    0.0.0.0/0            192.168.44.50
      15    16000            all  --  eth0   *       192.168.44.50        0.0.0.0/0
";
        let s4 = parse_acct_output(v4, false);
        assert!(s4.exists);
        assert_eq!(s4.references, 1);
        assert_eq!(s4.by_ip["192.168.43.24"], (1_500_000, 250_000));
        assert_eq!(s4.by_ip["192.168.42.129"], (1_200, 800));
        assert_eq!(s4.by_ip["192.168.44.50"], (64_000, 16_000));
        assert!(s4
            .existing_rules
            .contains(&("ap0".into(), "192.168.43.24".into(), AcctDir::Down)));
        assert!(s4
            .existing_rules
            .contains(&("ap0".into(), "192.168.43.24".into(), AcctDir::Up)));

        let v6 = "\
Chain LINKLAN_CLIENT_ACCT (1 references)
    pkts      bytes target     prot opt in     out     source               destination
      80   100000            all      *      ap0     ::/0                 2001:db8::24
      20    15000            all      ap0    *       2001:db8::24/128     ::/0
      10     9999            all      *      ap0     ::/0                 fe80::1
";
        let s6 = parse_acct_output(v6, true);
        assert!(s6.exists);
        assert_eq!(s6.references, 1);
        assert_eq!(s6.by_ip["2001:db8::24"], (100_000, 15_000));
        assert!(!s6.by_ip.contains_key("fe80::1"));
    }

    #[test]
    fn resets_counter_baseline_on_ip_reassignment_and_counter_drop() {
        let mut st = AcctState::default();
        assert_eq!(
            st.apply_counters("192.168.43.24", "02:00:00:00:00:01", 1000, 500),
            (1000, 500)
        );
        // Same MAC grows monotonically.
        assert_eq!(
            st.apply_counters("192.168.43.24", "02:00:00:00:00:01", 2500, 900),
            (2500, 900)
        );
        // New MAC inherits same IP -> starts at 0 B using current counters as base.
        assert_eq!(
            st.apply_counters("192.168.43.24", "02:00:00:00:00:02", 2500, 900),
            (0, 0)
        );
        assert_eq!(
            st.apply_counters("192.168.43.24", "02:00:00:00:00:02", 3100, 1200),
            (600, 300)
        );
        // Chain recreation drops counters -> baseline resets to 0.
        assert_eq!(
            st.apply_counters("192.168.43.24", "02:00:00:00:00:02", 400, 100),
            (400, 100)
        );
    }

    #[test]
    fn rejects_unspecified_link_local_and_multicast_ips() {
        for bad in [
            "0.0.0.0",
            "127.0.0.1",
            "224.0.0.251",
            "255.255.255.255",
            "169.254.1.10",
            "::",
            "::1",
            "fe80::1234",
            "ff02::fb",
        ] {
            assert!(format_cidr(bad).is_none(), "expected rejection for {bad}");
        }
        assert_eq!(
            format_cidr("192.168.43.24").as_deref(),
            Some("192.168.43.24/32")
        );
        assert_eq!(
            format_cidr("2001:db8::24").as_deref(),
            Some("2001:db8::24/128")
        );
    }
}
