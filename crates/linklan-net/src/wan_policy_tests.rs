use super::*;
use proptest::prelude::*;

fn assert_invariants(s: &WanPolicyState, now: u64) {
    if let Some(a) = s.active_wan {
        assert!(s.source(a).link_up);
        assert!(is_allowed_by_mode(a, s.mode, s.ethernet_role));
    }
    if s.ethernet_role == EthernetRole::LanTether {
        assert!(
            s.active_wan != Some(WanSource::Ethernet)
                && !s.ethernet.link_up
                && s.mode != WanMode::EthernetOnly
        );
    }
    match s.mode {
        WanMode::CellularOnly => {
            assert!(matches!(s.active_wan, Some(WanSource::Cellular) | None))
        }
        WanMode::WifiOnly => assert!(matches!(s.active_wan, Some(WanSource::Wifi) | None)),
        WanMode::EthernetOnly => {
            assert!(matches!(s.active_wan, Some(WanSource::Ethernet) | None))
        }
        WanMode::AutoFailover => {}
    }
    if s.mode == WanMode::AutoFailover
        && s.active_wan == Some(WanSource::Cellular)
        && s.cellular.health != WanHealth::Healthy
    {
        assert!(
            !is_healthy_usable(s, WanSource::Ethernet) && !is_healthy_usable(s, WanSource::Wifi)
        );
    }
    if s.assist_expires_boot_s.is_some_and(|e| e > now) {
        assert!(s.doh_captive_bypass);
    }
    if s.is_active_captive() {
        assert!(s.doh_captive_bypass && ALL_SOURCES.into_iter().all(|w| !is_healthy_usable(s, w)));
    }
    if !s.wifi_needed() {
        assert!(!s.wlan0_enabled);
    }
}

fn base() -> WanPolicyState {
    WanPolicyState::from_config(&WanConfig::default())
}

fn link(src: WanSource, validated: bool, captive: bool, now: u64) -> WanEvent {
    WanEvent::LinkUp {
        source: src,
        info: LinkUpInfo {
            iface: Some(table_for_source(src, "ccmni0").into()),
            ip: Some("198.51.100.10".into()),
            dns_servers: vec!["192.0.2.53".parse().unwrap()],
            has_http_proxy: src == WanSource::Cellular,
            validated,
            captive_portal: captive,
            portal_url: captive.then(|| "http://portal.example.net".into()),
        },
        now_boot_s: now,
    }
}

fn prb(src: WanSource, outcome: ProbeOutcomeKind, now: u64) -> WanEvent {
    WanEvent::ProbeResult {
        source: src,
        outcome,
        at_rfc3339: "2026-12-19T00:00:00.000Z".into(),
        now_boot_s: now,
    }
}

#[test]
fn zero_data_cellular_failover_hysteresis_and_cooldown() {
    let (s, eff) = reduce(&base(), link(WanSource::Cellular, true, false, 1));
    assert!(s.active_wan == Some(WanSource::Cellular) && !s.wlan0_enabled);
    assert!(eff
        .iter()
        .any(|e| matches!(e, WanEffect::NotifyWanChanged(_))));
    let (s, _) = reduce(
        &s,
        WanEvent::SetWifiSaved {
            saved: true,
            now_boot_s: 2,
        },
    );
    let (s, _) = reduce(
        &s,
        prb(WanSource::Cellular, ProbeOutcomeKind::NoInternet, 10),
    );
    let (s, _) = reduce(
        &s,
        prb(WanSource::Cellular, ProbeOutcomeKind::NoInternet, 20),
    );
    assert!(s.cellular.health == WanHealth::Healthy && !s.wlan0_enabled);
    let (s, eff) = reduce(
        &s,
        prb(WanSource::Cellular, ProbeOutcomeKind::NoInternet, 30),
    );
    assert!(
        s.cellular.health == WanHealth::NoInternet
            && s.wlan0_enabled
            && eff.contains(&WanEffect::SetWifiEnabled(true))
    );
    let (s, eff) = reduce(&s, link(WanSource::Wifi, true, false, 35));
    assert!(s.active_wan == Some(WanSource::Wifi) && eff.contains(&WanEffect::SetWifiScore(60)));
    let (s, _) = reduce(
        &s,
        prb(
            WanSource::Cellular,
            ProbeOutcomeKind::Reachable { rtt_ms: 40 },
            40,
        ),
    );
    let (s, _) = reduce(
        &s,
        prb(
            WanSource::Cellular,
            ProbeOutcomeKind::Reachable { rtt_ms: 40 },
            45,
        ),
    );
    assert_eq!(s.active_wan, Some(WanSource::Wifi)); // inside 30s cooldown
    let (s, eff) = reduce(&s, WanEvent::Tick { now_boot_s: 66 });
    assert!(
        s.active_wan == Some(WanSource::Cellular)
            && !s.wlan0_enabled
            && eff.contains(&WanEffect::SetWifiEnabled(false))
    );
    assert_invariants(&s, 66);
}

#[test]
fn captive_portal_bypass_and_eth_role_exclusion() {
    let mut s = base();
    s.priority = [WanSource::Wifi, WanSource::Ethernet, WanSource::Cellular];
    let (s, _) = reduce(
        &s,
        WanEvent::SetWifiSaved {
            saved: true,
            now_boot_s: 1,
        },
    );
    let (s, eff) = reduce(&s, link(WanSource::Wifi, false, true, 2));
    assert!(s.doh_captive_bypass && eff.contains(&WanEffect::SetDohCaptiveBypass(true)));
    let (s, _) = reduce(
        &s,
        WanEvent::SetCaptiveAssist {
            enabled: true,
            ttl_s: Some(180),
            now_boot_s: 10,
        },
    );
    assert_eq!(s.captive_state().remaining_s(50), 140);
    let (s, eff) = reduce(&s, link(WanSource::Cellular, true, false, 12));
    assert!(
        s.active_wan == Some(WanSource::Cellular)
            && !s.doh_captive_bypass
            && eff.contains(&WanEffect::SetDohCaptiveBypass(false))
    );
    let (s, _) = reduce(
        &s,
        WanEvent::SetEthernetRole {
            role: EthernetRole::LanTether,
            quiet_ap: Some(true),
            now_boot_s: 20,
        },
    );
    let (blk, beff) = reduce(
        &s,
        WanEvent::SetPolicy {
            mode: WanMode::EthernetOnly,
            priority: [WanSource::Ethernet, WanSource::Wifi, WanSource::Cellular],
            auto_join_saved_wifi: None,
            fail_threshold: None,
            recover_threshold: None,
            now_boot_s: 21,
        },
    );
    assert!(blk.mode == WanMode::AutoFailover && beff.is_empty());
    assert_invariants(&s, 21);
}

fn arb_ev(prio: [WanSource; 3]) -> impl Strategy<Value = (u64, u8, WanSource, bool, bool)> {
    (
        0u64..40,
        0u8..12,
        prop_oneof![
            Just(WanSource::Cellular),
            Just(WanSource::Ethernet),
            Just(WanSource::Wifi)
        ],
        any::<bool>(),
        any::<bool>(),
    )
        .prop_filter("ok", move |_| prio.len() == 3)
}

proptest! {
    #[test]
    fn proptest_all_wan_failover_invariants_hold(steps in prop::collection::vec(arb_ev([WanSource::Cellular, WanSource::Ethernet, WanSource::Wifi]), 1..80)) {
        let mut state = base();
        let mut now = 0u64;
        for (dt, kind, src, b1, b2) in steps {
            now = now.saturating_add(dt);
            let prev = state.clone();
            let ev = match kind {
                0 => WanEvent::SetPolicy { mode: if b1 { WanMode::AutoFailover } else if b2 { WanMode::CellularOnly } else { WanMode::WifiOnly }, priority: state.priority, auto_join_saved_wifi: None, fail_threshold: None, recover_threshold: None, now_boot_s: now },
                1 => WanEvent::SetPolicy { mode: WanMode::EthernetOnly, priority: state.priority, auto_join_saved_wifi: None, fail_threshold: None, recover_threshold: None, now_boot_s: now },
                2 => WanEvent::SetEthernetRole { role: if b1 { EthernetRole::LanTether } else { EthernetRole::Wan }, quiet_ap: None, now_boot_s: now },
                3 => WanEvent::SetWifiSaved { saved: b1, now_boot_s: now },
                4 => WanEvent::SetManualScan { active: b1, now_boot_s: now },
                5 => WanEvent::EthPlugged { plugged: b1, now_boot_s: now },
                6 => WanEvent::RndisChanged { up: b1, now_boot_s: now },
                7 => link(src, b1, b2, now),
                8 => WanEvent::LinkDown { source: src, now_boot_s: now },
                9 => prb(src, if b1 { ProbeOutcomeKind::Reachable { rtt_ms: 20 } } else if b2 { ProbeOutcomeKind::CaptivePortal { url: Some("http://p.example".into()) } } else { ProbeOutcomeKind::NoInternet }, now),
                10 => WanEvent::SetCaptiveAssist { enabled: b1, ttl_s: Some(120), now_boot_s: now },
                _ => WanEvent::Tick { now_boot_s: now },
            };
            let (next, eff) = reduce(&state, ev);
            assert_invariants(&next, now);
            if !ActiveWanSnapshot::from_state(&prev).matches_fields(&ActiveWanSnapshot::from_state(&next)) {
                assert_eq!(next.generation, prev.generation + 1);
                assert!(eff.iter().any(|e| matches!(e, WanEffect::NotifyWanChanged(_))));
            }
            for e in eff {
                if let WanEffect::SetWifiScore(sc) = e { assert!(sc == 40 || sc == 60); }
            }
            state = next;
        }
    }
}

#[test]
fn custom_probe_thresholds_override_defaults() {
    let mut cfg = WanConfig::default();
    cfg.probe.fail_threshold = 2;
    cfg.probe.recover_threshold = 3;
    let s = WanPolicyState::from_config(&cfg);
    let (s, _) = reduce(&s, link(WanSource::Cellular, true, false, 1));
    let (s, _) = reduce(
        &s,
        prb(WanSource::Cellular, ProbeOutcomeKind::NoInternet, 5),
    );
    assert_eq!(s.cellular.health, WanHealth::Healthy);
    let (s, _) = reduce(
        &s,
        prb(WanSource::Cellular, ProbeOutcomeKind::NoInternet, 10),
    );
    assert_eq!(s.cellular.health, WanHealth::NoInternet);

    let (s, _) = reduce(
        &s,
        prb(
            WanSource::Cellular,
            ProbeOutcomeKind::Reachable { rtt_ms: 18 },
            15,
        ),
    );
    let (s, _) = reduce(
        &s,
        prb(
            WanSource::Cellular,
            ProbeOutcomeKind::Reachable { rtt_ms: 18 },
            20,
        ),
    );
    assert_eq!(s.cellular.health, WanHealth::NoInternet);
    let (s, _) = reduce(
        &s,
        prb(
            WanSource::Cellular,
            ProbeOutcomeKind::Reachable { rtt_ms: 18 },
            25,
        ),
    );
    assert_eq!(s.cellular.health, WanHealth::Healthy);

    // Updating thresholds via SetPolicy takes effect immediately, clamping 0 to 1.
    let (s, _) = reduce(
        &s,
        WanEvent::SetPolicy {
            mode: s.mode,
            priority: s.priority,
            auto_join_saved_wifi: None,
            fail_threshold: Some(0),
            recover_threshold: Some(1),
            now_boot_s: 30,
        },
    );
    assert_eq!(s.fail_threshold, 1);
    let (s, _) = reduce(
        &s,
        prb(WanSource::Cellular, ProbeOutcomeKind::NoInternet, 35),
    );
    assert_eq!(s.cellular.health, WanHealth::NoInternet);
    assert_invariants(&s, 35);
}

#[test]
fn quality_aware_demotes_congested_wifi_to_cellular_and_recovers_with_hysteresis() {
    let mut cfg = WanConfig {
        priority: vec![WanSource::Wifi, WanSource::Cellular, WanSource::Ethernet],
        ..Default::default()
    };
    cfg.probe.fail_threshold = 2;
    cfg.probe.recover_threshold = 2;
    cfg.probe.max_rtt_ms = 300;
    cfg.probe.max_loss_pct = 15;
    let s = WanPolicyState::from_config(&cfg);
    let (s, _) = reduce(
        &s,
        WanEvent::SetWifiSaved {
            saved: true,
            now_boot_s: 1,
        },
    );
    let (s, _) = reduce(&s, link(WanSource::Wifi, true, false, 2));
    let (s, _) = reduce(&s, link(WanSource::Cellular, true, false, 3));
    assert_eq!(s.active_wan, Some(WanSource::Wifi));

    // Single high-RTT sample must NOT flip (hysteresis fail_threshold=2)
    let (s, _) = reduce(
        &s,
        prb(
            WanSource::Wifi,
            ProbeOutcomeKind::Reachable { rtt_ms: 420 },
            10,
        ),
    );
    assert_eq!(s.active_wan, Some(WanSource::Wifi));
    assert!(!s.wifi.quality_degraded);

    // Second high-RTT sample triggers quality degradation -> demotes Wi-Fi to Cellular
    let (s, eff) = reduce(
        &s,
        prb(
            WanSource::Wifi,
            ProbeOutcomeKind::Reachable { rtt_ms: 450 },
            20,
        ),
    );
    assert!(s.wifi.quality_degraded);
    assert_eq!(s.wifi.health, WanHealth::Healthy);
    assert_eq!(s.active_wan, Some(WanSource::Cellular));
    assert!(eff.contains(&WanEffect::SetWifiScore(WIFI_SCORE_DEMOTE)));
    assert_eq!(s.wifi.rolling_rtt_ms(), Some(435));
    assert_eq!(s.wifi.probe_loss_pct(), Some(0.0));

    // Marginal RTT (270ms > 80% of 300ms = 240ms) stays degraded
    let (s, _) = reduce(
        &s,
        prb(
            WanSource::Wifi,
            ProbeOutcomeKind::Reachable { rtt_ms: 270 },
            60,
        ),
    );
    assert!(s.wifi.quality_degraded);
    assert_eq!(s.active_wan, Some(WanSource::Cellular));

    // Two clean samples <= 240ms recover Wi-Fi and promote it back once cooldown expires
    let (s, _) = reduce(
        &s,
        prb(
            WanSource::Wifi,
            ProbeOutcomeKind::Reachable { rtt_ms: 45 },
            70,
        ),
    );
    assert!(s.wifi.quality_degraded);
    let (s, eff) = reduce(
        &s,
        prb(
            WanSource::Wifi,
            ProbeOutcomeKind::Reachable { rtt_ms: 40 },
            80,
        ),
    );
    assert!(!s.wifi.quality_degraded);
    assert_eq!(s.active_wan, Some(WanSource::Wifi));
    assert!(eff.contains(&WanEffect::SetWifiScore(WIFI_SCORE_PROMOTE)));
    assert_invariants(&s, 80);
}
