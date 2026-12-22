use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use ring::digest::{digest as sha256_digest, SHA256};
use serde::{Deserialize, Serialize};

use crate::config::write_json_atomic_sync;
use crate::error::AppResult;
use crate::services::{load_json_or_default, prune_window};
use crate::types::{NrMode, RfMobilityState};

const RF_MAP_FILE: &str = "state/rf_map.json";
pub const MAX_RF_MAP_ENTRIES: usize = 64;
pub const RF_MAP_EXPIRY_S: u64 = 14 * 86_400;
pub const RF_MAP_DROP_INVALIDATE_PTS: u8 = 20;
pub const MAX_SWEEPS_PER_DAY_PER_TOWER: u8 = 2;

pub const MOBILITY_WINDOW_S: u64 = 300;
pub const MOBILITY_CHANGE_THRESHOLD: usize = 2;
pub const MOBILITY_SWEEP_PAUSE_S: u64 = 900;

/// Privacy-preserving SHA-256 key for a cell tower/TAC cluster.
/// Never stores or exposes raw PLMN, Cell ID, or TAC.
pub fn hash_tower_key(
    sim_slot: u8,
    plmn: Option<&str>,
    tac: Option<&str>,
    cid: Option<&str>,
    pci: Option<u32>,
) -> Option<String> {
    let cluster = match (tac, cid, pci) {
        (Some(t), Some(c), _) => {
            // Cluster by TAC + coarse eNB prefix when hex CID has >= 4 chars.
            let enb = if c.len() > 2 { &c[..c.len() - 2] } else { c };
            format!("tac:{t}:enb:{enb}")
        }
        (Some(t), None, Some(p)) => format!("tac:{t}:pci:{p}"),
        (Some(t), None, None) => format!("tac:{t}"),
        (None, Some(c), _) => format!("cid:{c}"),
        (None, None, Some(p)) => format!("pci:{p}"),
        (None, None, None) => return None,
    };
    let plmn_part = plmn.unwrap_or("unknown");
    let digest = sha256_digest(
        &SHA256,
        format!("v1:{sim_slot}:{plmn_part}:{cluster}").as_bytes(),
    );
    Some(hex::encode(digest.as_ref()))
}

pub fn tower_hash_prefix(hash: &str) -> String {
    hash.chars().take(8).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RfMapEntry {
    pub tower_hash: String,
    pub best_lte_bands: Vec<u32>,
    pub best_nr_bands: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_nr_mode: Option<NrMode>,
    pub best_score: u8,
    pub updated_unix_s: u64,
    pub last_used_unix_s: u64,
    pub sweeps_today: u8,
    pub sweeps_day_bucket: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RfMapData {
    pub entries: Vec<RfMapEntry>,
}

#[derive(Debug, Clone)]
pub struct RfMapStore {
    path: PathBuf,
    data: RfMapData,
}

impl RfMapStore {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(RF_MAP_FILE);
        Self {
            data: load_json_or_default(&path),
            path,
        }
    }

    pub fn len(&self) -> usize {
        self.data.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.entries.is_empty()
    }

    pub fn save(&self) -> AppResult<()> {
        write_json_atomic_sync(&self.path, &self.data, 0o600)
    }

    pub fn clear(&mut self) -> AppResult<()> {
        self.data.entries.clear();
        self.save()
    }

    pub fn prune(&mut self, now_unix_s: u64) -> bool {
        let before = self.data.entries.len();
        self.data
            .entries
            .retain(|e| now_unix_s.saturating_sub(e.updated_unix_s) < RF_MAP_EXPIRY_S);
        if self.data.entries.len() > MAX_RF_MAP_ENTRIES {
            self.data
                .entries
                .sort_by_key(|a| std::cmp::Reverse(a.last_used_unix_s));
            self.data.entries.truncate(MAX_RF_MAP_ENTRIES);
        }
        self.data.entries.len() != before
    }

    pub fn get(&self, tower_hash: &str, now_unix_s: u64) -> Option<&RfMapEntry> {
        self.data.entries.iter().find(|e| {
            e.tower_hash == tower_hash
                && now_unix_s.saturating_sub(e.updated_unix_s) < RF_MAP_EXPIRY_S
        })
    }

    pub fn can_sweep_today(&self, tower_hash: &str, now_unix_s: u64) -> bool {
        let day = now_unix_s / 86_400;
        match self.get(tower_hash, now_unix_s) {
            Some(e) if e.sweeps_day_bucket == day => e.sweeps_today < MAX_SWEEPS_PER_DAY_PER_TOWER,
            _ => true,
        }
    }

    pub fn record_sweep_result(
        &mut self,
        tower_hash: &str,
        lte_bands: Vec<u32>,
        nr_bands: Vec<u32>,
        nr_mode: Option<NrMode>,
        score: u8,
        now_unix_s: u64,
    ) -> AppResult<()> {
        let day = now_unix_s / 86_400;
        if let Some(existing) = self
            .data
            .entries
            .iter_mut()
            .find(|e| e.tower_hash == tower_hash)
        {
            if existing.sweeps_day_bucket != day {
                existing.sweeps_day_bucket = day;
                existing.sweeps_today = 0;
            }
            existing.sweeps_today = existing.sweeps_today.saturating_add(1);
            if score >= existing.best_score || existing.best_lte_bands.is_empty() {
                existing.best_lte_bands = lte_bands;
                existing.best_nr_bands = nr_bands;
                existing.best_nr_mode = nr_mode;
                existing.best_score = score;
                existing.updated_unix_s = now_unix_s;
            }
            existing.last_used_unix_s = now_unix_s;
        } else {
            self.data.entries.push(RfMapEntry {
                tower_hash: tower_hash.to_string(),
                best_lte_bands: lte_bands,
                best_nr_bands: nr_bands,
                best_nr_mode: nr_mode,
                best_score: score,
                updated_unix_s: now_unix_s,
                last_used_unix_s: now_unix_s,
                sweeps_today: 1,
                sweeps_day_bucket: day,
            });
        }
        self.prune(now_unix_s);
        self.save()
    }

    pub fn mark_replayed(&mut self, tower_hash: &str, now_unix_s: u64) {
        if let Some(existing) = self
            .data
            .entries
            .iter_mut()
            .find(|e| e.tower_hash == tower_hash)
        {
            existing.last_used_unix_s = now_unix_s;
            let _ = self.save();
        }
    }

    pub fn remove(&mut self, tower_hash: &str) -> bool {
        let before = self.data.entries.len();
        self.data.entries.retain(|e| e.tower_hash != tower_hash);
        if self.data.entries.len() != before {
            let _ = self.save();
            return true;
        }
        false
    }

    /// Invalidate cached tower recommendation if observed score drops by > 20 pts below best_score.
    pub fn check_drop_invalidation(&mut self, tower_hash: &str, current_score: u8) -> bool {
        let before = self.data.entries.len();
        self.data.entries.retain(|e| {
            if e.tower_hash != tower_hash {
                return true;
            }
            e.best_score.saturating_sub(current_score) <= RF_MAP_DROP_INVALIDATE_PTS
        });
        if self.data.entries.len() != before {
            let _ = self.save();
            return true;
        }
        false
    }
}

#[derive(Debug, Default)]
pub struct MobilityTracker {
    last_tower_hash: Option<String>,
    transitions_boot_s: VecDeque<u64>,
    state: RfMobilityState,
    sweeps_paused_until_boot_s: u64,
}

impl MobilityTracker {
    pub fn state(&self) -> RfMobilityState {
        self.state
    }

    pub fn sweeps_paused(&self, now_boot_s: u64) -> bool {
        self.state == RfMobilityState::Mobile || now_boot_s < self.sweeps_paused_until_boot_s
    }

    /// Observe current tower hash. Returns `true` when transitioning into `Mobile`
    /// (signaling immediate revert to Full Auto).
    pub fn observe(&mut self, tower_hash: Option<&str>, now_boot_s: u64) -> bool {
        prune_window(
            &mut self.transitions_boot_s,
            now_boot_s,
            MOBILITY_WINDOW_S,
            true,
        );

        if let Some(hash) = tower_hash {
            if let Some(prev) = self.last_tower_hash.as_deref() {
                if prev != hash {
                    self.transitions_boot_s.push_back(now_boot_s);
                }
            }
            self.last_tower_hash = Some(hash.to_string());
        }

        if self.transitions_boot_s.len() >= MOBILITY_CHANGE_THRESHOLD {
            let was_stationary = self.state == RfMobilityState::Stationary;
            self.state = RfMobilityState::Mobile;
            self.sweeps_paused_until_boot_s = now_boot_s.saturating_add(MOBILITY_SWEEP_PAUSE_S);
            return was_stationary;
        }

        if self.state == RfMobilityState::Mobile && now_boot_s >= self.sweeps_paused_until_boot_s {
            self.state = RfMobilityState::Stationary;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tower_hash_is_sha256_and_never_contains_raw_ids() {
        let h =
            hash_tower_key(1, Some("310260"), Some("A1B2"), Some("00123456"), Some(101)).unwrap();
        assert_eq!(h.len(), 64);
        assert!(!h.contains("310260"));
        assert!(!h.contains("A1B2"));
        assert!(!h.contains("00123456"));
        assert_eq!(tower_hash_prefix(&h).len(), 8);
    }

    #[test]
    fn rf_map_enforces_lru_expiry_daily_limit_and_drop_invalidation() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = RfMapStore::load(dir.path());
        let base_t = 1_750_000_000u64;

        for i in 0..70u64 {
            let h = format!("{i:064x}");
            store
                .record_sweep_result(&h, vec![3, 7], vec![78], None, 80, base_t + i)
                .unwrap();
        }
        assert_eq!(store.len(), MAX_RF_MAP_ENTRIES);

        let latest = format!("{:064x}", 69u64);
        assert!(store.can_sweep_today(&latest, base_t + 70));
        store
            .record_sweep_result(
                &latest,
                vec![3, 7],
                vec![78],
                Some(NrMode::SaOnly),
                82,
                base_t + 70,
            )
            .unwrap();
        assert!(!store.can_sweep_today(&latest, base_t + 71));
        assert_eq!(
            store.get(&latest, base_t + 71).unwrap().best_nr_mode,
            Some(NrMode::SaOnly)
        );
        store.mark_replayed(&latest, base_t + 75);
        assert_eq!(
            store.get(&latest, base_t + 75).unwrap().last_used_unix_s,
            base_t + 75
        );

        // > 20 pt drop invalidates entry.
        assert!(store.check_drop_invalidation(&latest, 55));
        assert!(store.get(&latest, base_t + 72).is_none());

        // Legacy rf_map.json without best_nr_mode deserializes with None.
        let legacy: RfMapEntry = serde_json::from_str(
            r#"{"tower_hash":"abc","best_lte_bands":[7],"best_nr_bands":[78],"best_score":80,"updated_unix_s":10,"last_used_unix_s":10,"sweeps_today":1,"sweeps_day_bucket":0}"#,
        )
        .unwrap();
        assert_eq!(legacy.best_nr_mode, None);

        // Explicit remove deletes entry.
        let prev = format!("{:064x}", 68u64);
        assert!(store.remove(&prev));
        assert!(store.get(&prev, base_t + 72).is_none());

        // 14d expiry prunes remaining entries.
        assert!(store.prune(base_t + RF_MAP_EXPIRY_S + 100));
        assert!(store.is_empty());
    }

    #[test]
    fn mobility_detector_triggers_on_two_changes_in_five_minutes() {
        let mut mob = MobilityTracker::default();
        assert!(!mob.observe(Some("aaa"), 100));
        assert!(!mob.observe(Some("bbb"), 150));
        assert_eq!(mob.state(), RfMobilityState::Stationary);

        assert!(mob.observe(Some("ccc"), 220));
        assert_eq!(mob.state(), RfMobilityState::Mobile);
        assert!(mob.sweeps_paused(220));
        assert!(mob.sweeps_paused(220 + MOBILITY_SWEEP_PAUSE_S - 1));

        // After 15m pause with no new transitions, returns to stationary.
        assert!(!mob.observe(Some("ccc"), 220 + MOBILITY_SWEEP_PAUSE_S + 1));
        assert_eq!(mob.state(), RfMobilityState::Stationary);
    }
}
