use std::time::Duration;

use linklan_modem::parser::{decode_band_mask, encode_e5gopt, parse_ecainfo};

use super::arbitrator::ArbitratorOwner;
use super::rf_map::{tower_hash_prefix, RfMapEntry};
use super::RfAutoEngine;
use crate::clock::{boottime_secs, now_unix_secs};
use crate::error::{AppError, AppResult};
use crate::modem::at_cmds::ModemService;
use crate::modem::rild::PriorityLane;
use crate::modem::{EpbsehMasks, ModemTelemetrySnapshot, FAST_TIMEOUT, USER_TIMEOUT};
use crate::types::{NeighborCell, NrMode, RfAutoConfig, RfPreset, RfSweepResponse};

pub const IDLE_HOLD_SECS: u64 = 60;
pub const SWEEP_DWELL_SECS: u64 = 1800; // 30 minutes
pub const SWEEP_HYSTERESIS_PTS: u8 = 15;
pub const DEGRADED_SCORE_THRESHOLD: u8 = 40;
pub const HIGH_RTT_THRESHOLD_MS: u32 = 150;
pub const MAX_SWEEP_CANDIDATES: usize = 4;

const SWEEP_SETTLE_INITIAL_MS: u64 = 1_000;
const SWEEP_SETTLE_STEP_MS: u64 = 500;
const SWEEP_SETTLE_MAX_MS: u64 = 5_000;
const SWEEP_SETTLE_FAST_MS: u64 = 5;

const MIDBAND_LTE: &[u32] = &[1, 2, 3, 4, 7, 38, 40, 41, 42, 48, 66];
const MIDBAND_NR: &[u32] = &[41, 77, 78, 79];
const LONGRANGE_LTE: &[u32] = &[5, 8, 12, 13, 14, 17, 18, 19, 20, 26, 28, 71];
const LONGRANGE_NR: &[u32] = &[5, 8, 20, 28, 71];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetBandPlan {
    pub lte_bands: Vec<u32>,
    pub nr_bands: Vec<u32>,
    pub nr_mode: NrMode,
    pub endc_deactivated: bool,
    pub clear_cell_lock: bool,
}

fn intersect_or_fallback(supported: &[u32], preferred: &[u32]) -> Vec<u32> {
    let filtered: Vec<u32> = supported
        .iter()
        .copied()
        .filter(|b| preferred.contains(b))
        .collect();
    if filtered.is_empty() {
        supported.to_vec()
    } else {
        filtered
    }
}

/// Map an `RfPreset` cleanly against the modem's actual `AT+EPBSEH=?` supported band sets.
pub fn plan_preset_bands(
    preset: RfPreset,
    supported_lte: &[u32],
    supported_nr: &[u32],
) -> PresetBandPlan {
    match preset {
        RfPreset::Auto => PresetBandPlan {
            lte_bands: supported_lte.to_vec(),
            nr_bands: supported_nr.to_vec(),
            nr_mode: NrMode::SaNsa,
            endc_deactivated: false,
            clear_cell_lock: true,
        },
        RfPreset::FiveGMidband => PresetBandPlan {
            lte_bands: intersect_or_fallback(supported_lte, MIDBAND_LTE),
            nr_bands: intersect_or_fallback(supported_nr, MIDBAND_NR),
            nr_mode: NrMode::SaNsa,
            endc_deactivated: false,
            clear_cell_lock: true,
        },
        RfPreset::LongRange => PresetBandPlan {
            lte_bands: intersect_or_fallback(supported_lte, LONGRANGE_LTE),
            nr_bands: intersect_or_fallback(supported_nr, LONGRANGE_NR),
            nr_mode: NrMode::SaNsa,
            endc_deactivated: false,
            clear_cell_lock: true,
        },
        RfPreset::CoolLte => PresetBandPlan {
            lte_bands: supported_lte.to_vec(),
            nr_bands: supported_nr.to_vec(),
            nr_mode: NrMode::LteOnly,
            endc_deactivated: true,
            clear_cell_lock: true,
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepCandidate {
    pub label: &'static str,
    pub lte_bands: Vec<u32>,
    pub nr_bands: Vec<u32>,
    /// Optional 5G mode override (`AT+E5GOPT=3` SA-only or `AT+E5GOPT=5` NSA-only).
    /// `None` preserves the baseline `E5GOPT` setting.
    pub nr_mode: Option<NrMode>,
    /// Serving LTE band intentionally excluded by this candidate (used by the settle loop).
    pub excluded_lte_band: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
pub struct SweepCandidateInput<'a> {
    pub supported_lte: &'a [u32],
    pub supported_nr: &'a [u32],
    pub cells: &'a [NeighborCell],
    pub serving_band: Option<&'a str>,
    pub current_nr_mode: NrMode,
    pub network_mode: &'a str,
}

pub fn parse_lte_band(band: &str) -> Option<u32> {
    let trimmed = band.trim();
    trimmed
        .strip_prefix('B')
        .or_else(|| trimmed.strip_prefix('b'))?
        .parse::<u32>()
        .ok()
}

fn resolve_serving_lte_band(serving_band: Option<&str>, cells: &[NeighborCell]) -> Option<u32> {
    serving_band.and_then(parse_lte_band).or_else(|| {
        cells
            .iter()
            .find(|c| c.serving && c.rat.eq_ignore_ascii_case("LTE"))
            .and_then(|c| c.band.as_deref())
            .and_then(parse_lte_band)
    })
}

fn push_unique_candidate(out: &mut Vec<SweepCandidate>, cand: SweepCandidate) {
    if out.len() >= MAX_SWEEP_CANDIDATES {
        return;
    }
    if cand.lte_bands.is_empty() && cand.nr_bands.is_empty() {
        return;
    }
    if !out.iter().any(|existing| {
        existing.lte_bands == cand.lte_bands
            && existing.nr_bands == cand.nr_bands
            && existing.nr_mode == cand.nr_mode
    }) {
        out.push(cand);
    }
}

/// Build bounded candidate band/RAT sets for a band-exclusion sweep.
/// Returns at most `MAX_SWEEP_CANDIDATES` (4) non-empty candidates covering:
/// - Mid-band focus (`midband`)
/// - Single-band exclusion of the currently serving congested LTE band (`exclude_serving`)
/// - Neighbor-observed strong LTE bands (`strong_neighbors`)
/// - 5G mode isolation (`nr_sa_only` -> `AT+E5GOPT=3`, `nr_nsa_only` -> `AT+E5GOPT=5`)
pub fn build_sweep_candidates(inp: SweepCandidateInput<'_>) -> Vec<SweepCandidate> {
    let SweepCandidateInput {
        supported_lte,
        supported_nr,
        cells,
        serving_band,
        current_nr_mode,
        network_mode,
    } = inp;
    let mut out = Vec::with_capacity(MAX_SWEEP_CANDIDATES);

    // Candidate 1: Mid-band focus (when supported has both low and mid bands).
    let mid_lte = intersect_or_fallback(supported_lte, MIDBAND_LTE);
    let mid_nr = intersect_or_fallback(supported_nr, MIDBAND_NR);
    if !mid_lte.is_empty() && mid_lte.len() < supported_lte.len() {
        push_unique_candidate(
            &mut out,
            SweepCandidate {
                label: "midband",
                lte_bands: mid_lte,
                nr_bands: mid_nr,
                nr_mode: None,
                excluded_lte_band: None,
            },
        );
    }

    // Candidate 2: Single-band exclusion (drop only the currently serving congested LTE band
    // while preserving all other supported LTE bands, EN-DC anchors, and NR bands).
    if let Some(serving_lte) = resolve_serving_lte_band(serving_band, cells) {
        if supported_lte.contains(&serving_lte) && supported_lte.len() >= 2 {
            let excl_lte: Vec<u32> = supported_lte
                .iter()
                .copied()
                .filter(|&b| b != serving_lte)
                .collect();
            push_unique_candidate(
                &mut out,
                SweepCandidate {
                    label: "exclude_serving",
                    lte_bands: excl_lte,
                    nr_bands: supported_nr.to_vec(),
                    nr_mode: None,
                    excluded_lte_band: Some(serving_lte),
                },
            );
        }
    }

    // Candidate 3: Neighbor-observed strong LTE bands (from AT+ECELL).
    let mut neighbor_lte: Vec<u32> = cells
        .iter()
        .filter(|c| !c.serving && c.rat == "LTE" && c.rsrp > -108.0)
        .filter_map(|c| c.band.as_deref().and_then(parse_lte_band))
        .filter(|b| supported_lte.contains(b))
        .collect();
    neighbor_lte.sort_unstable();
    neighbor_lte.dedup();
    if !neighbor_lte.is_empty() && neighbor_lte.len() < supported_lte.len() {
        push_unique_candidate(
            &mut out,
            SweepCandidate {
                label: "strong_neighbors",
                lte_bands: neighbor_lte,
                nr_bands: supported_nr.to_vec(),
                nr_mode: None,
                excluded_lte_band: None,
            },
        );
    }

    // Candidate 4+: 5G mode candidates (SA-only AT+E5GOPT=3 and NSA-only AT+E5GOPT=5)
    // when NR is supported and user/preset has not forced LTE/UMTS-only mode.
    if !supported_nr.is_empty()
        && matches!(
            current_nr_mode,
            NrMode::SaNsa | NrMode::SaOnly | NrMode::NsaOnly
        )
    {
        let ordered_modes = if network_mode.eq_ignore_ascii_case("5G SA") {
            [NrMode::NsaOnly, NrMode::SaOnly]
        } else {
            [NrMode::SaOnly, NrMode::NsaOnly]
        };
        for mode in ordered_modes {
            if mode == current_nr_mode {
                continue;
            }
            let label = match mode {
                NrMode::SaOnly => "nr_sa_only",
                NrMode::NsaOnly => "nr_nsa_only",
                _ => continue,
            };
            push_unique_candidate(
                &mut out,
                SweepCandidate {
                    label,
                    lte_bands: supported_lte.to_vec(),
                    nr_bands: supported_nr.to_vec(),
                    nr_mode: Some(mode),
                    excluded_lte_band: None,
                },
            );
        }
    }

    out.truncate(MAX_SWEEP_CANDIDATES);
    out
}

pub fn has_stronger_midband_neighbor(cells: &[NeighborCell], serving_rsrp: f64) -> bool {
    cells.iter().any(|c| {
        if c.serving {
            return false;
        }
        let is_mid = c
            .band
            .as_deref()
            .and_then(|b| b.strip_prefix('B').or_else(|| b.strip_prefix('n')))
            .and_then(|n| n.parse::<u32>().ok())
            .is_some_and(|b| MIDBAND_LTE.contains(&b) || MIDBAND_NR.contains(&b));
        is_mid && c.rsrp >= serving_rsrp + 4.0 && c.rsrp > -105.0
    })
}

#[derive(Debug, Clone, Copy)]
pub struct PassiveSweepInput<'a> {
    pub cfg: &'a RfAutoConfig,
    pub now_boot_s: u64,
    pub dl_mbps: f64,
    pub ul_mbps: f64,
    pub rf_score: u8,
    pub rtt_ms: Option<u32>,
    pub serving_rsrp: f64,
    pub cells: &'a [NeighborCell],
}

#[derive(Debug, Default)]
pub struct IdleSweepTracker {
    idle_since_boot_s: Option<u64>,
    last_sweep_applied_boot_s: u64,
}

impl IdleSweepTracker {
    pub fn record_applied(&mut self, now_boot_s: u64) {
        self.last_sweep_applied_boot_s = now_boot_s;
        self.idle_since_boot_s = None;
    }

    pub fn should_trigger_passive_sweep(&mut self, inp: PassiveSweepInput<'_>) -> bool {
        let PassiveSweepInput {
            cfg,
            now_boot_s,
            dl_mbps,
            ul_mbps,
            rf_score,
            rtt_ms,
            serving_rsrp,
            cells,
        } = inp;
        if !cfg.enabled || !cfg.auto_band_sweep {
            self.idle_since_boot_s = None;
            return false;
        }
        let total_kbps = (dl_mbps.max(0.0) + ul_mbps.max(0.0)) * 1000.0;
        if total_kbps < cfg.idle_threshold_kbps as f64 {
            self.idle_since_boot_s.get_or_insert(now_boot_s);
        } else {
            self.idle_since_boot_s = None;
            return false;
        }

        let idle_ok = self
            .idle_since_boot_s
            .is_some_and(|since| now_boot_s.saturating_sub(since) >= IDLE_HOLD_SECS);
        if !idle_ok {
            return false;
        }
        if self.last_sweep_applied_boot_s > 0
            && now_boot_s.saturating_sub(self.last_sweep_applied_boot_s) < SWEEP_DWELL_SECS
        {
            return false;
        }
        rf_score < DEGRADED_SCORE_THRESHOLD
            || (rtt_ms.is_some_and(|r| r > HIGH_RTT_THRESHOLD_MS)
                && has_stronger_midband_neighbor(cells, serving_rsrp))
    }

    pub fn meets_hysteresis(baseline_score: u8, candidate_score: u8) -> bool {
        candidate_score >= baseline_score.saturating_add(SWEEP_HYSTERESIS_PTS)
    }
}

pub(super) fn decode_supported_bands(cap: &EpbsehMasks) -> (Vec<u32>, Vec<u32>) {
    (
        decode_band_mask(&cap.lte_mask, "B", &cap.lte_mask)
            .into_iter()
            .map(|b| b.band)
            .collect(),
        decode_band_mask(&cap.nr_mask, "n", &cap.nr_mask)
            .into_iter()
            .map(|b| b.band)
            .collect(),
    )
}

fn is_registered_snapshot(snap: &ModemTelemetrySnapshot) -> bool {
    !snap.network_mode.eq_ignore_ascii_case("No Service")
        && !snap.network_mode.eq_ignore_ascii_case("Unknown")
        && snap.rsrp.is_finite()
        && snap.rsrp < -40.0
        && snap.rsrp > -135.0
}

fn serving_lte_band(snap: &ModemTelemetrySnapshot) -> Option<u32> {
    snap.lte_anchor
        .as_ref()
        .and_then(|a| parse_lte_band(&a.band))
        .or_else(|| parse_lte_band(&snap.primary_band))
}

impl RfAutoEngine {
    async fn refresh_ca_info(modem: &ModemService) {
        if let Ok(raw) = modem
            .send_at(PriorityLane::Fast, "AT+ECAINFO?", FAST_TIMEOUT)
            .await
        {
            if let Some(ca) = parse_ecainfo(&raw) {
                modem.snapshot.write().await.apply_ca_info(ca);
            }
        }
    }

    async fn settle_and_measure_candidate(
        &self,
        modem: &ModemService,
        cand: &SweepCandidate,
    ) -> Option<u8> {
        {
            let mut guard = modem.snapshot.write().await;
            guard.ca_bandwidth_mhz = 0.0;
            guard.ca_active = false;
            guard.ca_carriers_mhz.clear();
        }
        let fast = crate::config::fast_sync_enabled();
        let initial = Duration::from_millis(if fast {
            SWEEP_SETTLE_FAST_MS
        } else {
            SWEEP_SETTLE_INITIAL_MS
        });
        let step = Duration::from_millis(if fast {
            SWEEP_SETTLE_FAST_MS
        } else {
            SWEEP_SETTLE_STEP_MS
        });
        let max_wait = Duration::from_millis(if fast {
            SWEEP_SETTLE_FAST_MS * 4
        } else {
            SWEEP_SETTLE_MAX_MS
        });
        let deadline = tokio::time::Instant::now() + max_wait;
        tokio::time::sleep(initial).await;

        let mut saw_unregistered = false;
        loop {
            if self.arbitrator.is_esim_locked() {
                return None;
            }
            modem.poll_fast().await;
            let snap = modem.snapshot().await;
            if !is_registered_snapshot(&snap) {
                saw_unregistered = true;
            } else {
                let still_excluded = cand
                    .excluded_lte_band
                    .is_some_and(|excl| serving_lte_band(&snap) == Some(excl));
                if !still_excluded {
                    if saw_unregistered {
                        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
                        if !rem.is_zero() {
                            tokio::time::sleep(step.min(rem)).await;
                            modem.poll_fast().await;
                        }
                    }
                    break;
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                break;
            }
            tokio::time::sleep(step.min(deadline - now)).await;
        }

        if self.arbitrator.is_esim_locked() {
            return None;
        }
        Self::refresh_ca_info(modem).await;
        let snap = modem.snapshot().await;
        if !is_registered_snapshot(&snap) {
            return None;
        }
        let fresh_rtt = if !snap.airplane_mode && snap.mobile_data_enabled {
            match self.probe_cellular().await {
                Some((false, _)) => return None,
                Some((true, rtt)) => rtt,
                None => self.last_rtt_ms(),
            }
        } else {
            self.last_rtt_ms()
        };
        let mut guard = modem.snapshot.write().await;
        guard.refresh_rf_score(fresh_rtt, &modem.rild);
        Some(guard.rf_score)
    }

    pub(super) async fn run_sweep_inner(
        &self,
        modem: &ModemService,
        snap: &ModemTelemetrySnapshot,
    ) -> AppResult<RfSweepResponse> {
        let (cap, cur, cur_e5gopt, cur_lock) = modem.capture_rf_baseline().await?;
        let (sup_lte, sup_nr) = decode_supported_bands(&cap);
        Self::refresh_ca_info(modem).await;
        let baseline_rtt = if !snap.airplane_mode && snap.mobile_data_enabled {
            match self.probe_cellular().await {
                Some((true, rtt)) => rtt,
                Some((false, _)) => None,
                None => self.last_rtt_ms(),
            }
        } else {
            self.last_rtt_ms()
        };
        let (
            baseline_score,
            baseline_ca_bw,
            baseline_ca_active,
            baseline_ca_carriers,
            baseline_nr_mode,
            baseline_endc_deact,
        ) = {
            let mut guard = modem.snapshot.write().await;
            guard.refresh_rf_score(baseline_rtt, &modem.rild);
            (
                guard.rf_score,
                guard.ca_bandwidth_mhz,
                guard.ca_active,
                guard.ca_carriers_mhz.clone(),
                guard.nr_mode,
                guard.endc_deactivated,
            )
        };
        let serving_band = snap
            .lte_anchor
            .as_ref()
            .map(|a| a.band.as_str())
            .or_else(|| (!snap.primary_band.is_empty()).then_some(snap.primary_band.as_str()));
        let candidates = build_sweep_candidates(SweepCandidateInput {
            supported_lte: &sup_lte,
            supported_nr: &sup_nr,
            cells: &snap.cells,
            serving_band,
            current_nr_mode: baseline_nr_mode,
            network_mode: &snap.network_mode,
        });
        if candidates.is_empty() {
            let msg = "no narrower band candidates available; kept current bands".to_string();
            self.push_event("sweep", &msg);
            return Ok(RfSweepResponse {
                ok: true,
                message: msg,
                status: self.status(),
            });
        }

        self.arm_rollback_baseline("auto_band_sweep", &cur, cur_e5gopt, cur_lock)?;

        let mut active_e5gopt = cur_e5gopt;
        let mut winner: Option<(SweepCandidate, u8)> = None;
        for cand in candidates {
            if self.arbitrator.is_esim_locked() {
                break;
            }
            if modem
                .encode_and_set_epbseh(&cur, &cand.lte_bands, &cand.nr_bands)
                .await
                .is_err()
            {
                continue;
            }
            let target_e5gopt = cand.nr_mode.map(encode_e5gopt).unwrap_or(cur_e5gopt);
            if target_e5gopt != active_e5gopt {
                if modem
                    .send_at(
                        PriorityLane::User,
                        &format!("AT+E5GOPT={target_e5gopt}"),
                        USER_TIMEOUT,
                    )
                    .await
                    .is_err()
                {
                    continue;
                }
                active_e5gopt = target_e5gopt;
            }
            let Some(tested_score) = self.settle_and_measure_candidate(modem, &cand).await else {
                continue;
            };
            if IdleSweepTracker::meets_hysteresis(baseline_score, tested_score)
                && winner.as_ref().is_none_or(|(_, s)| tested_score > *s)
            {
                winner = Some((cand, tested_score));
            }
        }

        if self.arbitrator.is_esim_locked() {
            return Err(AppError::conflict("sweep preempted: eSIM lock active"));
        }

        let now_boot = boottime_secs();
        let now_unix = now_unix_secs();
        let msg = if let Some((win, best_score)) = winner {
            let _ = modem
                .encode_and_set_epbseh(&cur, &win.lte_bands, &win.nr_bands)
                .await;
            let win_e5gopt = win.nr_mode.map(encode_e5gopt).unwrap_or(cur_e5gopt);
            if win_e5gopt != active_e5gopt {
                let _ = modem
                    .send_at(
                        PriorityLane::User,
                        &format!("AT+E5GOPT={win_e5gopt}"),
                        USER_TIMEOUT,
                    )
                    .await;
            }
            modem
                .set_nr_mode_cached(win.nr_mode.unwrap_or(baseline_nr_mode), baseline_endc_deact)
                .await;
            modem.invalidate_bands();
            let mut g = self.lock_inner();
            g.idle_sweep.record_applied(now_boot);
            if let Some(hash) = g.current_tower_hash.clone() {
                g.last_replayed_tower_hash = Some(hash.clone());
                if g.config.rf_map_enabled {
                    let _ = g.rf_map.record_sweep_result(
                        &hash,
                        win.lte_bands,
                        win.nr_bands,
                        win.nr_mode,
                        best_score,
                        now_unix,
                    );
                }
            }
            drop(g);
            self.push_event_marker(format!("sweep:{}_{best_score}", win.label));
            format!(
                "adopted {} candidate (score {baseline_score} -> {best_score})",
                win.label
            )
        } else {
            // Restore exact baseline EPBSEH + E5GOPT if no candidate cleared +15 pt hysteresis.
            let _ = modem
                .set_epbseh_masks(&cur.gsm_mask, &cur.umts_mask, &cur.lte_mask, &cur.nr_mask)
                .await;
            let _ = modem
                .send_at(
                    PriorityLane::User,
                    &format!("AT+E5GOPT={cur_e5gopt}"),
                    USER_TIMEOUT,
                )
                .await;
            modem
                .set_nr_mode_cached(baseline_nr_mode, baseline_endc_deact)
                .await;
            {
                let mut guard = modem.snapshot.write().await;
                guard.ca_bandwidth_mhz = baseline_ca_bw;
                guard.ca_active = baseline_ca_active;
                guard.ca_carriers_mhz = baseline_ca_carriers;
                guard.refresh_rf_score(baseline_rtt, &modem.rild);
            }
            modem.invalidate_bands();
            self.disarm_rollback("sweep_kept_baseline");
            format!("kept baseline bands (score {baseline_score}, no +15 pt gain)")
        };

        self.push_event("sweep", &msg);
        Ok(RfSweepResponse {
            ok: true,
            message: msg,
            status: self.status(),
        })
    }

    pub(super) async fn replay_rf_map_entry(
        &self,
        modem: &ModemService,
        entry: &RfMapEntry,
        current_score: u8,
        now_unix: u64,
    ) -> bool {
        let Ok(_permit) = self
            .arbitrator
            .try_acquire(ArbitratorOwner::AutoBandOptimizer)
        else {
            return false;
        };
        let Ok((_cap, cur, cur_e5gopt, cur_lock)) = modem.capture_rf_baseline().await else {
            return false;
        };
        if self
            .arm_rollback_baseline("rf_map_replay", &cur, cur_e5gopt, cur_lock)
            .is_err()
        {
            return false;
        }
        if modem
            .encode_and_set_epbseh(&cur, &entry.best_lte_bands, &entry.best_nr_bands)
            .await
            .is_err()
        {
            self.disarm_rollback("rf_map_replay_write_failed");
            self.lock_inner().last_replayed_tower_hash = Some(entry.tower_hash.clone());
            return false;
        }
        if let Some(nr_mode) = entry.best_nr_mode {
            let target_e5gopt = encode_e5gopt(nr_mode);
            if target_e5gopt != cur_e5gopt
                && modem
                    .send_at(
                        PriorityLane::User,
                        &format!("AT+E5GOPT={target_e5gopt}"),
                        USER_TIMEOUT,
                    )
                    .await
                    .is_ok()
            {
                let endc = modem.snapshot().await.endc_deactivated;
                modem.set_nr_mode_cached(nr_mode, endc).await;
            }
        }
        modem.invalidate_bands();
        {
            let mut g = self.lock_inner();
            g.last_replayed_tower_hash = Some(entry.tower_hash.clone());
            g.rf_map.mark_replayed(&entry.tower_hash, now_unix);
        }
        let prefix = tower_hash_prefix(&entry.tower_hash);
        self.push_event(
            "rf_map_replay",
            &format!(
                "replayed cached bands for tower {prefix} (score {current_score} -> cached {})",
                entry.best_score
            ),
        );
        self.push_event_marker(format!("rf_map:replay_{}", entry.best_score));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_presets_against_supported_bands_without_empty_masks() {
        let sup_lte = vec![1, 3, 5, 7, 8, 20, 28, 38, 40, 41];
        let sup_nr = vec![1, 3, 28, 41, 77, 78];

        let auto = plan_preset_bands(RfPreset::Auto, &sup_lte, &sup_nr);
        assert_eq!(auto.lte_bands, sup_lte);
        assert_eq!(auto.nr_mode, NrMode::SaNsa);
        assert!(!auto.endc_deactivated);

        let mid = plan_preset_bands(RfPreset::FiveGMidband, &sup_lte, &sup_nr);
        assert!(mid.lte_bands.contains(&7) && !mid.lte_bands.contains(&28));
        assert_eq!(mid.nr_bands, vec![41, 77, 78]);

        let lr = plan_preset_bands(RfPreset::LongRange, &sup_lte, &sup_nr);
        assert!(lr.lte_bands.contains(&28) && !lr.lte_bands.contains(&7));
        assert_eq!(lr.nr_bands, vec![28]);

        let cool = plan_preset_bands(RfPreset::CoolLte, &sup_lte, &sup_nr);
        assert_eq!(cool.nr_mode, NrMode::LteOnly);
        assert!(cool.endc_deactivated);
    }

    #[test]
    fn passive_sweep_requires_idle_dwell_and_degraded_rf_with_hysteresis() {
        let mut tracker = IdleSweepTracker::default();
        let cfg = RfAutoConfig::default();

        let mk = |now_boot_s, dl_mbps, ul_mbps| PassiveSweepInput {
            cfg: &cfg,
            now_boot_s,
            dl_mbps,
            ul_mbps,
            rf_score: 25,
            rtt_ms: Some(200),
            serving_rsrp: -110.0,
            cells: &[],
        };

        // Busy traffic -> never triggers.
        assert!(!tracker.should_trigger_passive_sweep(mk(100, 2.0, 0.5)));
        // Idle starts at t=200.
        assert!(!tracker.should_trigger_passive_sweep(mk(200, 0.01, 0.01)));
        // Still < 60s idle.
        assert!(!tracker.should_trigger_passive_sweep(mk(250, 0.01, 0.01)));
        // Idle >= 60s and score < 40 -> triggers!
        assert!(tracker.should_trigger_passive_sweep(mk(265, 0.01, 0.01)));
        tracker.record_applied(265);
        // Within 30m dwell -> blocked.
        assert!(!tracker.should_trigger_passive_sweep(mk(400, 0.01, 0.01)));
        assert!(!IdleSweepTracker::meets_hysteresis(50, 64));
        assert!(IdleSweepTracker::meets_hysteresis(50, 65));
    }

    #[test]
    fn builds_bounded_candidates_with_single_band_exclusion_and_5g_modes() {
        let sup_lte = vec![2, 4, 5, 12, 66, 71];
        let sup_nr = vec![41, 71, 77];

        // Congested LTE B12 without strong neighbors -> midband, exclude_serving, SA-only, NSA-only.
        let cands = build_sweep_candidates(SweepCandidateInput {
            supported_lte: &sup_lte,
            supported_nr: &sup_nr,
            cells: &[],
            serving_band: Some("B12"),
            current_nr_mode: NrMode::SaNsa,
            network_mode: "LTE",
        });
        assert_eq!(cands.len(), MAX_SWEEP_CANDIDATES);
        let labels: Vec<&str> = cands.iter().map(|c| c.label).collect();
        assert_eq!(
            labels,
            vec!["midband", "exclude_serving", "nr_sa_only", "nr_nsa_only"]
        );

        let excl = cands.iter().find(|c| c.label == "exclude_serving").unwrap();
        assert_eq!(excl.excluded_lte_band, Some(12));
        assert!(!excl.lte_bands.contains(&12));
        assert_eq!(excl.lte_bands, vec![2, 4, 5, 66, 71]);
        assert_eq!(excl.nr_bands, sup_nr);
        assert_eq!(excl.nr_mode, None);

        let sa = cands.iter().find(|c| c.label == "nr_sa_only").unwrap();
        assert_eq!(sa.nr_mode, Some(NrMode::SaOnly));
        assert_eq!(sa.lte_bands, sup_lte);
        assert_eq!(sa.nr_bands, sup_nr);

        let nsa = cands.iter().find(|c| c.label == "nr_nsa_only").unwrap();
        assert_eq!(nsa.nr_mode, Some(NrMode::NsaOnly));

        // With strong neighbors present, total remains strictly <= 4.
        let cells = vec![NeighborCell {
            rat: "LTE".into(),
            band: Some("B66".into()),
            pci: 202,
            arfcn: 66536,
            rsrp: -92.0,
            rsrq: -9.0,
            sinr: 12.0,
            serving: false,
        }];
        let cands_nbr = build_sweep_candidates(SweepCandidateInput {
            supported_lte: &sup_lte,
            supported_nr: &sup_nr,
            cells: &cells,
            serving_band: Some("B12"),
            current_nr_mode: NrMode::SaNsa,
            network_mode: "LTE",
        });
        assert!(cands_nbr.len() <= MAX_SWEEP_CANDIDATES);
        assert!(cands_nbr.iter().any(|c| c.label == "strong_neighbors"));
        assert!(cands_nbr.iter().any(|c| c.label == "exclude_serving"));
        assert!(cands_nbr.iter().any(|c| c.label == "nr_sa_only"));

        // LteOnly suppresses 5G mode candidates while preserving band candidates.
        let cands_lte_only = build_sweep_candidates(SweepCandidateInput {
            supported_lte: &sup_lte,
            supported_nr: &sup_nr,
            cells: &cells,
            serving_band: Some("B12"),
            current_nr_mode: NrMode::LteOnly,
            network_mode: "LTE",
        });
        assert!(cands_lte_only.iter().all(|c| c.nr_mode.is_none()));
        assert!(cands_lte_only.iter().any(|c| c.label == "exclude_serving"));

        // Single supported LTE band never yields an empty mask.
        let cands_single = build_sweep_candidates(SweepCandidateInput {
            supported_lte: &[12],
            supported_nr: &[],
            cells: &[],
            serving_band: Some("B12"),
            current_nr_mode: NrMode::LteOnly,
            network_mode: "LTE",
        });
        assert!(cands_single.is_empty());
    }
}
