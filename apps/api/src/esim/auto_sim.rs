use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::clock::{boottime_secs, now_rfc3339};
use crate::error::AppResult;
use crate::modem::rf_auto::arbitrator::ArbitratorOwner;
use crate::modem::ModemService;
use crate::redact::LogRing;
use crate::services::prune_window;
use crate::types::{
    AutoSimPolicyConfig, AutoSimPolicyResponse, AutoSimPolicyStatus, EsimProfileMetadata,
    UpdateApnRequest,
};

use super::metadata::EsimMetadataStore;

const SWITCH_WINDOW_SECS: u64 = 3600;
const HARD_MAX_SWITCHES_PER_HOUR: usize = 2;
pub const DEFAULT_CONGESTION_RTT_MS: u32 = 400;
pub const CONGESTION_WITH_DEGRADED_RF_RTT_MS: u32 = 250;
pub const DEGRADED_SINR_CONGESTION_DB: f64 = 2.0;
pub const DEGRADED_RSRQ_CONGESTION_DB: f64 = -14.0;

#[derive(Debug, Clone, Default)]
pub struct AutoSimEvalInput {
    pub now_boot_s: u64,
    pub active_slot: u8,
    pub airplane_mode: bool,
    pub mobile_data_enabled: bool,
    pub esim_locked: bool,
    pub wan_healthy: bool,
    pub self_heal_exhausted: bool,
    pub rsrp: f64,
    pub sinr: f64,
    pub rsrq: Option<f64>,
    pub last_rtt_ms: Option<u32>,
    pub congestion_rtt_threshold_ms: Option<u32>,
    pub serving_mcc: Option<String>,
    pub cellular_monthly_used_mb: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoSimDecision {
    pub target_slot: u8,
    pub target_profile_key: Option<String>,
    pub bound_apn: Option<String>,
    pub reason: String,
}

#[derive(Debug, Default)]
struct AutoSimTracker {
    switch_timestamps_s: VecDeque<u64>,
    last_switch_boot_s: Option<u64>,
    last_switch_at: Option<String>,
    last_switch_reason: Option<String>,
    poor_rf_since_s: Option<u64>,
    congestion_since_s: Option<u64>,
    mcc_candidate: Option<(String, u64)>,
    last_serving_mcc: Option<String>,
    last_active_slot: u8,
    last_self_heal_exhausted: bool,
}

fn build_decision(
    target_slot: u8,
    meta: Option<&EsimProfileMetadata>,
    reason: impl Into<String>,
) -> AutoSimDecision {
    AutoSimDecision {
        target_slot,
        target_profile_key: meta.map(|p| p.profile_key.clone()),
        bound_apn: meta.and_then(|p| p.bound_apn.clone()),
        reason: reason.into(),
    }
}

impl AutoSimTracker {
    fn prune(&mut self, now_boot_s: u64) {
        prune_window(
            &mut self.switch_timestamps_s,
            now_boot_s,
            SWITCH_WINDOW_SECS,
            false,
        );
    }

    fn switches_last_hour(&self, now_boot_s: u64) -> u8 {
        self.switch_timestamps_s
            .iter()
            .filter(|&&ts| now_boot_s.saturating_sub(ts) < SWITCH_WINDOW_SECS)
            .count()
            .min(HARD_MAX_SWITCHES_PER_HOUR) as u8
    }

    fn dwell_remaining_s(&self, cfg: &AutoSimPolicyConfig, now_boot_s: u64) -> u64 {
        let Some(last) = self.last_switch_boot_s else {
            return 0;
        };
        last.saturating_add(cfg.dwell_s).saturating_sub(now_boot_s)
    }

    fn record_switch(&mut self, now_boot_s: u64, reason: String) {
        self.prune(now_boot_s);
        self.switch_timestamps_s.push_back(now_boot_s);
        self.last_switch_boot_s = Some(now_boot_s);
        self.last_switch_at = Some(now_rfc3339());
        self.last_switch_reason = Some(reason);
        self.poor_rf_since_s = None;
        self.congestion_since_s = None;
        self.mcc_candidate = None;
    }

    /// Pure deterministic state-machine evaluation matching `formal/RfAndSimAutonomy.tla`:
    /// - Strictly yields when `esim_locked` is true (`EsimMutualExclusion`).
    /// - Never performs dead-WAN failover before `self_heal_exhausted` (`FailoverAfterSelfHeal`).
    /// - Enforces hard rolling-hour rate cap (`<= 2/hr`, `BoundedSimSwitchRate`) + dwell cooldown.
    pub fn evaluate(
        &mut self,
        cfg: &AutoSimPolicyConfig,
        profiles: &[EsimProfileMetadata],
        input: &AutoSimEvalInput,
    ) -> Option<AutoSimDecision> {
        let now = input.now_boot_s;
        self.prune(now);
        self.last_active_slot = input.active_slot;
        self.last_serving_mcc = input.serving_mcc.clone();
        self.last_self_heal_exhausted = input.self_heal_exhausted;

        if !cfg.enabled || input.airplane_mode || !input.mobile_data_enabled || input.esim_locked {
            self.poor_rf_since_s = None;
            self.congestion_since_s = None;
            return None;
        }

        let max_per_hr = usize::from(cfg.max_switches_per_hour).min(HARD_MAX_SWITCHES_PER_HOUR);
        if self.switch_timestamps_s.len() >= max_per_hr {
            return None;
        }
        if self.dwell_remaining_s(cfg, now) > 0 {
            return None;
        }

        let active_meta = profiles.iter().find(|p| p.slot == input.active_slot);
        let alternate_slot = if input.active_slot == 0 { 1 } else { 0 };
        let alternate_meta = pick_candidate_profile(
            profiles,
            alternate_slot,
            input.serving_mcc.as_deref(),
            cfg.roaming_guard_enabled,
        );

        // Trigger 1: Dead WAN strictly AFTER active-SIM L0-L3 self-heal exhausted.
        if cfg.failover_on_dead_wan && !input.wan_healthy && input.self_heal_exhausted {
            return Some(build_decision(
                alternate_slot,
                alternate_meta,
                "dead_wan_after_self_heal_exhausted",
            ));
        }

        // Trigger 2: Per-profile monthly quota >= threshold (e.g. 95% / 100%).
        if let (Some(pct), Some(cur)) = (cfg.failover_on_quota_pct, active_meta) {
            if let Some(limit_mb) = cur.monthly_quota_mb.filter(|&l| l > 0) {
                let used = cur.used_mb.max(input.cellular_monthly_used_mb);
                let threshold_mb = (limit_mb.saturating_mul(u64::from(pct))) / 100;
                if used >= threshold_mb {
                    if let Some(cand) = alternate_meta {
                        let cand_ok = cand
                            .monthly_quota_mb
                            .filter(|&l| l > 0)
                            .is_none_or(|l| cand.used_mb < (l * u64::from(pct)) / 100);
                        if cand_ok {
                            return Some(build_decision(
                                cand.slot,
                                Some(cand),
                                format!("quota_threshold_{pct}pct"),
                            ));
                        }
                    }
                }
            }
        }

        // Trigger 3: Sustained unusable RF (RSRP < threshold OR SINR < threshold for poor_rf_dwell_s)
        // or sustained severe tower congestion (high RTT alone, or elevated RTT + degraded SINR/RSRQ).
        if cfg.failover_on_poor_rf {
            let rf_bad = (input.rsrp.is_finite() && input.rsrp < cfg.poor_rf_rsrp_dbm)
                || (input.sinr.is_finite() && input.sinr < cfg.poor_rf_sinr_db);
            if rf_bad {
                let since = *self.poor_rf_since_s.get_or_insert(now);
                if now.saturating_sub(since) >= cfg.poor_rf_dwell_s {
                    return Some(build_decision(
                        alternate_slot,
                        alternate_meta,
                        "sustained_poor_rf",
                    ));
                }
            } else {
                self.poor_rf_since_s = None;
            }

            let severe_rtt_ms = input
                .congestion_rtt_threshold_ms
                .unwrap_or(DEFAULT_CONGESTION_RTT_MS)
                .max(100);
            let degraded_rf = (input.sinr.is_finite() && input.sinr < DEGRADED_SINR_CONGESTION_DB)
                || input
                    .rsrq
                    .is_some_and(|q| q.is_finite() && q <= DEGRADED_RSRQ_CONGESTION_DB);
            let congested = input.wan_healthy
                && input.last_rtt_ms.is_some_and(|rtt| {
                    rtt > severe_rtt_ms
                        || (degraded_rf
                            && rtt > CONGESTION_WITH_DEGRADED_RF_RTT_MS.min(severe_rtt_ms))
                });
            if congested {
                let since = *self.congestion_since_s.get_or_insert(now);
                if now.saturating_sub(since) >= cfg.poor_rf_dwell_s {
                    return Some(build_decision(
                        alternate_slot,
                        alternate_meta,
                        "sustained_congestion",
                    ));
                }
            } else {
                self.congestion_since_s = None;
            }
        } else {
            self.poor_rf_since_s = None;
            self.congestion_since_s = None;
        }

        // Trigger 4: Opt-in country/MCC arrival (10-15m dwell to avoid border ping-pong).
        if cfg.country_mcc_auto_switch {
            if let Some(ref mcc) = input.serving_mcc {
                let local_target = profiles
                    .iter()
                    .filter(|p| p.country_mcc.as_deref() == Some(mcc.as_str()))
                    .min_by_key(|p| p.priority);
                if let Some(target) = local_target {
                    let active_matches =
                        active_meta.and_then(|a| a.country_mcc.as_deref()) == Some(mcc.as_str());
                    if !active_matches && target.slot != input.active_slot {
                        let since = match &self.mcc_candidate {
                            Some((prev_mcc, since)) if prev_mcc == mcc => *since,
                            _ => {
                                self.mcc_candidate = Some((mcc.clone(), now));
                                now
                            }
                        };
                        if now.saturating_sub(since) >= cfg.country_mcc_dwell_s {
                            return Some(build_decision(
                                target.slot,
                                Some(target),
                                format!("country_mcc_arrival_{mcc}"),
                            ));
                        }
                    } else {
                        self.mcc_candidate = None;
                    }
                } else {
                    self.mcc_candidate = None;
                }
            }
        }

        None
    }
}

fn pick_candidate_profile<'a>(
    profiles: &'a [EsimProfileMetadata],
    preferred_slot: u8,
    serving_mcc: Option<&str>,
    roaming_guard: bool,
) -> Option<&'a EsimProfileMetadata> {
    let mut cands: Vec<&EsimProfileMetadata> = profiles
        .iter()
        .filter(|p| p.slot == preferred_slot)
        .filter(|p| {
            if !roaming_guard {
                return true;
            }
            match (p.country_mcc.as_deref(), serving_mcc) {
                (Some(pmcc), Some(smcc)) if pmcc != smcc => p.roaming_allowed,
                _ => true,
            }
        })
        .collect();
    cands.sort_by_key(|p| p.priority);
    cands.into_iter().next()
}

pub fn extract_mcc_from_plmn(plmn: Option<&str>) -> Option<String> {
    let raw = plmn?.trim();
    if raw.len() >= 3 && raw.as_bytes()[..3].iter().all(u8::is_ascii_digit) {
        Some(raw[..3].to_string())
    } else {
        None
    }
}

#[derive(Clone)]
pub struct AutoSimEngine {
    metadata: EsimMetadataStore,
    logs: LogRing,
    tracker: Arc<Mutex<AutoSimTracker>>,
}

impl AutoSimEngine {
    pub fn new(metadata: EsimMetadataStore, logs: LogRing) -> Self {
        Self {
            metadata,
            logs,
            tracker: Arc::new(Mutex::new(AutoSimTracker::default())),
        }
    }

    pub fn metadata(&self) -> &EsimMetadataStore {
        &self.metadata
    }

    pub fn response(&self, esim_locked: bool) -> AutoSimPolicyResponse {
        let cfg = self.metadata.get_policy();
        let now = boottime_secs();
        let g = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        let active_profile_key = self
            .metadata
            .active_profile_for_slot(g.last_active_slot)
            .map(|p| p.profile_key);
        AutoSimPolicyResponse {
            status: AutoSimPolicyStatus {
                active_slot: g.last_active_slot,
                active_profile_key,
                serving_mcc: g.last_serving_mcc.clone(),
                switches_last_hour: g.switches_last_hour(now),
                dwell_remaining_s: g.dwell_remaining_s(&cfg, now),
                last_switch_at: g.last_switch_at.clone(),
                last_switch_reason: g.last_switch_reason.clone(),
                paused_by_esim_lock: esim_locked,
                self_heal_exhausted: g.last_self_heal_exhausted,
            },
            config: cfg,
        }
    }

    pub async fn update_policy(
        &self,
        cfg: AutoSimPolicyConfig,
        esim_locked: bool,
    ) -> AppResult<AutoSimPolicyResponse> {
        self.metadata.set_policy(cfg).await?;
        Ok(self.response(esim_locked))
    }

    /// Background tick called from the 10s slow loop; returns `Some((from_slot, to_slot, reason))`
    /// whenever an automatic SIM switch executes so callers can emit alerts and event markers.
    pub async fn tick(
        &self,
        modem: &ModemService,
        wan_healthy: bool,
        cellular_monthly_used_mb: u64,
    ) -> Option<(u8, u8, String)> {
        let now = boottime_secs();
        let snap = modem.snapshot().await;
        let arb = modem.rf_auto().arbitrator();
        let esim_locked = arb.is_esim_locked();
        let self_heal_exhausted = modem.rf_auto().is_self_heal_exhausted();
        let last_rtt_ms = modem.rf_auto().last_rtt_ms();
        let serving_mcc = extract_mcc_from_plmn(snap.serving_plmn.as_deref());
        let cfg = self.metadata.get_policy();
        let profiles = self.metadata.list().profiles;

        let decision = {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            tr.evaluate(
                &cfg,
                &profiles,
                &AutoSimEvalInput {
                    now_boot_s: now,
                    active_slot: snap.sim_slot,
                    airplane_mode: snap.airplane_mode,
                    mobile_data_enabled: snap.mobile_data_enabled,
                    esim_locked,
                    wan_healthy,
                    self_heal_exhausted,
                    rsrp: snap.rsrp,
                    sinr: snap.sinr,
                    rsrq: (snap.rsrq.is_finite() && snap.rsrq < 0.0).then_some(snap.rsrq),
                    last_rtt_ms,
                    congestion_rtt_threshold_ms: None,
                    serving_mcc,
                    cellular_monthly_used_mb,
                },
            )
        }?;

        // Strictly acquire ModemControlArbitrator::AutoSimHook (always yields to EsimLockGuard).
        let _permit = match arb.try_acquire(ArbitratorOwner::AutoSimHook) {
            Ok(p) => p,
            Err(e) => {
                self.logs.push(
                    "INFO",
                    "esim::auto_sim",
                    &format!("deferring auto-SIM switch ({}): {e}", decision.reason),
                );
                return None;
            }
        };

        let from_slot = snap.sim_slot;
        match modem.set_sim_slot(decision.target_slot).await {
            Ok(_) => {
                if let Some(ref apn_name) = decision.bound_apn {
                    let apn_label = decision
                        .target_profile_key
                        .as_deref()
                        .and_then(|key| profiles.iter().find(|p| p.profile_key == key))
                        .map(|p| p.label.clone())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| format!("Auto-{}", decision.target_slot));
                    let _ = modem
                        .update_apn(UpdateApnRequest {
                            id: None,
                            name: apn_label,
                            apn: apn_name.clone(),
                            protocol: "IPV4V6".into(),
                            roaming_protocol: "IPV4V6".into(),
                            apn_type: "default".into(),
                            mtu: None,
                            user: None,
                            password: None,
                            auth_type: None,
                            proxy: None,
                            port: None,
                            mcc: None,
                            mnc: None,
                        })
                        .await;
                }
                {
                    let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
                    tr.record_switch(now, decision.reason.clone());
                    tr.last_active_slot = decision.target_slot;
                }
                modem.rf_auto().push_event_marker(format!(
                    "sim:slot{}->slot{}:{}",
                    from_slot, decision.target_slot, decision.reason
                ));
                self.logs.push(
                    "INFO",
                    "esim::auto_sim",
                    &format!(
                        "auto-switched SIM slot {} -> {} (reason={})",
                        from_slot, decision.target_slot, decision.reason
                    ),
                );
                Some((from_slot, decision.target_slot, decision.reason))
            }
            Err(e) => {
                self.logs.push(
                    "WARN",
                    "esim::auto_sim",
                    &format!(
                        "auto-SIM switch {} -> {} failed: {e}",
                        from_slot, decision.target_slot
                    ),
                );
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_profile(
        key: &str,
        slot: u8,
        mcc: &str,
        roaming: bool,
        quota_mb: Option<u64>,
    ) -> EsimProfileMetadata {
        EsimProfileMetadata {
            profile_key: key.into(),
            label: key.into(),
            carrier: None,
            country_mcc: Some(mcc.into()),
            roaming_allowed: roaming,
            monthly_quota_mb: quota_mb,
            billing_day: Some(1),
            expires_at: None,
            priority: 100,
            bound_apn: Some("internet".into()),
            slot,
            used_mb: 0,
            updated_at: "2026-12-20T00:00:00.000Z".into(),
        }
    }

    fn base_input(t: u64) -> AutoSimEvalInput {
        AutoSimEvalInput {
            now_boot_s: t,
            active_slot: 0,
            airplane_mode: false,
            mobile_data_enabled: true,
            esim_locked: false,
            wan_healthy: true,
            self_heal_exhausted: false,
            rsrp: -90.0,
            sinr: 12.0,
            rsrq: Some(-9.0),
            last_rtt_ms: None,
            congestion_rtt_threshold_ms: None,
            serving_mcc: Some("310".into()),
            cellular_monthly_used_mb: 100,
        }
    }

    #[test]
    fn enforces_self_heal_exhaustion_esim_lock_dwell_and_rate_cap() {
        let mut tr = AutoSimTracker::default();
        let cfg = AutoSimPolicyConfig {
            enabled: true,
            dwell_s: 1800,
            max_switches_per_hour: 2,
            ..Default::default()
        };
        let profiles = vec![
            mk_profile("p_us", 0, "310", false, Some(10_000)),
            mk_profile("p_alt", 1, "310", true, Some(10_000)),
        ];

        // Dead WAN BEFORE self-heal exhausted -> MUST NOT switch (FailoverAfterSelfHeal).
        let mut inp = base_input(100);
        inp.wan_healthy = false;
        inp.self_heal_exhausted = false;
        assert_eq!(tr.evaluate(&cfg, &profiles, &inp), None);

        // Dead WAN while eSIM lock held -> MUST NOT switch (EsimMutualExclusion).
        inp.self_heal_exhausted = true;
        inp.esim_locked = true;
        assert_eq!(tr.evaluate(&cfg, &profiles, &inp), None);

        // Self-heal exhausted & eSIM idle -> switches slot 0 -> 1 with bound APN.
        inp.esim_locked = false;
        let d1 = tr.evaluate(&cfg, &profiles, &inp).unwrap();
        assert_eq!(d1.target_slot, 1);
        assert_eq!(d1.bound_apn.as_deref(), Some("internet"));
        tr.record_switch(100, d1.reason);

        // Within 30m dwell -> blocked.
        inp.active_slot = 1;
        inp.now_boot_s = 100 + 1799;
        assert_eq!(tr.evaluate(&cfg, &profiles, &inp), None);

        // After 30m dwell -> 2nd switch allowed.
        inp.now_boot_s = 100 + 1800;
        let d2 = tr.evaluate(&cfg, &profiles, &inp).unwrap();
        assert_eq!(d2.target_slot, 0);
        tr.record_switch(inp.now_boot_s, d2.reason);

        // 3rd switch within rolling 1h window -> strictly blocked (MaxSimSwitchesPerWindow = 2).
        inp.active_slot = 0;
        inp.now_boot_s = 100 + 3599;
        assert_eq!(tr.evaluate(&cfg, &profiles, &inp), None);
    }

    #[test]
    fn quota_poor_rf_and_mcc_arrival_dwell_work() {
        let mut tr = AutoSimTracker::default();
        let cfg = AutoSimPolicyConfig {
            enabled: true,
            failover_on_quota_pct: Some(95),
            failover_on_poor_rf: true,
            poor_rf_dwell_s: 120,
            country_mcc_auto_switch: true,
            country_mcc_dwell_s: 600,
            dwell_s: 300,
            ..Default::default()
        };
        let profiles = vec![
            mk_profile("p_us", 0, "310", false, Some(1000)),
            mk_profile("p_uk", 1, "234", true, Some(5000)),
        ];

        // Quota >= 95% switches to alternate profile.
        let mut inp = base_input(1000);
        inp.cellular_monthly_used_mb = 960;
        let d = tr.evaluate(&cfg, &profiles, &inp).unwrap();
        assert_eq!(d.target_slot, 1);
        assert_eq!(d.reason, "quota_threshold_95pct");

        // Poor RF requires sustained dwell.
        let mut tr_rf = AutoSimTracker::default();
        let mut inp_rf = base_input(1000);
        inp_rf.rsrp = -122.0;
        assert_eq!(tr_rf.evaluate(&cfg, &profiles, &inp_rf), None);
        inp_rf.now_boot_s = 1119;
        assert_eq!(tr_rf.evaluate(&cfg, &profiles, &inp_rf), None);
        inp_rf.now_boot_s = 1120;
        assert_eq!(
            tr_rf.evaluate(&cfg, &profiles, &inp_rf).unwrap().reason,
            "sustained_poor_rf"
        );

        // Country MCC arrival requires 600s border-ping-pong dwell.
        let mut tr_mcc = AutoSimTracker::default();
        let mut inp_mcc = base_input(2000);
        inp_mcc.serving_mcc = Some("234".into());
        assert_eq!(tr_mcc.evaluate(&cfg, &profiles, &inp_mcc), None);
        inp_mcc.now_boot_s = 2599;
        assert_eq!(tr_mcc.evaluate(&cfg, &profiles, &inp_mcc), None);
        inp_mcc.now_boot_s = 2600;
        let d_mcc = tr_mcc.evaluate(&cfg, &profiles, &inp_mcc).unwrap();
        assert_eq!(d_mcc.target_slot, 1);
        assert_eq!(d_mcc.reason, "country_mcc_arrival_234");
    }

    #[test]
    fn congestion_aware_failover_respects_dwell_rf_context_esim_and_rate_cap() {
        let cfg = AutoSimPolicyConfig {
            enabled: true,
            failover_on_poor_rf: true,
            poor_rf_dwell_s: 120,
            dwell_s: 600,
            max_switches_per_hour: 2,
            ..Default::default()
        };
        let profiles = vec![
            mk_profile("p_us", 0, "310", false, Some(10_000)),
            mk_profile("p_alt", 1, "310", true, Some(10_000)),
        ];

        // Live LA7-5G congestion profile: RSRP -99, RSRQ -15, SINR -1, RTT 280ms.
        let mut tr = AutoSimTracker::default();
        let mut inp = base_input(1000);
        inp.rsrp = -99.0;
        inp.rsrq = Some(-15.0);
        inp.sinr = -1.0;
        inp.last_rtt_ms = Some(280);
        assert_eq!(tr.evaluate(&cfg, &profiles, &inp), None);
        inp.now_boot_s = 1119;
        assert_eq!(tr.evaluate(&cfg, &profiles, &inp), None);
        inp.now_boot_s = 1120;
        let d1 = tr.evaluate(&cfg, &profiles, &inp).unwrap();
        assert_eq!(d1.target_slot, 1);
        assert_eq!(d1.reason, "sustained_congestion");
        tr.record_switch(inp.now_boot_s, d1.reason);

        // Within switch dwell -> blocked even under severe 600ms RTT.
        inp.active_slot = 1;
        inp.last_rtt_ms = Some(600);
        inp.now_boot_s = 1120 + 599;
        assert_eq!(tr.evaluate(&cfg, &profiles, &inp), None);

        // After dwell, severe RTT (> 400ms) triggers 2nd switch even with healthy RF.
        inp.rsrp = -85.0;
        inp.rsrq = Some(-8.0);
        inp.sinr = 15.0;
        inp.now_boot_s = 1120 + 600;
        assert_eq!(tr.evaluate(&cfg, &profiles, &inp), None);
        inp.now_boot_s = 1120 + 720;
        let d2 = tr.evaluate(&cfg, &profiles, &inp).unwrap();
        assert_eq!(d2.target_slot, 0);
        assert_eq!(d2.reason, "sustained_congestion");
        tr.record_switch(inp.now_boot_s, d2.reason);

        // 3rd switch within rolling hour -> strictly blocked by hard cap <= 2/hr.
        inp.active_slot = 0;
        inp.now_boot_s = 1120 + 720 + 720;
        assert_eq!(tr.evaluate(&cfg, &profiles, &inp), None);

        // Moderate RTT (280ms) on healthy RF does NOT trigger false failover.
        let mut tr_clean = AutoSimTracker::default();
        let mut inp_clean = base_input(5000);
        inp_clean.last_rtt_ms = Some(280);
        assert_eq!(tr_clean.evaluate(&cfg, &profiles, &inp_clean), None);
        inp_clean.now_boot_s = 5300;
        assert_eq!(tr_clean.evaluate(&cfg, &profiles, &inp_clean), None);

        // Dead WAN before self-heal exhausted does NOT trigger congestion failover.
        let mut tr_dead = AutoSimTracker::default();
        let mut inp_dead = base_input(6000);
        inp_dead.wan_healthy = false;
        inp_dead.self_heal_exhausted = false;
        inp_dead.last_rtt_ms = Some(600);
        assert_eq!(tr_dead.evaluate(&cfg, &profiles, &inp_dead), None);
        inp_dead.now_boot_s = 6300;
        assert_eq!(tr_dead.evaluate(&cfg, &profiles, &inp_dead), None);
    }
}
