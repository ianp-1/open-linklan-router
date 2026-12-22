---
name: formal-verify
description: "Model-check open-linklan concurrency, A/B OTA crash safety, SGP.22 eSIM, multi-WAN failover, autonomous RF/Multi-SIM, hardware button remapping, debloat WAL recovery, and thermal/charging arbitration invariants with TLA+ TLC on Linux or WSL2."
---

# Formal Verification (`open-linklan`)

Verify concurrency, crash/power-loss atomicity, and hardware-boundary state machines in `apps/api` using the 8 TLA+ models in [formal/](../../../formal/) via `tlc.sh` on Linux (or WSL2 on Windows).

## 1. Check Covered Surfaces Since Last Sync

**Covered surfaces:** Re-audit matching models and re-run all 20 TLC checks whenever modifying:

## 2. Run All 20 TLC Checks (8 Models: 10 Positive + 10 Negative)

Run on Linux or WSL2 from repo root. Remove any leftover `states/` directory after failing `*_Buggy.cfg` runs.

```bash
export PATH="$HOME/.local/bin:$PATH"

# 10 positive configs (must PASS, exit 0)
tlc.sh -workers auto -config formal/AgentLifecycle.cfg formal/AgentLifecycle.tla
tlc.sh -workers auto -config formal/AgentUpdater.cfg formal/AgentUpdater.tla
tlc.sh -workers auto -config formal/EsimDownload.cfg formal/EsimDownload.tla
tlc.sh -workers auto -config formal/WanFailover.cfg formal/WanFailover.tla
tlc.sh -workers auto -config formal/WanFailover_Tailscale.cfg formal/WanFailover.tla
tlc.sh -workers auto -config formal/WanFailover_KillSwitch.cfg formal/WanFailover.tla
tlc.sh -workers auto -config formal/RfAndSimAutonomy.cfg formal/RfAndSimAutonomy.tla
tlc.sh -workers auto -config formal/ControlsRemap.cfg formal/ControlsRemap.tla
tlc.sh -workers auto -config formal/DebloatWalRecovery.cfg formal/DebloatWalRecovery.tla
tlc.sh -workers auto -config formal/ThermalChargeArbitration.cfg formal/ThermalChargeArbitration.tla

# 10 mandatory negative mutations (each must FAIL with a counterexample)
! tlc.sh -workers auto -config formal/AgentLifecycle_Buggy.cfg formal/AgentLifecycle.tla
! tlc.sh -workers auto -config formal/AgentUpdater_Buggy.cfg formal/AgentUpdater.tla
! tlc.sh -workers auto -config formal/EsimDownload_Buggy.cfg formal/EsimDownload.tla
! tlc.sh -workers auto -config formal/WanFailover_Buggy.cfg formal/WanFailover.tla
! tlc.sh -workers auto -config formal/WanFailover_Tailscale_Buggy.cfg formal/WanFailover.tla
! tlc.sh -workers auto -config formal/WanFailover_KillSwitch_Buggy.cfg formal/WanFailover.tla
! tlc.sh -workers auto -config formal/RfAndSimAutonomy_Buggy.cfg formal/RfAndSimAutonomy.tla
! tlc.sh -workers auto -config formal/ControlsRemap_Buggy.cfg formal/ControlsRemap.tla
! tlc.sh -workers auto -config formal/DebloatWalRecovery_Buggy.cfg formal/DebloatWalRecovery.tla
! tlc.sh -workers auto -config formal/ThermalChargeArbitration_Buggy.cfg formal/ThermalChargeArbitration.tla
```

## 3. Models, Invariants, Bounds & Buggy Mutations

### 3.1 `AgentLifecycle` (`formal/AgentLifecycle.tla`)
- **Covers:** `apps/api/src/{events.rs,main.rs,shim_exec.rs}`, `httpd/sse.rs`, `httpd/auth/`, `modem/{rild.rs,denylist.rs}`, `sysfs/mod.rs`.
- **Invariants:**
  - `SingleFlightRild` — at most 1 AT command in flight on `rild-atci` (prevents response interleaving).
  - `EsimLockExclusive` — `EsimLockGuard` blocks `user`/`fast`/`slow` lanes during ES10x APDUs.
  - `ZeroIdlePolling` — `sse_subscribers == 0` forces telemetry polling asleep (saves modem/battery).
  - `NoStaleBytesOnDesync` — desynced `rild-atci` stream drops and reconnects before sending.
  - `BoundedQueueAndThreads` — lane queues `<= MaxQueue`, blocking tasks (`argon_sem` + sysfs + shim) `<= MaxBlockingThreads`.
  - `DenylistEnforced` — NVRAM/USB-mode AT commands (`WIFIPA=`, `+EMACW`, `+EIMEI`, `+EGMR=1`, `+EUSBMODE=1`) never reach `rild-atci`.
- **Bounds:** `MaxSseSubscribers=2`, `MaxQueue=3` (runtime `64`), `MaxBlockingThreads=4` (`main.rs`), `MaxAuthPermits=2` (`auth/store.rs`). Safety only.
- **Buggy (`AgentLifecycle_Buggy.cfg`):** `AllowZeroIdlePollingBug = TRUE` leaves `polling = TRUE` after `SseUnsubscribe` -> violates `ZeroIdlePolling`.

### 3.2 `AgentUpdater` (`formal/AgentUpdater.tla`)
- **Covers:** `apps/api/src/updater/{mod.rs,state.rs}`, `apps/api/scripts/start.sh`.
- **Invariants:**
  - `NeverBootsUnverifiedOrDowngraded` — running slot is intact, Ed25519-verified, `build_seq >= current_build_seq`, `min_boot_stub_version <= BootStubVer`, matching `config.toml`.
  - `CrashSafeActiveSlot` — power loss at any `write tmp -> fsync -> rename -> fsync(dir)` step leaves `active_slot` intact and healthy.
  - `BoundedTrialRollback` — `trial_attempts` persisted (`>= 1`) before launching `trial_slot`, bounded by `MaxTrialAttempts`, reverting to `active_slot` + `config.toml.bak` on exhaustion.
  - `SupervisorFlockMutualExclusion` — at most 1 supervisor holds `supervisor.lock`.
- **Bounds:** `MaxSeq=3`, `BootStubVer=1`, `TrialTimeout=2`, `MaxTrialAttempts=2` (runtime `start.sh`: `3`), 2 supervisors, 2 slots. Assumes sound Ed25519/SHA-256 and POSIX `f2fs` rename.
- **Buggy (`AgentUpdater_Buggy.cfg`):** `AllowUnpersistedTrialLaunch = TRUE` launches `trial_slot` before persisting `trial_attempts` -> violates `BoundedTrialRollback`.

### 3.3 `EsimDownload` (`formal/EsimDownload.tla`)
- **Covers:** `apps/api/src/esim/{mod.rs,sgp22.rs,direct.rs,phone_proxy.rs,apdu.rs}`.
- **Invariants:**
  - `AtMostOneActiveChannelOrDownload` — at most 1 eSIM lock holder and 1 open ISD-R logical channel.
  - `CleanupOnFailure` — `Idle`/`Completed`/`Failed`/`Cancelled` always leaves `channel=0`, `download_lock=FALSE`, `active_workers={}`.
  - `NotificationRemovedOnlyAfterSmdpAck` — `BF30` deletes `BF2B` notifications strictly after SM-DP+ ack.
  - `BoundedCatBusyRetries` — `SW=9300` (`catBusy`) retries `<= MaxCatBusyRetries`.
- **Bounds:** `MaxChannels=4` (runtime `1..=4`), `MaxCatBusyRetries=3` (runtime `5`), `MaxPendingNotifs=2`, 2 workers, 2 idempotency keys. `SW=6CXX` (`MAX_LE_RETRIES=3`) and BER-TLV covered by Rust tests.
- **Buggy (`EsimDownload_Buggy.cfg`):** `AllowUnackedNotificationRemoval = TRUE` fires `BF30` before SM-DP+ ack -> violates `NotificationRemovedOnlyAfterSmdpAck`.

### 3.4 `WanFailover` (`formal/WanFailover.tla`)
- **Covers:** `apps/api/src/net/wan/`, `net/tailscale_rules.rs`, `net/doh.rs`, `net/softap.rs`, `esim/direct.rs`, `dns.rs`.
- **Exact product-automaton decomposition:** Observer slices (`WanFailover.cfg` Core+DoH, `WanFailover_Tailscale.cfg` Core+Tailscale, `WanFailover_KillSwitch.cfg` Core+KillSwitch) check all 11 invariants identically while cutting state space from `1,168,680` to `62k–135k` per slice.
- **Invariants:**
  - `TypeOK`, `SingleActiveWanAndRoute` (`route_table == TableFor(active_wan)` and active link is up).
  - `EthernetRoleMutuallyExclusive` (`eth_role="lan_tether"` forbids `eth0` WAN and `ethernet_only`).
  - `ModeLockRespected` (`cellular_only`/`wifi_only`/`ethernet_only` allow only locked WAN or `"none"`).
  - `NoDataCellularNeverBeatsHealthyFallback` (unhealthy/`no_data` cellular never beats healthy `ethernet`/`wifi`).
  - `CaptivePortalNeverBlackholesTraffic` (captive/assist disables `doh_redirect_active`; healthy non-captive beats captive).
  - `TailscaleRuleConvergesToActiveWan` (`pref 5240` tracks `route_table` once netlink sync clears).
  - `SmdpDnsInvalidatedOnWanSwitch` (`~smdp_dns_stale`; pooled SM-DP+ client & DNS cache reset on switch).
  - `ZeroIdleWifiOverhead` (`~WifiNeeded => ~wlan0_enabled`).
  - `HysteresisPreventsFlapping` (non-emergency switches respect cooldown & probe thresholds).
- **Bounds:** `FailThreshold=2` (runtime `3`), `RecoverThreshold=2`, `MaxCooldown=2` (runtime `30s`), `MaxAssistTtl=2`, 2 priority permutations. Safety only.
- **Buggy configs:** `WanFailover_Buggy.cfg` (`AllowNoDataCellularWinBug`), `WanFailover_Tailscale_Buggy.cfg` (`AllowTailscaleDriftBug`), `WanFailover_KillSwitch_Buggy.cfg` (kill-switch leak). Additional single-flag bugs in `.tla` (`AllowCaptiveBlackholeBug`, `AllowEthDualRoleBug`, `AllowIdleWifiWasteBug`, `AllowOscillationBug`).

### 3.5 `RfAndSimAutonomy` (`formal/RfAndSimAutonomy.tla`)
- **Covers:** `ModemControlArbitrator`, `apps/api/src/modem/`, `rf_rollback.json`, zombie self-heal L0–L3, auto-band optimizer, mobility detector, multi-SIM failover, `EsimLockGuard`.
- **Invariants & Liveness:**
  - `TypeOK`, `EsimMutualExclusion` (no RF write/SIM switch or active sweep while `esim_lock_held`).
  - `BoundedCfunRate` (`<= 3` per window, persisted across reboots), `BoundedSimSwitchRate` (`<= 2` per window, persisted).
  - `DeadLockRollbackSafety` (armed RF mutation persists `rf_rollback.json` with valid target; `dead_lock` always backed by live timer or boot recovery).
  - `FailoverAfterSelfHeal` (auto-SIM failover waits until active-SIM `ZombieSelfHeal` is exhausted).
  - `MobilityRevertsLock` (`cell_changes >= 2` suspends sweeps and reverts auto locks, queuing `mobility_revert_pending` if eSIM lock held).
  - `DeadLockEventuallyRecovers` (liveness): `[](rf_config = "dead_lock" => <>(rf_config /= "dead_lock"))`.
  - `MobilityEventuallyRevertsAutoLock` (liveness): `[]((mobile /\ lock_source = "auto") => <>(rf_config = "full_auto" /\ lock_source = "none"))`.
- **Bounds:** `MaxCfunPerWindow=3`, `MaxSimSwitchesPerWindow=2`, `RollbackTimeout=2` (runtime `90s`), `MobilityThreshold=2`, `MaxReboots=2`.
- **Buggy (`RfAndSimAutonomy_Buggy.cfg`):** `AllowUnpersistedRollbackBug = TRUE` omits `rf_rollback.json` -> violates `DeadLockRollbackSafety`. Additional flags: `AllowEsimExclusionBug`, `AllowCfunLoopBug`, `AllowSimPingPongBug`, `AllowPrematureFailoverBug`, `AllowMobilityStaleLockBug`.

### 3.6 `ControlsRemap` (`formal/ControlsRemap.tla`)
- **Covers:** `apps/api/src/services/controls/{fsm.rs,evdev.rs,mod.rs}`, `crates/linklan-types/src/controls.rs`.
- **Invariants:**
  - `TypeOK`, `NoGrabWhenStockOrCrashed` (`EVIOCGRAB` released when stock or agent dead).
  - `NeverBlocksHardwarePowerOff` (`KEY_POWER` held to `4.0s` unconditionally forwards hardware shutdown).
  - `ChordNeverLeaksPowerSleep` (Power+Side chord never leaks bare `KEY_POWER` sleep pulse).
  - `WakeWhenDisplayAsleep` (button press while asleep wakes screen without firing blind remapped action).
  - `EmergencyPowerOffReachable` (enforces `EVIOCGKEY` idle-check before grabbing after restart).
- **Bounds:** `HoldTicks=2`, `ChordTicks=1`, `PowerOffTicks=4`, `MaxRestarts=2`.
- **Buggy (`ControlsRemap_Buggy.cfg`):** `AllowSwallowPowerOffBug = TRUE` swallows Power hold past `PowerOffTicks` -> violates `NeverBlocksHardwarePowerOff`.

### 3.7 `DebloatWalRecovery` (`formal/DebloatWalRecovery.tla`)
- **Covers:** `apps/api/src/services/debloat.rs` (`DebloatManager`).
- **Invariants:** `TypeOK`, `StockKteNeverExposedOnLan`, `ProtectedTargetNeverMutated`, `WalCoversAllDisabledApks`, `ReconciledStateMatchesDevice`.
- **Bounds:** `MaxReboots=2`.
- **Buggy (`DebloatWalRecovery_Buggy.cfg`):** `AllowSkipFirewallOnPartialFailureBug = TRUE` -> violates `StockKteNeverExposedOnLan`.

### 3.8 `ThermalChargeArbitration` (`formal/ThermalChargeArbitration.tla`)
- **Covers:** `apps/api/src/services/thermal_governor.rs`, `thermal_service.rs`, `sysfs/battery.rs`, `httpd/routes_power.rs`.
- **Invariants:** `TypeOK`, `ThermalPauseHasPriority`, `UserCapPreservedAfterCooldownAndTopUp`, `NeverWritesUnsafeCurrentNode`, `NrScgYieldsToEsimLock`, `CooldownHysteresisRespected`.
- **Bounds:** `DwellTicks=2`, `MaxSysfsFails=1`.
- **Buggy (`ThermalChargeArbitration_Buggy.cfg`):** `AllowUncoordinatedDualWriterBug = TRUE`.

## 4. Handling Failures & Updating Models

1. Trace counterexamples directly against the exact code paths above.
2. **Real bug:** Fix product code. Never weaken a TLA+ invariant to make TLC pass.
3. **Modeling error / intentional state change:** Update `.tla`/`.cfg` so each step matches one indivisible code step.
4. Re-run all **20** checks (10 positive + 10 `*_Buggy.cfg`) and run `python3 .ci/repo-guard.py`.
