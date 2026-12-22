use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, OnceLock, RwLock};

use hickory_resolver::config::{
    ConnectionConfig, NameServerConfig, ProtocolConfig, ResolverConfig,
};
use hickory_resolver::net::runtime::TokioRuntimeProvider;
use hickory_resolver::TokioResolver;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};

use crate::error::{AppError, AppResult};
use crate::shim_exec::BinRunner;

static ACTIVE_DNS_OVERRIDE: OnceLock<RwLock<Vec<IpAddr>>> = OnceLock::new();

fn active_dns_store() -> &'static RwLock<Vec<IpAddr>> {
    ACTIVE_DNS_OVERRIDE.get_or_init(|| RwLock::new(Vec::new()))
}

pub fn set_active_dns_servers(ips: Vec<IpAddr>) {
    let cleaned = dedup_valid_ips(ips);
    *active_dns_store()
        .write()
        .unwrap_or_else(|e| e.into_inner()) = cleaned;
}

pub fn active_dns_servers() -> Vec<IpAddr> {
    active_dns_store()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn dedup_valid_ips(ips: impl IntoIterator<Item = IpAddr>) -> Vec<IpAddr> {
    let mut out = Vec::new();
    for ip in ips {
        if !ip.is_unspecified() && !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

fn extract_dns_addresses(section: &str) -> Vec<IpAddr> {
    let Some(idx) = section.find("DnsAddresses:") else {
        return Vec::new();
    };
    let rest = section[idx + "DnsAddresses:".len()..].trim_start();
    let Some(after_open) = rest.strip_prefix('[') else {
        return Vec::new();
    };
    let Some(end) = after_open.find(']') else {
        return Vec::new();
    };
    let raw_list = &after_open[..end];
    dedup_valid_ips(
        raw_list
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter_map(|tok| tok.trim().trim_start_matches('/').parse::<IpAddr>().ok()),
    )
}

fn block_matches_network_id(block: &str, net_id: &str) -> bool {
    let mut cursor = block;
    while let Some(idx) = cursor.find("network") {
        let after_kw = cursor[idx + "network".len()..].trim_start();
        if let Some(after_brace) = after_kw.strip_prefix('{') {
            let trimmed = after_brace.trim_start();
            if let Some(end) = trimmed.find('}') {
                if trimmed[..end].trim() == net_id {
                    return true;
                }
            }
        }
        cursor = &cursor[idx + "network".len()..];
    }
    false
}

pub fn parse_active_network_dns(dumpsys: &str) -> Vec<IpAddr> {
    let active_net_id = dumpsys.lines().find_map(|line| {
        let raw = line.trim().strip_prefix("Active default network:")?;
        let val = raw.trim();
        if val.is_empty() || val.eq_ignore_ascii_case("none") || val.eq_ignore_ascii_case("null") {
            return Some(None);
        }
        Some(val.bytes().all(|b| b.is_ascii_digit()).then_some(val))
    });

    match active_net_id {
        Some(None) => Vec::new(),
        Some(Some(net_id)) => {
            let mut starts: Vec<usize> = dumpsys
                .match_indices("NetworkAgentInfo")
                .map(|(i, _)| i)
                .collect();
            if starts.is_empty() {
                return Vec::new();
            }
            starts.push(dumpsys.len());
            for pair in starts.windows(2) {
                let block = &dumpsys[pair[0]..pair[1]];
                if block_matches_network_id(block, net_id) {
                    return extract_dns_addresses(block);
                }
            }
            Vec::new()
        }
        None => extract_dns_addresses(dumpsys),
    }
}

#[derive(Debug, Clone)]
pub struct AndroidDnsResolver {
    dns_ips: Option<Vec<IpAddr>>,
    runner: Option<BinRunner>,
}

impl AndroidDnsResolver {
    pub async fn from_runner(runner: &BinRunner) -> Self {
        let ips = Self::read_dns_ips(Some(runner)).await;
        Self {
            dns_ips: Some(ips),
            runner: Some(runner.clone()),
        }
    }

    pub fn lazy(runner: BinRunner) -> Self {
        Self {
            dns_ips: None,
            runner: Some(runner),
        }
    }

    async fn read_dns_ips(runner: Option<&BinRunner>) -> Vec<IpAddr> {
        let override_ips = active_dns_servers();
        Self::read_dns_ips_with_override(runner, &override_ips).await
    }

    async fn read_dns_ips_with_override(
        runner: Option<&BinRunner>,
        override_ips: &[IpAddr],
    ) -> Vec<IpAddr> {
        let mut ips = dedup_valid_ips(override_ips.iter().copied());
        if ips.is_empty() {
            if let Some(r) = runner {
                if let Ok(dumpsys) = r.run_ok("dumpsys", ["connectivity"]).await {
                    for ip in parse_active_network_dns(&dumpsys) {
                        if !ips.contains(&ip) {
                            ips.push(ip);
                        }
                    }
                }
            }
        }
        if ips.is_empty() {
            if let Some(r) = runner {
                for key in ["net.dns1", "net.dns2"] {
                    let val = r.getprop(key).await;
                    if let Ok(ip) = val.trim().parse::<IpAddr>() {
                        if !ip.is_unspecified() && !ips.contains(&ip) {
                            ips.push(ip);
                        }
                    }
                }
            }
        }
        for bootstrap in [
            IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9)),
        ] {
            if !ips.contains(&bootstrap) {
                ips.push(bootstrap);
            }
        }
        ips
    }

    async fn resolver(&self) -> Result<TokioResolver, hickory_resolver::net::NetError> {
        let ips = match &self.dns_ips {
            Some(ips) => ips.clone(),
            None => Self::read_dns_ips(self.runner.as_ref()).await,
        };
        let servers = ips
            .into_iter()
            .map(|ip| {
                NameServerConfig::new(
                    ip,
                    true,
                    vec![
                        ConnectionConfig::new(ProtocolConfig::Udp),
                        ConnectionConfig::new(ProtocolConfig::Tcp),
                    ],
                )
            })
            .collect();
        let cfg = ResolverConfig::from_parts(None, Vec::new(), servers);
        TokioResolver::builder_with_config(cfg, TokioRuntimeProvider::default()).build()
    }

    pub async fn resolve_host(&self, host: &str, port: u16) -> AppResult<Vec<SocketAddr>> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![SocketAddr::new(ip, port)]);
        }
        if host.eq_ignore_ascii_case("localhost") {
            return Ok(vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)]);
        }
        let resolver = self
            .resolver()
            .await
            .map_err(|e| AppError::internal(format!("dns resolver init: {e}")))?;
        let lookup = resolver
            .lookup_ip(host)
            .await
            .map_err(|e| AppError::internal(format!("dns lookup {host}: {e}")))?;
        let addrs: Vec<SocketAddr> = lookup.iter().map(|ip| SocketAddr::new(ip, port)).collect();
        if addrs.is_empty() {
            return Err(AppError::internal(format!("dns lookup {host}: no records")));
        }
        Ok(addrs)
    }

    pub fn into_arc(self) -> Arc<Self> {
        Arc::new(self)
    }
}

impl Resolve for AndroidDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        let this = self.clone();
        Box::pin(async move {
            if let Ok(ip) = host.parse::<IpAddr>() {
                let addrs: Addrs = Box::new(std::iter::once(SocketAddr::new(ip, 0)));
                return Ok(addrs);
            }
            if host.eq_ignore_ascii_case("localhost") {
                let addrs: Addrs = Box::new(std::iter::once(SocketAddr::new(
                    IpAddr::V4(Ipv4Addr::LOCALHOST),
                    0,
                )));
                return Ok(addrs);
            }
            let resolver = this.resolver().await?;
            let lookup = resolver.lookup_ip(host.as_str()).await?;
            let list: Vec<SocketAddr> = lookup.iter().map(|ip| SocketAddr::new(ip, 0)).collect();
            let addrs: Addrs = Box::new(list.into_iter());
            Ok(addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn resolves_ip_literals_and_localhost_without_etc_resolv_conf() {
        let runner = BinRunner::new("/nonexistent");
        let eager = AndroidDnsResolver::from_runner(&runner).await;
        assert!(eager
            .dns_ips
            .as_ref()
            .unwrap()
            .contains(&IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
        let lazy = AndroidDnsResolver::lazy(runner);
        assert_eq!(
            lazy.resolve_host("127.0.0.1", 587).await.unwrap(),
            vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 587)]
        );
        assert_eq!(
            lazy.resolve_host("localhost", 465).await.unwrap(),
            vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 465)]
        );
    }

    #[test]
    fn parses_active_default_network_dns_from_dumpsys_connectivity() {
        let dumpsys = "\
Active default network: 102
NetworkAgentInfo{ ni{[type: MOBILE[LTE]]} network{100} lp{{InterfaceName: ccmni0 DnsAddresses: [ /10.0.0.1,/10.0.0.2 ]}} }
NetworkAgentInfo{ ni{[type: WIFI[]]} network{102} lp{{InterfaceName: wlan0 DnsAddresses: [ /192.168.1.1, /fe80::1%wlan0, /0.0.0.0, /2001:4860:4860::8888 ]}} }
";
        assert_eq!(
            parse_active_network_dns(dumpsys),
            vec![
                "192.168.1.1".parse::<IpAddr>().unwrap(),
                "2001:4860:4860::8888".parse::<IpAddr>().unwrap(),
            ]
        );

        let none_active = "\
Active default network: none
NetworkAgentInfo{ network{100} lp{{DnsAddresses: [ /10.0.0.1 ]}} }
";
        assert!(parse_active_network_dns(none_active).is_empty());

        let missing_active_block = "\
Active default network: 999
NetworkAgentInfo{ network{100} lp{{DnsAddresses: [ /10.0.0.1 ]}} }
";
        assert!(parse_active_network_dns(missing_active_block).is_empty());

        let snippet = "lp{{InterfaceName: eth0 DnsAddresses: [ /192.0.2.53, /192.0.2.53 ]}}";
        assert_eq!(
            parse_active_network_dns(snippet),
            vec!["192.0.2.53".parse::<IpAddr>().unwrap()]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dns_precedence_prefers_override_then_dumpsys_then_props_then_bootstrap() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let dumpsys_flag = dir.path().join("use_dumpsys");
        let dumpsys_script = format!(
            "#!/bin/sh\nif [ -f \"{}\" ]; then\n  printf 'Active default network: 105\\nNetworkAgentInfo{{ network{{105}} lp{{{{DnsAddresses: [ /198.51.100.53 ]}}}} }}\\n'\n  exit 0\nfi\nexit 1\n",
            dumpsys_flag.display()
        );
        let getprop_script = "#!/bin/sh\ncase \"$1\" in\n  net.dns1) echo 203.0.113.10 ;;\n  net.dns2) echo 203.0.113.11 ;;\nesac\nexit 0\n";
        crate::test_support::write_sh_stubs(
            &bin,
            &[("dumpsys", &dumpsys_script), ("getprop", getprop_script)],
        );
        let runner = BinRunner::new(&bin);
        let b1 = "1.1.1.1".parse::<IpAddr>().unwrap();
        let b2 = "9.9.9.9".parse::<IpAddr>().unwrap();

        // 1. Override wins over dumpsys and net.dns*
        std::fs::write(&dumpsys_flag, "1").unwrap();
        let ov = "192.0.2.1".parse::<IpAddr>().unwrap();
        let ips = AndroidDnsResolver::read_dns_ips_with_override(Some(&runner), &[ov]).await;
        assert_eq!(ips, vec![ov, b1, b2]);

        // 2. dumpsys connectivity wins over net.dns* when override is empty
        let ips = AndroidDnsResolver::read_dns_ips_with_override(Some(&runner), &[]).await;
        assert_eq!(
            ips,
            vec!["198.51.100.53".parse::<IpAddr>().unwrap(), b1, b2]
        );

        // 3. net.dns1/net.dns2 used when both override and dumpsys are unavailable
        std::fs::remove_file(&dumpsys_flag).unwrap();
        let ips = AndroidDnsResolver::read_dns_ips_with_override(Some(&runner), &[]).await;
        assert_eq!(
            ips,
            vec![
                "203.0.113.10".parse::<IpAddr>().unwrap(),
                "203.0.113.11".parse::<IpAddr>().unwrap(),
                b1,
                b2,
            ]
        );

        // 4. Bootstrap fallback when runner is absent
        let ips = AndroidDnsResolver::read_dns_ips_with_override(None, &[]).await;
        assert_eq!(ips, vec![b1, b2]);

        // 5. Global setter/getter round-trip
        let prev = active_dns_servers();
        set_active_dns_servers(vec![ov, ov, IpAddr::V4(Ipv4Addr::UNSPECIFIED)]);
        assert_eq!(active_dns_servers(), vec![ov]);
        set_active_dns_servers(prev);
    }
}
