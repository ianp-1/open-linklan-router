use std::collections::VecDeque;

use crate::services::prune_window;

pub const STRANDED_LOCK_SECS: u64 = 60;
pub const ZOMBIE_PROBE_FAIL_THRESHOLD: u32 = 3;
pub const ZOMBIE_ZERO_RX_STALL_SECS: u64 = 60;
pub const WEAK_NR_HOLD_SECS: u64 = 45;
pub const SCG_FLAP_WINDOW_SECS: u64 = 120;
pub const SCG_FLAP_THRESHOLD: usize = 5; // > 4 flaps in 120s
pub const ENDC_PAUSE_COOLDOWN_SECS: u64 = 300; // 5m cooldown
pub const CFUN_WINDOW_SECS: u64 = 3600;
pub const MAX_CFUN_RESETS_PER_HOUR: usize = 3;
pub const CFUN_BACKOFF_STEPS_SECS: [u64; 4] = [30, 120, 600, 1800];
pub const STAGE_COOLDOWN_SECS: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfHealAction {
    L0ClearLocks,
    L1EndcPause,
    L1EndcRestore,
    L2DataBounce,
    L3CfunReset,
}

impl SelfHealAction {
    pub fn stage_number(self) -> u8 {
        match self {
            Self::L0ClearLocks => 1,
            Self::L1EndcPause | Self::L1EndcRestore => 2,
            Self::L2DataBounce => 3,
            Self::L3CfunReset => 4,
        }
    }

    pub fn marker(self) -> &'static str {
        match self {
            Self::L0ClearLocks => "self_heal:L0_clear_locks",
            Self::L1EndcPause => "self_heal:L1_endc_pause",
            Self::L1EndcRestore => "self_heal:L1_endc_restore",
            Self::L2DataBounce => "self_heal:L2_data_bounce",
            Self::L3CfunReset => "self_heal:L3_cfun_reset",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SelfHealInput {
    pub now_boot_s: u64,
    pub airplane_mode: bool,
    pub mobile_data_enabled: bool,
    pub no_service: bool,
    pub rsrp: f64,
    pub nr_attached: bool,
    pub nr_rsrp: Option<f64>,
    pub nr_sinr: Option<f64>,
    pub endc_deactivated: bool,
    pub probe_ok: Option<bool>,
    pub rx_bytes: Option<u64>,
    pub tx_bytes: Option<u64>,
}

#[derive(Debug, Default)]
pub struct SelfHealTracker {
    no_service_since_s: Option<u64>,
    consecutive_probe_fails: u32,
    zero_rx_stall_since_s: Option<u64>,
    last_rx_bytes: Option<u64>,
    last_tx_bytes: Option<u64>,
    weak_nr_since_s: Option<u64>,
    prev_nr_attached: Option<bool>,
    scg_flaps_s: VecDeque<u64>,
    stage: u8,
    last_action_s: u64,
    endc_paused_by_heal_until_s: Option<u64>,
    cfun_timestamps_s: VecDeque<u64>,
    cfun_backoff_idx: usize,
    next_cfun_allowed_s: u64,
}

impl SelfHealTracker {
    pub fn stage(&self) -> u8 {
        self.stage
    }

    /// True once active-SIM L0-L3 recovery has been attempted and reached L3 or hit CFUN rate cap.
    pub fn is_exhausted(&self, now_boot_s: u64) -> bool {
        self.stage >= 4
            || (self.stage >= 3
                && self.cfun_resets_1h(now_boot_s) >= MAX_CFUN_RESETS_PER_HOUR as u8)
    }

    pub fn cfun_resets_1h(&self, now_boot_s: u64) -> u8 {
        self.cfun_timestamps_s
            .iter()
            .filter(|&&ts| now_boot_s.saturating_sub(ts) < CFUN_WINDOW_SECS)
            .count()
            .min(MAX_CFUN_RESETS_PER_HOUR) as u8
    }

    pub fn record_cfun_reset(&mut self, now_boot_s: u64) {
        self.prune_cfun(now_boot_s);
        self.cfun_timestamps_s.push_back(now_boot_s);
        let backoff =
            CFUN_BACKOFF_STEPS_SECS[self.cfun_backoff_idx.min(CFUN_BACKOFF_STEPS_SECS.len() - 1)];
        self.cfun_backoff_idx = (self.cfun_backoff_idx + 1).min(CFUN_BACKOFF_STEPS_SECS.len() - 1);
        self.next_cfun_allowed_s = now_boot_s.saturating_add(backoff);
        self.last_action_s = now_boot_s;
        self.stage = 4;
    }

    pub fn record_action_executed(&mut self, action: SelfHealAction, now_boot_s: u64) {
        self.last_action_s = now_boot_s;
        match action {
            SelfHealAction::L0ClearLocks => {
                self.stage = 1;
            }
            SelfHealAction::L1EndcPause => {
                self.stage = 2;
                self.weak_nr_since_s = None;
                self.scg_flaps_s.clear();
                self.endc_paused_by_heal_until_s =
                    Some(now_boot_s.saturating_add(ENDC_PAUSE_COOLDOWN_SECS));
            }
            SelfHealAction::L1EndcRestore => {
                self.endc_paused_by_heal_until_s = None;
                if self.stage == 2 {
                    self.stage = 0;
                }
            }
            SelfHealAction::L2DataBounce => {
                self.stage = 3;
            }
            SelfHealAction::L3CfunReset => {
                self.endc_paused_by_heal_until_s = None;
                self.record_cfun_reset(now_boot_s);
            }
        }
    }

    fn prune_cfun(&mut self, now_boot_s: u64) {
        prune_window(
            &mut self.cfun_timestamps_s,
            now_boot_s,
            CFUN_WINDOW_SECS,
            false,
        );
    }

    pub fn can_cfun_reset(&mut self, now_boot_s: u64) -> bool {
        self.prune_cfun(now_boot_s);
        self.cfun_timestamps_s.len() < MAX_CFUN_RESETS_PER_HOUR
            && now_boot_s >= self.next_cfun_allowed_s
    }

    /// Evaluate telemetry and decide if a self-healing ladder step should execute.
    pub fn evaluate(&mut self, input: &SelfHealInput) -> Option<SelfHealAction> {
        let now = input.now_boot_s;
        self.prune_cfun(now);

        if input.airplane_mode || !input.mobile_data_enabled {
            self.reset_transient_faults();
            return None;
        }

        // Auto-restore hitless EN-DC pause once the 5m cooldown elapses.
        if let Some(until) = self.endc_paused_by_heal_until_s {
            if now >= until {
                if input.endc_deactivated {
                    return Some(SelfHealAction::L1EndcRestore);
                }
                self.endc_paused_by_heal_until_s = None;
            }
        }

        // 1. Track stranded no-service duration.
        if input.no_service {
            self.no_service_since_s.get_or_insert(now);
        } else {
            self.no_service_since_s = None;
        }
        let stranded_lock = self
            .no_service_since_s
            .is_some_and(|since| now.saturating_sub(since) >= STRANDED_LOCK_SECS);

        // 2. Track zombie PDN (strong RSRP + 3 failed probes OR 0-RX stall with TX activity).
        match input.probe_ok {
            Some(true) => {
                self.consecutive_probe_fails = 0;
                if !input.no_service {
                    self.stage = 0;
                    self.cfun_backoff_idx = 0;
                }
            }
            Some(false) => {
                self.consecutive_probe_fails = self.consecutive_probe_fails.saturating_add(1);
            }
            None => {}
        }

        let mut zero_rx_stall = false;
        if let (Some(rx), Some(tx)) = (input.rx_bytes, input.tx_bytes) {
            if let (Some(prx), Some(ptx)) = (self.last_rx_bytes, self.last_tx_bytes) {
                if rx == prx && tx > ptx {
                    self.zero_rx_stall_since_s.get_or_insert(now);
                } else if rx > prx {
                    self.zero_rx_stall_since_s = None;
                }
            }
            self.last_rx_bytes = Some(rx);
            self.last_tx_bytes = Some(tx);
            zero_rx_stall = self
                .zero_rx_stall_since_s
                .is_some_and(|since| now.saturating_sub(since) >= ZOMBIE_ZERO_RX_STALL_SECS);
        }

        let strong_signal = input.rsrp.is_finite() && input.rsrp >= -105.0 && input.rsrp < 0.0;
        let zombie_pdn = !input.no_service
            && strong_signal
            && (self.consecutive_probe_fails >= ZOMBIE_PROBE_FAIL_THRESHOLD || zero_rx_stall);

        // 3. Track parasitic/flapping weak NR SCG.
        prune_window(&mut self.scg_flaps_s, now, SCG_FLAP_WINDOW_SECS, true);
        if let Some(prev) = self.prev_nr_attached {
            if prev != input.nr_attached {
                self.scg_flaps_s.push_back(now);
            }
        }
        self.prev_nr_attached = Some(input.nr_attached);

        let nr_weak_now = input.nr_attached
            && (input.nr_rsrp.is_some_and(|v| v < -118.0)
                || input.nr_sinr.is_some_and(|v| v < -3.0));
        if nr_weak_now {
            self.weak_nr_since_s.get_or_insert(now);
        } else {
            self.weak_nr_since_s = None;
        }
        let parasitic_nr = !input.endc_deactivated
            && self.endc_paused_by_heal_until_s.is_none()
            && (self
                .weak_nr_since_s
                .is_some_and(|since| now.saturating_sub(since) >= WEAK_NR_HOLD_SECS)
                || self.scg_flaps_s.len() >= SCG_FLAP_THRESHOLD);

        if now.saturating_sub(self.last_action_s) < STAGE_COOLDOWN_SECS && self.last_action_s > 0 {
            return None;
        }

        // Parasitic NR SCG jumps directly to L1 hitless EN-DC pause.
        if parasitic_nr && !stranded_lock && !zombie_pdn {
            return Some(SelfHealAction::L1EndcPause);
        }

        if !stranded_lock && !zombie_pdn {
            return None;
        }

        // Escalation ladder: L0 -> L1 -> L2 -> L3 (capped <= 3/hr with exponential backoff).
        match self.stage {
            0 => Some(SelfHealAction::L0ClearLocks),
            1 => {
                if !input.endc_deactivated && self.endc_paused_by_heal_until_s.is_none() {
                    Some(SelfHealAction::L1EndcPause)
                } else {
                    Some(SelfHealAction::L2DataBounce)
                }
            }
            2 => Some(SelfHealAction::L2DataBounce),
            _ => {
                if self.can_cfun_reset(now) {
                    Some(SelfHealAction::L3CfunReset)
                } else {
                    None
                }
            }
        }
    }

    fn reset_transient_faults(&mut self) {
        self.no_service_since_s = None;
        self.consecutive_probe_fails = 0;
        self.zero_rx_stall_since_s = None;
        self.weak_nr_since_s = None;
        self.scg_flaps_s.clear();
        self.stage = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input(t: u64) -> SelfHealInput {
        SelfHealInput {
            now_boot_s: t,
            airplane_mode: false,
            mobile_data_enabled: true,
            no_service: false,
            rsrp: -88.0,
            nr_attached: true,
            nr_rsrp: Some(-95.0),
            nr_sinr: Some(12.0),
            endc_deactivated: false,
            probe_ok: Some(true),
            rx_bytes: Some(1000),
            tx_bytes: Some(500),
        }
    }

    #[test]
    fn suppresses_when_airplane_or_data_off() {
        let mut tracker = SelfHealTracker::default();
        let mut inp = base_input(100);
        inp.no_service = true;
        inp.airplane_mode = true;
        assert_eq!(tracker.evaluate(&inp), None);
        inp.now_boot_s = 200;
        assert_eq!(tracker.evaluate(&inp), None);
    }

    #[test]
    fn detects_parasitic_nr_and_restores_after_cooldown() {
        let mut tracker = SelfHealTracker::default();
        let mut inp = base_input(100);
        inp.nr_rsrp = Some(-121.0);
        assert_eq!(tracker.evaluate(&inp), None);
        inp.now_boot_s = 145;
        assert_eq!(tracker.evaluate(&inp), Some(SelfHealAction::L1EndcPause));
        tracker.record_action_executed(SelfHealAction::L1EndcPause, 145);

        inp.endc_deactivated = true;
        inp.nr_attached = false;
        inp.now_boot_s = 145 + ENDC_PAUSE_COOLDOWN_SECS;
        assert_eq!(tracker.evaluate(&inp), Some(SelfHealAction::L1EndcRestore));
    }

    #[test]
    fn escalates_l0_to_l3_and_enforces_hard_cfun_cap_of_three_per_hour() {
        let mut tracker = SelfHealTracker::default();
        let mut inp = base_input(100);
        inp.probe_ok = Some(false);
        assert_eq!(tracker.evaluate(&inp), None);
        inp.now_boot_s = 110;
        assert_eq!(tracker.evaluate(&inp), None);
        inp.now_boot_s = 120;
        assert_eq!(tracker.evaluate(&inp), Some(SelfHealAction::L0ClearLocks));
        tracker.record_action_executed(SelfHealAction::L0ClearLocks, 120);

        inp.now_boot_s = 155;
        assert_eq!(tracker.evaluate(&inp), Some(SelfHealAction::L1EndcPause));
        tracker.record_action_executed(SelfHealAction::L1EndcPause, 155);

        inp.endc_deactivated = true;
        inp.now_boot_s = 190;
        assert_eq!(tracker.evaluate(&inp), Some(SelfHealAction::L2DataBounce));
        tracker.record_action_executed(SelfHealAction::L2DataBounce, 190);

        // 1st CFUN reset -> next backoff 30s
        inp.now_boot_s = 225;
        assert_eq!(tracker.evaluate(&inp), Some(SelfHealAction::L3CfunReset));
        tracker.record_action_executed(SelfHealAction::L3CfunReset, 225);
        assert_eq!(tracker.cfun_resets_1h(225), 1);

        // 2nd CFUN reset blocked during 30s backoff, allowed after
        inp.now_boot_s = 250;
        assert_eq!(tracker.evaluate(&inp), None);
        inp.now_boot_s = 260;
        assert_eq!(tracker.evaluate(&inp), Some(SelfHealAction::L3CfunReset));
        tracker.record_action_executed(SelfHealAction::L3CfunReset, 260);
        assert_eq!(tracker.cfun_resets_1h(260), 2);

        // 3rd CFUN reset allowed after 2m (120s) backoff
        inp.now_boot_s = 390;
        assert_eq!(tracker.evaluate(&inp), Some(SelfHealAction::L3CfunReset));
        tracker.record_action_executed(SelfHealAction::L3CfunReset, 390);
        assert_eq!(tracker.cfun_resets_1h(390), 3);

        // 4th CFUN reset strictly blocked within the 1h window even after 10m backoff!
        inp.endc_deactivated = false;
        inp.now_boot_s = 1100;
        assert_eq!(tracker.evaluate(&inp), None);
        assert_eq!(tracker.cfun_resets_1h(1100), 3);
    }
}
