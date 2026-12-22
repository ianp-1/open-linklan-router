---- MODULE RfAndSimAutonomy ----

\* Models the ModemControlArbitrator and autonomous cellular state machines for
\* open-linklan on the Linklan LA7-5G (mt6877 / mtkfusionrild):
\*   - EsimLockGuard: exclusive SGP.22 eSIM download / profile-switch lock.
\*   - ManualRfMutation: user band/cell/NR-mode writes (EPBSEH, E5GOPT, EMMCHLCK, EGMC).
\*   - DeadManRollback: 90s dead-man timer + atomic boot recovery from persisted
\*     rf_rollback.json under /data/local/linklan-agent/state/.
\*   - ZombieSelfHeal: staged active-SIM recovery
\*     L0 (clear locks) -> L1 (hitless EN-DC pause) -> L2 (data bounce) -> L3 (CFUN reset).
\*   - AutoBandOptimizer: idle-only band-exclusion sweep, suspended when mobile.
\*   - AutoSimFailover: Slot 0 <-> Slot 1/eSIM switch strictly after active-SIM
\*     self-heal has been attempted and exhausted.
\*   - MobilityDetector: >= MobilityThreshold (2) cell/TAC changes trip mobile=TRUE,
\*     immediately reverting automatic RF restrictions to Full Auto (or queuing urgent
\*     revert behind an active EsimLockGuard) and suspending sweeps.
\*   - Reboot: crash/restart at any step; volatile timers/locks reset while persisted
\*     rf_rollback.json, modem RF config, active SIM, and rolling-window rate counters
\*     survive.
\*
\* Runtime defaults map to bounded model constants:
\*   CFUN cap = 3 / rolling window -> MaxCfunPerWindow = 3
\*   SIM switch cap = 2 / rolling window -> MaxSimSwitchesPerWindow = 2
\*   Dead-man timer = 90s -> RollbackTimeout = 2
\*   Mobility threshold = 2 cell/TAC changes -> MobilityThreshold = 2

EXTENDS Naturals, FiniteSets

CONSTANTS
    MaxCfunPerWindow,
    MaxSimSwitchesPerWindow,
    RollbackTimeout,
    MobilityThreshold,
    MaxReboots,
    AllowEsimExclusionBug,
    AllowCfunLoopBug,
    AllowSimPingPongBug,
    AllowUnpersistedRollbackBug,
    AllowPrematureFailoverBug,
    AllowMobilityStaleLockBug

ASSUME MaxCfunPerWindow \in Nat /\ MaxCfunPerWindow >= 1
ASSUME MaxSimSwitchesPerWindow \in Nat /\ MaxSimSwitchesPerWindow >= 1
ASSUME RollbackTimeout \in Nat /\ RollbackTimeout >= 1
ASSUME MobilityThreshold \in Nat /\ MobilityThreshold >= 1
ASSUME MaxReboots \in Nat /\ MaxReboots >= 1
ASSUME AllowEsimExclusionBug \in BOOLEAN
ASSUME AllowCfunLoopBug \in BOOLEAN
ASSUME AllowSimPingPongBug \in BOOLEAN
ASSUME AllowUnpersistedRollbackBug \in BOOLEAN
ASSUME AllowPrematureFailoverBug \in BOOLEAN
ASSUME AllowMobilityStaleLockBug \in BOOLEAN

VARIABLES
    \* ModemControlArbitrator & eSIM mutual exclusion
    esim_lock_held,
    esim_exclusion_violated,
    \* Modem RF configuration & dead-man rollback (persisted rf_rollback.json)
    rf_config,
    lock_source,
    rf_rollback_armed,
    rf_rollback_persisted,
    rollback_timer,
    rollback_target,
    boot_recovery_pending,
    \* Cellular PDN & ZombieSelfHeal ladder
    pdn_healthy,
    heal_stage,
    self_heal_attempted,
    cfun_count,
    \* Multi-SIM / eSIM failover
    active_sim,
    sim_switch_count,
    premature_failover,
    \* AutoBandOptimizer & MobilityDetector
    router_idle,
    sweep_active,
    cell_changes,
    mobile,
    mobility_revert_pending,
    \* Crash / reboot bound for exhaustive safety + liveness verification
    reboot_count

arb_vars == <<esim_lock_held, esim_exclusion_violated>>
rf_vars == <<
    rf_config, lock_source, rf_rollback_armed, rf_rollback_persisted,
    rollback_timer, rollback_target, boot_recovery_pending
>>
heal_vars == <<pdn_healthy, heal_stage, self_heal_attempted, cfun_count>>
sim_vars == <<active_sim, sim_switch_count, premature_failover>>
opt_vars == <<router_idle, sweep_active, cell_changes, mobile, mobility_revert_pending>>
vars == <<arb_vars, rf_vars, heal_vars, sim_vars, opt_vars, reboot_count>>

RfCommands == {"EPBSEH", "E5GOPT", "EMMCHLCK", "EGMC"}
RfConfigs == {"full_auto", "ok_lock", "dead_lock"}
LockSources == {"none", "manual", "auto"}
RollbackTargets == {"none", "full_auto", "prev_manual_ok"}
HealStages == {"idle", "L0_done", "L1_done", "L2_done", "exhausted"}
SimSlots == {0, 1}

WanOk == pdn_healthy /\ (rf_config /= "dead_lock")

CanRunModemMutation ==
    ~esim_lock_held \/ AllowEsimExclusionBug

PrevKnownGoodTarget ==
    IF rf_config = "ok_lock" /\ lock_source = "manual"
    THEN "prev_manual_ok"
    ELSE "full_auto"

TargetRfConfig(tgt) ==
    IF tgt = "prev_manual_ok" THEN "ok_lock" ELSE "full_auto"

TargetLockSource(tgt) ==
    IF tgt = "prev_manual_ok" THEN "manual" ELSE "none"

Init ==
    /\ esim_lock_held = FALSE
    /\ esim_exclusion_violated = FALSE
    /\ rf_config = "full_auto"
    /\ lock_source = "none"
    /\ rf_rollback_armed = FALSE
    /\ rf_rollback_persisted = FALSE
    /\ rollback_timer = 0
    /\ rollback_target = "none"
    /\ boot_recovery_pending = FALSE
    /\ pdn_healthy = TRUE
    /\ heal_stage = "idle"
    /\ self_heal_attempted = FALSE
    /\ cfun_count = 0
    /\ active_sim = 0
    /\ sim_switch_count = 0
    /\ premature_failover = FALSE
    /\ router_idle = TRUE
    /\ sweep_active = FALSE
    /\ cell_changes = 0
    /\ mobile = FALSE
    /\ mobility_revert_pending = FALSE
    /\ reboot_count = 0

\* --- 1. EsimLockGuard (SGP.22 Download / Profile Switch) ---

AcquireEsimLock ==
    /\ ~boot_recovery_pending
    /\ ~esim_lock_held
    /\ ~mobility_revert_pending
    /\ ~(rf_rollback_armed /\ rollback_timer = 0)
    /\ esim_lock_held' = TRUE
    /\ sweep_active' = FALSE
    /\ UNCHANGED <<
        esim_exclusion_violated, rf_vars, heal_vars, sim_vars,
        router_idle, cell_changes, mobile, mobility_revert_pending, reboot_count
       >>

ReleaseEsimLock ==
    /\ esim_lock_held
    /\ esim_lock_held' = FALSE
    /\ UNCHANGED <<
        esim_exclusion_violated, rf_vars, heal_vars, sim_vars, opt_vars, reboot_count
       >>

\* --- 2. ManualRfMutation (EPBSEH / E5GOPT / EMMCHLCK / EGMC) ---

ManualRfMutation(cmd, outcome) ==
    /\ cmd \in RfCommands
    /\ outcome \in {"ok_lock", "dead_lock"}
    /\ ~boot_recovery_pending
    /\ ~rf_rollback_armed
    /\ ~sweep_active
    /\ ~mobility_revert_pending
    /\ CanRunModemMutation
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ rf_config' = outcome
    /\ lock_source' = "manual"
    /\ rf_rollback_armed' = TRUE
    /\ rf_rollback_persisted' = IF AllowUnpersistedRollbackBug THEN FALSE ELSE TRUE
    /\ rollback_timer' = RollbackTimeout
    /\ rollback_target' = PrevKnownGoodTarget
    /\ UNCHANGED <<
        esim_lock_held, boot_recovery_pending, heal_vars, sim_vars, opt_vars, reboot_count
       >>

ManualClearLocks ==
    /\ ~boot_recovery_pending
    /\ rf_config /= "full_auto"
    /\ CanRunModemMutation
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ rf_config' = "full_auto"
    /\ lock_source' = "none"
    /\ rf_rollback_armed' = FALSE
    /\ rf_rollback_persisted' = FALSE
    /\ rollback_timer' = 0
    /\ rollback_target' = "none"
    /\ mobility_revert_pending' = FALSE
    /\ UNCHANGED <<
        esim_lock_held, boot_recovery_pending, heal_vars, sim_vars,
        router_idle, sweep_active, cell_changes, mobile, reboot_count
       >>

\* --- 3. DeadManRollback (90s Timer + Boot Recovery from rf_rollback.json) ---

ConfirmRfMutationOk ==
    /\ ~boot_recovery_pending
    /\ rf_rollback_armed
    /\ ~mobility_revert_pending
    /\ WanOk
    /\ rf_rollback_armed' = FALSE
    /\ rf_rollback_persisted' = FALSE
    /\ rollback_timer' = 0
    /\ rollback_target' = "none"
    /\ UNCHANGED <<
        arb_vars, rf_config, lock_source, boot_recovery_pending,
        heal_vars, sim_vars, opt_vars, reboot_count
       >>

TickRollbackTimer ==
    /\ ~boot_recovery_pending
    /\ rf_rollback_armed
    /\ rollback_timer > 0
    /\ rollback_timer' = rollback_timer - 1
    /\ UNCHANGED <<
        arb_vars, rf_config, lock_source, rf_rollback_armed, rf_rollback_persisted,
        rollback_target, boot_recovery_pending, heal_vars, sim_vars, opt_vars, reboot_count
       >>

ExecuteDeadManRollback ==
    /\ ~boot_recovery_pending
    /\ rf_rollback_armed
    /\ rollback_timer = 0
    /\ CanRunModemMutation
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ rf_config' = TargetRfConfig(rollback_target)
    /\ lock_source' = TargetLockSource(rollback_target)
    /\ rf_rollback_armed' = FALSE
    /\ rf_rollback_persisted' = FALSE
    /\ rollback_timer' = 0
    /\ rollback_target' = "none"
    /\ mobility_revert_pending' = FALSE
    /\ UNCHANGED <<
        esim_lock_held, boot_recovery_pending, heal_vars, sim_vars,
        router_idle, sweep_active, cell_changes, mobile, reboot_count
       >>

BootRecoverRollback ==
    /\ boot_recovery_pending
    /\ CanRunModemMutation
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ rf_config' = TargetRfConfig(rollback_target)
    /\ lock_source' = TargetLockSource(rollback_target)
    /\ rf_rollback_armed' = FALSE
    /\ rf_rollback_persisted' = FALSE
    /\ rollback_timer' = 0
    /\ rollback_target' = "none"
    /\ boot_recovery_pending' = FALSE
    /\ mobility_revert_pending' = FALSE
    /\ UNCHANGED <<
        esim_lock_held, heal_vars, sim_vars,
        router_idle, sweep_active, cell_changes, mobile, reboot_count
       >>

\* --- 4. ZombieSelfHeal (L0 Clear Locks -> L1 EN-DC Pause -> L2 Data Bounce -> L3 CFUN) ---

EnvPdnGoZombie ==
    /\ ~boot_recovery_pending
    /\ pdn_healthy
    /\ pdn_healthy' = FALSE
    /\ heal_stage' = "idle"
    /\ self_heal_attempted' = FALSE
    /\ sweep_active' = FALSE
    /\ UNCHANGED <<
        arb_vars, rf_vars, cfun_count, sim_vars,
        router_idle, cell_changes, mobile, mobility_revert_pending, reboot_count
       >>

SelfHealL0ClearLocks(recovered) ==
    /\ recovered \in BOOLEAN
    /\ ~boot_recovery_pending
    /\ ~pdn_healthy
    /\ heal_stage = "idle"
    /\ CanRunModemMutation
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ rf_config' = "full_auto"
    /\ lock_source' = "none"
    /\ rf_rollback_armed' = FALSE
    /\ rf_rollback_persisted' = FALSE
    /\ rollback_timer' = 0
    /\ rollback_target' = "none"
    /\ sweep_active' = FALSE
    /\ mobility_revert_pending' = FALSE
    /\ pdn_healthy' = recovered
    /\ heal_stage' = IF recovered THEN "idle" ELSE "L0_done"
    /\ self_heal_attempted' = IF recovered THEN FALSE ELSE TRUE
    /\ UNCHANGED <<
        esim_lock_held, boot_recovery_pending, cfun_count, sim_vars,
        router_idle, cell_changes, mobile, reboot_count
       >>

SelfHealL1EndcPause(recovered) ==
    /\ recovered \in BOOLEAN
    /\ ~boot_recovery_pending
    /\ ~pdn_healthy
    /\ heal_stage = "L0_done"
    /\ CanRunModemMutation
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ pdn_healthy' = recovered
    /\ heal_stage' = IF recovered THEN "idle" ELSE "L1_done"
    /\ self_heal_attempted' = IF recovered THEN FALSE ELSE TRUE
    /\ UNCHANGED <<
        esim_lock_held, rf_vars, cfun_count, sim_vars, opt_vars, reboot_count
       >>

SelfHealL2DataBounce(recovered) ==
    /\ recovered \in BOOLEAN
    /\ ~boot_recovery_pending
    /\ ~pdn_healthy
    /\ heal_stage = "L1_done"
    /\ CanRunModemMutation
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ pdn_healthy' = recovered
    /\ heal_stage' = IF recovered THEN "idle" ELSE "L2_done"
    /\ self_heal_attempted' = IF recovered THEN FALSE ELSE TRUE
    /\ UNCHANGED <<
        esim_lock_held, rf_vars, cfun_count, sim_vars, opt_vars, reboot_count
       >>

SelfHealL3CfunReset(recovered) ==
    /\ recovered \in BOOLEAN
    /\ ~boot_recovery_pending
    /\ ~pdn_healthy
    /\ heal_stage = "L2_done"
    /\ CanRunModemMutation
    /\ IF AllowCfunLoopBug
       THEN cfun_count <= MaxCfunPerWindow
       ELSE cfun_count < MaxCfunPerWindow
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ cfun_count' = cfun_count + 1
    /\ pdn_healthy' = recovered
    /\ heal_stage' = IF recovered THEN "idle" ELSE "exhausted"
    /\ self_heal_attempted' = IF recovered THEN FALSE ELSE TRUE
    /\ UNCHANGED <<
        esim_lock_held, rf_vars, sim_vars, opt_vars, reboot_count
       >>

SelfHealSkipCfunAtCap ==
    /\ ~boot_recovery_pending
    /\ ~pdn_healthy
    /\ heal_stage = "L2_done"
    /\ ~AllowCfunLoopBug
    /\ cfun_count >= MaxCfunPerWindow
    /\ heal_stage' = "exhausted"
    /\ UNCHANGED <<
        arb_vars, rf_vars, pdn_healthy, self_heal_attempted, cfun_count,
        sim_vars, opt_vars, reboot_count
       >>

\* --- 5. AutoSimFailover (Slot 0 <-> Slot 1 / eSIM Profile Switch) ---

AutoSimFailoverSwitch(new_pdn_ok) ==
    /\ new_pdn_ok \in BOOLEAN
    /\ ~boot_recovery_pending
    /\ ~pdn_healthy
    /\ CanRunModemMutation
    /\ IF AllowPrematureFailoverBug
       THEN TRUE
       ELSE (heal_stage = "exhausted" /\ self_heal_attempted)
    /\ IF AllowSimPingPongBug
       THEN sim_switch_count <= MaxSimSwitchesPerWindow
       ELSE sim_switch_count < MaxSimSwitchesPerWindow
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ premature_failover' = (premature_failover \/ ~self_heal_attempted \/ heal_stage /= "exhausted")
    /\ active_sim' = IF active_sim = 0 THEN 1 ELSE 0
    /\ sim_switch_count' = sim_switch_count + 1
    /\ pdn_healthy' = new_pdn_ok
    /\ heal_stage' = "idle"
    /\ self_heal_attempted' = FALSE
    /\ sweep_active' = FALSE
    /\ UNCHANGED <<
        esim_lock_held, rf_vars, cfun_count,
        router_idle, cell_changes, mobile, mobility_revert_pending, reboot_count
       >>

RateWindowReset ==
    /\ ~boot_recovery_pending
    /\ (cfun_count > 0 \/ sim_switch_count > 0)
    /\ cfun_count' = 0
    /\ sim_switch_count' = 0
    /\ UNCHANGED <<
        arb_vars, rf_vars, pdn_healthy, heal_stage, self_heal_attempted,
        active_sim, premature_failover, opt_vars, reboot_count
       >>

\* --- 6. AutoBandOptimizer (Idle-Only Band-Exclusion Sweep) ---

EnvSetRouterIdle(idle) ==
    /\ idle \in BOOLEAN
    /\ idle /= router_idle
    /\ ~boot_recovery_pending
    /\ router_idle' = idle
    /\ sweep_active' = IF idle THEN sweep_active ELSE FALSE
    /\ UNCHANGED <<
        arb_vars, rf_vars, heal_vars, sim_vars,
        cell_changes, mobile, mobility_revert_pending, reboot_count
       >>

StartAutoBandSweep ==
    /\ ~boot_recovery_pending
    /\ router_idle
    /\ ~mobile
    /\ ~sweep_active
    /\ ~rf_rollback_armed
    /\ ~mobility_revert_pending
    /\ pdn_healthy
    /\ lock_source /= "manual"
    /\ CanRunModemMutation
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ sweep_active' = TRUE
    /\ UNCHANGED <<
        esim_lock_held, rf_vars, heal_vars, sim_vars,
        router_idle, cell_changes, mobile, mobility_revert_pending, reboot_count
       >>

AutoBandApplyResult(outcome) ==
    /\ outcome \in {"ok_lock", "dead_lock"}
    /\ ~boot_recovery_pending
    /\ sweep_active
    /\ router_idle
    /\ ~mobile
    /\ CanRunModemMutation
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ sweep_active' = FALSE
    /\ rf_config' = outcome
    /\ lock_source' = "auto"
    /\ rf_rollback_armed' = TRUE
    /\ rf_rollback_persisted' = IF AllowUnpersistedRollbackBug THEN FALSE ELSE TRUE
    /\ rollback_timer' = RollbackTimeout
    /\ rollback_target' = "full_auto"
    /\ UNCHANGED <<
        esim_lock_held, boot_recovery_pending, heal_vars, sim_vars,
        router_idle, cell_changes, mobile, mobility_revert_pending, reboot_count
       >>

CancelAutoBandSweep ==
    /\ ~boot_recovery_pending
    /\ sweep_active
    /\ sweep_active' = FALSE
    /\ UNCHANGED <<
        arb_vars, rf_vars, heal_vars, sim_vars,
        router_idle, cell_changes, mobile, mobility_revert_pending, reboot_count
       >>

\* --- 7. MobilityDetector (>= MobilityThreshold Cell/TAC Changes) ---

DetectCellOrTacChange ==
    /\ ~boot_recovery_pending
    /\ cell_changes < MobilityThreshold
    /\ LET next_cc == cell_changes + 1
           tripped == next_cc >= MobilityThreshold
           has_auto_lock == lock_source = "auto"
           revert_now == tripped /\ ~AllowMobilityStaleLockBug /\ has_auto_lock /\ ~esim_lock_held
           defer_revert == tripped /\ ~AllowMobilityStaleLockBug /\ has_auto_lock /\ esim_lock_held
       IN
           /\ cell_changes' = next_cc
           /\ mobile' = (mobile \/ tripped)
           /\ sweep_active' = IF tripped /\ ~AllowMobilityStaleLockBug THEN FALSE ELSE sweep_active
           /\ rf_config' = IF revert_now THEN "full_auto" ELSE rf_config
           /\ lock_source' = IF revert_now THEN "none" ELSE lock_source
           /\ rf_rollback_armed' = IF revert_now THEN FALSE ELSE rf_rollback_armed
           /\ rf_rollback_persisted' =
               IF revert_now THEN FALSE
               ELSE IF defer_revert THEN TRUE
               ELSE rf_rollback_persisted
           /\ rollback_timer' = IF revert_now THEN 0 ELSE rollback_timer
           /\ rollback_target' =
               IF revert_now THEN "none"
               ELSE IF defer_revert THEN "full_auto"
               ELSE rollback_target
           /\ mobility_revert_pending' = (mobility_revert_pending \/ defer_revert)
           /\ UNCHANGED <<
               arb_vars, boot_recovery_pending, heal_vars, sim_vars, router_idle, reboot_count
              >>

ExecutePendingMobilityRevert ==
    /\ ~boot_recovery_pending
    /\ mobility_revert_pending
    /\ CanRunModemMutation
    /\ esim_exclusion_violated' = (esim_exclusion_violated \/ esim_lock_held)
    /\ rf_config' = "full_auto"
    /\ lock_source' = "none"
    /\ rf_rollback_armed' = FALSE
    /\ rf_rollback_persisted' = FALSE
    /\ rollback_timer' = 0
    /\ rollback_target' = "none"
    /\ mobility_revert_pending' = FALSE
    /\ UNCHANGED <<
        esim_lock_held, boot_recovery_pending, heal_vars, sim_vars,
        router_idle, sweep_active, cell_changes, mobile, reboot_count
       >>

MobilityWindowReset ==
    /\ ~boot_recovery_pending
    /\ cell_changes > 0
    /\ ~mobility_revert_pending
    /\ cell_changes' = 0
    /\ mobile' = FALSE
    /\ UNCHANGED <<
        arb_vars, rf_vars, heal_vars, sim_vars,
        router_idle, sweep_active, mobility_revert_pending, reboot_count
       >>

\* --- 8. Crash / Reboot at Any Step ---

Reboot ==
    /\ reboot_count < MaxReboots
    /\ reboot_count' = reboot_count + 1
    \* Volatile state clears on crash/restart
    /\ esim_lock_held' = FALSE
    /\ rf_rollback_armed' = FALSE
    /\ rollback_timer' = 0
    /\ heal_stage' = "idle"
    /\ self_heal_attempted' = FALSE
    /\ sweep_active' = FALSE
    /\ cell_changes' = 0
    /\ mobile' = FALSE
    /\ mobility_revert_pending' = FALSE
    \* Boot recovery triggers iff rf_rollback.json was persisted to /data
    /\ boot_recovery_pending' = rf_rollback_persisted
    \* Persisted state survives: rf_config, lock_source, rf_rollback_persisted,
    \* rollback_target, pdn_healthy, cfun_count, active_sim, sim_switch_count
    /\ UNCHANGED <<
        esim_exclusion_violated, rf_config, lock_source, rf_rollback_persisted,
        rollback_target, pdn_healthy, cfun_count, sim_vars, router_idle
       >>

Next ==
    \/ AcquireEsimLock
    \/ ReleaseEsimLock
    \/ \E cmd \in RfCommands, outcome \in {"ok_lock", "dead_lock"} : ManualRfMutation(cmd, outcome)
    \/ ManualClearLocks
    \/ ConfirmRfMutationOk
    \/ TickRollbackTimer
    \/ ExecuteDeadManRollback
    \/ BootRecoverRollback
    \/ EnvPdnGoZombie
    \/ \E r \in BOOLEAN : SelfHealL0ClearLocks(r)
    \/ \E r \in BOOLEAN : SelfHealL1EndcPause(r)
    \/ \E r \in BOOLEAN : SelfHealL2DataBounce(r)
    \/ \E r \in BOOLEAN : SelfHealL3CfunReset(r)
    \/ SelfHealSkipCfunAtCap
    \/ \E ok \in BOOLEAN : AutoSimFailoverSwitch(ok)
    \/ RateWindowReset
    \/ \E idle \in BOOLEAN : EnvSetRouterIdle(idle)
    \/ StartAutoBandSweep
    \/ \E outcome \in {"ok_lock", "dead_lock"} : AutoBandApplyResult(outcome)
    \/ CancelAutoBandSweep
    \/ DetectCellOrTacChange
    \/ ExecutePendingMobilityRevert
    \/ MobilityWindowReset
    \/ Reboot

Fairness ==
    /\ WF_vars(ReleaseEsimLock)
    /\ WF_vars(TickRollbackTimer)
    /\ WF_vars(ExecuteDeadManRollback)
    /\ WF_vars(BootRecoverRollback)
    /\ WF_vars(ExecutePendingMobilityRevert)

Spec == Init /\ [][Next]_vars /\ Fairness

\* --- Safety Invariants ---

TypeOK ==
    /\ esim_lock_held \in BOOLEAN
    /\ esim_exclusion_violated \in BOOLEAN
    /\ rf_config \in RfConfigs
    /\ lock_source \in LockSources
    /\ rf_rollback_armed \in BOOLEAN
    /\ rf_rollback_persisted \in BOOLEAN
    /\ rollback_timer \in 0..RollbackTimeout
    /\ rollback_target \in RollbackTargets
    /\ boot_recovery_pending \in BOOLEAN
    /\ pdn_healthy \in BOOLEAN
    /\ heal_stage \in HealStages
    /\ self_heal_attempted \in BOOLEAN
    /\ cfun_count \in 0..(MaxCfunPerWindow + 1)
    /\ active_sim \in SimSlots
    /\ sim_switch_count \in 0..(MaxSimSwitchesPerWindow + 1)
    /\ premature_failover \in BOOLEAN
    /\ router_idle \in BOOLEAN
    /\ sweep_active \in BOOLEAN
    /\ cell_changes \in 0..MobilityThreshold
    /\ mobile \in BOOLEAN
    /\ mobility_revert_pending \in BOOLEAN
    /\ reboot_count \in 0..MaxReboots

EsimMutualExclusion ==
    /\ ~esim_exclusion_violated
    /\ (esim_lock_held => ~sweep_active)

BoundedCfunRate ==
    cfun_count <= MaxCfunPerWindow

BoundedSimSwitchRate ==
    sim_switch_count <= MaxSimSwitchesPerWindow

DeadLockRollbackSafety ==
    /\ (rf_rollback_armed =>
            /\ rf_rollback_persisted
            /\ rollback_target \in {"full_auto", "prev_manual_ok"})
    /\ (boot_recovery_pending =>
            /\ rf_rollback_persisted
            /\ rollback_target \in {"full_auto", "prev_manual_ok"})
    /\ (rf_config = "dead_lock" =>
            /\ rf_rollback_persisted
            /\ rollback_target \in {"full_auto", "prev_manual_ok"}
            /\ (rf_rollback_armed \/ boot_recovery_pending))

FailoverAfterSelfHeal ==
    ~premature_failover

MobilityRevertsLock ==
    mobile =>
        /\ ~sweep_active
        /\ (lock_source = "auto" => mobility_revert_pending)

\* --- Liveness Properties ---

DeadLockEventuallyRecovers ==
    [](rf_config = "dead_lock" => <>(rf_config /= "dead_lock"))

MobilityEventuallyRevertsAutoLock ==
    []((mobile /\ lock_source = "auto") => <>(rf_config = "full_auto" /\ lock_source = "none"))

====
