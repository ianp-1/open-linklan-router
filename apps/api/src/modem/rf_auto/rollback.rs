use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::clock::{boottime_secs, now_unix_secs};
use crate::config::write_json_atomic_sync;
use crate::error::AppResult;

const ROLLBACK_FILE: &str = "state/rf_rollback.json";
/// Minimum settle time after an RF mutation before verification may disarm the timer.
pub const ROLLBACK_SETTLE_S: u64 = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingRfRollback {
    pub armed_at_unix_s: u64,
    pub armed_at_boot_s: u64,
    pub deadline_s: u64,
    pub reason: String,
    pub prev_epbseh: Option<[String; 4]>,
    pub prev_e5gopt: Option<u8>,
    pub prev_cell_lock_locked: bool,
}

impl PendingRfRollback {
    pub fn remaining_s(&self, now_boot_s: u64) -> u64 {
        let elapsed = now_boot_s.saturating_sub(self.armed_at_boot_s);
        self.deadline_s.saturating_sub(elapsed)
    }

    pub fn is_expired(&self, now_boot_s: u64, now_unix_s: u64) -> bool {
        // Reboot detection: if boot clock went backwards relative to armed_at_boot_s,
        // treat as immediate rollback candidate on boot.
        if now_boot_s < self.armed_at_boot_s {
            return true;
        }
        if now_boot_s.saturating_sub(self.armed_at_boot_s) >= self.deadline_s {
            return true;
        }
        now_unix_s.saturating_sub(self.armed_at_unix_s) >= self.deadline_s
    }

    pub fn is_settled(&self, now_boot_s: u64) -> bool {
        now_boot_s >= self.armed_at_boot_s
            && now_boot_s.saturating_sub(self.armed_at_boot_s) >= ROLLBACK_SETTLE_S
    }
}

#[derive(Debug, Clone)]
pub struct RollbackStore {
    path: PathBuf,
}

impl RollbackStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(ROLLBACK_FILE),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Option<PendingRfRollback> {
        let raw = fs::read_to_string(&self.path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn arm(
        &self,
        reason: impl Into<String>,
        deadline_s: u64,
        prev_epbseh: Option<[String; 4]>,
        prev_e5gopt: Option<u8>,
        prev_cell_lock_locked: bool,
    ) -> AppResult<PendingRfRollback> {
        let entry = PendingRfRollback {
            armed_at_unix_s: now_unix_secs(),
            armed_at_boot_s: boottime_secs(),
            deadline_s: deadline_s.clamp(30, 300),
            reason: reason.into(),
            prev_epbseh,
            prev_e5gopt,
            prev_cell_lock_locked,
        };
        write_json_atomic_sync(&self.path, &entry, 0o600)?;
        Ok(entry)
    }

    pub fn disarm(&self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_persists_arms_expires_and_detects_reboot() {
        let dir = tempfile::tempdir().unwrap();
        let store = RollbackStore::new(dir.path());
        assert!(store.load().is_none());

        let pending = store
            .arm(
                "manual_set_bands",
                90,
                Some([
                    "00000002".into(),
                    "00000091".into(),
                    "880800D5000007A0".into(),
                    "080800D5000001A000003000".into(),
                ]),
                Some(7),
                false,
            )
            .unwrap();
        let reloaded = store.load().unwrap();
        assert_eq!(reloaded, pending);
        assert!(!reloaded.is_expired(reloaded.armed_at_boot_s + 5, reloaded.armed_at_unix_s + 5));
        assert!(reloaded.is_expired(reloaded.armed_at_boot_s + 90, reloaded.armed_at_unix_s + 90));
        // Simulated reboot where monotonic boot clock resets below armed_at_boot_s:
        if reloaded.armed_at_boot_s > 0 {
            assert!(reloaded.is_expired(0, reloaded.armed_at_unix_s + 5));
        }

        store.disarm();
        assert!(store.load().is_none());
    }
}
