use std::sync::{Arc, Mutex};

use crate::error::{AppError, AppResult};
use crate::modem::RildClient;

/// Single-flight ownership priority for cellular modem RF mutations.
/// Strict ordering:
/// `EsimLockGuard (7) > DeadManRollback (6) > Manual (5) > ZombieSelfHeal (4) > ThermalGovernor (3) > AutoSimHook (2) > AutoBandOptimizer (1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ArbitratorOwner {
    AutoBandOptimizer = 1,
    AutoSimHook = 2,
    ThermalGovernor = 3,
    ZombieSelfHeal = 4,
    Manual = 5,
    DeadManRollback = 6,
    EsimLockGuard = 7,
}

impl ArbitratorOwner {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AutoBandOptimizer => "auto_band_optimizer",
            Self::AutoSimHook => "auto_sim_hook",
            Self::ThermalGovernor => "thermal_governor",
            Self::ZombieSelfHeal => "zombie_self_heal",
            Self::Manual => "manual",
            Self::DeadManRollback => "dead_man_rollback",
            Self::EsimLockGuard => "esim_lock",
        }
    }
}

#[derive(Debug, Default)]
struct ArbitratorState {
    owner: Option<ArbitratorOwner>,
}

/// Coordinates single-flight access to RF control mutations while strictly enforcing
/// `EsimMutualExclusion` via `RildClient::is_esim_locked()`.
#[derive(Clone)]
pub struct ModemControlArbitrator {
    rild: RildClient,
    state: Arc<Mutex<ArbitratorState>>,
}

pub struct ArbitratorPermit {
    owner: ArbitratorOwner,
    state: Arc<Mutex<ArbitratorState>>,
}

impl ArbitratorPermit {
    pub fn owner(&self) -> ArbitratorOwner {
        self.owner
    }
}

impl Drop for ArbitratorPermit {
    fn drop(&mut self) {
        if let Ok(mut g) = self.state.lock() {
            if g.owner == Some(self.owner) {
                g.owner = None;
            }
        }
    }
}

impl ModemControlArbitrator {
    pub fn new(rild: RildClient) -> Self {
        Self {
            rild,
            state: Arc::new(Mutex::new(ArbitratorState::default())),
        }
    }

    pub fn is_esim_locked(&self) -> bool {
        self.rild.is_esim_locked()
    }

    pub fn current_owner(&self) -> Option<ArbitratorOwner> {
        if self.rild.is_esim_locked() {
            return Some(ArbitratorOwner::EsimLockGuard);
        }
        self.state.lock().ok().and_then(|g| g.owner)
    }

    /// Attempt to acquire single-flight RF control ownership.
    /// Always denies while `EsimLockGuard` is held (`EsimMutualExclusion` invariant).
    pub fn try_acquire(&self, requester: ArbitratorOwner) -> AppResult<ArbitratorPermit> {
        if self.rild.is_esim_locked() {
            return Err(AppError::conflict(
                "modem control paused: eSIM ISD-R single-flight lock held",
            ));
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = guard.owner {
            return Err(AppError::conflict(format!(
                "modem control busy (held by {})",
                active.as_str()
            )));
        }
        guard.owner = Some(requester);
        Ok(ArbitratorPermit {
            owner: requester,
            state: Arc::clone(&self.state),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::redact::LogRing;
    use tokio::net::UnixListener;

    #[tokio::test]
    async fn enforces_single_flight_and_esim_mutual_exclusion() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("rild.sock");
        let _listener = UnixListener::bind(&sock).unwrap();
        let rild = RildClient::spawn(sock, LogRing::new());
        let arb = ModemControlArbitrator::new(rild.clone());

        let p1 = arb.try_acquire(ArbitratorOwner::AutoBandOptimizer).unwrap();
        assert_eq!(
            arb.current_owner(),
            Some(ArbitratorOwner::AutoBandOptimizer)
        );
        assert!(arb.try_acquire(ArbitratorOwner::ZombieSelfHeal).is_err());
        drop(p1);
        assert_eq!(arb.current_owner(), None);

        let esim_guard = rild.acquire_esim_lock().await.unwrap();
        assert!(arb.is_esim_locked());
        assert_eq!(arb.current_owner(), Some(ArbitratorOwner::EsimLockGuard));
        assert!(arb.try_acquire(ArbitratorOwner::DeadManRollback).is_err());
        assert!(arb.try_acquire(ArbitratorOwner::Manual).is_err());
        drop(esim_guard);

        let p2 = arb.try_acquire(ArbitratorOwner::DeadManRollback).unwrap();
        assert_eq!(arb.current_owner(), Some(ArbitratorOwner::DeadManRollback));
        drop(p2);
    }
}
