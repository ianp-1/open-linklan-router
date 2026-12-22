use std::collections::BTreeSet;

use crate::error::AppResult;
use crate::net::firewall::ensure_rule;

use super::routing::{
    BypassOwnerInfo, RoutingCoordinator, CHAIN_FWD, CHAIN_KILLSWITCH, CHAIN_NAT, CHAIN_V6_LEAK,
    WAN_CANDIDATES,
};
use super::{
    active_lan_ifaces, cleanup_fwmark_bypass, collect_tables, ensure_chain_jump,
    flush_chain_if_exists, ip_fam, normalize_ws, pair_rule, reconcile_fwmark_bypass, resolve_wan,
};

impl RoutingCoordinator {
    pub(super) async fn apply_locked(&self) -> AppResult<()> {
        let (eth, lan, v6_on, offload_bypass, ks_block, owners, clients) = {
            let st = self.state.lock().await;
            (
                st.lan_eth_enabled,
                active_lan_ifaces(st.lan_eth_enabled),
                !st.v6_leak_owners.is_empty(),
                !st.offload_owners.is_empty(),
                st.kill_switch_enabled && st.active_vpns.is_empty(),
                st.bypass_owners.values().cloned().collect::<Vec<_>>(),
                st.client_routes.values().cloned().collect::<Vec<_>>(),
            )
        };
        if offload_bypass {
            let _ = crate::net::tuner::teardown_bpf_offload_filters(&self.runner).await;
        }
        for fam in ["-4", "-6"] {
            if let Some(tbl) = resolve_wan(&self.runner, fam, eth).await {
                for o in &owners {
                    let pref = o.pref.to_string();
                    reconcile_fwmark_bypass(&self.runner, fam, &pref, &o.fwmark, &tbl).await?;
                }
            }
        }
        self.sync_tunnel_chains(&lan, &owners).await?;
        self.sync_v6_leak(&lan, v6_on).await?;
        self.sync_kill_switch(&lan, ks_block).await?;
        for c in &clients {
            self.ensure_client_rule(ip_fam(&c.ip), c.pref, &c.ip, &c.table)
                .await?;
        }
        Ok(())
    }

    async fn rule_show(&self, fam: &str) -> String {
        self.runner
            .run_ok("ip", [fam, "rule", "show"])
            .await
            .unwrap_or_default()
    }

    pub(super) async fn cleanup_pref_rules(&self, pref: u16, fw: &str) {
        let p = pref.to_string();
        for fam in ["-4", "-6"] {
            cleanup_fwmark_bypass(&self.runner, fam, &[&p], fw, WAN_CANDIDATES).await;
        }
    }

    pub(super) async fn sync_tunnel_chains(
        &self,
        lan: &[String],
        owners: &[BypassOwnerInfo],
    ) -> AppResult<()> {
        let r = &self.runner;
        let tuns: Vec<&str> = owners
            .iter()
            .filter_map(|o| o.tunnel_iface.as_deref())
            .collect();
        if !tuns.is_empty() {
            ensure_chain_jump(r, "iptables", None, "tetherctrl_FORWARD", CHAIN_FWD).await?;
            ensure_chain_jump(r, "iptables", Some("nat"), "POSTROUTING", CHAIN_NAT).await?;
        }
        flush_chain_if_exists(r, "iptables", None, CHAIN_FWD).await;
        flush_chain_if_exists(r, "iptables", Some("nat"), CHAIN_NAT).await;
        for tun in tuns {
            for l in lan.iter().filter(|l| l.as_str() != tun) {
                pair_rule(r, "iptables", CHAIN_FWD, l, tun, "ACCEPT", true).await?;
            }
            ensure_rule(
                r,
                "iptables",
                Some("nat"),
                &[CHAIN_NAT, "-o", tun, "-j", "MASQUERADE"],
                false,
            )
            .await?;
        }
        Ok(())
    }

    pub(super) async fn sync_v6_leak(&self, lan: &[String], active: bool) -> AppResult<()> {
        let r = &self.runner;
        if !active {
            flush_chain_if_exists(r, "ip6tables", None, CHAIN_V6_LEAK).await;
            return Ok(());
        }
        ensure_chain_jump(r, "ip6tables", None, "FORWARD", CHAIN_V6_LEAK).await?;
        if !lan.iter().any(|l| l == "eth0") {
            for w in WAN_CANDIDATES.iter().filter(|w| **w != "eth0") {
                pair_rule(r, "ip6tables", CHAIN_V6_LEAK, "eth0", w, "DROP", false).await?;
            }
        }
        for l in lan {
            for w in WAN_CANDIDATES.iter().filter(|w| **w != l.as_str()) {
                pair_rule(r, "ip6tables", CHAIN_V6_LEAK, l, w, "DROP", true).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn sync_kill_switch(
        &self,
        lan: &[String],
        block_direct: bool,
    ) -> AppResult<()> {
        let r = &self.runner;
        if !block_direct {
            flush_chain_if_exists(r, "iptables", None, CHAIN_KILLSWITCH).await;
            flush_chain_if_exists(r, "ip6tables", None, CHAIN_KILLSWITCH).await;
            return Ok(());
        }
        ensure_chain_jump(r, "iptables", None, "FORWARD", CHAIN_KILLSWITCH).await?;
        let _ =
            ensure_chain_jump(r, "iptables", None, "tetherctrl_FORWARD", CHAIN_KILLSWITCH).await;
        ensure_chain_jump(r, "ip6tables", None, "FORWARD", CHAIN_KILLSWITCH).await?;
        for tool in ["iptables", "ip6tables"] {
            for l in lan {
                for w in WAN_CANDIDATES.iter().filter(|w| **w != l.as_str()) {
                    ensure_rule(
                        r,
                        tool,
                        None,
                        &[CHAIN_KILLSWITCH, "-i", l, "-o", w, "-j", "DROP"],
                        false,
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    pub(super) async fn ensure_client_rule(
        &self,
        fam: &str,
        pref: u16,
        ip: &str,
        tbl: &str,
    ) -> AppResult<()> {
        let (p, exp) = (pref.to_string(), format!("{pref}: from {ip} lookup {tbl}"));
        if self
            .rule_show(fam)
            .await
            .lines()
            .any(|l| normalize_ws(l) == exp)
        {
            return Ok(());
        }
        self.runner
            .run_ok(
                "ip",
                [fam, "rule", "add", "pref", &p, "from", ip, "lookup", tbl],
            )
            .await
            .map(|_| ())
    }

    pub(super) async fn del_client_rule(&self, fam: &str, pref: u16, ip: &str, tbl: &str) {
        let (p, mut tbls) = (pref.to_string(), BTreeSet::from([tbl.to_string()]));
        collect_tables(
            &self.rule_show(fam).await,
            &format!("{pref}: from {ip} lookup "),
            &mut tbls,
        );
        for t in tbls {
            let _ = self
                .runner
                .run(
                    "ip",
                    [fam, "rule", "del", "pref", &p, "from", ip, "lookup", &t],
                )
                .await;
        }
    }
}
