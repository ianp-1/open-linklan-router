pub mod arbitrator;
pub mod optimizer;
pub mod rf_map;
pub mod rollback;
pub mod score;
pub mod self_heal;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::sync::{Notify, RwLock};

use linklan_modem::parser::{encode_e5gopt, parse_epbseh_read};

use self::arbitrator::{ArbitratorOwner, ModemControlArbitrator};
use self::optimizer::{
    decode_supported_bands, plan_preset_bands, IdleSweepTracker, PassiveSweepInput,
};
use self::rf_map::{hash_tower_key, tower_hash_prefix, MobilityTracker, RfMapStore};
use self::rollback::{PendingRfRollback, RollbackStore};
use self::self_heal::{SelfHealAction, SelfHealInput, SelfHealTracker};
use super::at_cmds::ModemService;
use super::rild::{PriorityLane, RildClient};
use super::{EpbsehMasks, CELLULAR_IFACES, USER_TIMEOUT};
use crate::clock::{boottime_secs, now_rfc3339, now_unix_secs};
use crate::error::{AppError, AppResult};
use crate::net::wan::policy::ProbeOutcomeKind;
use crate::net::wan::probe::WanProber;
use crate::redact::LogRing;
use crate::services::push_bounded;
use crate::types::{
    MobileDataRequest, NrMode, RfAutoConfig, RfAutoEvent, RfAutoResponse, RfAutoState,
    RfAutoStatus, RfMobilityState, RfPreset, RfSweepResponse, SignalFinderRequest,
    SignalFinderResponse, WanSource,
};

pub const MAX_SIGNAL_FINDER_SECS: u64 = 120;
const MAX_RECENT_EVENTS: usize = 32;

struct RfRuntimeInner {
    config: RfAutoConfig,
    active_preset: RfPreset,
    last_action: Option<String>,
    pending_rollback: Option<PendingRfRollback>,
    rf_map: RfMapStore,
    mobility: MobilityTracker,
    self_heal: SelfHealTracker,
    idle_sweep: IdleSweepTracker,
    current_tower_hash: Option<String>,
    last_replayed_tower_hash: Option<String>,
    recent_events: VecDeque<RfAutoEvent>,
    pending_event_markers: VecDeque<String>,
    sweeping_now: bool,
    healing_now: bool,
    mobility_revert_pending: bool,
    last_rtt_ms: Option<u32>,
}

pub struct RfAutoEngine {
    arbitrator: ModemControlArbitrator,
    rollback_store: RollbackStore,
    logs: LogRing,
    inner: StdMutex<RfRuntimeInner>,
    signal_finder_until_boot_s: AtomicU64,
    signal_finder_notify: Arc<Notify>,
    prober: RwLock<Option<Arc<dyn WanProber>>>,
}

impl RfAutoEngine {
    pub fn new(rild: RildClient, data_dir: PathBuf, logs: LogRing) -> Self {
        let rollback_store = RollbackStore::new(&data_dir);
        let pending_rollback = rollback_store.load();
        let rf_map = RfMapStore::load(&data_dir);
        Self {
            arbitrator: ModemControlArbitrator::new(rild),
            rollback_store,
            logs,
            inner: StdMutex::new(RfRuntimeInner {
                config: RfAutoConfig::default(),
                active_preset: RfPreset::Auto,
                last_action: None,
                pending_rollback,
                rf_map,
                mobility: MobilityTracker::default(),
                self_heal: SelfHealTracker::default(),
                idle_sweep: IdleSweepTracker::default(),
                current_tower_hash: None,
                last_replayed_tower_hash: None,
                recent_events: VecDeque::with_capacity(MAX_RECENT_EVENTS),
                pending_event_markers: VecDeque::with_capacity(16),
                sweeping_now: false,
                healing_now: false,
                mobility_revert_pending: false,
                last_rtt_ms: None,
            }),
            signal_finder_until_boot_s: AtomicU64::new(0),
            signal_finder_notify: Arc::new(Notify::new()),
            prober: RwLock::new(None),
        }
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, RfRuntimeInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn arbitrator(&self) -> &ModemControlArbitrator {
        &self.arbitrator
    }

    pub async fn attach_prober(&self, prober: Arc<dyn WanProber>) {
        *self.prober.write().await = Some(prober);
    }

    pub fn set_config(&self, cfg: RfAutoConfig) -> RfAutoConfig {
        let clean = cfg.sanitized();
        let mut g = self.lock_inner();
        g.config = clean.clone();
        g.active_preset = clean.mode;
        clean
    }

    pub fn config(&self) -> RfAutoConfig {
        self.lock_inner().config.clone()
    }

    pub fn last_rtt_ms(&self) -> Option<u32> {
        self.lock_inner().last_rtt_ms
    }

    pub fn is_self_heal_exhausted(&self) -> bool {
        self.lock_inner().self_heal.is_exhausted(boottime_secs())
    }

    pub fn current_tower_hash_prefix(&self) -> Option<String> {
        self.lock_inner()
            .current_tower_hash
            .as_deref()
            .map(tower_hash_prefix)
    }

    pub fn is_signal_finder_active(&self) -> bool {
        let until = self.signal_finder_until_boot_s.load(Ordering::Acquire);
        until > 0 && boottime_secs() < until
    }

    pub fn signal_finder_remaining_s(&self) -> u64 {
        let until = self.signal_finder_until_boot_s.load(Ordering::Acquire);
        if until == 0 {
            return 0;
        }
        let now = boottime_secs();
        if now >= until {
            self.signal_finder_until_boot_s.store(0, Ordering::Release);
            0
        } else {
            until.saturating_sub(now)
        }
    }

    pub async fn wait_for_signal_finder(&self) {
        let notified = self.signal_finder_notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if self.is_signal_finder_active() {
            return;
        }
        notified.await;
    }

    pub fn set_signal_finder(&self, req: SignalFinderRequest) -> SignalFinderResponse {
        if !req.enabled {
            self.signal_finder_until_boot_s.store(0, Ordering::Release);
            self.push_event("signal_finder", "disabled");
            return SignalFinderResponse {
                active: false,
                expires_s: 0,
                cadence_hz: 1,
            };
        }
        let dur = req
            .duration_s
            .unwrap_or(MAX_SIGNAL_FINDER_SECS)
            .clamp(5, MAX_SIGNAL_FINDER_SECS);
        let until = boottime_secs().saturating_add(dur);
        self.signal_finder_until_boot_s
            .store(until, Ordering::Release);
        self.signal_finder_notify.notify_waiters();
        self.push_event("signal_finder", &format!("enabled for {dur}s at 2 Hz"));
        SignalFinderResponse {
            active: true,
            expires_s: dur,
            cadence_hz: 2,
        }
    }

    pub fn take_pending_event_marker(&self) -> Option<String> {
        self.lock_inner().pending_event_markers.pop_front()
    }

    pub fn push_event_marker(&self, marker: impl Into<String>) {
        push_bounded(
            &mut self.lock_inner().pending_event_markers,
            16,
            marker.into(),
        );
    }

    pub fn push_event(&self, kind: &str, detail: &str) {
        let mut g = self.lock_inner();
        push_bounded(
            &mut g.recent_events,
            MAX_RECENT_EVENTS,
            RfAutoEvent {
                timestamp: now_rfc3339(),
                kind: kind.to_string(),
                detail: detail.to_string(),
            },
        );
        g.last_action = Some(format!("{kind}: {detail}"));
    }

    pub fn status(&self) -> RfAutoStatus {
        let now_boot = boottime_secs();
        let owner = self.arbitrator.current_owner();
        let sf_rem = self.signal_finder_remaining_s();
        let g = self.lock_inner();

        let state = if self.arbitrator.is_esim_locked() {
            RfAutoState::PausedEsim
        } else if g.pending_rollback.is_some() {
            RfAutoState::RollbackPending
        } else if g.healing_now {
            RfAutoState::Healing
        } else if g.sweeping_now {
            RfAutoState::Sweeping
        } else if !g.config.enabled {
            RfAutoState::Disabled
        } else if g.mobility.state() == RfMobilityState::Mobile {
            RfAutoState::PausedMobile
        } else {
            RfAutoState::Monitoring
        };

        RfAutoStatus {
            state,
            arbitrator_owner: owner.map(|o| o.as_str().to_string()),
            active_preset: g.active_preset,
            rollback_armed: g.pending_rollback.is_some(),
            rollback_deadline_s: g.pending_rollback.as_ref().map(|r| r.remaining_s(now_boot)),
            last_action: g.last_action.clone(),
            self_heal_stage: g.self_heal.stage(),
            cfun_resets_1h: g.self_heal.cfun_resets_1h(now_boot),
            mobility_state: g.mobility.state(),
            rf_map_entries: g.rf_map.len(),
            current_tower_hash_prefix: g.current_tower_hash.as_deref().map(tower_hash_prefix),
            signal_finder_active: sf_rem > 0,
            signal_finder_expires_s: (sf_rem > 0).then_some(sf_rem),
            recent_events: g.recent_events.iter().cloned().collect(),
        }
    }

    pub fn response(&self) -> RfAutoResponse {
        RfAutoResponse {
            config: self.config(),
            status: self.status(),
        }
    }

    pub fn clear_map(&self) -> AppResult<RfAutoResponse> {
        {
            let mut g = self.lock_inner();
            g.rf_map.clear()?;
            g.last_replayed_tower_hash = None;
        }
        self.push_event("rf_map", "cleared");
        Ok(self.response())
    }

    /// Arm Dead-Man's-Switch Rollback BEFORE applying a manual or autonomous RF mutation.
    pub fn arm_rollback(
        &self,
        reason: &str,
        prev_epbseh: Option<[String; 4]>,
        prev_e5gopt: Option<u8>,
        prev_cell_lock_locked: bool,
    ) -> AppResult<PendingRfRollback> {
        let deadline_s = self.config().dead_man_rollback_s;
        let pending = self.rollback_store.arm(
            reason,
            deadline_s,
            prev_epbseh,
            prev_e5gopt,
            prev_cell_lock_locked,
        )?;
        self.lock_inner().pending_rollback = Some(pending.clone());
        self.push_event("rollback_armed", &format!("{reason} ({deadline_s}s)"));
        Ok(pending)
    }

    pub fn disarm_rollback(&self, detail: &str) {
        let had = {
            let mut g = self.lock_inner();
            // TLC RfAndSimAutonomy safeguard: never clear rf_rollback.json while a deferred
            // mobility full-auto revert is still pending (prevents crash-window stranded lock).
            if g.mobility_revert_pending {
                return;
            }
            self.rollback_store.disarm();
            g.pending_rollback.take().is_some()
        };
        if had {
            self.push_event("rollback_disarmed", detail);
        }
    }

    /// On startup, check `state/rf_rollback.json` and immediately roll back if a previous boot
    /// left an unverified RF mutation pending.
    pub async fn startup_recovery(&self, modem: &ModemService) {
        let pending = self.rollback_store.load();
        let Some(p) = pending else {
            return;
        };
        let now_boot = boottime_secs();
        let now_unix = now_unix_secs();
        if p.is_expired(now_boot, now_unix) {
            self.logs.push(
                "WARN",
                "modem::rf_auto",
                &format!(
                    "startup detected unverified pending RF rollback (reason={}); restoring",
                    p.reason
                ),
            );
            let _ = self.execute_rollback(modem, &p).await;
        }
    }

    async fn execute_rollback(
        &self,
        modem: &ModemService,
        pending: &PendingRfRollback,
    ) -> AppResult<()> {
        let _permit = self
            .arbitrator
            .try_acquire(ArbitratorOwner::DeadManRollback)?;
        let _ = modem
            .send_at(PriorityLane::User, "AT+EMMCHLCK=0", USER_TIMEOUT)
            .await;
        if let Some(ref prev) = pending.prev_epbseh {
            let _ = modem
                .set_epbseh_masks(&prev[0], &prev[1], &prev[2], &prev[3])
                .await;
        } else if let Ok(cap_raw) = modem
            .send_at(PriorityLane::User, "AT+EPBSEH=?", USER_TIMEOUT)
            .await
        {
            if let Ok(cap) = parse_epbseh_read(&cap_raw) {
                let _ = modem
                    .set_epbseh_masks(&cap.gsm_mask, &cap.umts_mask, &cap.lte_mask, &cap.nr_mask)
                    .await;
            }
        }
        let e5gopt = pending
            .prev_e5gopt
            .unwrap_or_else(|| encode_e5gopt(NrMode::SaNsa));
        let _ = modem
            .send_at(
                PriorityLane::User,
                &format!("AT+E5GOPT={e5gopt}"),
                USER_TIMEOUT,
            )
            .await;
        let _ = modem
            .send_at(
                PriorityLane::User,
                "AT+EGMC=1,\"endc_deactivation\",0,0",
                USER_TIMEOUT,
            )
            .await;
        modem.invalidate_bands();
        self.rollback_store.disarm();
        {
            let mut g = self.lock_inner();
            if pending.reason == "rf_map_replay" {
                if let Some(hash) = g.current_tower_hash.clone() {
                    g.rf_map.remove(&hash);
                }
            }
            g.pending_rollback = None;
            g.mobility_revert_pending = false;
            g.active_preset = RfPreset::Auto;
        }
        self.push_event(
            "rollback",
            &format!("restored previous RF ({})", pending.reason),
        );
        self.push_event_marker("rollback:restored_prev_rf");
        Ok(())
    }

    async fn probe_cellular(&self) -> Option<(bool, Option<u32>)> {
        let prober = self.prober.read().await.clone()?;
        for iface in CELLULAR_IFACES {
            match prober.probe(WanSource::Cellular, iface).await {
                ProbeOutcomeKind::Reachable { rtt_ms } => {
                    self.lock_inner().last_rtt_ms = Some(rtt_ms);
                    return Some((true, Some(rtt_ms)));
                }
                ProbeOutcomeKind::CaptivePortal { .. } => return Some((true, None)),
                ProbeOutcomeKind::NoInternet => {}
            }
        }
        Some((false, None))
    }

    fn arm_rollback_baseline(
        &self,
        reason: &str,
        cur: &EpbsehMasks,
        e5gopt: u8,
        cell_lock: bool,
    ) -> AppResult<PendingRfRollback> {
        self.arm_rollback(
            reason,
            Some([
                cur.gsm_mask.clone(),
                cur.umts_mask.clone(),
                cur.lte_mask.clone(),
                cur.nr_mask.clone(),
            ]),
            Some(e5gopt),
            cell_lock,
        )
    }

    /// Apply an RF preset (`auto`, `5g_midband`, `long_range`, `cool_lte`) via `AT+EPBSEH=` + `AT+E5GOPT=`.
    pub async fn apply_preset(
        &self,
        modem: &ModemService,
        preset: RfPreset,
        owner: ArbitratorOwner,
    ) -> AppResult<RfAutoResponse> {
        let _permit = self.arbitrator.try_acquire(owner)?;
        let (cap, cur, cur_e5gopt, cur_lock) = modem.capture_rf_baseline().await?;
        let (sup_lte, sup_nr) = decode_supported_bands(&cap);
        let plan = plan_preset_bands(preset, &sup_lte, &sup_nr);

        if preset != RfPreset::Auto {
            self.arm_rollback_baseline(
                &format!("preset_{}", preset.as_str()),
                &cur,
                cur_e5gopt,
                cur_lock,
            )?;
        }

        if plan.clear_cell_lock {
            let _ = modem
                .send_at(PriorityLane::User, "AT+EMMCHLCK=0", USER_TIMEOUT)
                .await;
        }
        if !plan.lte_bands.is_empty() || !plan.nr_bands.is_empty() {
            modem
                .encode_and_set_epbseh(&cur, &plan.lte_bands, &plan.nr_bands)
                .await?;
        }
        let e5gopt_val = encode_e5gopt(plan.nr_mode);
        modem
            .send_at(
                PriorityLane::User,
                &format!("AT+E5GOPT={e5gopt_val}"),
                USER_TIMEOUT,
            )
            .await?;
        let endc_val = u8::from(plan.endc_deactivated);
        let _ = modem
            .send_at(
                PriorityLane::User,
                &format!("AT+EGMC=1,\"endc_deactivation\",{endc_val},0"),
                USER_TIMEOUT,
            )
            .await;

        modem
            .set_nr_mode_cached(plan.nr_mode, plan.endc_deactivated)
            .await;
        modem.invalidate_bands();
        {
            let mut g = self.lock_inner();
            g.active_preset = preset;
            g.config.mode = preset;
        }
        self.push_event("preset", preset.as_str());
        self.push_event_marker(format!("preset:{}", preset.as_str()));
        Ok(self.response())
    }

    /// Execute a bounded band-exclusion sweep (manual or autonomous).
    pub async fn run_sweep(
        &self,
        modem: &ModemService,
        manual: bool,
    ) -> AppResult<RfSweepResponse> {
        if self.arbitrator.is_esim_locked() {
            return Err(AppError::conflict("sweep blocked: eSIM lock active"));
        }
        let snap = modem.snapshot().await;
        if snap.airplane_mode {
            return Err(AppError::conflict("sweep blocked: airplane mode active"));
        }
        if self.lock_inner().mobility.state() == RfMobilityState::Mobile {
            return Err(AppError::conflict("sweep paused while device is mobile"));
        }

        let owner = if manual {
            ArbitratorOwner::Manual
        } else {
            ArbitratorOwner::AutoBandOptimizer
        };
        let _permit = self.arbitrator.try_acquire(owner)?;
        self.lock_inner().sweeping_now = true;
        let res = self.run_sweep_inner(modem, &snap).await;
        self.lock_inner().sweeping_now = false;
        res
    }

    /// Periodic background tick (invoked every ~10s even when SSE subscriber_count == 0).
    pub async fn tick(
        &self,
        modem: &ModemService,
        dl_mbps: f64,
        ul_mbps: f64,
        rx_bytes: Option<u64>,
        tx_bytes: Option<u64>,
    ) {
        let now_boot = boottime_secs();
        let now_unix = now_unix_secs();
        let snap = modem.snapshot().await;

        // 1. Update privacy-hashed tower key & mobility detector even if eSIM lock is held so
        // mobility transitions are never missed across an eSIM session.
        let tower_hash = hash_tower_key(
            snap.sim_slot,
            snap.serving_plmn.as_deref(),
            snap.serving_tac.as_deref(),
            snap.serving_cid.as_deref(),
            snap.serving_pci,
        );
        let (became_mobile, revert_pending) = {
            let mut g = self.lock_inner();
            if let Some(ref h) = tower_hash {
                if g.last_replayed_tower_hash.as_deref() != Some(h.as_str()) {
                    g.last_replayed_tower_hash = None;
                }
            }
            g.current_tower_hash = tower_hash.clone();
            if let Some(ref h) = tower_hash {
                if g.config.rf_map_enabled
                    && g.last_replayed_tower_hash.as_deref() == Some(h.as_str())
                    && g.pending_rollback.is_none()
                    && g.rf_map.check_drop_invalidation(h, snap.rf_score)
                {
                    self.logs.push(
                        "INFO",
                        "modem::rf_auto",
                        "invalidated cached RF map entry after >20pt score drop",
                    );
                }
            }
            g.rf_map.prune(now_unix);
            let became = g.mobility.observe(tower_hash.as_deref(), now_boot);
            if became {
                g.mobility_revert_pending = true;
                g.last_replayed_tower_hash = None;
            }
            (became, g.mobility_revert_pending)
        };
        if became_mobile {
            // Persist full-auto rollback target BEFORE attempting revert (or deferring behind eSIM).
            let _ = self.arm_rollback(
                "mobility_full_auto_revert",
                None,
                Some(encode_e5gopt(NrMode::SaNsa)),
                false,
            );
            self.push_event("mobility", "mobile detected; reverting to full auto");
            self.push_event_marker("mobility:auto_revert");
        }

        if self.arbitrator.is_esim_locked() {
            return;
        }

        if revert_pending {
            if self
                .apply_preset(modem, RfPreset::Auto, ArbitratorOwner::AutoBandOptimizer)
                .await
                .is_ok()
            {
                self.rollback_store.disarm();
                let mut g = self.lock_inner();
                g.mobility_revert_pending = false;
                g.pending_rollback = None;
            }
            return;
        }

        // 2. Priority 1 (below eSIM): Dead-Man's-Switch Rollback verification / expiration.
        let pending = self.lock_inner().pending_rollback.clone();
        let mut probe_result: Option<(bool, Option<u32>)> = None;
        if let Some(p) = pending {
            let registered = !snap.network_mode.eq_ignore_ascii_case("No Service")
                && !snap.network_mode.eq_ignore_ascii_case("Unknown")
                && snap.rsrp < -40.0
                && snap.rsrp > -135.0;
            if p.is_settled(now_boot) && registered {
                let net_ok = if snap.airplane_mode || !snap.mobile_data_enabled {
                    true
                } else {
                    probe_result = self.probe_cellular().await;
                    probe_result.is_none_or(|(ok, _)| ok)
                };
                if net_ok {
                    self.disarm_rollback("verified_healthy");
                }
            }
            if p.is_expired(now_boot, now_unix) {
                let _ = self.execute_rollback(modem, &p).await;
                return;
            }
        }

        let cfg = self.config();
        if !cfg.enabled || snap.airplane_mode {
            return;
        }

        // 3. Auto-CA Verify: re-enable AT+ECASW=1 if unexpectedly 0.
        if cfg.auto_ca_verify && snap.ca_switch_enabled == Some(false) {
            if let Ok(_permit) = self
                .arbitrator
                .try_acquire(ArbitratorOwner::AutoBandOptimizer)
            {
                if modem
                    .send_at(PriorityLane::Slow, "AT+ECASW=1", USER_TIMEOUT)
                    .await
                    .is_ok()
                {
                    modem.set_ca_switch_cached(true).await;
                    self.push_event("ca_verify", "re-enabled AT+ECASW=1");
                    self.push_event_marker("ca:re_enabled_ecasw");
                }
            }
        }

        // 4. Priority 2: Self-Healing Ladder.
        if cfg.auto_self_heal {
            let no_service = snap.network_mode.eq_ignore_ascii_case("No Service")
                || snap.rsrp >= 0.0
                || snap.rsrp <= -135.0;
            if probe_result.is_none() && !no_service && snap.mobile_data_enabled {
                probe_result = self.probe_cellular().await;
            }
            let heal_input = SelfHealInput {
                now_boot_s: now_boot,
                airplane_mode: snap.airplane_mode,
                mobile_data_enabled: snap.mobile_data_enabled,
                no_service,
                rsrp: snap.rsrp,
                nr_attached: snap.nr_leg.is_some(),
                nr_rsrp: snap.nr_leg.as_ref().map(|n| n.rsrp),
                nr_sinr: snap.nr_leg.as_ref().map(|n| n.sinr),
                endc_deactivated: snap.endc_deactivated,
                probe_ok: probe_result.map(|(ok, _)| ok),
                rx_bytes,
                tx_bytes,
            };
            let action = self.lock_inner().self_heal.evaluate(&heal_input);
            if let Some(act) = action {
                self.execute_self_heal(modem, act, now_boot).await;
                return;
            }
        }

        // 4.5. Priority 2.5: Tower-band replay from RfMapStore when stationary, in Auto preset,
        // and with no rollback pending (matching TLA+ lock_source /= "manual").
        let replay_entry = if cfg.rf_map_enabled {
            let g = self.lock_inner();
            let stationary = g.mobility.state() == RfMobilityState::Stationary
                && !g.mobility.sweeps_paused(now_boot);
            if stationary
                && g.active_preset == RfPreset::Auto
                && g.pending_rollback.is_none()
                && !g.sweeping_now
                && !g.healing_now
            {
                tower_hash.as_deref().and_then(|h| {
                    if g.last_replayed_tower_hash.as_deref() == Some(h) {
                        return None;
                    }
                    let entry = g.rf_map.get(h, now_unix)?;
                    let has_bands =
                        !entry.best_lte_bands.is_empty() || !entry.best_nr_bands.is_empty();
                    (has_bands
                        && IdleSweepTracker::meets_hysteresis(snap.rf_score, entry.best_score))
                    .then(|| entry.clone())
                })
            } else {
                None
            }
        } else {
            None
        };
        if let Some(entry) = replay_entry {
            if self
                .replay_rf_map_entry(modem, &entry, snap.rf_score, now_unix)
                .await
            {
                return;
            }
        }

        // 5. Priority 3: Idle-Only Auto Band-Exclusion Sweep.
        let should_sweep = {
            let mut g = self.lock_inner();
            let paused = g.mobility.sweeps_paused(now_boot);
            let daily_ok = tower_hash
                .as_deref()
                .is_none_or(|h| g.rf_map.can_sweep_today(h, now_unix));
            let rtt = g.last_rtt_ms;
            !paused
                && daily_ok
                && g.idle_sweep
                    .should_trigger_passive_sweep(PassiveSweepInput {
                        cfg: &cfg,
                        now_boot_s: now_boot,
                        dl_mbps,
                        ul_mbps,
                        rf_score: snap.rf_score,
                        rtt_ms: rtt,
                        serving_rsrp: snap.rsrp,
                        cells: &snap.cells,
                    })
        };
        if should_sweep {
            let _ = self.run_sweep(modem, false).await;
        }
    }

    async fn execute_self_heal(&self, modem: &ModemService, action: SelfHealAction, now_boot: u64) {
        let Ok(_permit) = self.arbitrator.try_acquire(ArbitratorOwner::ZombieSelfHeal) else {
            return;
        };
        self.lock_inner().healing_now = true;
        let ok = match action {
            SelfHealAction::L0ClearLocks => {
                let r1 = modem
                    .send_at(PriorityLane::User, "AT+EMMCHLCK=0", USER_TIMEOUT)
                    .await
                    .is_ok();
                let _ = modem
                    .send_at(PriorityLane::User, "AT+ECASW=1", USER_TIMEOUT)
                    .await;
                modem.invalidate_bands();
                r1
            }
            SelfHealAction::L1EndcPause | SelfHealAction::L1EndcRestore => {
                let deact = matches!(action, SelfHealAction::L1EndcPause);
                let cmd = format!("AT+EGMC=1,\"endc_deactivation\",{},0", u8::from(deact));
                let ok = modem
                    .send_at(PriorityLane::User, &cmd, USER_TIMEOUT)
                    .await
                    .is_ok();
                if ok {
                    modem.set_endc_deactivated_cached(deact).await;
                }
                ok
            }
            SelfHealAction::L2DataBounce => {
                let roaming = modem.snapshot().await.data_roaming_enabled;
                let _ = modem
                    .set_mobile_data(MobileDataRequest {
                        mobile_data_enabled: false,
                        data_roaming_enabled: roaming,
                    })
                    .await;
                tokio::time::sleep(Duration::from_secs(2)).await;
                modem
                    .set_mobile_data(MobileDataRequest {
                        mobile_data_enabled: true,
                        data_roaming_enabled: roaming,
                    })
                    .await
                    .is_ok()
            }
            SelfHealAction::L3CfunReset => {
                let _ = modem
                    .send_at(PriorityLane::User, "AT+CFUN=4", USER_TIMEOUT)
                    .await;
                tokio::time::sleep(Duration::from_secs(2)).await;
                let ok = modem
                    .send_at(PriorityLane::User, "AT+CFUN=1", USER_TIMEOUT)
                    .await
                    .is_ok();
                modem.invalidate_sim_caches();
                ok
            }
        };
        {
            let mut g = self.lock_inner();
            g.healing_now = false;
            if ok {
                g.self_heal.record_action_executed(action, now_boot);
            }
        }
        if ok {
            self.push_event("self_heal", action.marker());
            self.push_event_marker(action.marker());
        }
    }
}
