use crate::error::AppResult;
use crate::net_plane::{TAILSCALE_FWMARK as FWMARK_BYPASS, WAN_CANDIDATES};
use crate::shim_exec::BinRunner;

use super::firewall::{ensure_rule_cached, remove_rule_cached, sync_rule_cached, ChainSnapshot};
use super::util::{cleanup_fwmark_bypass, reconcile_fwmark_bypass, resolve_wan_table};

// Must sit strictly below tailscaled's own 5250 unreachable rule (linklan_net::vpn_config::TAILSCALE_PREF).
const RULE_PREF: &str = "5240";
const LEGACY_RULE_PREF: &str = "5500";
const BASE_LAN_IFACES: &[&str] = &["ap0", "rndis0"];
const FALLBACK_TEARDOWN_TABLES: &[&str] = &["ccmni1", "ccmni0", "wlan0", "eth0"];

pub(crate) async fn read_offload_disabled(runner: &BinRunner) -> bool {
    if !super::tuner::active_bpf_offload_ifaces(runner)
        .await
        .is_empty()
    {
        return false;
    }
    if runner
        .run_ok("settings", ["get", "global", "tether_offload_disabled"])
        .await
        .is_ok_and(|s| s.trim() == "1")
    {
        return true;
    }
    runner
        .run_ok("dumpsys", ["tethering"])
        .await
        .is_ok_and(|d| d.contains("enableBpfOffload: false"))
}

#[cfg(test)]
pub(crate) async fn apply_rules_locked(
    runner: &BinRunner,
    ipv6_leak_protection: bool,
) -> AppResult<()> {
    apply_rules_with_eth_lan_locked(runner, ipv6_leak_protection, false).await
}

async fn sync_pair_cached(
    runner: &BinRunner,
    (tool, chain, target): (&str, &str, &str),
    snap: Option<&ChainSnapshot>,
    (a, b): (&str, &str),
    insert: bool,
    add: bool,
) -> AppResult<()> {
    for (i, o) in [(a, b), (b, a)] {
        sync_rule_cached(
            runner,
            tool,
            None,
            snap,
            &[chain, "-i", i, "-o", o, "-j", target],
            insert,
            add,
        )
        .await?;
    }
    Ok(())
}

pub(crate) async fn apply_rules_with_eth_lan_locked(
    runner: &BinRunner,
    ipv6_leak_protection: bool,
    eth_lan_tether: bool,
) -> AppResult<()> {
    for family in ["-4", "-6"] {
        if let Some(table) = resolve_wan_table(runner, family, false).await {
            reconcile_fwmark_bypass(runner, family, RULE_PREF, FWMARK_BYPASS, &table).await?;
        }
    }
    let (v4_fwd, v4_nat, v6_fwd) = tokio::join!(
        ChainSnapshot::fetch(runner, "iptables", None, "tetherctrl_FORWARD"),
        ChainSnapshot::fetch(runner, "iptables", Some("nat"), "POSTROUTING"),
        ChainSnapshot::fetch(runner, "ip6tables", None, "FORWARD"),
    );
    let fwd_spec = ("iptables", "tetherctrl_FORWARD", "ACCEPT");
    let v6_spec = ("ip6tables", "FORWARD", "DROP");
    for &lan in BASE_LAN_IFACES {
        sync_pair_cached(
            runner,
            fwd_spec,
            v4_fwd.as_ref(),
            (lan, "tailscale0"),
            false,
            true,
        )
        .await?;
    }
    sync_pair_cached(
        runner,
        fwd_spec,
        v4_fwd.as_ref(),
        ("eth0", "tailscale0"),
        false,
        eth_lan_tether,
    )
    .await?;
    ensure_rule_cached(
        runner,
        "iptables",
        Some("nat"),
        v4_nat.as_ref(),
        &["POSTROUTING", "-o", "tailscale0", "-j", "MASQUERADE"],
        false,
    )
    .await?;
    for &lan in BASE_LAN_IFACES {
        for &wan in WAN_CANDIDATES {
            sync_pair_cached(
                runner,
                v6_spec,
                v6_fwd.as_ref(),
                (lan, wan),
                true,
                ipv6_leak_protection,
            )
            .await?;
        }
    }
    // Only active when eth0 is in LAN tether mode; never drops eth0 <-> eth0.
    for &wan in WAN_CANDIDATES.iter().filter(|w| **w != "eth0") {
        sync_pair_cached(
            runner,
            v6_spec,
            v6_fwd.as_ref(),
            ("eth0", wan),
            true,
            ipv6_leak_protection && eth_lan_tether,
        )
        .await?;
    }
    Ok(())
}

pub(crate) async fn teardown_rules_locked(runner: &BinRunner) {
    for family in ["-4", "-6"] {
        cleanup_fwmark_bypass(
            runner,
            family,
            &[RULE_PREF, LEGACY_RULE_PREF],
            FWMARK_BYPASS,
            FALLBACK_TEARDOWN_TABLES,
        )
        .await;
    }
    let (v4_fwd, v4_nat, v6_fwd) = tokio::join!(
        ChainSnapshot::fetch(runner, "iptables", None, "tetherctrl_FORWARD"),
        ChainSnapshot::fetch(runner, "iptables", Some("nat"), "POSTROUTING"),
        ChainSnapshot::fetch(runner, "ip6tables", None, "FORWARD"),
    );
    let fwd_spec = ("iptables", "tetherctrl_FORWARD", "ACCEPT");
    let v6_spec = ("ip6tables", "FORWARD", "DROP");
    for &lan in BASE_LAN_IFACES.iter().chain(["eth0"].iter()) {
        let _ = sync_pair_cached(
            runner,
            fwd_spec,
            v4_fwd.as_ref(),
            (lan, "tailscale0"),
            false,
            false,
        )
        .await;
    }
    remove_rule_cached(
        runner,
        "iptables",
        Some("nat"),
        v4_nat.as_ref(),
        &["POSTROUTING", "-o", "tailscale0", "-j", "MASQUERADE"],
    )
    .await;
    for &lan in BASE_LAN_IFACES.iter().chain(["eth0"].iter()) {
        for &wan in WAN_CANDIDATES.iter().filter(|w| **w != lan) {
            let _ =
                sync_pair_cached(runner, v6_spec, v6_fwd.as_ref(), (lan, wan), true, false).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[cfg(unix)]
    #[tokio::test]
    async fn applies_and_tears_down_eth_lan_and_dynamic_wan_rules() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let (ip_log, ipt_log, ip6_log) = (
            dir.path().join("ip.log"),
            dir.path().join("ipt.log"),
            dir.path().join("ip6.log"),
        );
        let ip_script = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nif [ \"$2\" = \"rule\" ] && [ \"$3\" = \"show\" ]; then\n  if [ \"$1\" = \"-4\" ]; then\n    printf '5240:\\tfrom all fwmark 0x80000/0xff0000 lookup customwan0\\n5500:\\tfrom all fwmark 0x80000/0xff0000 lookup wlan0\\n'\n  else\n    printf '5240:\\tfrom all fwmark 0x80000/0xff0000 lookup eth0\\n'\n  fi\nfi\nif [ \"$2\" = \"route\" ] && [ \"$3\" = \"show\" ] && [ \"$5\" = \"wlan0\" ]; then\n  echo 'default via 192.168.1.1 dev wlan0'\nfi\nexit 0\n",
            ip_log.display()
        );
        let xt_stub = |p: &Path| {
            format!(
                "#!/bin/sh\necho \"$@\" >> \"{}\"\nfor a in \"$@\"; do [ \"$a\" = \"-C\" ] && exit 1; done\nexit 0\n",
                p.display()
            )
        };
        crate::test_support::write_sh_stubs(
            &bin,
            &[
                ("ip", &ip_script),
                ("iptables", &xt_stub(&ipt_log)),
                ("ip6tables", &xt_stub(&ip6_log)),
            ],
        );
        let runner = BinRunner::new(&bin);

        assert_eq!(
            resolve_wan_table(&runner, "-4", false).await.as_deref(),
            Some("wlan0")
        );

        apply_rules_with_eth_lan_locked(&runner, true, true)
            .await
            .unwrap();
        let ipt_calls = std::fs::read_to_string(&ipt_log).unwrap();
        assert!(ipt_calls.contains("-A tetherctrl_FORWARD -i eth0 -o tailscale0 -j ACCEPT"));
        assert!(ipt_calls.contains("-A tetherctrl_FORWARD -i tailscale0 -o eth0 -j ACCEPT"));
        let ip6_calls = std::fs::read_to_string(&ip6_log).unwrap();
        assert!(ip6_calls.contains("-I FORWARD -i ap0 -o wlan0 -j DROP"));
        assert!(ip6_calls.contains("-I FORWARD -i ap0 -o eth0 -j DROP"));
        assert!(ip6_calls.contains("-I FORWARD -i eth0 -o wlan0 -j DROP"));
        assert!(!ip6_calls.contains("-i eth0 -o eth0"));

        for p in [&ip_log, &ipt_log, &ip6_log] {
            std::fs::write(p, "").unwrap();
        }
        teardown_rules_locked(&runner).await;
        let ip_calls = std::fs::read_to_string(&ip_log).unwrap();
        for expected in [
            "-4 rule del pref 5240 fwmark 0x80000/0xff0000 lookup customwan0",
            "-4 rule del pref 5500 fwmark 0x80000/0xff0000 lookup wlan0",
            "-4 rule del pref 5240 fwmark 0x80000/0xff0000 lookup eth0",
            "-6 rule del pref 5240 fwmark 0x80000/0xff0000 lookup eth0",
        ] {
            assert!(
                ip_calls.contains(expected),
                "missing {expected} in {ip_calls}"
            );
        }
        assert!(std::fs::read_to_string(&ipt_log)
            .unwrap()
            .contains("-D tetherctrl_FORWARD -i eth0 -o tailscale0 -j ACCEPT"));
        let ip6_td = std::fs::read_to_string(&ip6_log).unwrap();
        assert!(ip6_td.contains("-D FORWARD -i eth0 -o wlan0 -j DROP"));
        assert!(ip6_td.contains("-D FORWARD -i ap0 -o eth0 -j DROP"));
    }

    #[test]
    fn rule_pref_matches_shared_vpn_config() {
        assert_eq!(
            RULE_PREF.parse::<u16>().unwrap(),
            linklan_net::vpn_config::TAILSCALE_PREF
        );
    }
}
