use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};

use super::*;
use crate::shim_exec::BinRunner;

fn wg_cfg() -> WireGuardConfig {
    WireGuardConfig {
        interface_name: "wg0".into(),
        private_key: STANDARD.encode([0x11u8; 32]),
        addresses: vec!["10.77.0.2/32".into(), "fd77::2/128".into()],
        dns: vec!["1.1.1.1".into()],
        mtu: 1420,
        peer_public_key: STANDARD.encode([0x22u8; 32]),
        preshared_key: Some(STANDARD.encode([0x33u8; 32])),
        endpoint: "vpn.example.test:51820".into(),
        allowed_ips: vec!["0.0.0.0/0".into(), "::/0".into()],
        persistent_keepalive: Some(25),
    }
}

#[cfg(unix)]
fn stub_tools(dir: &Path, r4: &str, r6: &str) -> (PathBuf, PathBuf) {
    let (bin, log, sf) = (
        dir.join("bin"),
        dir.join("calls.log"),
        dir.join("settings.txt"),
    );
    fs::write(&sf, "0").unwrap();
    let l = log.display();
    let ip = format!(
        "#!/bin/sh\necho \"ip $*\" >> \"{l}\"\n[ \"$2\" = rule ] && [ \"$3\" = show ] && {{ [ \"$1\" = -4 ] && printf '{r4}' || printf '{r6}'; }}\n[ \"$2\" = route ] && [ \"$3\" = show ] && case \"$5\" in wlan0|eth0) echo \"default via 192.0.2.1 dev $5\";; esac\nexit 0\n"
    );
    let xt = |n: &str| {
        let cf = dir.join(format!("chains_{n}"));
        format!(
            "#!/bin/sh\necho \"{n} $*\" >> \"{l}\"\nprev=\"\"; key=\"{cf}\"; op=\"\"; ch=\"\"\nfor a in \"$@\"; do\n  [ \"$prev\" = -t ] && key=\"${{key}}_$a\"\n  [ \"$prev\" = -S ] && {{ op=S; ch=\"$a\"; }}\n  [ \"$prev\" = -N ] && {{ op=N; ch=\"$a\"; }}\n  [ \"$a\" = -C ] && exit 1\n  [ \"$a\" = -D ] && exit 1\n  prev=\"$a\"\ndone\n[ \"$op\" = S ] && {{ grep -qx \"$ch\" \"$key\" 2>/dev/null; exit $?; }}\n[ \"$op\" = N ] && {{ echo \"$ch\" >> \"$key\"; exit 0; }}\nexit 0\n",
            cf = cf.display()
        )
    };
    let st = format!(
        "#!/bin/sh\necho \"settings $*\" >> \"{l}\"\ncase \"$1\" in get) cat \"{s}\"; echo;; put) printf '%s' \"$4\" > \"{s}\";; delete) printf null > \"{s}\";; esac\nexit 0\n",
        s = sf.display()
    );
    crate::test_support::write_sh_stubs(
        &bin,
        &[
            ("ip", &ip),
            ("iptables", &xt("iptables")),
            ("ip6tables", &xt("ip6tables")),
            ("settings", &st),
            ("dumpsys", "#!/bin/sh\nexit 0\n"),
        ],
    );
    (bin, log)
}

fn no_ip6_nat(s: &str) {
    for l in s.lines().filter(|l| l.starts_with("ip6tables ")) {
        assert!(!l.contains("-t nat"), "forbidden ip6tables -t nat: {l}");
    }
}

fn has_all(h: &str, ns: &[&str]) {
    for n in ns {
        assert!(h.contains(n), "missing `{n}` in:\n{h}");
    }
}

fn rd(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_default()
}

#[cfg(unix)]
async fn wait_for_log(log: &Path, needle: &str, secs: u64, msg: &str) {
    let ok = tokio::time::timeout(Duration::from_secs(secs), async {
        while !rd(log).contains(needle) {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await;
    assert!(ok.is_ok(), "{msg}");
}

#[cfg(unix)]
#[tokio::test]
async fn refcounted_offload_and_v6_leak_guard_release_only_on_last_owner() {
    let dir = tempfile::tempdir().unwrap();
    let (bin, log) = stub_tools(dir.path(), "", "");
    let rc = RoutingCoordinator::new(BinRunner::new(&bin), dir.path().into());
    let base = dir.path().join("state/tether_offload_base");
    let sf = dir.path().join("settings.txt");
    for o in ["tailscale", "wireguard"] {
        rc.acquire_offload_bypass(o).await.unwrap();
        rc.set_v6_leak_guard(o, true).await.unwrap();
    }
    assert_eq!(rd(&base), "0");
    rc.release_offload_bypass("wireguard").await.unwrap();
    rc.set_v6_leak_guard("wireguard", false).await.unwrap();
    let mid = rd(&log);
    assert!(base.exists() && rd(&sf) == "1" && !mid.contains("-F LINKLAN_V6_LEAK"));
    has_all(&mid, &["ip6tables -w 5 -N LINKLAN_V6_LEAK"]);
    no_ip6_nat(&mid);
    rc.release_offload_bypass("tailscale").await.unwrap();
    rc.set_v6_leak_guard("tailscale", false).await.unwrap();
    assert!(!base.exists() && rd(&sf) == "0");
    has_all(&rd(&log), &["ip6tables -w 5 -F LINKLAN_V6_LEAK"]);
    fs::write(&sf, "null").unwrap();
    rc.acquire_offload_bypass("wg0").await.unwrap();
    rc.release_offload_bypass("wg0").await.unwrap();
    has_all(
        &rd(&log),
        &["settings delete global tether_offload_disabled"],
    );
    // teardown_all must also clear offload_owners and restore tether_offload_base.
    fs::write(&sf, "0").unwrap();
    rc.acquire_offload_bypass("tailscale").await.unwrap();
    assert_eq!(rc.offload_owners().await, vec!["tailscale".to_string()]);
    rc.teardown_all().await.unwrap();
    assert!(rc.offload_owners().await.is_empty());
    assert!(!base.exists() && rd(&sf) == "0");
    no_ip6_nat(&rd(&log));
}

#[cfg(unix)]
#[tokio::test]
async fn dynamic_lan_eth_wan_resolution_and_full_teardown_cleans_all_tables() {
    let dir = tempfile::tempdir().unwrap();
    let r4 = "22000:\tfrom all lookup legacy_network\n22000:\tfrom all lookup 52\n22000:\tfrom all lookup eth0\n5240:\tfrom all fwmark 0x80000/0xff0000 lookup rmnet_data2\n";
    let (bin, log) = stub_tools(
        dir.path(),
        r4,
        "22000:\tfrom all lookup tailscale0\n22000:\tfrom all lookup wlan0\n",
    );
    let rc = RoutingCoordinator::new(BinRunner::new(&bin), dir.path().into());
    rc.register_bypass_owner("tailscale", TAILSCALE_PREF, TAILSCALE_FWMARK)
        .await
        .unwrap();
    rc.register_bypass_owner("wireguard", WG_BYPASS_PREF, WG_BYPASS_FWMARK)
        .await
        .unwrap();
    rc.set_owner_tunnel_iface("wireguard", Some("wg0"))
        .await
        .unwrap();
    rc.apply_rules().await.unwrap();
    let s1 = rc.inspect_net_plane().await;
    assert_eq!(
        (s1.ipv4_wan_table.as_deref(), s1.ipv6_wan_table.as_deref()),
        (Some("eth0"), Some("wlan0"))
    );
    rc.set_v6_leak_guard("wireguard", true).await.unwrap();
    rc.set_lan_eth_enabled(true).await.unwrap();
    let s2 = rc.inspect_net_plane().await;
    assert_eq!(s2.lan_interfaces, vec!["ap0", "rndis0", "eth0"]);
    assert_eq!(s2.ipv4_wan_table.as_deref(), Some("wlan0"));
    has_all(
        &rd(&log),
        &[
            "-i eth0 -o wlan0 -j DROP",
            "-4 rule add pref 5240 fwmark 0x80000/0xff0000 lookup eth0",
            "-6 rule add pref 5241 fwmark 0x100000/0xff0000 lookup wlan0",
            "LINKLAN_FWD -i eth0 -o wg0 -j ACCEPT",
            "LINKLAN_NAT -o wg0 -j MASQUERADE",
        ],
    );
    fs::write(&log, "").unwrap();
    rc.teardown_all().await.unwrap();
    let td = rd(&log);
    for pf in [
        "5240 fwmark 0x80000/0xff0000",
        "5241 fwmark 0x100000/0xff0000",
    ] {
        for t in WAN_CANDIDATES {
            has_all(
                &td,
                &[
                    &format!("-4 rule del pref {pf} lookup {t}"),
                    &format!("-6 rule del pref {pf} lookup {t}"),
                ],
            );
        }
    }
    has_all(
        &td,
        &[
            "-4 rule del pref 5240 fwmark 0x80000/0xff0000 lookup rmnet_data2",
            "iptables -w 5 -F LINKLAN_FWD",
            "iptables -w 5 -t nat -F LINKLAN_NAT",
            "ip6tables -w 5 -F LINKLAN_V6_LEAK",
        ],
    );
    no_ip6_nat(&td);
}

#[cfg(unix)]
#[tokio::test]
async fn inspect_redacts_chain_counters_and_wake_reapply_runs_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    crate::test_support::write_sh_stubs(
        &bin,
        &[
            ("ip", "#!/bin/sh\nexit 0\n"),
            ("settings", "#!/bin/sh\necho 0\n"),
            ("dumpsys", "#!/bin/sh\nexit 0\n"),
            (
                "iptables",
                "#!/bin/sh\necho \"0 0 ACCEPT all -- * * token=topsecret123\"\n",
            ),
            ("ip6tables", "#!/bin/sh\nexit 0\n"),
        ],
    );
    let cnt = RoutingCoordinator::new(BinRunner::new(&bin), dir.path().into())
        .inspect_net_plane()
        .await
        .chain_counters;
    assert!(!cnt.is_empty());
    assert!(cnt.iter().all(|l| !l.contains("topsecret123")));
    assert!(cnt.iter().any(|l| l.contains("[REDACTED]")));

    let d2 = tempfile::tempdir().unwrap();
    let (b2, log) = stub_tools(d2.path(), "22000: from all lookup wlan0\n", "");
    let rc = RoutingCoordinator::new(BinRunner::new(&b2), d2.path().into())
        .with_reconcile_interval(Duration::from_secs(30));
    rc.register_bypass_owner("tailscale", TAILSCALE_PREF, TAILSCALE_FWMARK)
        .await
        .unwrap();
    rc.set_reconcile_active(true);
    let h = rc.spawn_reconciler();
    tokio::time::sleep(Duration::from_millis(80)).await;
    fs::write(&log, "").unwrap();
    rc.wake_reapply();
    let needle = "rule add pref 5240 fwmark 0x80000/0xff0000 lookup wlan0";
    wait_for_log(
        &log,
        needle,
        2,
        "wake_reapply did not trigger immediate reapply",
    )
    .await;

    // Verify wake_reapply also runs when reconcile_active flips false.
    rc.set_reconcile_active(false);
    tokio::time::sleep(Duration::from_millis(50)).await;
    fs::write(&log, "").unwrap();
    rc.wake_reapply();
    wait_for_log(
        &log,
        needle,
        2,
        "wake_reapply dropped while reconcile_active=false",
    )
    .await;
    h.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn client_route_allocation_update_validation_and_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let (bin, log) = stub_tools(dir.path(), "", "");
    let rc = RoutingCoordinator::new(BinRunner::new(&bin), dir.path().into());
    for (ip, t) in [
        ("bad", "5241"),
        ("0.0.0.0", "5241"),
        ("192.0.2.10", "legacy_network"),
    ] {
        assert!(rc.set_client_route(ip, t).await.is_err());
    }
    assert_eq!(
        rc.set_client_route("192.0.2.10", "5241").await.unwrap(),
        5300
    );
    assert_eq!(
        rc.set_client_route("2001:db8::10", "5241").await.unwrap(),
        5301
    );
    assert_eq!(
        rc.set_client_route("192.0.2.10", "5242").await.unwrap(),
        5300
    );
    rc.clear_client_route("192.0.2.10").await.unwrap();
    assert_eq!(
        rc.set_client_route("192.0.2.11", "5241").await.unwrap(),
        5300
    );
    has_all(
        &rd(&log),
        &[
            "-4 rule add pref 5300 from 192.0.2.10 lookup 5241",
            "-4 rule del pref 5300 from 192.0.2.10 lookup 5241",
            "-4 rule add pref 5300 from 192.0.2.10 lookup 5242",
            "-6 rule add pref 5301 from 2001:db8::10 lookup 5241",
            "-4 rule del pref 5300 from 192.0.2.10 lookup 5242",
        ],
    );
}

#[cfg(unix)]
#[tokio::test]
async fn dns_coordinator_transitions_and_captive_bypass_preserve_desired_owner() {
    let dir = tempfile::tempdir().unwrap();
    let (bin, log) = stub_tools(dir.path(), "", "");
    let dns = DnsCoordinator::new(BinRunner::new(&bin));
    assert!(dns.set_owner(DnsOwner::Doh { port: 53 }).await.is_err());
    assert!(dns
        .set_owner(DnsOwner::Plugin {
            id: "../bad".into(),
            port: 5355
        })
        .await
        .is_err());
    let doh = DnsOwner::Doh { port: 5354 };
    assert_eq!(
        dns.set_owner(doh.clone()).await.unwrap().effective_owner,
        doh
    );
    dns.set_lan_eth_enabled(true).await.unwrap();
    let plugin = DnsOwner::Plugin {
        id: "adguard".into(),
        port: 5355,
    };
    assert_eq!(
        dns.set_owner(plugin.clone()).await.unwrap().lan_interfaces,
        vec!["ap0", "rndis0", "eth0"]
    );
    fs::write(&log, "").unwrap();
    let bp = dns.set_captive_bypass(true).await.unwrap();
    assert_eq!(
        (bp.desired_owner, bp.effective_owner),
        (plugin.clone(), DnsOwner::Stock)
    );
    let bc = rd(&log);
    has_all(
        &bc,
        &[
            "iptables -w 5 -t nat -F LINKLAN_DNS",
            "ip6tables -w 5 -F LINKLAN_DNS",
        ],
    );
    assert!(!bc.contains("--to-ports 5355"));
    fs::write(&log, "").unwrap();
    assert_eq!(
        dns.set_captive_bypass(false).await.unwrap().effective_owner,
        plugin
    );
    let rc = rd(&log);
    has_all(
        &rc,
        &[
            "-i eth0 -p udp --dport 53 -j REDIRECT --to-ports 5355",
            "ip6tables -w 5 -A LINKLAN_DNS -i eth0 -p tcp --dport 53 -j DROP",
        ],
    );
    no_ip6_nat(&rc);
    assert_eq!(
        dns.set_owner(DnsOwner::Stock).await.unwrap().desired_owner,
        DnsOwner::Stock
    );
    no_ip6_nat(&rd(&log));
}

#[test]
fn wireguard_config_validation_and_debug_secret_redaction() {
    let cfg = wg_cfg();
    assert!(cfg.validate().is_ok());
    let dbg = format!("{cfg:?}");
    assert!(!dbg.contains(&cfg.private_key));
    assert!(!dbg.contains(cfg.preshared_key.as_deref().unwrap()));
    assert!(dbg.contains("[REDACTED]"));
    let mut cases = [
        wg_cfg(),
        wg_cfg(),
        wg_cfg(),
        wg_cfg(),
        wg_cfg(),
        wg_cfg(),
        wg_cfg(),
    ];
    cases[0].private_key = STANDARD.encode([0x11u8; 16]);
    cases[1].preshared_key = Some("not valid!".into());
    cases[2].endpoint = "vpn.example.test:51820;rm -rf /".into();
    cases[3].interface_name = "wg0\n".into();
    cases[4].allowed_ips = vec!["10.0.0.0/33".into()];
    cases[5].mtu = 500;
    cases[6].endpoint = "[not-ipv6]:51820".into();
    for c in cases {
        assert!(c.validate().is_err(), "expected err for {c:?}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn vpn_registry_and_wireguard_backend_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let (bin, log) = stub_tools(dir.path(), "22000: from all lookup wlan0\n", "");
    let tun = dir.path().join("tun");
    fs::write(&tun, "").unwrap();
    crate::test_support::write_sh_stubs(
        &bin,
        &[
            (
                "boringtun",
                "#!/bin/sh\ntrap 'exit 0' TERM\nwhile true; do sleep 1; done\n",
            ),
            ("wg", "#!/bin/sh\nexit 0\n"),
        ],
    );
    let rc = RoutingCoordinator::new(BinRunner::new(&bin), dir.path().into());
    let mk = |id| {
        Arc::new(
            WireGuardBackend::new(
                id,
                wg_cfg(),
                BinRunner::new(&bin),
                rc.clone(),
                dir.path().into(),
            )
            .unwrap()
            .with_tun_path(&tun),
        )
    };
    let (wg, dup, reg) = (mk(WG_DEFAULT_ID), mk("wg-second"), VpnRegistry::new());
    reg.register(wg.clone()).unwrap();
    assert!(reg.register(wg.clone()).is_err());
    assert!(reg.register(dup).is_err());
    assert_eq!(reg.list().len(), 1);
    assert!(reg.get(WG_DEFAULT_ID).is_some());
    let st = wg.start().await.unwrap();
    let conf = dir.path().join("wireguard/wireguard.conf");
    let log_file = dir.path().join("wireguard/wg0.log");
    assert!(st.running && st.connected && reg.statuses().await.len() == 1 && conf.exists());
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&log_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "wg log file must be mode 0600");
    }
    let stopped = reg.stop_all().await;
    assert_eq!(stopped.len(), 1);
    assert!(!stopped[0].1.as_ref().unwrap().running);
    assert!(!conf.exists());
    assert!(reg.unregister(WG_DEFAULT_ID).is_some());
    assert!(reg.list().is_empty());

    // Failing `wg setconf` rolls back process, files, and routing refs.
    crate::test_support::write_sh_stubs(&bin, &[("wg", "#!/bin/sh\nexit 2\n")]);
    assert!(wg.start().await.is_err());
    assert!(!wg.status().await.unwrap().running && !conf.exists());
    let snap = rc.inspect_net_plane().await;
    assert!(snap.offload_owners.is_empty() && snap.v6_leak_owners.is_empty());

    // Failing `ip6tables` rolls back `v6_leak_owners` membership.
    crate::test_support::write_sh_stubs(&bin, &[("ip6tables", "#!/bin/sh\nexit 1\n")]);
    assert!(rc.set_v6_leak_guard("tailscale", true).await.is_err());
    assert!(rc.inspect_net_plane().await.v6_leak_owners.is_empty());
    no_ip6_nat(&rd(&log));
}

#[test]
fn wg_fwmark_is_disjoint_from_tailscale_and_android_netd() {
    fn parse_fwmark(spec: &str) -> (u32, u32) {
        let (v, m) = spec.split_once('/').expect("fwmark/mask");
        let val = u32::from_str_radix(v.trim_start_matches("0x"), 16).unwrap();
        let mask = u32::from_str_radix(m.trim_start_matches("0x"), 16).unwrap();
        (val, mask)
    }

    let (wg_val, wg_mask) = parse_fwmark(WG_BYPASS_FWMARK);
    let (ts_val, ts_mask) = parse_fwmark(TAILSCALE_FWMARK);
    assert_eq!(wg_val & wg_mask, wg_val, "WG fwmark bits dropped by mask");
    assert_ne!(
        wg_val & wg_mask,
        ts_val & ts_mask,
        "WG fwmark must not collide with Tailscale fwmark"
    );
    // Android 11 netd uses bits 0..19 (netId 0xffff, explicit 0x10000, protected 0x20000, perm 0xc0000).
    assert_eq!(
        wg_val & 0x000f_ffff,
        0,
        "WG fwmark must sit above Android 11 netd bits 0..19"
    );
    let conf = WireGuardConfig {
        interface_name: "wg0".into(),
        private_key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
        addresses: vec!["10.9.0.2/32".into()],
        dns: vec![],
        mtu: 1420,
        peer_public_key: "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=".into(),
        preshared_key: None,
        endpoint: "198.51.100.10:51820".into(),
        allowed_ips: vec!["0.0.0.0/0".into()],
        persistent_keepalive: None,
    }
    .render_wg_conf_with_fwmark(Some(super::wireguard::WG_BYPASS_FWMARK_VAL));
    assert!(conf.contains("FwMark = 0x100000\n"));
}

#[cfg(unix)]
#[tokio::test]
async fn idle_reconcile_backs_off_without_active_vpn_and_wakes_on_vpn_activation() {
    let dir = tempfile::tempdir().unwrap();
    let (bin, log) = stub_tools(dir.path(), "22000: from all lookup wlan0\n", "");

    // Default intervals: 300s idle (no active VPN) vs 15s active VPN.
    let defaults = RoutingCoordinator::new(BinRunner::new(&bin), dir.path().into());
    assert_eq!(
        defaults.effective_reconcile_interval().await,
        Duration::from_secs(300)
    );
    defaults.set_vpn_active("wg0", true).await.unwrap();
    assert_eq!(
        defaults.effective_reconcile_interval().await,
        Duration::from_secs(15)
    );
    defaults.set_vpn_active("wg0", false).await.unwrap();
    assert_eq!(
        defaults.effective_reconcile_interval().await,
        Duration::from_secs(300)
    );

    // Runtime loop: backs off to idle interval with no active VPN, wakes immediately on set_vpn_active.
    let rc = RoutingCoordinator::new(BinRunner::new(&bin), dir.path().into())
        .with_reconcile_interval(Duration::from_millis(40))
        .with_idle_reconcile_interval(Duration::from_secs(10));
    rc.register_bypass_owner("tailscale", TAILSCALE_PREF, TAILSCALE_FWMARK)
        .await
        .unwrap();
    rc.set_reconcile_active(true);
    let h = rc.spawn_reconciler();

    tokio::time::sleep(Duration::from_millis(160)).await;
    assert!(
        !rd(&log).contains("rule add pref 5240 fwmark 0x80000/0xff0000 lookup wlan0"),
        "idle reconciler must not fire periodic apply_rules while no VPN is active"
    );

    rc.set_vpn_active("tailscale", true).await.unwrap();
    let needle = "rule add pref 5240 fwmark 0x80000/0xff0000 lookup wlan0";
    wait_for_log(
        &log,
        needle,
        1,
        "activating VPN must wake idle reconciler and resume fast active cadence",
    )
    .await;

    rc.set_vpn_active("tailscale", false).await.unwrap();
    // Drain any in-flight active-interval apply_rules() holding apply_lock before clearing the log.
    rc.apply_rules().await.unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    fs::write(&log, "").unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !rd(&log).contains(needle),
        "deactivating last VPN must immediately return reconciler to idle backoff"
    );

    rc.wake_reapply();
    wait_for_log(
        &log,
        needle,
        1,
        "wake_reapply must bypass idle backoff immediately",
    )
    .await;
    h.abort();
}
