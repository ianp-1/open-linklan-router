pub mod adblock;
pub mod client_acct;
pub mod client_discovery;
pub use linklan_net::client_identity;
pub use linklan_net::oui as client_oui;
pub mod clients;
pub use linklan_net::clients_parse;
pub mod diagnostics;
pub mod doh;
pub mod doh_cache;
pub mod firewall;
pub mod qos;
pub mod qos_client;
pub mod softap;
mod softap_radio;
pub mod speedtest;
pub mod tailscale;
pub mod tailscale_daemon;
pub mod tailscale_netlink;
pub mod tailscale_rules;
pub mod traffic;
pub mod ttl;
pub mod tuner;
pub mod user_firewall;
pub(crate) mod util;
pub mod wan;
pub mod wifi_acs;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::RwLock;
use tokio::task::JoinHandle;

use crate::config::{AgentConfig, CliArgs};
use crate::net_plane::{ClientVpnPolicyStore, DnsCoordinator, RoutingCoordinator, VpnRegistry};
use crate::redact::{LogRedactor, LogRing};
use crate::shim_exec::BinRunner;
use crate::types::EthernetRole;

use self::clients::ClientsManager;
use self::doh::DohProxy;
use self::qos::QosManager;
use self::softap::SoftApManager;
use self::tailscale::TailscaleManager;
use self::traffic::TrafficMonitor;
use self::ttl::TtlManager;
use self::tuner::DataPlaneTuner;
use self::user_firewall::UserFirewallManager;
use self::wan::{WanHooks, WanManager};

#[derive(Clone)]
pub struct NetManager {
    pub clients: ClientsManager,
    pub softap: SoftApManager,
    pub tailscale: TailscaleManager,
    pub doh: DohProxy,
    pub traffic: TrafficMonitor,
    pub user_firewall: UserFirewallManager,
    pub wan: WanManager,
    pub routing: RoutingCoordinator,
    pub dns_coord: DnsCoordinator,
    pub vpn: VpnRegistry,
    pub vpn_policies: ClientVpnPolicyStore,
    pub tuner: DataPlaneTuner,
    pub qos: QosManager,
    pub ttl: TtlManager,
    config: Arc<RwLock<AgentConfig>>,
    reconciler_handle: Arc<Mutex<Option<JoinHandle<()>>>>,
    runner: BinRunner,
}

impl NetManager {
    pub fn new(
        args: &CliArgs,
        config: Arc<RwLock<AgentConfig>>,
        runner: BinRunner,
        logs: LogRing,
    ) -> Self {
        let enable_lan_discovery = args.bin_dir == std::path::Path::new("/system/bin");
        let clients = ClientsManager::new(
            runner.clone(),
            args.data_dir.clone(),
            args.sysfs_root.clone(),
            args.hostapd_ctrl_dir.clone(),
            args.dnsmasq_leases.clone(),
            args.wlan_driver_proc.clone(),
            logs.clone(),
            enable_lan_discovery,
        );
        let softap = SoftApManager::new(
            runner.clone(),
            args.data_dir.clone(),
            args.sysfs_root.clone(),
            args.hostapd_ctrl_dir.clone(),
            args.softap_xml.clone(),
            logs.clone(),
        )
        .with_wlan_driver_proc(args.wlan_driver_proc.clone(), clients.wlan_driver_lock());
        let routing = RoutingCoordinator::new(runner.clone(), args.data_dir.clone());
        let tuner = DataPlaneTuner::new(runner.clone(), args.sysfs_root.clone(), logs.clone())
            .with_data_dir(args.data_dir.clone());
        let tailscale = TailscaleManager::new(
            runner.clone(),
            Arc::clone(&config),
            args.data_dir.clone(),
            logs.clone(),
        )
        .with_routing(routing.clone())
        .with_sysfs_root(args.sysfs_root.clone())
        .with_tuner(tuner.clone());
        let doh = DohProxy::new(
            runner.clone(),
            Arc::clone(&config),
            args.data_dir.clone(),
            args.doh_listen,
            logs.clone(),
        )
        .with_clients(clients.clone());
        let traffic = TrafficMonitor::new(
            args.sysfs_root.clone(),
            args.data_dir.clone(),
            Arc::clone(&config),
        );
        let user_firewall = UserFirewallManager::new(
            runner.clone(),
            args.data_dir.clone(),
            Arc::clone(&config),
            logs.clone(),
        );
        let fw_for_doh = user_firewall.clone();
        doh.set_on_toggled(Arc::new(move |doh_enabled| {
            let fw = fw_for_doh.clone();
            Box::pin(async move {
                fw.sync_custom_dns_for_doh_state(doh_enabled).await;
            })
        }));
        let wan = WanManager::new(
            runner.clone(),
            Arc::clone(&config),
            args.data_dir.clone(),
            args.sysfs_root.clone(),
            args.hostapd_ctrl_dir.clone(),
            logs.clone(),
        );
        if args.wan_probe_interval_ms
            != u64::from(crate::types::WanProbeConfig::DEFAULT_INTERVAL_S) * 1000
        {
            wan.set_probe_interval(Duration::from_millis(args.wan_probe_interval_ms));
        }
        let dns_coord = DnsCoordinator::new(runner.clone());
        let vpn = VpnRegistry::new();
        let vpn_policies = ClientVpnPolicyStore::new(args.data_dir.clone());
        let qos = QosManager::new(
            runner.clone(),
            Arc::clone(&config),
            args.data_dir.clone(),
            routing.clone(),
            logs.clone(),
        );
        let ttl = TtlManager::new(
            runner.clone(),
            Arc::clone(&config),
            args.data_dir.clone(),
            routing.clone(),
            logs.clone(),
        );
        let (doh_b, doh_l, clients_l, softap_h) =
            (doh.clone(), doh.clone(), clients.clone(), softap.clone());
        let (ts_l, ts_w, routing_l, routing_w) = (
            tailscale.clone(),
            tailscale.clone(),
            routing.clone(),
            routing.clone(),
        );
        let (dns_b, dns_l, qos_w, ttl_w, logs_b, logs_l) = (
            dns_coord.clone(),
            dns_coord.clone(),
            qos.clone(),
            ttl.clone(),
            logs.clone(),
            logs,
        );
        wan.set_hooks(WanHooks {
            on_doh_bypass: Some(Arc::new(move |bypass| {
                let (d, dc, l) = (doh_b.clone(), dns_b.clone(), logs_b.clone());
                Box::pin(async move {
                    if let Err(e) = d.set_captive_bypass(bypass).await {
                        l.push(
                            "WARN",
                            "net::wan",
                            &format!("doh captive bypass({bypass}) failed: {e}"),
                        );
                    }
                    if let Err(e) = dc.set_captive_bypass(bypass).await {
                        l.push(
                            "WARN",
                            "net::wan",
                            &format!("dns_coord captive bypass({bypass}) failed: {e}"),
                        );
                    }
                })
            })),
            on_softap_enabled: Some(Arc::new(move |enabled| {
                let s = softap_h.clone();
                Box::pin(async move {
                    let _ = s.set_enabled(enabled).await;
                })
            })),
            on_lan_ifaces_changed: Some(Arc::new(move |ifaces| {
                let (d, c, t, r, dc, l) = (
                    doh_l.clone(),
                    clients_l.clone(),
                    ts_l.clone(),
                    routing_l.clone(),
                    dns_l.clone(),
                    logs_l.clone(),
                );
                Box::pin(async move {
                    let eth_lan = ifaces.iter().any(|i| i == "eth0");
                    c.set_eth_lan_enabled(eth_lan);
                    let _ = d.set_eth_lan_enabled(eth_lan).await;
                    t.set_lan_eth_tether(eth_lan).await;
                    if let Err(e) = r.set_lan_eth_enabled(eth_lan).await {
                        l.push(
                            "WARN",
                            "net::wan",
                            &format!("routing set_lan_eth_enabled({eth_lan}) failed: {e}"),
                        );
                    }
                    if let Err(e) = dc.set_lan_eth_enabled(eth_lan).await {
                        l.push(
                            "WARN",
                            "net::wan",
                            &format!("dns_coord set_lan_eth_enabled({eth_lan}) failed: {e}"),
                        );
                    }
                })
            })),
            on_wan_changed: Some(Arc::new(move |snap| {
                let (t, r, q, tl) = (
                    ts_w.clone(),
                    routing_w.clone(),
                    qos_w.clone(),
                    ttl_w.clone(),
                );
                Box::pin(async move {
                    crate::dns::set_active_dns_servers(snap.dns_servers);
                    t.wake_reapply();
                    r.wake_reapply();
                    q.apply_if_enabled().await;
                    tl.apply_if_enabled().await;
                })
            })),
        });
        Self {
            clients,
            softap,
            tailscale,
            doh,
            traffic,
            user_firewall,
            wan,
            routing,
            dns_coord,
            vpn,
            vpn_policies,
            tuner,
            qos,
            ttl,
            config,
            reconciler_handle: Arc::new(Mutex::new(None)),
            runner,
        }
    }

    pub async fn start_background_tasks(&self) {
        if self.wan.snapshot().ethernet_role == EthernetRole::LanTether {
            self.clients.set_eth_lan_enabled(true);
            let _ = self.doh.set_eth_lan_enabled(true).await;
            self.tailscale.set_lan_eth_tether(true).await;
            let _ = self.routing.set_lan_eth_enabled(true).await;
            let _ = self.dns_coord.set_lan_eth_enabled(true).await;
        }
        if self.config.read().await.vpn_kill_switch {
            let _ = self.routing.set_kill_switch(true).await;
        }
        let tuner = self.tuner.clone();
        let qos = self.qos.clone();
        let ttl = self.ttl.clone();
        tokio::spawn(async move {
            let _ = tuner.apply_boot_tuning().await;
            qos.apply_if_enabled().await;
            ttl.apply_if_enabled().await;
        });
        {
            let mut slot = self
                .reconciler_handle
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if slot.as_ref().is_none_or(JoinHandle::is_finished) {
                *slot = Some(self.routing.spawn_reconciler());
            }
        }
        self.tailscale.spawn_watchdog();
        self.tailscale.start_if_enabled().await;
        self.doh.start_if_enabled().await;
        self.user_firewall.apply_persisted().await;
        self.softap.spawn_boot_ensure();
        self.clients.start_background_tasks().await;
        self.wan.spawn_actor();
    }

    pub fn runner(&self) -> &BinRunner {
        &self.runner
    }

    pub fn abort_reconciler(&self) {
        if let Some(handle) = self
            .reconciler_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            handle.abort();
        }
    }

    pub async fn diagnostics_net_state(&self) -> (Vec<String>, Vec<String>) {
        let (ipt_filter, ipt_nat, ip6_filter, rules4, rules6) = tokio::join!(
            self.runner.run_ok("iptables", ["-w", "5", "-S"]),
            self.runner
                .run_ok("iptables", ["-w", "5", "-t", "nat", "-S"]),
            self.runner.run_ok("ip6tables", ["-w", "5", "-S"]),
            self.runner.run_ok("ip", ["-4", "rule", "show"]),
            self.runner.run_ok("ip", ["-6", "rule", "show"]),
        );
        let collect = |items: &[(&str, crate::error::AppResult<String>)]| -> Vec<String> {
            items
                .iter()
                .filter_map(|(tag, res)| res.as_ref().ok().map(|out| (*tag, out)))
                .flat_map(|(tag, out)| {
                    out.lines()
                        .filter(|l| !l.trim().is_empty())
                        .map(move |line| LogRedactor::redact(&format!("{tag}: {line}")))
                })
                .collect()
        };
        (
            collect(&[
                ("iptables", ipt_filter),
                ("iptables", ipt_nat),
                ("ip6tables", ip6_filter),
            ]),
            collect(&[("-4", rules4), ("-6", rules6)]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::write_sh_stubs;
    use crate::types::{DohProvider, DohUpdateRequest};
    use clap::Parser;
    use std::path::Path;
    use std::time::Duration;
    use tempfile::TempDir;

    fn test_args(dir: &Path) -> CliArgs {
        CliArgs::parse_from([
            "linklan-agent",
            "--data-dir",
            dir.to_str().unwrap(),
            "--bin-dir",
            dir.join("bin").to_str().unwrap(),
            "--sysfs-root",
            dir.join("sys").to_str().unwrap(),
            "--dnsmasq-leases",
            dir.join("dnsmasq.leases").to_str().unwrap(),
            "--softap-xml",
            dir.join("softap.xml").to_str().unwrap(),
            "--hostapd-ctrl-dir",
            dir.join("ctrl").to_str().unwrap(),
            "--doh-listen",
            "127.0.0.1:0",
        ])
    }

    #[tokio::test]
    async fn traffic_reads_sysfs_counters_and_updates_quotas() {
        let dir = TempDir::new().unwrap();
        let args = test_args(dir.path());
        let stats = args.sysfs_root.join("class/net/ccmni1/statistics");
        std::fs::create_dir_all(&stats).unwrap();
        std::fs::write(stats.join("rx_bytes"), "1000000\n").unwrap();
        std::fs::write(stats.join("tx_bytes"), "250000\n").unwrap();
        std::fs::write(stats.join("rx_packets"), "100\n").unwrap();
        std::fs::write(stats.join("tx_packets"), "50\n").unwrap();

        let net = NetManager::new(
            &args,
            Arc::new(RwLock::new(AgentConfig::default())),
            BinRunner::new(&args.bin_dir),
            LogRing::new(),
        );
        let t1 = net.traffic.get_summary().await.unwrap();
        assert_eq!(t1.interfaces.len(), 1);
        assert_eq!(t1.cellular_quota.daily_used_bytes, 1_250_000);

        std::fs::write(stats.join("rx_bytes"), "1500000\n").unwrap();
        let t2 = net.traffic.get_summary().await.unwrap();
        assert_eq!(t2.cellular_quota.daily_used_bytes, 1_750_000);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn clients_match_leases_strictly_by_mac_and_never_block_wrong_ip() {
        let dir = tempfile::tempdir().unwrap();
        let args = test_args(dir.path());
        let ipt_log = dir.path().join("iptables.log");
        let ipt = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
            ipt_log.display()
        );
        write_sh_stubs(
            &args.bin_dir,
            &[
                ("ip", "#!/bin/sh\nexit 0\n"),
                ("hostapd_cli", "#!/bin/sh\nif [ \"$3\" = \"status\" ]; then echo 'channel=149\nfreq=5745'; else printf '02:aa:bb:cc:dd:02\\nsignal=-50\\nrx_bytes=10\\ntx_bytes=20\\n'; fi\n"),
                ("iptables", &ipt),
            ],
        );
        std::fs::write(
            &args.dnsmasq_leases,
            "1700000000 02:aa:bb:cc:dd:99 192.168.43.99 InnocentPhone *\n",
        )
        .unwrap();

        let net = NetManager::new(
            &args,
            Arc::new(RwLock::new(AgentConfig::default())),
            BinRunner::new(&args.bin_dir),
            LogRing::new(),
        );
        let res = net.clients.list_clients().await.unwrap();
        assert_eq!(res.clients.len(), 1);
        assert_eq!(res.clients[0].ip, "0.0.0.0");
        assert!(
            net.clients
                .block_client(&res.clients[0].id, true)
                .await
                .unwrap()
                .blocked
        );
        let ipt_calls = std::fs::read_to_string(&ipt_log).unwrap_or_default();
        assert!(!ipt_calls.contains("192.168.43.99"));
        assert!(!ipt_calls.contains("0.0.0.0"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn clients_use_iptables_acct_filter_sentinel_rssi_refresh_dhcp_and_override() {
        let dir = tempfile::tempdir().unwrap();
        let args = test_args(dir.path());
        let counter_file = dir.path().join("acct.txt");
        std::fs::write(&counter_file, "1000000 250000").unwrap();
        let ipt = format!(
            "#!/bin/sh\nif [ \"$3\" = \"-L\" ]; then\n  read rx tx < \"{}\"\n  printf 'Chain LINKLAN_CLIENT_ACCT (1 references)\\n pkts bytes target prot opt in out source destination\\n 10 %s all -- * ap0 0.0.0.0/0 192.168.43.24\\n 5 %s all -- ap0 * 192.168.43.24 0.0.0.0/0\\n' \"$rx\" \"$tx\"\nfi\nexit 0\n",
            counter_file.display()
        );
        let dumpsys = "#!/bin/sh\necho '2026-12-19T00:00:00 - [ap0.DHCP.Repository] DHCPREQUEST hwAddr: b6:00:00:00:00:24, netAddr: 192.168.43.24/24, expTime: 100,hostname: iPhone'\n";
        write_sh_stubs(
            &args.bin_dir,
            &[
                (
                    "ip",
                    "#!/bin/sh\necho '192.168.43.24 dev ap0 lladdr b6:00:00:00:00:24 REACHABLE'\n",
                ),
                (
                    "hostapd_cli",
                    "#!/bin/sh\nif [ \"$3\" = \"status\" ]; then echo 'channel=149\nfreq=5745'; else printf 'b6:00:00:00:00:24\\nsignal=-110\\nrx_bytes=0\\ntx_bytes=0\\ntx_rate_info=5160\\n'; fi\n",
                ),
                ("iptables", &ipt),
                ("dumpsys", dumpsys),
            ],
        );

        let net = NetManager::new(
            &args,
            Arc::new(RwLock::new(AgentConfig::default())),
            BinRunner::new(&args.bin_dir),
            LogRing::new(),
        );
        let r1 = net.clients.list_clients().await.unwrap();
        assert_eq!(r1.clients.len(), 1);
        assert_eq!(r1.clients[0].name, "iPhone");
        assert_eq!(r1.clients[0].rx_bytes, 1_000_000);
        assert_eq!(r1.clients[0].tx_bytes, 250_000);
        assert_eq!(r1.clients[0].signal_dbm, None);
        assert_eq!(r1.clients[0].rx_mbps, Some(0.0));
        assert_eq!(r1.clients[0].mac_randomized, Some(true));

        std::fs::write(&counter_file, "2000000 500000").unwrap();
        tokio::time::sleep(Duration::from_millis(80)).await;
        net.clients.invalidate_cache();
        let r2 = net.clients.list_clients().await.unwrap();
        assert_eq!(r2.clients[0].rx_bytes, 2_000_000);
        assert_eq!(r2.clients[0].tx_bytes, 500_000);
        assert!(r2.clients[0].rx_mbps.unwrap() > 0.0);
        assert!(r2.clients[0].tx_mbps.unwrap() > 0.0);

        let id = r2.clients[0].id.clone();
        let updated = net
            .clients
            .update_client(
                &id,
                crate::types::UpdateClientRequest {
                    name: Some("Travel Phone".into()),
                    category: Some(crate::types::ClientCategory::Phone),
                    icon: Some("iphone".into()),
                    reset: false,
                    rate_limit_mbps: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.name, "Travel Phone");
        assert_eq!(updated.icon.as_deref(), Some("iphone"));
        assert_eq!(updated.custom_name, Some(true));

        let reset = net
            .clients
            .update_client(
                &id,
                crate::types::UpdateClientRequest {
                    reset: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(reset.name, "iPhone");
        assert_eq!(reset.custom_name, Some(false));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn clients_fallback_to_sta_statistics_rssi_when_hostapd_returns_sentinel() {
        let dir = tempfile::tempdir().unwrap();
        let args = test_args(dir.path());
        write_sh_stubs(
            &args.bin_dir,
            &[
                (
                    "ip",
                    "#!/bin/sh\nprintf '192.168.43.10 dev ap0 lladdr 02:00:00:00:00:10 REACHABLE\\n192.168.43.11 dev ap0 lladdr 02:00:00:00:00:11 REACHABLE\\n192.168.42.20 dev rndis0 lladdr 02:00:00:00:00:20 REACHABLE\\n'\n",
                ),
                (
                    "hostapd_cli",
                    "#!/bin/sh\nif [ \"$3\" = \"status\" ]; then echo 'channel=149\nfreq=5745'; else printf '02:00:00:00:00:10\\nsignal=-110\\n02:00:00:00:00:11\\nsignal=-110\\n'; fi\n",
                ),
                ("iptables", "#!/bin/sh\nexit 0\n"),
            ],
        );

        let clients = ClientsManager::new(
            BinRunner::new(&args.bin_dir),
            args.data_dir.clone(),
            args.sysfs_root.clone(),
            args.hostapd_ctrl_dir.clone(),
            args.dnsmasq_leases.clone(),
            args.wlan_driver_proc.clone(),
            LogRing::new(),
            false,
        )
        .with_wlan_driver_mock(Arc::new(|cmd| {
            assert!(
                !cmd.starts_with("GET_WTBL") && !cmd.starts_with("GET_STA_IDX"),
                "unsafe WTBL driver command issued: {cmd}"
            );
            match cmd {
                "GET_STA_STATISTICS 02:00:00:00:00:10 KEEPCOUNTER" => Some(
                    "STa Stat:\nTx total cnt = 100\nRSSI\t = -53\nLinkSpeed = 458\n".to_string(),
                ),
                "GET_STA_STATISTICS 02:00:00:00:00:11 KEEPCOUNTER" => Some(
                    "STa Stat:\nTx total cnt = 200\nRSSI\t = -50\nLinkSpeed = 573\n".to_string(),
                ),
                _ => None,
            }
        }));

        let res = clients.list_clients().await.unwrap();
        assert_eq!(res.clients.len(), 3);
        let by_ip: std::collections::HashMap<&str, Option<f64>> = res
            .clients
            .iter()
            .map(|c| (c.ip.as_str(), c.signal_dbm))
            .collect();
        assert_eq!(by_ip.get("192.168.43.10").copied(), Some(Some(-53.0)));
        assert_eq!(by_ip.get("192.168.43.11").copied(), Some(Some(-50.0)));
        assert_eq!(by_ip.get("192.168.42.20").copied(), Some(None));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn doh_scopes_input_rules_syncs_on_startup_rolls_back_on_error_and_cleans_doh_port() {
        let dir = TempDir::new().unwrap();
        let args = test_args(dir.path());
        let ipt_log = dir.path().join("ipt.log");
        let fail_flag = dir.path().join("fail_ipt");
        let ipt = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nfor a in \"$@\"; do if [ \"$a\" = \"-C\" ] || [ \"$a\" = \"-D\" ]; then exit 1; fi; done\nif [ -f \"{}\" ]; then for a in \"$@\"; do if [ \"$a\" = \"-A\" ] || [ \"$a\" = \"-I\" ]; then exit 1; fi; done; fi\nexit 0\n",
            ipt_log.display(),
            fail_flag.display()
        );
        write_sh_stubs(&args.bin_dir, &[("iptables", &ipt), ("ip6tables", &ipt)]);

        std::fs::write(&fail_flag, "1").unwrap();
        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let net = NetManager::new(
            &args,
            Arc::clone(&cfg),
            BinRunner::new(&args.bin_dir),
            LogRing::new(),
        );
        let req = |enabled| DohUpdateRequest {
            enabled,
            provider: DohProvider::Cloudflare,
            custom_url: None,
            nextdns_profile_id: None,
        };
        assert!(net.doh.update(req(true)).await.is_err());
        assert!(!cfg.read().await.doh_enabled);
        assert!(!dir.path().join("state/doh_port").exists());

        std::fs::remove_file(&fail_flag).unwrap();
        assert!(net.doh.update(req(true)).await.unwrap().enabled);
        assert!(dir.path().join("state/doh_port").is_file());
        let calls = std::fs::read_to_string(&ipt_log).unwrap();
        assert!(calls.contains("INPUT -i ap0 -p udp"));
        assert!(calls.contains("INPUT -i rndis0 -p tcp"));
        assert!(calls.contains("INPUT -i lo -p udp"));
        assert!(!calls.contains("-I INPUT -p udp --dport"));
        assert!(!calls.contains("-A INPUT -p udp --dport"));

        assert!(!net.doh.update(req(false)).await.unwrap().enabled);
        assert!(!dir.path().join("state/doh_port").exists());

        std::fs::write(&ipt_log, "").unwrap();
        let boot_cfg = AgentConfig {
            doh_enabled: true,
            ..Default::default()
        };
        let boot_net = NetManager::new(
            &args,
            Arc::new(RwLock::new(boot_cfg)),
            BinRunner::new(&args.bin_dir),
            LogRing::new(),
        );
        boot_net.doh.start_if_enabled().await;
        let boot_calls = std::fs::read_to_string(&ipt_log).unwrap();
        assert!(boot_calls.contains("PREROUTING -i ap0 -p udp"));
        assert!(boot_calls.contains("INPUT -i ap0 -p udp"));
        let _ = boot_net.doh.update(req(false)).await;
    }
}
