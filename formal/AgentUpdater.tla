---- MODULE AgentUpdater ----

EXTENDS Naturals, FiniteSets

CONSTANTS
    MaxSeq,
    BootStubVer,
    MaxTrialAttempts,
    TrialTimeout,
    AllowUnpersistedTrialLaunch

ASSUME AllowUnpersistedTrialLaunch \in BOOLEAN

VARIABLES
    active_slot,
    current_build_seq,
    trial_slot,
    trial_attempts,
    boot_armed,
    rolled_back,
    running_slot,
    boottime_elapsed,
    slot_intact,
    slot_verified,
    slot_seq,
    slot_min_stub,
    slot_healthy,
    ota_phase,
    ota_target,
    tmp_slot,
    config_ver,
    config_bak_ver,
    sup_pc,
    flock_holder

slot_vars == <<active_slot, current_build_seq, trial_slot, trial_attempts, boot_armed, rolled_back, running_slot, boottime_elapsed>>
storage_vars == <<slot_intact, slot_verified, slot_seq, slot_min_stub, slot_healthy>>
ota_vars == <<ota_phase, ota_target, tmp_slot, config_ver, config_bak_ver>>
sup_vars == <<sup_pc, flock_holder>>
vars == <<slot_vars, storage_vars, ota_vars, sup_vars>>

Slots == {"a", "b"}
Supervisors == {"s1", "s2"}
OtaPhases == {"Idle", "Verified", "WriteTmp", "FsyncTmp", "Renamed"}
SupStates == {"Stopped", "InCritical", "Monitoring"}

OtherSlot(s) == IF s = "a" THEN "b" ELSE "a"

EmptyTmp == [
    valid |-> FALSE,
    flushed |-> FALSE,
    verified |-> FALSE,
    seq |-> 0,
    min_stub |-> 0,
    healthy |-> FALSE
]

Init ==
    /\ active_slot = "a"
    /\ current_build_seq = 2
    /\ trial_slot = "none"
    /\ trial_attempts = 0
    /\ boot_armed = FALSE
    /\ rolled_back = FALSE
    /\ running_slot = "none"
    /\ boottime_elapsed = 0
    /\ slot_intact = [s \in Slots |-> (s = "a")]
    /\ slot_verified = [s \in Slots |-> (s = "a")]
    /\ slot_seq = [s \in Slots |-> IF s = "a" THEN 2 ELSE 0]
    /\ slot_min_stub = [s \in Slots |-> IF s = "a" THEN 1 ELSE 0]
    /\ slot_healthy = [s \in Slots |-> (s = "a")]
    /\ ota_phase = "Idle"
    /\ ota_target = "none"
    /\ tmp_slot = EmptyTmp
    /\ config_ver = 2
    /\ config_bak_ver = 0
    /\ sup_pc = [s \in Supervisors |-> "Stopped"]
    /\ flock_holder = "none"

AcquireFlock(s) ==
    /\ flock_holder = "none"
    /\ sup_pc[s] = "Stopped"
    /\ flock_holder' = s
    /\ sup_pc' = [sup_pc EXCEPT ![s] = "InCritical"]
    /\ UNCHANGED <<slot_vars, storage_vars, ota_vars>>

PersistTrialAttempt(s) ==
    /\ sup_pc[s] = "InCritical"
    /\ flock_holder = s
    /\ running_slot = "none"
    /\ trial_slot /= "none"
    /\ ~boot_armed
    /\ trial_attempts < MaxTrialAttempts
    /\ trial_attempts' = trial_attempts + 1
    /\ boot_armed' = TRUE
    /\ UNCHANGED <<active_slot, current_build_seq, trial_slot, rolled_back, running_slot, boottime_elapsed, storage_vars, ota_vars, sup_vars>>

LaunchTrialSlot(s) ==
    /\ sup_pc[s] = "InCritical"
    /\ flock_holder = s
    /\ running_slot = "none"
    /\ trial_slot /= "none"
    /\ IF AllowUnpersistedTrialLaunch THEN trial_attempts < MaxTrialAttempts ELSE boot_armed
    /\ running_slot' = trial_slot
    /\ boottime_elapsed' = 0
    /\ config_ver' = slot_seq[trial_slot]
    /\ sup_pc' = [sup_pc EXCEPT ![s] = "Monitoring"]
    /\ UNCHANGED <<active_slot, current_build_seq, trial_slot, trial_attempts, boot_armed, rolled_back, storage_vars, ota_phase, ota_target, tmp_slot, config_bak_ver, flock_holder>>

ExhaustedRollback(s) ==
    /\ sup_pc[s] = "InCritical"
    /\ flock_holder = s
    /\ running_slot = "none"
    /\ trial_slot /= "none"
    /\ trial_attempts >= MaxTrialAttempts
    /\ trial_slot' = "none"
    /\ boot_armed' = FALSE
    /\ rolled_back' = TRUE
    /\ running_slot' = active_slot
    /\ boottime_elapsed' = 0
    /\ config_ver' = IF config_bak_ver /= 0 THEN config_bak_ver ELSE config_ver
    /\ config_bak_ver' = 0
    /\ sup_pc' = [sup_pc EXCEPT ![s] = "Monitoring"]
    /\ UNCHANGED <<active_slot, current_build_seq, trial_attempts, storage_vars, ota_phase, ota_target, tmp_slot, flock_holder>>

BootActiveSlot(s) ==
    /\ sup_pc[s] = "InCritical"
    /\ flock_holder = s
    /\ running_slot = "none"
    /\ trial_slot = "none"
    /\ running_slot' = active_slot
    /\ boottime_elapsed' = 0
    /\ sup_pc' = [sup_pc EXCEPT ![s] = "Monitoring"]
    /\ UNCHANGED <<active_slot, current_build_seq, trial_slot, trial_attempts, boot_armed, rolled_back, storage_vars, ota_vars, flock_holder>>

BootTimeTick ==
    /\ running_slot /= "none"
    /\ running_slot = trial_slot
    /\ boottime_elapsed < TrialTimeout
    /\ boottime_elapsed' = boottime_elapsed + 1
    /\ UNCHANGED <<active_slot, current_build_seq, trial_slot, trial_attempts, boot_armed, rolled_back, running_slot, storage_vars, ota_vars, sup_vars>>

TrialHealthy ==
    /\ running_slot /= "none"
    /\ running_slot = trial_slot
    /\ slot_healthy[running_slot]
    /\ ota_phase = "Idle"
    /\ active_slot' = trial_slot
    /\ current_build_seq' = slot_seq[trial_slot]
    /\ trial_slot' = "none"
    /\ trial_attempts' = 0
    /\ boot_armed' = FALSE
    /\ rolled_back' = FALSE
    /\ config_bak_ver' = 0
    /\ UNCHANGED <<running_slot, boottime_elapsed, storage_vars, ota_phase, ota_target, tmp_slot, config_ver, sup_vars>>

TrialFailedOrTimeout ==
    /\ running_slot /= "none"
    /\ running_slot = trial_slot
    /\ (~slot_healthy[running_slot] \/ boottime_elapsed = TrialTimeout)
    /\ running_slot' = "none"
    /\ boot_armed' = FALSE
    /\ boottime_elapsed' = 0
    /\ sup_pc' = [s \in Supervisors |-> "Stopped"]
    /\ flock_holder' = "none"
    /\ UNCHANGED <<active_slot, current_build_seq, trial_slot, trial_attempts, rolled_back, storage_vars, ota_vars>>

VerifyManifest(sig_valid, seq, min_stub, healthy) ==
    /\ running_slot = active_slot
    /\ trial_slot = "none"
    /\ ota_phase = "Idle"
    /\ sig_valid
    /\ seq > current_build_seq
    /\ min_stub <= BootStubVer
    /\ ota_phase' = "Verified"
    /\ ota_target' = OtherSlot(active_slot)
    /\ tmp_slot' = [valid |-> FALSE, flushed |-> FALSE, verified |-> TRUE, seq |-> seq, min_stub |-> min_stub, healthy |-> healthy]
    /\ config_bak_ver' = config_ver
    /\ UNCHANGED <<slot_vars, storage_vars, config_ver, sup_vars>>

WriteTmp ==
    /\ ota_phase = "Verified"
    /\ ota_target /= active_slot
    /\ ota_phase' = "WriteTmp"
    /\ tmp_slot' = [tmp_slot EXCEPT !.valid = TRUE, !.flushed = FALSE]
    /\ UNCHANGED <<slot_vars, storage_vars, ota_target, config_ver, config_bak_ver, sup_vars>>

FsyncTmp ==
    /\ ota_phase = "WriteTmp"
    /\ tmp_slot.valid
    /\ ota_phase' = "FsyncTmp"
    /\ tmp_slot' = [tmp_slot EXCEPT !.flushed = TRUE]
    /\ UNCHANGED <<slot_vars, storage_vars, ota_target, config_ver, config_bak_ver, sup_vars>>

RenameToInactive ==
    /\ ota_phase = "FsyncTmp"
    /\ tmp_slot.flushed
    /\ ota_target \in Slots
    /\ ota_target /= active_slot
    /\ ota_phase' = "Renamed"
    /\ slot_intact' = [slot_intact EXCEPT ![ota_target] = TRUE]
    /\ slot_verified' = [slot_verified EXCEPT ![ota_target] = tmp_slot.verified]
    /\ slot_seq' = [slot_seq EXCEPT ![ota_target] = tmp_slot.seq]
    /\ slot_min_stub' = [slot_min_stub EXCEPT ![ota_target] = tmp_slot.min_stub]
    /\ slot_healthy' = [slot_healthy EXCEPT ![ota_target] = tmp_slot.healthy]
    /\ UNCHANGED <<slot_vars, ota_target, tmp_slot, config_ver, config_bak_ver, sup_vars>>

FsyncDirAndArmTrial ==
    /\ ota_phase = "Renamed"
    /\ ota_target \in Slots
    /\ ota_phase' = "Idle"
    /\ trial_slot' = ota_target
    /\ trial_attempts' = 0
    /\ boot_armed' = FALSE
    /\ rolled_back' = FALSE
    /\ ota_target' = "none"
    /\ tmp_slot' = EmptyTmp
    /\ running_slot' = "none"
    /\ boottime_elapsed' = 0
    /\ sup_pc' = [s \in Supervisors |-> "Stopped"]
    /\ flock_holder' = "none"
    /\ UNCHANGED <<active_slot, current_build_seq, storage_vars, config_ver, config_bak_ver>>

PowerLoss ==
    /\ running_slot /= "none" \/ ota_phase /= "Idle" \/ flock_holder /= "none"
    /\ running_slot' = "none"
    /\ boottime_elapsed' = 0
    /\ boot_armed' = FALSE
    /\ sup_pc' = [s \in Supervisors |-> "Stopped"]
    /\ flock_holder' = "none"
    /\ ota_phase' = "Idle"
    /\ ota_target' = "none"
    /\ tmp_slot' = EmptyTmp
    /\ UNCHANGED <<active_slot, current_build_seq, trial_slot, trial_attempts, rolled_back, storage_vars, config_ver, config_bak_ver>>

Next ==
    \/ \E s \in Supervisors :
        \/ AcquireFlock(s)
        \/ PersistTrialAttempt(s)
        \/ LaunchTrialSlot(s)
        \/ ExhaustedRollback(s)
        \/ BootActiveSlot(s)
    \/ BootTimeTick
    \/ TrialHealthy
    \/ TrialFailedOrTimeout
    \/ \E sig \in BOOLEAN, seq \in 1..MaxSeq, ms \in 1..2, h \in BOOLEAN :
        VerifyManifest(sig, seq, ms, h)
    \/ WriteTmp
    \/ FsyncTmp
    \/ RenameToInactive
    \/ FsyncDirAndArmTrial
    \/ PowerLoss

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ active_slot \in Slots
    /\ current_build_seq \in 1..MaxSeq
    /\ trial_slot \in (Slots \cup {"none"})
    /\ trial_attempts \in 0..MaxTrialAttempts
    /\ boot_armed \in BOOLEAN
    /\ rolled_back \in BOOLEAN
    /\ running_slot \in (Slots \cup {"none"})
    /\ boottime_elapsed \in 0..TrialTimeout
    /\ \A s \in Slots :
        /\ slot_intact[s] \in BOOLEAN
        /\ slot_verified[s] \in BOOLEAN
        /\ slot_seq[s] \in 0..MaxSeq
        /\ slot_min_stub[s] \in 0..2
        /\ slot_healthy[s] \in BOOLEAN
    /\ ota_phase \in OtaPhases
    /\ ota_target \in (Slots \cup {"none"})
    /\ config_ver \in 1..MaxSeq
    /\ config_bak_ver \in 0..MaxSeq
    /\ \A s \in Supervisors : sup_pc[s] \in SupStates
    /\ flock_holder \in (Supervisors \cup {"none"})

NeverBootsUnverifiedOrDowngraded ==
    running_slot /= "none" =>
        /\ slot_intact[running_slot]
        /\ slot_verified[running_slot]
        /\ slot_seq[running_slot] >= current_build_seq
        /\ slot_min_stub[running_slot] <= BootStubVer
        /\ config_ver = slot_seq[running_slot]

CrashSafeActiveSlot ==
    /\ active_slot \in Slots
    /\ slot_intact[active_slot]
    /\ slot_verified[active_slot]
    /\ slot_healthy[active_slot]

BoundedTrialRollback ==
    /\ trial_attempts <= MaxTrialAttempts
    /\ ((running_slot /= "none" /\ running_slot = trial_slot) => trial_attempts >= 1)
    /\ (rolled_back => trial_slot = "none" /\ (running_slot = "none" \/ running_slot = active_slot))

SupervisorFlockMutualExclusion ==
    Cardinality({s \in Supervisors : sup_pc[s] \in {"InCritical", "Monitoring"}}) <= 1

====
