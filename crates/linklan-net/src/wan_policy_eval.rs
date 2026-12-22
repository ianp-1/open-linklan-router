use super::*;

pub fn reduce(state: &WanPolicyState, event: WanEvent) -> (WanPolicyState, Vec<WanEffect>) {
    let mut next = state.clone();
    let mut effects = Vec::new();
    let mut persist = false;
    let now_boot_s;

    match event {
        WanEvent::SetPolicy {
            mode,
            priority,
            auto_join_saved_wifi,
            fail_threshold,
            recover_threshold,
            now_boot_s: t,
        } => {
            now_boot_s = t;
            if (mode == WanMode::EthernetOnly && next.ethernet_role == EthernetRole::LanTether)
                || !is_valid_permutation(priority)
            {
                return (next, effects);
            }
            next.mode = mode;
            next.priority = priority;
            if let Some(aj) = auto_join_saved_wifi {
                next.auto_join_saved_wifi = aj;
            }
            if let Some(ft) = fail_threshold {
                next.fail_threshold = ft.max(1);
            }
            if let Some(rt) = recover_threshold {
                next.recover_threshold = rt.max(1);
            }
            persist = true;
        }
        WanEvent::SetQualityThresholds {
            max_rtt_ms,
            max_loss_pct,
            quality_degrade_enabled,
            now_boot_s: t,
        } => {
            now_boot_s = t;
            next.max_rtt_ms = max_rtt_ms.clamp(
                WanProbeConfig::MIN_MAX_RTT_MS,
                WanProbeConfig::MAX_MAX_RTT_MS,
            );
            next.max_loss_pct = max_loss_pct.clamp(
                WanProbeConfig::MIN_MAX_LOSS_PCT,
                WanProbeConfig::MAX_MAX_LOSS_PCT,
            );
            next.quality_degrade_enabled = quality_degrade_enabled;
            if !quality_degrade_enabled {
                for src in ALL_SOURCES {
                    let st = next.source_mut(src);
                    st.quality_degraded = false;
                    st.quality_fail_streak = 0;
                    st.quality_ok_streak = 0;
                }
            }
            persist = true;
        }
        WanEvent::SetEthernetRole {
            role,
            quiet_ap,
            now_boot_s: t,
        } => {
            now_boot_s = t;
            if role == EthernetRole::LanTether && next.mode == WanMode::EthernetOnly {
                return (next, effects);
            }
            if next.ethernet_role != role {
                next.ethernet_role = role;
                if role == EthernetRole::LanTether {
                    next.ethernet.clear_link(WanHealth::Disabled);
                } else {
                    next.ethernet.health = WanHealth::LinkDown;
                }
                persist = true;
            }
            if let Some(q) = quiet_ap {
                next.ap_quiet = q;
                next.auto_quieted_by_rndis = false;
            }
        }
        WanEvent::SetWifiSaved {
            saved,
            now_boot_s: t,
        } => {
            now_boot_s = t;
            next.wifi_saved = saved;
            if !saved {
                let h = if next.wlan0_enabled {
                    WanHealth::LinkDown
                } else {
                    WanHealth::Disabled
                };
                next.wifi.clear_link(h);
                next.wifi_score = None;
            }
        }
        WanEvent::SetManualScan {
            active,
            now_boot_s: t,
        } => {
            now_boot_s = t;
            next.manual_scan = active;
        }
        WanEvent::EthPlugged {
            plugged,
            now_boot_s: t,
        } => {
            now_boot_s = t;
            next.eth_plugged = plugged;
            if !plugged {
                let h = if next.ethernet_role == EthernetRole::LanTether {
                    WanHealth::Disabled
                } else {
                    WanHealth::LinkDown
                };
                next.ethernet.clear_link(h);
            }
        }
        WanEvent::RndisChanged { up, now_boot_s: t } => {
            now_boot_s = t;
            let was_up = next.rndis_up;
            next.rndis_up = up;
            if up && !was_up && next.quiet_ap_on_rndis && !next.ap_quiet {
                next.ap_quiet = true;
                next.auto_quieted_by_rndis = true;
            } else if !up && was_up && next.auto_quieted_by_rndis {
                next.ap_quiet = false;
                next.auto_quieted_by_rndis = false;
            }
        }
        WanEvent::LinkUp {
            source,
            info,
            now_boot_s: t,
        } => {
            now_boot_s = t;
            if (source == WanSource::Ethernet
                && (next.ethernet_role == EthernetRole::LanTether || !next.eth_plugged))
                || (source == WanSource::Wifi && (!next.wlan0_enabled || !next.wifi_saved))
            {
                return (next, effects);
            }
            let st = next.source_mut(source);
            let was_up = st.link_up;
            if let Some(name) = info.iface {
                st.iface = name;
            }
            st.link_up = true;
            st.ip = info.ip;
            st.dns_servers = info.dns_servers;
            st.has_http_proxy = info.has_http_proxy;
            if info.captive_portal {
                st.reset_health(true, WanHealth::CaptivePortal, info.portal_url);
            } else if info.validated {
                st.reset_health(false, WanHealth::Healthy, None);
            } else if !was_up {
                st.reset_health(false, WanHealth::Unknown, None);
            }
        }
        WanEvent::LinkDown {
            source,
            now_boot_s: t,
        } => {
            now_boot_s = t;
            let h = match source {
                WanSource::Ethernet if next.ethernet_role == EthernetRole::LanTether => {
                    WanHealth::Disabled
                }
                WanSource::Wifi if !next.wlan0_enabled => WanHealth::Disabled,
                _ => WanHealth::LinkDown,
            };
            next.source_mut(source).clear_link(h);
            if source == WanSource::Wifi {
                next.wifi_score = None;
            }
        }
        WanEvent::ProbeResult {
            source,
            outcome,
            at_rfc3339,
            now_boot_s: t,
        } => {
            now_boot_s = t;
            if (source == WanSource::Ethernet && next.ethernet_role == EthernetRole::LanTether)
                || (source == WanSource::Wifi && !next.wlan0_enabled)
                || !next.source(source).link_up
            {
                return (next, effects);
            }
            let fail_threshold = next.fail_threshold.max(1);
            let recover_threshold = next.recover_threshold.max(1);
            let max_rtt_ms = next.max_rtt_ms;
            let max_loss_pct = next.max_loss_pct;
            let quality_degrade_enabled = next.quality_degrade_enabled;
            apply_probe(
                next.source_mut(source),
                outcome,
                at_rfc3339,
                fail_threshold,
                recover_threshold,
                max_rtt_ms,
                max_loss_pct,
                quality_degrade_enabled,
            );
        }
        WanEvent::SetCaptiveAssist {
            enabled,
            ttl_s,
            now_boot_s: t,
        } => {
            now_boot_s = t;
            next.assist_expires_boot_s = if enabled && next.is_active_captive() {
                let ttl = clamp_assist_ttl(ttl_s.unwrap_or(next.captive_assist_default_ttl_s));
                Some(now_boot_s.saturating_add(u64::from(ttl)))
            } else {
                None
            };
        }
        WanEvent::Tick { now_boot_s: t } => now_boot_s = t,
    }

    reconcile(state, &mut next, now_boot_s, persist, &mut effects);
    (next, effects)
}

#[allow(clippy::too_many_arguments)]
fn apply_probe(
    st: &mut SourceState,
    outcome: ProbeOutcomeKind,
    at_rfc3339: String,
    fail_threshold: u32,
    recover_threshold: u32,
    max_rtt_ms: u32,
    max_loss_pct: u8,
    quality_degrade_enabled: bool,
) {
    let fail_thr = fail_threshold.max(1);
    let recover_thr = recover_threshold.max(1);
    st.last_probe_at = Some(at_rfc3339);
    match outcome {
        ProbeOutcomeKind::Reachable { rtt_ms } => {
            st.probe_rtt_ms = Some(rtt_ms);
            st.record_probe_sample(Some(rtt_ms));
            st.fail_streak = 0;
            if st.captive || st.health == WanHealth::CaptivePortal {
                st.reset_health(false, WanHealth::Healthy, None);
                st.probe_window.clear();
                st.record_probe_sample(Some(rtt_ms));
                st.quality_degraded = false;
                st.quality_fail_streak = 0;
                st.quality_ok_streak = 0;
            } else if st.health == WanHealth::NoInternet {
                st.ok_streak = st.ok_streak.saturating_add(1);
                if st.ok_streak >= recover_thr {
                    st.reset_health(false, WanHealth::Healthy, None);
                    st.probe_window.clear();
                    st.record_probe_sample(Some(rtt_ms));
                    st.quality_degraded = false;
                    st.quality_fail_streak = 0;
                    st.quality_ok_streak = 0;
                }
            } else {
                st.health = WanHealth::Healthy;
                st.ok_streak = 0;
            }
            update_quality_hysteresis(
                st,
                Some(rtt_ms),
                fail_thr,
                recover_thr,
                max_rtt_ms,
                max_loss_pct,
                quality_degrade_enabled,
            );
        }
        ProbeOutcomeKind::CaptivePortal { url } => {
            st.probe_rtt_ms = None;
            st.quality_degraded = false;
            st.quality_fail_streak = 0;
            st.quality_ok_streak = 0;
            st.reset_health(true, WanHealth::CaptivePortal, url);
        }
        ProbeOutcomeKind::NoInternet => {
            st.probe_rtt_ms = None;
            st.record_probe_sample(None);
            st.ok_streak = 0;
            if !st.captive && st.health != WanHealth::CaptivePortal {
                st.fail_streak = st.fail_streak.saturating_add(1);
                if st.fail_streak >= fail_thr {
                    st.health = WanHealth::NoInternet;
                    st.fail_streak = 0;
                }
            }
            update_quality_hysteresis(
                st,
                None,
                fail_thr,
                recover_thr,
                max_rtt_ms,
                max_loss_pct,
                quality_degrade_enabled,
            );
        }
    }
}

fn update_quality_hysteresis(
    st: &mut SourceState,
    sample_rtt_ms: Option<u32>,
    fail_thr: u32,
    recover_thr: u32,
    max_rtt_ms: u32,
    max_loss_pct: u8,
    enabled: bool,
) {
    if !enabled {
        st.quality_degraded = false;
        st.quality_fail_streak = 0;
        st.quality_ok_streak = 0;
        return;
    }
    let loss = st.probe_loss_pct().unwrap_or(0.0);
    let rtt_bad = sample_rtt_ms.is_some_and(|r| r > max_rtt_ms);
    let loss_bad = loss > f64::from(max_loss_pct);
    if rtt_bad || loss_bad || sample_rtt_ms.is_none() {
        st.quality_ok_streak = 0;
        st.quality_fail_streak = st.quality_fail_streak.saturating_add(1);
        if st.quality_fail_streak >= fail_thr {
            st.quality_degraded = true;
        }
        return;
    }
    st.quality_fail_streak = 0;
    if st.quality_degraded {
        let recover_rtt = (max_rtt_ms.saturating_mul(80) / 100).max(20);
        let recover_loss = f64::from(max_loss_pct) * 0.5;
        let rtt_ok = sample_rtt_ms.is_some_and(|r| r <= recover_rtt);
        if rtt_ok && loss <= recover_loss {
            st.quality_ok_streak = st.quality_ok_streak.saturating_add(1);
            if st.quality_ok_streak >= recover_thr {
                st.quality_degraded = false;
                st.quality_ok_streak = 0;
            }
        } else {
            st.quality_ok_streak = 0;
        }
    }
}

fn effective_cooldown_s() -> u64 {
    static OVERRIDE: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    (*OVERRIDE.get_or_init(|| {
        std::env::var("LINKLAN_WAN_COOLDOWN_S")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|s| s.clamp(1, 300))
    }))
    .unwrap_or(COOLDOWN_S)
}

fn reconcile(
    prev: &WanPolicyState,
    next: &mut WanPolicyState,
    now_boot_s: u64,
    persist: bool,
    effects: &mut Vec<WanEffect>,
) {
    if next.cooldown_until_boot_s.is_some_and(|u| now_boot_s >= u) {
        next.cooldown_until_boot_s = None;
    }
    if next.assist_expires_boot_s.is_some_and(|e| now_boot_s >= e) {
        next.assist_expires_boot_s = None;
    }

    let target = pick_wan(next);
    let emerg = needs_emergency_switch(next);
    if target != next.active_wan && (emerg || next.cooldown_remaining_s(now_boot_s) == 0) {
        let old = next.active_wan;
        next.active_wan = target;
        if old.is_some() && target.is_some() {
            next.cooldown_until_boot_s = Some(now_boot_s.saturating_add(effective_cooldown_s()));
        }
    }

    let need_wifi = next.wifi_needed();
    next.wlan0_enabled = need_wifi;
    if !need_wifi {
        next.wifi.clear_link(WanHealth::Disabled);
        next.wifi_score = None;
    } else if next.wifi.health == WanHealth::Disabled {
        next.wifi.health = WanHealth::LinkDown;
    }

    if !next.is_active_captive() {
        next.assist_expires_boot_s = None;
    }
    next.doh_captive_bypass = next.is_active_captive() || next.assist_expires_boot_s.is_some();

    if next.ethernet_role != prev.ethernet_role {
        effects.push(WanEffect::SetEthernetRole(next.ethernet_role));
    }
    if next.wlan0_enabled != prev.wlan0_enabled {
        effects.push(WanEffect::SetWifiEnabled(next.wlan0_enabled));
        if next.wlan0_enabled && next.manual_scan {
            effects.push(WanEffect::TriggerWifiScan {
                post_wake_wait: true,
            });
        }
    }
    if next.wlan0_enabled && next.wifi.link_up {
        let desired = if next.active_wan == Some(WanSource::Wifi) {
            WIFI_SCORE_PROMOTE
        } else {
            WIFI_SCORE_DEMOTE
        };
        if next.wifi_score != Some(desired) {
            next.wifi_score = Some(desired);
            effects.push(WanEffect::SetWifiScore(desired));
        }
    }
    if next.doh_captive_bypass != prev.doh_captive_bypass {
        effects.push(WanEffect::SetDohCaptiveBypass(next.doh_captive_bypass));
    }
    if next.ap_quiet != prev.ap_quiet {
        effects.push(WanEffect::SetSoftApEnabled(!next.ap_quiet));
    }
    if persist {
        effects.push(WanEffect::PersistPolicy);
    }

    let prev_snap = ActiveWanSnapshot::from_state(prev);
    let cand_snap = ActiveWanSnapshot::from_state(next);
    if !prev_snap.matches_fields(&cand_snap) {
        next.generation = prev.generation.saturating_add(1);
        effects.push(WanEffect::NotifyWanChanged(ActiveWanSnapshot::from_state(
            next,
        )));
    }
}

pub(super) fn is_valid_permutation(priority: [WanSource; 3]) -> bool {
    let mut seen = [false; 3];
    for s in priority {
        let i = match s {
            WanSource::Ethernet => 0,
            WanSource::Wifi => 1,
            WanSource::Cellular => 2,
        };
        if seen[i] {
            return false;
        }
        seen[i] = true;
    }
    seen == [true, true, true]
}

fn rank(priority: [WanSource; 3], src: WanSource) -> usize {
    if priority[0] == src {
        0
    } else if priority[1] == src {
        1
    } else {
        2
    }
}

pub(super) fn is_allowed_by_mode(src: WanSource, mode: WanMode, eth_role: EthernetRole) -> bool {
    let mode_ok = match mode {
        WanMode::AutoFailover => true,
        WanMode::CellularOnly => src == WanSource::Cellular,
        WanMode::WifiOnly => src == WanSource::Wifi,
        WanMode::EthernetOnly => src == WanSource::Ethernet,
    };
    mode_ok && (src != WanSource::Ethernet || eth_role == EthernetRole::Wan)
}

fn is_link_usable(s: &WanPolicyState, src: WanSource) -> bool {
    is_allowed_by_mode(src, s.mode, s.ethernet_role) && s.source(src).link_up
}

pub fn is_healthy_usable(s: &WanPolicyState, src: WanSource) -> bool {
    let st = s.source(src);
    is_link_usable(s, src) && !st.captive && st.health == WanHealth::Healthy
}

fn is_healthy_quality_ok(s: &WanPolicyState, src: WanSource) -> bool {
    is_healthy_usable(s, src) && !s.source(src).quality_degraded
}

fn is_captive_usable(s: &WanPolicyState, src: WanSource) -> bool {
    let st = s.source(src);
    is_link_usable(s, src) && (st.captive || st.health == WanHealth::CaptivePortal)
}

fn is_no_data_usable(s: &WanPolicyState, src: WanSource) -> bool {
    let st = s.source(src);
    is_link_usable(s, src)
        && !st.captive
        && st.health != WanHealth::Healthy
        && st.health != WanHealth::CaptivePortal
}

fn pick_wan(s: &WanPolicyState) -> Option<WanSource> {
    s.priority
        .into_iter()
        .find(|&w| is_healthy_quality_ok(s, w))
        .or_else(|| s.priority.into_iter().find(|&w| is_healthy_usable(s, w)))
        .or_else(|| s.priority.into_iter().find(|&w| is_captive_usable(s, w)))
        .or_else(|| s.priority.into_iter().find(|&w| is_no_data_usable(s, w)))
}

pub(super) fn higher_healthy_than_wifi(s: &WanPolicyState) -> bool {
    let wr = rank(s.priority, WanSource::Wifi);
    ALL_SOURCES
        .into_iter()
        .any(|w| w != WanSource::Wifi && rank(s.priority, w) < wr && is_healthy_usable(s, w))
}

fn needs_emergency_switch(s: &WanPolicyState) -> bool {
    let Some(cur) = s.active_wan else {
        return true;
    };
    if !is_link_usable(s, cur) {
        return true;
    }
    let st = s.source(cur);
    let cap = st.captive || st.health == WanHealth::CaptivePortal;
    (cap && ALL_SOURCES.into_iter().any(|w| is_healthy_usable(s, w)))
        || (st.health != WanHealth::Healthy
            && !cap
            && ALL_SOURCES
                .into_iter()
                .any(|w| is_healthy_usable(s, w) || is_captive_usable(s, w)))
        || (st.quality_degraded
            && ALL_SOURCES
                .into_iter()
                .any(|w| w != cur && is_healthy_quality_ok(s, w)))
}

#[cfg(test)]
mod boundary_tests {
    use super::*;

    #[test]
    fn exact_max_rtt_ms_boundary_does_not_degrade_quality() {
        let mut st = WanPolicyState::from_config(&WanConfig::default());
        let (s1, _) = reduce(
            &st,
            WanEvent::SetQualityThresholds {
                max_rtt_ms: 250,
                max_loss_pct: 20,
                quality_degrade_enabled: true,
                now_boot_s: 1,
            },
        );
        st = s1;
        let (s2, _) = reduce(
            &st,
            WanEvent::LinkUp {
                source: WanSource::Cellular,
                info: LinkUpInfo {
                    iface: Some("ccmni0".into()),
                    ip: None,
                    dns_servers: Vec::new(),
                    has_http_proxy: false,
                    validated: true,
                    captive_portal: false,
                    portal_url: None,
                },
                now_boot_s: 2,
            },
        );
        st = s2;
        for t in 3..=6 {
            let (next, _) = reduce(
                &st,
                WanEvent::ProbeResult {
                    source: WanSource::Cellular,
                    outcome: ProbeOutcomeKind::Reachable { rtt_ms: 250 },
                    at_rfc3339: "2026-01-01T00:00:00Z".into(),
                    now_boot_s: t,
                },
            );
            st = next;
        }
        assert!(
            !st.source(WanSource::Cellular).quality_degraded,
            "rtt == max_rtt_ms must not degrade quality"
        );
        for t in 7..=10 {
            let (next, _) = reduce(
                &st,
                WanEvent::ProbeResult {
                    source: WanSource::Cellular,
                    outcome: ProbeOutcomeKind::Reachable { rtt_ms: 251 },
                    at_rfc3339: "2026-01-01T00:00:00Z".into(),
                    now_boot_s: t,
                },
            );
            st = next;
        }
        assert!(
            st.source(WanSource::Cellular).quality_degraded,
            "rtt > max_rtt_ms must degrade quality after fail_threshold"
        );
    }
}
