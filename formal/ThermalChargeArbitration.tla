----------------------- MODULE ThermalChargeArbitration -----------------------
EXTENDS Naturals

(*
 * Formal safety and liveness model for coupled MT6360 Smart Charging, 24/7 Desk
 * Battery Care, 1-tap Travel Top-Up, and 3-Stage Thermal Governor arbitration:
 *   - apps/api/src/services/thermal_governor.rs (ThermalGovernor, ThermalGovernorExecutor)
 *   - apps/api/src/services/thermal_service.rs (ThermalGovernorManager, pending_nr_scg_shed)
 *   - apps/api/src/sysfs/battery.rs (DeskChargeController, apply_thermal_charge_pause)
 *   - apps/api/src/httpd/routes_power.rs (put_power_charging, post_power_top_up)
 *
 * Key safety promises:
 *   1. ThermalPauseHasPriority: Thermal Stage 1+ safe pause (enable_sc=1, sc_tuisoc=50)
 *      is never overridden by Top-Up expiry/start or user Desk Cap edits while hot.
 *   2. UserCapPreservedAfterCooldownAndTopUp: Once cooled to Normal and Top-Up is
 *      inactive, hardware converges back to the user's authoritative Desk Cap (never
 *      permanently overwritten by stale Top-Up 100% or stranded at pause50).
 *   3. NeverWritesUnsafeCurrentNode: Charging pause uses strictly MT6360 Smart Charging
 *      nodes (enable_sc/sc_tuisoc), never current_cmd 0 1 or chg1_current=0.
 *   4. NrScgYieldsToEsimLock: Stage 2 NR SCG shed/restore defers behind EsimLockGuard.
 *   5. CooldownHysteresisRespected: Stage step-down requires continuous DwellTicks.
 *)

CONSTANTS
    DwellTicks,
    MaxSysfsFails,
    AllowUncoordinatedDualWriterBug,
    AllowDestructiveTakeBug,
    AllowUnsafeCurrentCmdBug,
    AllowNrScgDuringEsimBug,
    AllowPrematureCooldownBug

ASSUME
    /\ DwellTicks \in 1..3
    /\ MaxSysfsFails \in 0..2
    /\ AllowUncoordinatedDualWriterBug \in BOOLEAN
    /\ AllowDestructiveTakeBug \in BOOLEAN
    /\ AllowUnsafeCurrentCmdBug \in BOOLEAN
    /\ AllowNrScgDuringEsimBug \in BOOLEAN
    /\ AllowPrematureCooldownBug \in BOOLEAN

UserCaps == {"off", "desk60", "desk80"}
HwCaps == {"off", "desk60", "desk80", "pause50"}
SavedCaps == {"none", "off", "desk60", "desk80"}
PendingNr == {"none", "shed", "restore"}

VARIABLES
    user_cap,
    topup_active,
    topup_restore,
    stage,
    cool_dwell,
    hw_cap,
    hw_sync_pending,
    saved_pre_pause,
    esim_lock,
    nr_scg_hw,
    pending_nr_scg,
    unsafe_current_cmd_written,
    esim_violation,
    premature_stepdown,
    sysfs_fail_budget

vars == <<
    user_cap, topup_active, topup_restore, stage, cool_dwell,
    hw_cap, hw_sync_pending, saved_pre_pause, esim_lock, nr_scg_hw,
    pending_nr_scg, unsafe_current_cmd_written, esim_violation,
    premature_stepdown, sysfs_fail_budget
>>

(* Single-owner desired hardware state computed purely from authoritative layers *)
DesiredHwCap(uCap, topUp, stg) ==
    IF stg >= 1 THEN "pause50"
    ELSE IF topUp THEN "off"
    ELSE uCap

TypeOK ==
    /\ user_cap \in UserCaps
    /\ topup_active \in BOOLEAN
    /\ topup_restore \in UserCaps
    /\ stage \in 0..3
    /\ cool_dwell \in 0..DwellTicks
    /\ hw_cap \in HwCaps
    /\ hw_sync_pending \in BOOLEAN
    /\ saved_pre_pause \in SavedCaps
    /\ esim_lock \in BOOLEAN
    /\ nr_scg_hw \in BOOLEAN
    /\ pending_nr_scg \in PendingNr
    /\ unsafe_current_cmd_written \in BOOLEAN
    /\ esim_violation \in BOOLEAN
    /\ premature_stepdown \in BOOLEAN
    /\ sysfs_fail_budget \in 0..MaxSysfsFails

Init ==
    /\ user_cap = "desk60"
    /\ topup_active = FALSE
    /\ topup_restore = "desk60"
    /\ stage = 0
    /\ cool_dwell = 0
    /\ hw_cap = "desk60"
    /\ hw_sync_pending = FALSE
    /\ saved_pre_pause = "none"
    /\ esim_lock = FALSE
    /\ nr_scg_hw = FALSE
    /\ pending_nr_scg = "none"
    /\ unsafe_current_cmd_written = FALSE
    /\ esim_violation = FALSE
    /\ premature_stepdown = FALSE
    /\ sysfs_fail_budget = MaxSysfsFails

(* User updates persistent Desk Battery Care cap via PUT /api/power/charging *)
UserSetDeskCap(cap) ==
    /\ cap \in UserCaps
    /\ cap /= user_cap
    /\ user_cap' = cap
    /\ topup_active' = FALSE
    /\ topup_restore' = cap
    /\ IF AllowUncoordinatedDualWriterBug THEN
           (* Production bug: routes_power.rs writes sysfs directly even during thermal Stage 1+,
              without updating ThermalGovernorExecutor.saved_pre_pause_charging. *)
           /\ hw_cap' = cap
           /\ hw_sync_pending' = FALSE
           /\ UNCHANGED sysfs_fail_budget
       ELSE
           LET target == DesiredHwCap(cap, FALSE, stage) IN
           \/ /\ hw_cap' = target
              /\ hw_sync_pending' = FALSE
              /\ UNCHANGED sysfs_fail_budget
           \/ /\ sysfs_fail_budget > 0
              /\ hw_cap /= target
              /\ UNCHANGED hw_cap
              /\ hw_sync_pending' = TRUE
              /\ sysfs_fail_budget' = sysfs_fail_budget - 1
    /\ UNCHANGED <<stage, cool_dwell, saved_pre_pause, esim_lock, nr_scg_hw,
                   pending_nr_scg, unsafe_current_cmd_written, esim_violation,
                   premature_stepdown>>

(* User starts 1-tap Travel Top-Up 100% via POST /api/power/top-up *)
StartTopUp ==
    /\ ~topup_active
    /\ topup_active' = TRUE
    /\ topup_restore' = user_cap
    /\ IF AllowUncoordinatedDualWriterBug THEN
           (* Production bug: battery.rs:321 writes enable_sc=0, sc_tuisoc=100 directly
              even if ThermalGovernor Stage 1 pause is active. *)
           /\ hw_cap' = "off"
           /\ hw_sync_pending' = FALSE
           /\ UNCHANGED sysfs_fail_budget
       ELSE
           LET target == DesiredHwCap(user_cap, TRUE, stage) IN
           \/ /\ hw_cap' = target
              /\ hw_sync_pending' = FALSE
              /\ UNCHANGED sysfs_fail_budget
           \/ /\ sysfs_fail_budget > 0
              /\ hw_cap /= target
              /\ UNCHANGED hw_cap
              /\ hw_sync_pending' = TRUE
              /\ sysfs_fail_budget' = sysfs_fail_budget - 1
    /\ UNCHANGED <<user_cap, stage, cool_dwell, saved_pre_pause, esim_lock, nr_scg_hw,
                   pending_nr_scg, unsafe_current_cmd_written, esim_violation,
                   premature_stepdown>>

(* Travel Top-Up reaches 100%, times out in tick_top_up, or is cancelled *)
CompleteOrCancelTopUp ==
    /\ topup_active
    /\ topup_active' = FALSE
    /\ IF AllowUncoordinatedDualWriterBug THEN
           (* Production bug: battery.rs:354,396 blindly restores topup_restore to sysfs
              even while ThermalGovernor Stage 1+ is active! *)
           /\ hw_cap' = topup_restore
           /\ hw_sync_pending' = FALSE
           /\ UNCHANGED sysfs_fail_budget
       ELSE
           LET target == DesiredHwCap(user_cap, FALSE, stage) IN
           \/ /\ hw_cap' = target
              /\ hw_sync_pending' = FALSE
              /\ UNCHANGED sysfs_fail_budget
           \/ /\ sysfs_fail_budget > 0
              /\ hw_cap /= target
              /\ UNCHANGED hw_cap
              /\ hw_sync_pending' = TRUE
              /\ sysfs_fail_budget' = sysfs_fail_budget - 1
    /\ UNCHANGED <<user_cap, topup_restore, stage, cool_dwell, saved_pre_pause,
                   esim_lock, nr_scg_hw, pending_nr_scg, unsafe_current_cmd_written,
                   esim_violation, premature_stepdown>>

(* Thermal sensors cross threshold and escalate immediately *)
ThermalEscalate(nextStage) ==
    /\ nextStage \in 1..3
    /\ nextStage > stage
    /\ stage' = nextStage
    /\ cool_dwell' = 0
    /\ IF stage = 0 THEN
           /\ unsafe_current_cmd_written' = (unsafe_current_cmd_written \/ AllowUnsafeCurrentCmdBug)
           /\ IF AllowUncoordinatedDualWriterBug THEN
                  (* Production bug: thermal_governor.rs:556 snapshots current sysfs (which
                     may be temporary Top-Up "off") into saved_pre_pause_charging. *)
                  /\ saved_pre_pause' = IF hw_cap = "pause50" THEN user_cap ELSE hw_cap
                  /\ hw_cap' = "pause50"
                  /\ hw_sync_pending' = FALSE
                  /\ UNCHANGED sysfs_fail_budget
              ELSE IF AllowDestructiveTakeBug THEN
                  /\ saved_pre_pause' = user_cap
                  /\ hw_cap' = "pause50"
                  /\ hw_sync_pending' = FALSE
                  /\ UNCHANGED sysfs_fail_budget
              ELSE
                  /\ saved_pre_pause' = "none"
                  /\ \/ /\ hw_cap' = "pause50"
                        /\ hw_sync_pending' = FALSE
                        /\ UNCHANGED sysfs_fail_budget
                     \/ /\ sysfs_fail_budget > 0
                        /\ UNCHANGED hw_cap
                        /\ hw_sync_pending' = TRUE
                        /\ sysfs_fail_budget' = sysfs_fail_budget - 1
       ELSE
           UNCHANGED <<saved_pre_pause, hw_cap, hw_sync_pending,
                       unsafe_current_cmd_written, sysfs_fail_budget>>
    /\ IF stage < 2 /\ nextStage >= 2 THEN
           pending_nr_scg' = "shed"
       ELSE
           UNCHANGED pending_nr_scg
    /\ UNCHANGED <<user_cap, topup_active, topup_restore, esim_lock, nr_scg_hw,
                   esim_violation, premature_stepdown>>

(* One cool telemetry tick below hysteresis exit threshold *)
ThermalCoolTick ==
    /\ stage > 0
    /\ cool_dwell < DwellTicks
    /\ cool_dwell' = cool_dwell + 1
    /\ UNCHANGED <<user_cap, topup_active, topup_restore, stage, hw_cap,
                   hw_sync_pending, saved_pre_pause, esim_lock, nr_scg_hw,
                   pending_nr_scg, unsafe_current_cmd_written, esim_violation,
                   premature_stepdown, sysfs_fail_budget>>

(* Thermal glitch inside hysteresis band resets cool-down dwell timer *)
ThermalDwellReset ==
    /\ stage > 0
    /\ cool_dwell > 0
    /\ cool_dwell' = 0
    /\ UNCHANGED <<user_cap, topup_active, topup_restore, stage, hw_cap,
                   hw_sync_pending, saved_pre_pause, esim_lock, nr_scg_hw,
                   pending_nr_scg, unsafe_current_cmd_written, esim_violation,
                   premature_stepdown, sysfs_fail_budget>>

(* Step down one thermal stage after continuous DwellTicks below exit threshold *)
ThermalStepDown ==
    /\ stage > 0
    /\ IF AllowPrematureCooldownBug THEN cool_dwell < DwellTicks ELSE cool_dwell = DwellTicks
    /\ LET nextStage == stage - 1 IN
       /\ stage' = nextStage
       /\ cool_dwell' = 0
       /\ premature_stepdown' = (premature_stepdown \/ (cool_dwell < DwellTicks))
       /\ IF stage = 2 /\ nextStage = 1 THEN
              pending_nr_scg' = "restore"
          ELSE
              UNCHANGED pending_nr_scg
       /\ IF stage = 1 /\ nextStage = 0 THEN
              IF AllowUncoordinatedDualWriterBug THEN
                  (* Production bug: thermal_governor.rs:564-575 restores stale snapshot,
                     overwriting newer user Desk Cap or restoring stale Top-Up "off"! *)
                  /\ hw_cap' = IF saved_pre_pause /= "none" THEN saved_pre_pause ELSE "off"
                  /\ saved_pre_pause' = "none"
                  /\ hw_sync_pending' = FALSE
                  /\ UNCHANGED sysfs_fail_budget
              ELSE IF AllowDestructiveTakeBug THEN
                  (* Production bug: thermal_governor.rs:567 calls .take() BEFORE sysfs
                     write and marks applied_charging_paused=false optimistically, so a
                     transient write failure strands pause50 permanently. *)
                  /\ saved_pre_pause' = "none"
                  /\ hw_sync_pending' = FALSE
                  /\ \/ /\ hw_cap' = IF saved_pre_pause /= "none" THEN saved_pre_pause ELSE "off"
                        /\ UNCHANGED sysfs_fail_budget
                     \/ /\ sysfs_fail_budget > 0
                        /\ UNCHANGED hw_cap
                        /\ sysfs_fail_budget' = sysfs_fail_budget - 1
              ELSE
                  LET target == DesiredHwCap(user_cap, topup_active, 0) IN
                  /\ saved_pre_pause' = "none"
                  /\ \/ /\ hw_cap' = target
                        /\ hw_sync_pending' = FALSE
                        /\ UNCHANGED sysfs_fail_budget
                     \/ /\ sysfs_fail_budget > 0
                        /\ hw_cap /= target
                        /\ UNCHANGED hw_cap
                        /\ hw_sync_pending' = TRUE
                        /\ sysfs_fail_budget' = sysfs_fail_budget - 1
          ELSE
              UNCHANGED <<hw_cap, hw_sync_pending, saved_pre_pause, sysfs_fail_budget>>
    /\ UNCHANGED <<user_cap, topup_active, topup_restore, esim_lock, nr_scg_hw,
                   unsafe_current_cmd_written, esim_violation>>

(* Reconciler retries pending MT6360 Smart Charging sysfs write after transient I/O error *)
RetryHwSync ==
    /\ hw_sync_pending
    /\ ~AllowUncoordinatedDualWriterBug
    /\ ~AllowDestructiveTakeBug
    /\ hw_cap' = DesiredHwCap(user_cap, topup_active, stage)
    /\ hw_sync_pending' = FALSE
    /\ UNCHANGED <<user_cap, topup_active, topup_restore, stage, cool_dwell,
                   saved_pre_pause, esim_lock, nr_scg_hw, pending_nr_scg,
                   unsafe_current_cmd_written, esim_violation, premature_stepdown,
                   sysfs_fail_budget>>

(* SGP.22 eSIM acquires / releases EsimLockGuard (highest arbitrator priority) *)
AcquireEsimLock ==
    /\ ~esim_lock
    /\ esim_lock' = TRUE
    /\ UNCHANGED <<user_cap, topup_active, topup_restore, stage, cool_dwell,
                   hw_cap, hw_sync_pending, saved_pre_pause, nr_scg_hw,
                   pending_nr_scg, unsafe_current_cmd_written, esim_violation,
                   premature_stepdown, sysfs_fail_budget>>

ReleaseEsimLock ==
    /\ esim_lock
    /\ esim_lock' = FALSE
    /\ UNCHANGED <<user_cap, topup_active, topup_restore, stage, cool_dwell,
                   hw_cap, hw_sync_pending, saved_pre_pause, nr_scg_hw,
                   pending_nr_scg, unsafe_current_cmd_written, esim_violation,
                   premature_stepdown, sysfs_fail_budget>>

(* Flush deferred NR SCG AT+EGMC command via ModemControlArbitrator *)
FlushPendingNrScg ==
    /\ pending_nr_scg /= "none"
    /\ IF AllowNrScgDuringEsimBug THEN TRUE ELSE ~esim_lock
    /\ esim_violation' = (esim_violation \/ esim_lock)
    /\ nr_scg_hw' = (pending_nr_scg = "shed")
    /\ pending_nr_scg' = "none"
    /\ UNCHANGED <<user_cap, topup_active, topup_restore, stage, cool_dwell,
                   hw_cap, hw_sync_pending, saved_pre_pause, esim_lock,
                   unsafe_current_cmd_written, premature_stepdown, sysfs_fail_budget>>

Next ==
    \/ \E cap \in UserCaps : UserSetDeskCap(cap)
    \/ StartTopUp
    \/ CompleteOrCancelTopUp
    \/ \E stg \in 1..3 : ThermalEscalate(stg)
    \/ ThermalCoolTick
    \/ ThermalDwellReset
    \/ ThermalStepDown
    \/ RetryHwSync
    \/ AcquireEsimLock
    \/ ReleaseEsimLock
    \/ FlushPendingNrScg

Fairness ==
    /\ WF_vars(RetryHwSync)
    /\ WF_vars(ReleaseEsimLock)
    /\ SF_vars(FlushPendingNrScg)

Spec == Init /\ [][Next]_vars /\ Fairness

(* === Safety Invariants === *)

ThermalPauseHasPriority ==
    (stage >= 1 /\ ~hw_sync_pending) => hw_cap = "pause50"

UserCapPreservedAfterCooldownAndTopUp ==
    (stage = 0 /\ ~topup_active /\ ~hw_sync_pending) => hw_cap = user_cap

NeverWritesUnsafeCurrentNode ==
    ~unsafe_current_cmd_written

NrScgYieldsToEsimLock ==
    ~esim_violation

CooldownHysteresisRespected ==
    ~premature_stepdown

(* === Liveness Properties === *)

HardwareEventuallySyncs ==
    [](hw_sync_pending => <>(~hw_sync_pending))

PendingNrScgEventuallyFlushes ==
    [](pending_nr_scg /= "none" => <>(pending_nr_scg = "none"))

===============================================================================
