use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};

use crate::config::{write_json_atomic, AgentConfig};
use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{NetConfig, PortForwardProto, PortForwardRule, UserFirewallConfig};

use super::firewall::{ensure_chain_jump_for, ensure_rule, flush_chain, teardown_chain};
use super::util::{load_json_opt, load_json_or_default};

pub const IPV6_TETHER_CHAIN: &str = "LINKLAN_IPV6_TETHER";
pub const CUSTOM_DNS_CHAIN: &str = "LINKLAN_CUSTOM_DNS";
pub const USER_FW_CHAIN: &str = "LINKLAN_USER_FW";
pub const PORTFWD_CHAIN: &str = "LINKLAN_PORTFWD";

const LAN_IFACES: &[&str] = &["ap0", "rndis0"];
const WAN_IFACES: &[&str] = &["ccmni+", "wlan0", "eth0"];
const MAX_CUSTOM_DNS: usize = 4;
const MAX_BLOCKLIST_ENTRIES: usize = 128;
const MAX_PORT_FORWARDS: usize = 64;

#[derive(Clone)]
pub struct UserFirewallManager {
    runner: BinRunner,
    data_dir: PathBuf,
    config: Arc<RwLock<AgentConfig>>,
    logs: LogRing,
    lock: Arc<Mutex<()>>,
    net_cfg: Arc<RwLock<NetConfig>>,
    fw_cfg: Arc<RwLock<UserFirewallConfig>>,
}

impl UserFirewallManager {
    pub fn new(
        runner: BinRunner,
        data_dir: PathBuf,
        config: Arc<RwLock<AgentConfig>>,
        logs: LogRing,
    ) -> Self {
        let net_cfg = load_json_opt::<NetConfig>(&data_dir.join("state/net_config.json"))
            .unwrap_or(NetConfig {
                ipv6_tether_enabled: true,
                custom_dns_servers: Vec::new(),
            });
        let fw_cfg = load_json_or_default(&data_dir.join("state/user_firewall.json"));
        Self {
            runner,
            data_dir,
            config,
            logs,
            lock: Arc::new(Mutex::new(())),
            net_cfg: Arc::new(RwLock::new(net_cfg)),
            fw_cfg: Arc::new(RwLock::new(fw_cfg)),
        }
    }

    pub async fn get_net_config(&self) -> NetConfig {
        self.net_cfg.read().await.clone()
    }

    pub async fn get_firewall_config(&self) -> UserFirewallConfig {
        self.fw_cfg.read().await.clone()
    }

    pub async fn apply_persisted(&self) {
        let (net, fw, doh_enabled) = (
            self.get_net_config().await,
            self.get_firewall_config().await,
            self.config.read().await.doh_enabled,
        );
        let _guard = self.lock.lock().await;
        if let Err(e) = sync_ipv6_tether_chain(&self.runner, net.ipv6_tether_enabled).await {
            self.logs
                .push("WARN", "net::fw", &format!("ipv6 tether sync failed: {e}"));
        }
        if let Err(e) =
            sync_custom_dns_chain(&self.runner, &net.custom_dns_servers, doh_enabled).await
        {
            self.logs
                .push("WARN", "net::fw", &format!("custom dns sync failed: {e}"));
        }
        if let Err(e) = sync_user_firewall_chains(&self.runner, &fw).await {
            self.logs.push(
                "WARN",
                "net::fw",
                &format!("user firewall sync failed: {e}"),
            );
        }
    }

    pub async fn sync_custom_dns_for_doh_state(&self, doh_enabled: bool) {
        let custom_dns = self.net_cfg.read().await.custom_dns_servers.clone();
        let _guard = self.lock.lock().await;
        if let Err(e) = sync_custom_dns_chain(&self.runner, &custom_dns, doh_enabled).await {
            self.logs.push(
                "WARN",
                "net::fw",
                &format!("custom dns resync (doh={doh_enabled}) failed: {e}"),
            );
        }
    }

    pub async fn update_net_config(&self, mut next: NetConfig) -> AppResult<NetConfig> {
        next.custom_dns_servers = validate_dns_servers(&next.custom_dns_servers)?;
        let doh_enabled = self.config.read().await.doh_enabled;
        let _guard = self.lock.lock().await;
        sync_ipv6_tether_chain(&self.runner, next.ipv6_tether_enabled).await?;
        sync_custom_dns_chain(&self.runner, &next.custom_dns_servers, doh_enabled).await?;
        write_json_atomic(self.data_dir.join("state/net_config.json"), &next, 0o600).await?;
        *self.net_cfg.write().await = next.clone();
        self.logs.push(
            "INFO",
            "net::fw",
            &format!(
                "net config updated ipv6_tether={} custom_dns={}",
                next.ipv6_tether_enabled,
                next.custom_dns_servers.len()
            ),
        );
        Ok(next)
    }

    pub async fn update_firewall_config(
        &self,
        mut next: UserFirewallConfig,
    ) -> AppResult<UserFirewallConfig> {
        next.ip_blocklist = validate_ip_blocklist(&next.ip_blocklist)?;
        next.port_forwards = validate_port_forwards(&next.port_forwards)?;
        next.dmz_host = validate_dmz_host(next.dmz_host.as_deref())?;

        let _guard = self.lock.lock().await;
        sync_user_firewall_chains(&self.runner, &next).await?;
        write_json_atomic(self.data_dir.join("state/user_firewall.json"), &next, 0o600).await?;
        *self.fw_cfg.write().await = next.clone();
        self.logs.push(
            "INFO",
            "net::fw",
            &format!(
                "user firewall updated enabled={} blocklist={} forwards={} dmz={}",
                next.firewall_enabled,
                next.ip_blocklist.len(),
                next.port_forwards.len(),
                next.dmz_host.is_some()
            ),
        );
        Ok(next)
    }
}

fn parse_unicast_host_v4(raw: &str, field: &str) -> AppResult<String> {
    let ip: Ipv4Addr = raw
        .trim()
        .parse()
        .map_err(|_| AppError::bad_request(format!("{field} must be a valid IPv4 address")))?;
    if ip.is_unspecified() || ip.is_multicast() {
        return Err(AppError::bad_request(format!(
            "{field} must be a unicast IPv4 address"
        )));
    }
    Ok(ip.to_string())
}

pub fn validate_dns_servers(servers: &[String]) -> AppResult<Vec<String>> {
    if servers.len() > MAX_CUSTOM_DNS {
        return Err(AppError::bad_request(format!(
            "custom_dns_servers supports at most {MAX_CUSTOM_DNS} entries"
        )));
    }
    let (mut out, mut seen) = (Vec::with_capacity(servers.len()), HashSet::new());
    for raw in servers {
        let s = raw.trim();
        let ip: IpAddr = s
            .parse()
            .map_err(|_| AppError::bad_request(format!("invalid DNS server IP: {s}")))?;
        let norm = ip.to_string();
        if seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    Ok(out)
}

pub fn validate_ip_or_cidr(raw: &str) -> AppResult<(String, bool)> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 64 || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AppError::bad_request(format!("invalid IP/CIDR: {s}")));
    }
    if let Some((addr_s, prefix_s)) = s.split_once('/') {
        let ip: IpAddr = addr_s
            .parse()
            .map_err(|_| AppError::bad_request(format!("invalid CIDR address: {s}")))?;
        let prefix: u8 = prefix_s
            .parse()
            .map_err(|_| AppError::bad_request(format!("invalid CIDR prefix: {s}")))?;
        if prefix > if ip.is_ipv4() { 32 } else { 128 } {
            return Err(AppError::bad_request(format!(
                "CIDR prefix out of range: {s}"
            )));
        }
        Ok((format!("{ip}/{prefix}"), ip.is_ipv6()))
    } else {
        let ip: IpAddr = s
            .parse()
            .map_err(|_| AppError::bad_request(format!("invalid IP address: {s}")))?;
        Ok((ip.to_string(), ip.is_ipv6()))
    }
}

pub fn validate_ip_blocklist(entries: &[String]) -> AppResult<Vec<String>> {
    if entries.len() > MAX_BLOCKLIST_ENTRIES {
        return Err(AppError::bad_request(format!(
            "ip_blocklist supports at most {MAX_BLOCKLIST_ENTRIES} entries"
        )));
    }
    let (mut out, mut seen) = (Vec::with_capacity(entries.len()), HashSet::new());
    for raw in entries {
        let (norm, _) = validate_ip_or_cidr(raw)?;
        if seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    Ok(out)
}

pub fn validate_port_forwards(rules: &[PortForwardRule]) -> AppResult<Vec<PortForwardRule>> {
    if rules.len() > MAX_PORT_FORWARDS {
        return Err(AppError::bad_request(format!(
            "port_forwards supports at most {MAX_PORT_FORWARDS} rules"
        )));
    }
    let (mut seen_ids, mut out) = (HashSet::new(), Vec::with_capacity(rules.len()));
    for rule in rules {
        let (id, name) = (rule.id.trim(), rule.name.trim());
        for (val, label) in [(id, "id"), (name, "name")] {
            if val.is_empty() || val.len() > 64 || val.chars().any(char::is_control) {
                return Err(AppError::bad_request(format!(
                    "port forward {label} must be 1..=64 chars"
                )));
            }
        }
        if !seen_ids.insert(id.to_string()) {
            return Err(AppError::bad_request(format!(
                "duplicate port forward id: {id}"
            )));
        }
        if rule.external_port == 0 || rule.internal_port == 0 {
            return Err(AppError::bad_request(
                "port forward ports must be in 1..=65535",
            ));
        }
        out.push(PortForwardRule {
            id: id.to_string(),
            name: name.to_string(),
            proto: rule.proto,
            external_port: rule.external_port,
            internal_ip: parse_unicast_host_v4(&rule.internal_ip, "internal_ip")?,
            internal_port: rule.internal_port,
            enabled: rule.enabled,
        });
    }
    Ok(out)
}

pub fn validate_dmz_host(raw: Option<&str>) -> AppResult<Option<String>> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| parse_unicast_host_v4(s, "dmz_host"))
        .transpose()
}

pub async fn sync_ipv6_tether_chain(runner: &BinRunner, enabled: bool) -> AppResult<()> {
    if enabled {
        teardown_chain(runner, "ip6tables", None, "FORWARD", IPV6_TETHER_CHAIN).await;
        return Ok(());
    }
    ensure_chain_jump_for(runner, "ip6tables", None, "FORWARD", IPV6_TETHER_CHAIN).await?;
    flush_chain(runner, "ip6tables", None, IPV6_TETHER_CHAIN).await;
    for lan in LAN_IFACES {
        for wan in WAN_IFACES {
            ensure_rule(
                runner,
                "ip6tables",
                None,
                &[IPV6_TETHER_CHAIN, "-i", lan, "-o", wan, "-j", "DROP"],
                false,
            )
            .await?;
        }
    }
    Ok(())
}

pub async fn sync_custom_dns_chain(
    runner: &BinRunner,
    custom_dns_servers: &[String],
    doh_enabled: bool,
) -> AppResult<()> {
    let first_v4 = custom_dns_servers
        .iter()
        .find(|s| s.parse::<Ipv4Addr>().is_ok());
    let Some(dns_ip) = (!doh_enabled).then_some(first_v4).flatten() else {
        teardown_chain(
            runner,
            "iptables",
            Some("nat"),
            "PREROUTING",
            CUSTOM_DNS_CHAIN,
        )
        .await;
        return Ok(());
    };
    let dest = format!("{dns_ip}:53");
    ensure_chain_jump_for(
        runner,
        "iptables",
        Some("nat"),
        "PREROUTING",
        CUSTOM_DNS_CHAIN,
    )
    .await?;
    flush_chain(runner, "iptables", Some("nat"), CUSTOM_DNS_CHAIN).await;
    for lan in LAN_IFACES {
        for proto in ["udp", "tcp"] {
            ensure_rule(
                runner,
                "iptables",
                Some("nat"),
                &[
                    CUSTOM_DNS_CHAIN,
                    "-i",
                    lan,
                    "-p",
                    proto,
                    "--dport",
                    "53",
                    "-j",
                    "DNAT",
                    "--to-destination",
                    &dest,
                ],
                false,
            )
            .await?;
        }
    }
    Ok(())
}

async fn sync_blocklist_chain(runner: &BinRunner, tool: &str, blocks: &[String]) -> AppResult<()> {
    if blocks.is_empty() {
        teardown_chain(runner, tool, None, "FORWARD", USER_FW_CHAIN).await;
        return Ok(());
    }
    ensure_chain_jump_for(runner, tool, None, "FORWARD", USER_FW_CHAIN).await?;
    flush_chain(runner, tool, None, USER_FW_CHAIN).await;
    for ip in blocks {
        for flag in ["-s", "-d"] {
            ensure_rule(
                runner,
                tool,
                None,
                &[USER_FW_CHAIN, flag, ip, "-j", "DROP"],
                false,
            )
            .await?;
        }
    }
    Ok(())
}

pub async fn sync_user_firewall_chains(
    runner: &BinRunner,
    fw: &UserFirewallConfig,
) -> AppResult<()> {
    let (mut v4_blocks, mut v6_blocks) = (Vec::new(), Vec::new());
    if fw.firewall_enabled {
        for entry in &fw.ip_blocklist {
            if let Ok((norm, is_v6)) = validate_ip_or_cidr(entry) {
                if is_v6 {
                    v6_blocks.push(norm);
                } else {
                    v4_blocks.push(norm);
                }
            }
        }
    }
    sync_blocklist_chain(runner, "iptables", &v4_blocks).await?;
    sync_blocklist_chain(runner, "ip6tables", &v6_blocks).await?;

    let active_forwards: Vec<&PortForwardRule> =
        fw.port_forwards.iter().filter(|r| r.enabled).collect();
    let dmz = fw.dmz_host.as_deref().filter(|s| !s.trim().is_empty());
    if active_forwards.is_empty() && dmz.is_none() {
        teardown_chain(runner, "iptables", Some("nat"), "PREROUTING", PORTFWD_CHAIN).await;
        teardown_chain(runner, "iptables", None, "FORWARD", PORTFWD_CHAIN).await;
        return Ok(());
    }

    ensure_chain_jump_for(runner, "iptables", Some("nat"), "PREROUTING", PORTFWD_CHAIN).await?;
    flush_chain(runner, "iptables", Some("nat"), PORTFWD_CHAIN).await;
    ensure_chain_jump_for(runner, "iptables", None, "FORWARD", PORTFWD_CHAIN).await?;
    flush_chain(runner, "iptables", None, PORTFWD_CHAIN).await;

    for rule in active_forwards {
        let (ext_s, int_s) = (
            rule.external_port.to_string(),
            rule.internal_port.to_string(),
        );
        let dest = format!("{}:{int_s}", rule.internal_ip);
        let protos: &[&str] = match rule.proto {
            PortForwardProto::Tcp => &["tcp"],
            PortForwardProto::Udp => &["udp"],
            PortForwardProto::Both => &["tcp", "udp"],
        };
        for proto in protos {
            for wan in WAN_IFACES {
                ensure_rule(
                    runner,
                    "iptables",
                    Some("nat"),
                    &[
                        PORTFWD_CHAIN,
                        "-i",
                        wan,
                        "-p",
                        proto,
                        "--dport",
                        &ext_s,
                        "-j",
                        "DNAT",
                        "--to-destination",
                        &dest,
                    ],
                    false,
                )
                .await?;
            }
            ensure_rule(
                runner,
                "iptables",
                None,
                &[
                    PORTFWD_CHAIN,
                    "-d",
                    &rule.internal_ip,
                    "-p",
                    proto,
                    "--dport",
                    &int_s,
                    "-j",
                    "ACCEPT",
                ],
                false,
            )
            .await?;
        }
    }

    if let Some(dmz_ip) = dmz {
        for wan in WAN_IFACES {
            ensure_rule(
                runner,
                "iptables",
                Some("nat"),
                &[
                    PORTFWD_CHAIN,
                    "-i",
                    wan,
                    "-j",
                    "DNAT",
                    "--to-destination",
                    dmz_ip,
                ],
                false,
            )
            .await?;
        }
        ensure_rule(
            runner,
            "iptables",
            None,
            &[PORTFWD_CHAIN, "-d", dmz_ip, "-j", "ACCEPT"],
            false,
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::write_sh_stubs;

    #[test]
    fn validators_reject_shell_chars_and_out_of_range_values() {
        assert!(validate_dns_servers(&["1.1.1.1".into(), "8.8.8.8".into()]).is_ok());
        assert!(validate_dns_servers(&["1.1.1.1;id".into()]).is_err());
        assert!(validate_dns_servers(&[
            "1.1.1.1".into(),
            "1.0.0.1".into(),
            "8.8.8.8".into(),
            "9.9.9.9".into(),
            "4.2.2.2".into(),
        ])
        .is_err());

        assert_eq!(
            validate_ip_or_cidr("203.0.113.0/24").unwrap(),
            ("203.0.113.0/24".into(), false)
        );
        assert_eq!(
            validate_ip_or_cidr("2001:db8::/32").unwrap(),
            ("2001:db8::/32".into(), true)
        );
        assert!(validate_ip_or_cidr("203.0.113.0/33").is_err());
        assert!(validate_ip_or_cidr("1.2.3.4 -j ACCEPT").is_err());

        assert!(validate_dmz_host(Some("192.168.43.50")).unwrap().is_some());
        assert!(validate_dmz_host(Some("")).unwrap().is_none());
        assert!(validate_dmz_host(Some("0.0.0.0")).is_err());
        assert!(validate_dmz_host(Some("224.0.0.1")).is_err());

        let bad_pf = PortForwardRule {
            id: "pf1".into(),
            name: "Web".into(),
            proto: PortForwardProto::Tcp,
            external_port: 0,
            internal_ip: "192.168.43.10".into(),
            internal_port: 80,
            enabled: true,
        };
        assert!(validate_port_forwards(&[bad_pf]).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ipv6_custom_dns_and_firewall_chains_manage_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let log = dir.path().join("ipt.log");
        let script = format!(
            "#!/bin/sh\necho \"$0 $@\" >> \"{}\"\nfor a in \"$@\"; do [ \"$a\" = \"-C\" ] && exit 1; done\nexit 0\n",
            log.display()
        );
        write_sh_stubs(&bin, &[("iptables", &script), ("ip6tables", &script)]);

        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let mgr = UserFirewallManager::new(
            BinRunner::new(&bin),
            dir.path().to_path_buf(),
            Arc::clone(&cfg),
            LogRing::new(),
        );

        mgr.update_net_config(NetConfig {
            ipv6_tether_enabled: false,
            custom_dns_servers: vec!["9.9.9.9".into()],
        })
        .await
        .unwrap();
        let out = std::fs::read_to_string(&log).unwrap();
        assert!(out.contains("ip6tables -w 5 -A LINKLAN_IPV6_TETHER -i ap0 -o ccmni+ -j DROP"));
        assert!(out.contains("iptables -w 5 -t nat -A LINKLAN_CUSTOM_DNS -i ap0 -p udp --dport 53 -j DNAT --to-destination 9.9.9.9:53"));

        std::fs::write(&log, "").unwrap();
        mgr.sync_custom_dns_for_doh_state(true).await;
        assert!(std::fs::read_to_string(&log)
            .unwrap()
            .contains("-X LINKLAN_CUSTOM_DNS"));

        std::fs::write(&log, "").unwrap();
        mgr.update_firewall_config(UserFirewallConfig {
            firewall_enabled: true,
            ip_blocklist: vec!["203.0.113.5".into(), "2001:db8::/48".into()],
            port_forwards: vec![PortForwardRule {
                id: "ssh".into(),
                name: "SSH".into(),
                proto: PortForwardProto::Tcp,
                external_port: 2222,
                internal_ip: "192.168.43.25".into(),
                internal_port: 22,
                enabled: true,
            }],
            dmz_host: Some("192.168.43.50".into()),
        })
        .await
        .unwrap();
        let fw_out = std::fs::read_to_string(&log).unwrap();
        assert!(fw_out.contains("iptables -w 5 -A LINKLAN_USER_FW -s 203.0.113.5 -j DROP"));
        assert!(fw_out.contains("ip6tables -w 5 -A LINKLAN_USER_FW -d 2001:db8::/48 -j DROP"));
        assert!(fw_out.contains("iptables -w 5 -t nat -A LINKLAN_PORTFWD -i ccmni+ -p tcp --dport 2222 -j DNAT --to-destination 192.168.43.25:22"));
        assert!(fw_out.contains("iptables -w 5 -t nat -A LINKLAN_PORTFWD -i ccmni+ -j DNAT --to-destination 192.168.43.50"));
    }
}
