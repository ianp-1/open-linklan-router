use super::*;
use crate::net::wan::policy::ProbeOutcomeKind;
use std::sync::atomic::{AtomicU64, AtomicUsize};
use std::sync::Mutex as StdMutex;

const DUMPSYS_CELLULAR: &str = "#!/bin/sh\necho 'Active default network: 101'\necho 'NetworkAgentInfo{ ni{[type: MOBILE[LTE]]} network{101} lp{{InterfaceName: ccmni0 DnsAddresses: [ /192.0.2.53 ]}} nc{[ Transports: CELLULAR Capabilities: INTERNET&VALIDATED ]} Score{50} }'\n";
const DUMPSYS_NONE: &str = "#!/bin/sh\necho 'Active default network: none'\n";

struct StaticProber(StdMutex<Vec<(WanSource, ProbeOutcomeKind)>>);
impl WanProber for StaticProber {
    fn probe<'a>(&'a self, source: WanSource, _iface: &'a str) -> BoxFuture<'a, ProbeOutcomeKind> {
        let outcome = self
            .0
            .lock()
            .ok()
            .and_then(|g| g.iter().find(|(s, _)| *s == source).map(|(_, o)| o.clone()))
            .unwrap_or(ProbeOutcomeKind::NoInternet);
        Box::pin(async move { outcome })
    }
}

struct CountingProber(Arc<AtomicUsize>);
impl WanProber for CountingProber {
    fn probe<'a>(&'a self, _s: WanSource, _i: &'a str) -> BoxFuture<'a, ProbeOutcomeKind> {
        let c = Arc::clone(&self.0);
        Box::pin(async move {
            c.fetch_add(1, Ordering::Relaxed);
            ProbeOutcomeKind::Reachable { rtt_ms: 10 }
        })
    }
}

#[cfg(unix)]
fn build_test_wan(
    dir: &std::path::Path,
    stubs: &[(&str, &str)],
    cfg: Arc<RwLock<AgentConfig>>,
    prober: Arc<dyn WanProber>,
    interval: Duration,
) -> WanManager {
    let bin = dir.join("bin");
    let mut all = vec![
        ("dumpsys", DUMPSYS_NONE),
        ("ip", "#!/bin/sh\necho 'inet 203.0.113.10/32'\n"),
        ("cmd", "#!/bin/sh\nexit 0\n"),
        ("am", "#!/bin/sh\nexit 0\n"),
        ("settings", "#!/bin/sh\necho 1\n"),
    ];
    for &(name, body) in stubs {
        if let Some(slot) = all.iter_mut().find(|(n, _)| *n == name) {
            slot.1 = body;
        } else {
            all.push((name, body));
        }
    }
    crate::test_support::write_sh_stubs(&bin, &all);
    let mgr = WanManager::new(
        BinRunner::new(&bin),
        cfg,
        dir.to_path_buf(),
        dir.join("sys"),
        dir.join("ctrl"),
        LogRing::new(),
    );
    mgr.set_prober(prober);
    mgr.set_probe_interval(interval);
    mgr
}

#[cfg(unix)]
#[tokio::test]
async fn actor_handles_policy_persist_and_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Arc::new(RwLock::new(AgentConfig::default()));
    let mgr = build_test_wan(
        dir.path(),
        &[("dumpsys", DUMPSYS_CELLULAR)],
        cfg,
        Arc::new(StaticProber(StdMutex::new(vec![(
            WanSource::Cellular,
            ProbeOutcomeKind::Reachable { rtt_ms: 20 },
        )]))),
        Duration::from_secs(60),
    );
    let changed = Arc::new(AtomicU64::new(0));
    let changed_cb = Arc::clone(&changed);
    mgr.set_hooks(WanHooks {
        on_wan_changed: Some(Arc::new(move |_| {
            let c = Arc::clone(&changed_cb);
            Box::pin(async move {
                c.fetch_add(1, Ordering::Relaxed);
            })
        })),
        ..Default::default()
    });
    mgr.spawn_actor();

    let status = mgr.trigger_probe_now().await.unwrap();
    assert_eq!(status.active_wan, WanActiveSource::Cellular);
    assert_eq!(
        mgr.get_status().await.unwrap().active_wan,
        WanActiveSource::Cellular
    );
    assert_eq!(mgr.snapshot().active_source, Some(WanSource::Cellular));
    assert!(changed.load(Ordering::Relaxed) >= 1);

    let updated = mgr
        .update_policy(WanPolicyUpdateRequest {
            mode: WanMode::AutoFailover,
            priority: vec![WanSource::Ethernet, WanSource::Wifi, WanSource::Cellular],
            auto_join_saved_wifi: Some(false),
            probe: Some(WanProbeConfig {
                targets: vec!["8.8.8.8:443".into(), "1.1.1.1:53".into()],
                interval_s: 25,
                timeout_ms: 1500,
                fail_threshold: 2,
                recover_threshold: 1,
                ..WanProbeConfig::default()
            }),
        })
        .await
        .unwrap();
    assert_eq!(updated.priority[0], WanSource::Ethernet);
    assert!(!updated.auto_join_saved_wifi && updated.probe.interval_s == 25);
    assert_eq!(updated.probe.targets, vec!["8.8.8.8:443", "1.1.1.1:53"]);
    assert!(mgr
        .update_policy(WanPolicyUpdateRequest {
            mode: WanMode::AutoFailover,
            priority: vec![WanSource::Ethernet, WanSource::Wifi, WanSource::Cellular],
            auto_join_saved_wifi: None,
            probe: Some(WanProbeConfig {
                targets: vec!["1.1.1.1:0".into()],
                ..WanProbeConfig::default()
            }),
        })
        .await
        .is_err());
    assert!(mgr
        .set_captive_assist(CaptivePortalAssistRequest {
            enabled: true,
            ttl_s: None
        })
        .await
        .is_err());
    let saved_toml = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
    assert!(
        saved_toml.contains("auto_join_saved_wifi = false")
            && saved_toml.contains("interval_s = 25")
            && saved_toml.contains("8.8.8.8:443")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn startup_disables_idle_wlan0_when_stock_radio_on_and_no_saved_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let cmd_log = dir.path().join("cmd.log");
    let cmd_script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"wifi\" ] && [ \"$2\" = \"status\" ]; then echo 'Wifi is enabled'; exit 0; fi\nif [ \"$1\" = \"wifi\" ] && [ \"$2\" = \"set-wifi-enabled\" ]; then echo \"$@\" >> \"{}\"; exit 0; fi\nexit 0\n",
        cmd_log.display()
    );
    let mgr = build_test_wan(
        dir.path(),
        &[("cmd", &cmd_script), ("ip", "#!/bin/sh\nexit 1\n")],
        Arc::new(RwLock::new(AgentConfig::default())),
        Arc::new(StaticProber(StdMutex::new(vec![]))),
        Duration::from_secs(60),
    );
    mgr.spawn_actor();

    let status = mgr.trigger_probe_now().await.unwrap();
    let calls = std::fs::read_to_string(&cmd_log).unwrap_or_default();
    assert!(
        calls.contains("wifi set-wifi-enabled disabled"),
        "expected idle wlan0 to be disabled on startup, got: {calls:?}"
    );
    assert!(!status.wifi.radio_enabled);
}

#[cfg(unix)]
#[tokio::test]
async fn actor_resets_probe_interval_when_policy_updates_interval_s() {
    let dir = tempfile::tempdir().unwrap();
    let eth_dir = dir.path().join("sys/class/net/eth0");
    std::fs::create_dir_all(&eth_dir).unwrap();
    std::fs::write(eth_dir.join("carrier"), "1\n").unwrap();
    let dumpsys = format!(
        "{DUMPSYS_CELLULAR}echo 'NetworkAgentInfo{{ ni{{[type: ETHERNET[]]}} network{{102}} lp{{{{InterfaceName: eth0 DnsAddresses: [ /198.51.100.1 ]}}}} nc{{[ Transports: ETHERNET Capabilities: INTERNET&VALIDATED ]}} Score{{70}} }}'\n"
    );
    let probes = Arc::new(AtomicUsize::new(0));
    let mgr = build_test_wan(
        dir.path(),
        &[("dumpsys", &dumpsys)],
        Arc::new(RwLock::new(AgentConfig::default())),
        Arc::new(CountingProber(Arc::clone(&probes))),
        Duration::from_secs(60),
    );
    mgr.spawn_actor();

    let _ = mgr.trigger_probe_now().await.unwrap();
    let count_before = probes.load(Ordering::Relaxed);
    // Resetting interval from 60s to 120ms must wake the actor loop and fire probes promptly.
    mgr.set_probe_interval(Duration::from_millis(120));
    tokio::time::timeout(Duration::from_millis(1500), async {
        while probes.load(Ordering::Relaxed) <= count_before {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("expected actor loop to reset probe interval and fire");

    let updated = mgr
        .update_policy(WanPolicyUpdateRequest {
            mode: WanMode::AutoFailover,
            priority: vec![WanSource::Cellular, WanSource::Ethernet, WanSource::Wifi],
            auto_join_saved_wifi: None,
            probe: Some(WanProbeConfig {
                interval_s: 5,
                ..WanProbeConfig::default()
            }),
        })
        .await
        .unwrap();
    assert_eq!(updated.probe.interval_s, 5);
    assert_eq!(*mgr.inner.probe_interval_tx.borrow(), 5_000);
}

#[cfg(unix)]
#[tokio::test]
async fn eth_ip_v1_timeout_and_lan_tether_reject_without_persisting() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Arc::new(RwLock::new(AgentConfig::default()));
    let mgr = build_test_wan(
        dir.path(),
        &[("ip", "#!/bin/sh\nexit 0\n")],
        Arc::clone(&cfg),
        Arc::new(StaticProber(StdMutex::new(vec![]))),
        Duration::from_secs(60),
    );
    mgr.spawn_actor();

    let static_req = crate::types::EthernetIpConfig {
        mode: crate::types::EthernetIpMode::Static,
        ipv4_cidr: Some("192.168.10.2/24".into()),
        gateway: Some("192.168.10.1".into()),
        dns_servers: vec!["1.1.1.1".into()],
        domains: None,
    };
    assert!(matches!(
        mgr.set_ethernet_ip(static_req.clone()).await.unwrap_err(),
        AppError::NotImplemented(_)
    ));
    assert!(!dir.path().join("config.toml").exists());

    mgr.set_ethernet_role(EthernetRoleUpdateRequest {
        role: EthernetRole::LanTether,
        quiet_ap: None,
    })
    .await
    .unwrap();
    assert!(matches!(
        mgr.set_ethernet_ip(static_req).await.unwrap_err(),
        AppError::Conflict(_)
    ));
    assert_eq!(
        cfg.read().await.wan.ethernet_ip.mode,
        crate::types::EthernetIpMode::Dhcp
    );
}

#[cfg(unix)]
#[tokio::test]
async fn eth0_hotplug_reapplies_mac_and_static_ip_once_per_plug() {
    let dir = tempfile::tempdir().unwrap();
    let eth_dir = dir.path().join("sys/class/net/eth0");
    let write_eth = || {
        std::fs::create_dir_all(&eth_dir).unwrap();
        std::fs::write(eth_dir.join("address"), "02:00:00:00:00:11\n").unwrap();
        std::fs::write(eth_dir.join("carrier"), "1\n").unwrap();
    };
    write_eth();

    let (ip_log, am_log) = (dir.path().join("ip.log"), dir.path().join("am.log"));
    let ip_sh = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
        ip_log.display()
    );
    let am_sh = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nout=\"\"; prev=\"\"\nfor arg in \"$@\"; do [ \"$prev\" = \"out_file\" ] && out=\"$arg\"; prev=\"$arg\"; done\ncase \"$*\" in *ACTION_SET_ETH_IP_CONFIG*) [ -n \"$out\" ] && printf '{{\"ok\":false,\"mode\":\"static\",\"error\":\"boom\"}}' > \"$out\" ;; esac\nexit 0\n",
        am_log.display()
    );
    let mut initial = AgentConfig::default();
    initial.wan.eth_mac_clone = Some("02:00:00:00:00:ab".into());
    initial.wan.ethernet_ip = crate::types::EthernetIpConfig {
        mode: crate::types::EthernetIpMode::Static,
        ipv4_cidr: Some("192.168.10.2/24".into()),
        gateway: Some("192.168.10.1".into()),
        dns_servers: vec!["1.1.1.1".into()],
        domains: None,
    };
    let mgr = build_test_wan(
        dir.path(),
        &[("ip", &ip_sh), ("am", &am_sh)],
        Arc::new(RwLock::new(initial)),
        Arc::new(StaticProber(StdMutex::new(vec![]))),
        Duration::from_secs(60),
    );
    mgr.spawn_actor();

    let _ = mgr.trigger_probe_now().await.unwrap();
    let _ = mgr.trigger_probe_now().await.unwrap();
    let ip_calls_1 = std::fs::read_to_string(&ip_log).unwrap_or_default();
    let am_calls_1 = std::fs::read_to_string(&am_log).unwrap_or_default();
    assert_eq!(
        ip_calls_1
            .matches("link set dev eth0 address 02:00:00:00:00:ab")
            .count(),
        1
    );
    assert_eq!(am_calls_1.matches("ACTION_SET_ETH_IP_CONFIG").count(), 1);

    // Unplug then replug resets the guard and triggers one more attempt.
    std::fs::remove_dir_all(&eth_dir).unwrap();
    let _ = mgr.trigger_probe_now().await.unwrap();
    write_eth();
    let _ = mgr.trigger_probe_now().await.unwrap();
    let _ = mgr.trigger_probe_now().await.unwrap();
    assert_eq!(
        std::fs::read_to_string(&ip_log)
            .unwrap_or_default()
            .matches("link set dev eth0 address 02:00:00:00:00:ab")
            .count(),
        2
    );
    assert_eq!(
        std::fs::read_to_string(&am_log)
            .unwrap_or_default()
            .matches("ACTION_SET_ETH_IP_CONFIG")
            .count(),
        2
    );
}

#[cfg(unix)]
#[tokio::test]
async fn sole_cellular_idle_skips_periodic_external_probes_until_explicit_or_multi_wan() {
    let dir = tempfile::tempdir().unwrap();
    let probes = Arc::new(AtomicUsize::new(0));
    let mgr = build_test_wan(
        dir.path(),
        &[("dumpsys", DUMPSYS_CELLULAR)],
        Arc::new(RwLock::new(AgentConfig::default())),
        Arc::new(CountingProber(Arc::clone(&probes))),
        Duration::from_millis(120),
    );
    mgr.spawn_actor();

    // Let several periodic ticks elapse in sole-cellular idle mode: zero external probes must fire.
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert_eq!(
        mgr.get_status().await.unwrap().active_wan,
        WanActiveSource::Cellular
    );
    assert_eq!(
        probes.load(Ordering::Relaxed),
        0,
        "periodic external probes must stay paused in sole-cellular idle mode"
    );

    // Explicit probe request still executes immediately.
    assert_eq!(
        mgr.trigger_probe_now().await.unwrap().active_wan,
        WanActiveSource::Cellular
    );
    assert_eq!(probes.load(Ordering::Relaxed), 1);

    // Subsequent periodic ticks stay paused while still sole-cellular idle.
    tokio::time::sleep(Duration::from_millis(360)).await;
    assert_eq!(
        probes.load(Ordering::Relaxed),
        1,
        "periodic probing must remain paused after explicit probe in sole-cellular idle mode"
    );

    // Plugging Ethernet WAN as a failover target re-enables active periodic probing.
    let eth_dir = dir.path().join("sys/class/net/eth0");
    std::fs::create_dir_all(&eth_dir).unwrap();
    std::fs::write(eth_dir.join("carrier"), "1\n").unwrap();
    tokio::time::timeout(Duration::from_millis(1500), async {
        while probes.load(Ordering::Relaxed) < 3 {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("expected active periodic probing once backup Ethernet WAN is available");
}

#[cfg(unix)]
#[tokio::test]
async fn maybe_auto_enable_rndis_is_edge_triggered_and_gated() {
    let dir = tempfile::tempdir().unwrap();
    let svc_log = dir.path().join("svc.log");
    let setprop_log = dir.path().join("setprop.log");
    let svc_sh = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
        svc_log.display()
    );
    let setprop_sh = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
        setprop_log.display()
    );

    let sys = dir.path().join("sys");
    let write_sys = |rel: &str, val: &str| {
        let p = sys.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, val).unwrap();
    };
    let set_usb = |mode: &str, data_role: &str, online: &str, usb_type: &str, state: &str| {
        write_sys("class/dual_role_usb/dual-role-type_c_port0/mode", mode);
        write_sys(
            "class/dual_role_usb/dual-role-type_c_port0/data_role",
            data_role,
        );
        write_sys("class/power_supply/usb/online", online);
        write_sys("class/power_supply/usb/type", usb_type);
        write_sys("class/android_usb/android0/state", state);
    };

    let mgr = build_test_wan(
        dir.path(),
        &[("svc", &svc_sh), ("setprop", &setprop_sh)],
        Arc::new(RwLock::new(AgentConfig::default())),
        Arc::new(StaticProber(StdMutex::new(vec![]))),
        Duration::from_secs(60),
    );
    let svc_count = || {
        std::fs::read_to_string(&svc_log)
            .unwrap_or_default()
            .matches("usb setFunctions rndis")
            .count()
    };

    let mut ov = WanRuntimeOverrides::from_config(&crate::types::WanConfig::default());
    assert!(ov.auto_rndis_tether);
    assert!(!ov.rndis_auto_attempted);

    // Skips USB_DCP charger and dfp host hub.
    set_usb("ufp\n", "device\n", "1\n", "USB_DCP\n", "CONFIGURED\n");
    let hw = read_ethernet_sysfs(&sys);
    maybe_auto_enable_rndis(&mgr.inner, &mut ov, &hw).await;
    assert_eq!(svc_count(), 0);

    set_usb("dfp\n", "host\n", "1\n", "USB\n", "CONFIGURED\n");
    let hw = read_ethernet_sysfs(&sys);
    maybe_auto_enable_rndis(&mgr.inner, &mut ov, &hw).await;
    assert_eq!(svc_count(), 0);

    // Fires once on USB host attach without rndis0; repeat tick does not re-fire.
    set_usb("ufp\n", "device\n", "1\n", "USB\n", "CONFIGURED\n");
    let hw = read_ethernet_sysfs(&sys);
    maybe_auto_enable_rndis(&mgr.inner, &mut ov, &hw).await;
    maybe_auto_enable_rndis(&mgr.inner, &mut ov, &hw).await;
    assert_eq!(svc_count(), 1);
    assert!(ov.rndis_auto_attempted);

    // Unplug resets guard; re-attach fires once more.
    set_usb("none\n", "none\n", "0\n", "Unknown\n", "DISCONNECTED\n");
    let hw = read_ethernet_sysfs(&sys);
    maybe_auto_enable_rndis(&mgr.inner, &mut ov, &hw).await;
    assert!(!ov.rndis_auto_attempted);

    set_usb("ufp\n", "device\n", "1\n", "USB\n", "CONFIGURED\n");
    let hw = read_ethernet_sysfs(&sys);
    maybe_auto_enable_rndis(&mgr.inner, &mut ov, &hw).await;
    assert_eq!(svc_count(), 2);

    // Skips when rndis_present or rndis_up.
    ov.rndis_auto_attempted = false;
    let mut hw_present = hw.clone();
    hw_present.rndis_present = true;
    maybe_auto_enable_rndis(&mgr.inner, &mut ov, &hw_present).await;
    assert_eq!(svc_count(), 2);

    let mut hw_up = hw.clone();
    hw_up.rndis_up = true;
    maybe_auto_enable_rndis(&mgr.inner, &mut ov, &hw_up).await;
    assert_eq!(svc_count(), 2);

    // Skips when auto_rndis_tether is disabled.
    ov.auto_rndis_tether = false;
    ov.rndis_auto_attempted = false;
    maybe_auto_enable_rndis(&mgr.inner, &mut ov, &hw).await;
    assert_eq!(svc_count(), 2);

    assert!(!setprop_log.exists());
}
