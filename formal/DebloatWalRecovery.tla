-------------------------- MODULE DebloatWalRecovery --------------------------
EXTENDS Naturals

(*
 * Formal crash-safety, firewall-safety, and reboot-reconciliation model for
 * LA7-5G debloat management:
 *   - apps/api/src/services/debloat.rs (DebloatManager::{new, update,
 *     reconcile_startup, apply_tier, apply_target, persist_disabled_list_with,
 *     sync_kte_8882_firewall})
 *
 * Models representative Tier-2 targets:
 *   - `kte` (cn.kte.mifi, APK, persistent across reboot, exposes stock :8882 API)
 *   - `svc` (boa / vendor.vibrator-default, init_service, RAM-only ctl.stop,
 *            automatically restarted by Android init on reboot)
 *   - `protected` (e.g. com.android.phone / surfaceflinger, strictly forbidden)
 *
 * Key safety promises:
 *   1. StockKteNeverExposedOnLan: Whenever cn.kte.mifi is enabled and no update
 *      transaction is mid-flight, iptables DROP on :8882 (ap0/rndis0) is active.
 *   2. ProtectedTargetNeverMutated: Protected APKs/daemons are never disabled.
 *   3. WalCoversAllDisabledApks: Write-ahead log (state/disabled_packages.list)
 *      always contains cn.kte.mifi whenever it is disabled on device, guaranteeing
 *      uninstall.sh reversibility even after crash mid-command.
 *   4. ReconciledStateMatchesDevice: Once startup reconciliation completes and no
 *      update is in progress, in-memory/API status matches true Android pm and
 *      init state (no post-reboot ghost stopped_services or stale disabled_packages).
 *)

CONSTANTS
    MaxReboots,
    AllowSkipFirewallOnPartialFailureBug,
    AllowGhostStoppedSvcAfterRebootBug,
    AllowNoWalBeforeDisableBug,
    AllowProtectedDisableBug

ASSUME
    /\ MaxReboots \in 1..3
    /\ AllowSkipFirewallOnPartialFailureBug \in BOOLEAN
    /\ AllowGhostStoppedSvcAfterRebootBug \in BOOLEAN
    /\ AllowNoWalBeforeDisableBug \in BOOLEAN
    /\ AllowProtectedDisableBug \in BOOLEAN

Ops == {
    "Idle",
    "DisablingKteWal",
    "DisablingKtePm",
    "DisablingSvcWal",
    "DisablingSvcCtl",
    "EnablingKtePm",
    "EnablingSvcCtl",
    "Committing",
    "Reconciling"
}

VARIABLES
    agent_up,
    reconciled,
    op,
    target_tier2,
    config_tier2,
    wal_pkgs,
    wal_svcs,
    pm_kte_disabled,
    init_svc_stopped,
    fw_8882_dropped,
    mem_pkgs,
    mem_svcs,
    protected_mutated,
    reboots

vars == <<
    agent_up, reconciled, op, target_tier2, config_tier2, wal_pkgs, wal_svcs,
    pm_kte_disabled, init_svc_stopped, fw_8882_dropped, mem_pkgs, mem_svcs,
    protected_mutated, reboots
>>

TypeOK ==
    /\ agent_up \in BOOLEAN
    /\ reconciled \in BOOLEAN
    /\ op \in Ops
    /\ target_tier2 \in BOOLEAN
    /\ config_tier2 \in BOOLEAN
    /\ wal_pkgs \in BOOLEAN
    /\ wal_svcs \in BOOLEAN
    /\ pm_kte_disabled \in BOOLEAN
    /\ init_svc_stopped \in BOOLEAN
    /\ fw_8882_dropped \in BOOLEAN
    /\ mem_pkgs \in BOOLEAN
    /\ mem_svcs \in BOOLEAN
    /\ protected_mutated \in BOOLEAN
    /\ reboots \in 0..MaxReboots

Init ==
    /\ agent_up = TRUE
    /\ reconciled = TRUE
    /\ op = "Idle"
    /\ target_tier2 = FALSE
    /\ config_tier2 = FALSE
    /\ wal_pkgs = FALSE
    /\ wal_svcs = FALSE
    /\ pm_kte_disabled = FALSE
    /\ init_svc_stopped = FALSE
    /\ fw_8882_dropped = TRUE
    /\ mem_pkgs = FALSE
    /\ mem_svcs = FALSE
    /\ protected_mutated = FALSE
    /\ reboots = 0

(* Attempt to mutate a protected package/daemon: must be rejected with 403 *)
AttemptProtectedTarget ==
    /\ agent_up /\ reconciled /\ op = "Idle"
    /\ IF AllowProtectedDisableBug THEN
           protected_mutated' = TRUE
       ELSE
           UNCHANGED protected_mutated
    /\ UNCHANGED <<agent_up, reconciled, op, target_tier2, config_tier2, wal_pkgs,
                   wal_svcs, pm_kte_disabled, init_svc_stopped, fw_8882_dropped,
                   mem_pkgs, mem_svcs, reboots>>

(* Start update(tier2_enabled = TRUE) *)
BeginDisableTier2 ==
    /\ agent_up /\ reconciled /\ op = "Idle"
    /\ ~config_tier2
    /\ target_tier2' = TRUE
    /\ op' = IF AllowNoWalBeforeDisableBug THEN "DisablingKtePm" ELSE "DisablingKteWal"
    /\ UNCHANGED <<agent_up, reconciled, config_tier2, wal_pkgs, wal_svcs,
                   pm_kte_disabled, init_svc_stopped, fw_8882_dropped,
                   mem_pkgs, mem_svcs, protected_mutated, reboots>>

DisableKteWriteWal ==
    /\ agent_up /\ op = "DisablingKteWal"
    /\ wal_pkgs' = TRUE
    /\ op' = "DisablingKtePm"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, config_tier2, wal_svcs,
                   pm_kte_disabled, init_svc_stopped, fw_8882_dropped,
                   mem_pkgs, mem_svcs, protected_mutated, reboots>>

DisableKtePmOk ==
    /\ agent_up /\ op = "DisablingKtePm"
    /\ pm_kte_disabled' = TRUE
    /\ mem_pkgs' = TRUE
    /\ op' = "DisablingSvcWal"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, config_tier2, wal_pkgs,
                   wal_svcs, init_svc_stopped, fw_8882_dropped, mem_svcs,
                   protected_mutated, reboots>>

DisableKtePmFail ==
    /\ agent_up /\ op = "DisablingKtePm"
    /\ wal_pkgs' = mem_pkgs
    /\ op' = "Idle"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, config_tier2, wal_svcs,
                   pm_kte_disabled, init_svc_stopped, fw_8882_dropped,
                   mem_pkgs, mem_svcs, protected_mutated, reboots>>

DisableSvcWriteWal ==
    /\ agent_up /\ op = "DisablingSvcWal"
    /\ wal_svcs' = TRUE
    /\ op' = "DisablingSvcCtl"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, config_tier2, wal_pkgs,
                   pm_kte_disabled, init_svc_stopped, fw_8882_dropped,
                   mem_pkgs, mem_svcs, protected_mutated, reboots>>

DisableSvcCtlOk ==
    /\ agent_up /\ op = "DisablingSvcCtl"
    /\ init_svc_stopped' = TRUE
    /\ mem_svcs' = TRUE
    /\ op' = "Committing"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, config_tier2, wal_pkgs,
                   wal_svcs, pm_kte_disabled, fw_8882_dropped, mem_pkgs,
                   protected_mutated, reboots>>

(* Partial failure mid-Tier-2 disable: KTE already disabled, svc failed *)
DisableSvcCtlFail ==
    /\ agent_up /\ op = "DisablingSvcCtl"
    /\ wal_pkgs' = mem_pkgs
    /\ wal_svcs' = mem_svcs
    /\ fw_8882_dropped' = (~mem_pkgs)
    /\ op' = "Idle"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, config_tier2,
                   pm_kte_disabled, init_svc_stopped, mem_pkgs, mem_svcs,
                   protected_mutated, reboots>>

(* Start update(tier2_enabled = FALSE): re-enable cn.kte.mifi and init services *)
BeginEnableTier2 ==
    /\ agent_up /\ reconciled /\ op = "Idle"
    /\ (config_tier2 \/ pm_kte_disabled \/ init_svc_stopped)
    /\ target_tier2' = FALSE
    /\ op' = "EnablingKtePm"
    /\ UNCHANGED <<agent_up, reconciled, config_tier2, wal_pkgs, wal_svcs,
                   pm_kte_disabled, init_svc_stopped, fw_8882_dropped,
                   mem_pkgs, mem_svcs, protected_mutated, reboots>>

EnableKtePmOk ==
    /\ agent_up /\ op = "EnablingKtePm"
    /\ pm_kte_disabled' = FALSE
    /\ mem_pkgs' = FALSE
    /\ (* Fixed code arms :8882 DROP firewall before/with pm enable cn.kte.mifi;
          buggy production code (debloat.rs:290) defers firewall sync until after all targets! *)
       fw_8882_dropped' = IF AllowSkipFirewallOnPartialFailureBug THEN fw_8882_dropped ELSE TRUE
    /\ op' = "EnablingSvcCtl"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, config_tier2, wal_pkgs,
                   wal_svcs, init_svc_stopped, mem_svcs, protected_mutated, reboots>>

EnableKtePmFail ==
    /\ agent_up /\ op = "EnablingKtePm"
    /\ wal_pkgs' = mem_pkgs
    /\ wal_svcs' = mem_svcs
    /\ op' = "Idle"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, config_tier2,
                   pm_kte_disabled, init_svc_stopped, fw_8882_dropped,
                   mem_pkgs, mem_svcs, protected_mutated, reboots>>

EnableSvcCtlOk ==
    /\ agent_up /\ op = "EnablingSvcCtl"
    /\ init_svc_stopped' = FALSE
    /\ mem_svcs' = FALSE
    /\ op' = "Committing"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, config_tier2, wal_pkgs,
                   wal_svcs, pm_kte_disabled, fw_8882_dropped, mem_pkgs,
                   protected_mutated, reboots>>

(* Partial failure mid-Tier-2 re-enable: cn.kte.mifi is ALREADY running on :8882! *)
EnableSvcCtlFail ==
    /\ agent_up /\ op = "EnablingSvcCtl"
    /\ wal_pkgs' = mem_pkgs
    /\ wal_svcs' = mem_svcs
    /\ (* Production bug (debloat.rs:261-264, 290): returns Err before calling
          sync_kte_8882_firewall(!kte_disabled), leaving :8882 exposed on ap0/rndis0! *)
       fw_8882_dropped' = IF AllowSkipFirewallOnPartialFailureBug THEN fw_8882_dropped ELSE (~mem_pkgs)
    /\ op' = "Idle"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, config_tier2,
                   pm_kte_disabled, init_svc_stopped, mem_pkgs, mem_svcs,
                   protected_mutated, reboots>>

(* Commit config.toml, WAL files, and sync :8882 firewall *)
CommitUpdate ==
    /\ agent_up /\ op = "Committing"
    /\ config_tier2' = target_tier2
    /\ wal_pkgs' = mem_pkgs
    /\ wal_svcs' = mem_svcs
    /\ fw_8882_dropped' = (~mem_pkgs)
    /\ op' = "Idle"
    /\ UNCHANGED <<agent_up, reconciled, target_tier2, pm_kte_disabled,
                   init_svc_stopped, mem_pkgs, mem_svcs, protected_mutated, reboots>>

(* Arbitrary crash + router reboot at any step: RAM-only init_svc and iptables reset *)
CrashAndReboot ==
    /\ agent_up
    /\ reboots < MaxReboots
    /\ agent_up' = FALSE
    /\ reconciled' = FALSE
    /\ op' = "Idle"
    /\ init_svc_stopped' = FALSE
    /\ fw_8882_dropped' = FALSE
    /\ mem_pkgs' = FALSE
    /\ mem_svcs' = FALSE
    /\ reboots' = reboots + 1
    /\ UNCHANGED <<target_tier2, config_tier2, wal_pkgs, wal_svcs,
                   pm_kte_disabled, protected_mutated>>

(* Boot loads WAL files into DebloatManager::new() and begins reconcile_startup() *)
StartAgentOnBoot ==
    /\ ~agent_up
    /\ agent_up' = TRUE
    /\ reconciled' = FALSE
    /\ op' = "Reconciling"
    /\ mem_pkgs' = wal_pkgs
    /\ mem_svcs' = wal_svcs
    /\ UNCHANGED <<target_tier2, config_tier2, wal_pkgs, wal_svcs,
                   pm_kte_disabled, init_svc_stopped, fw_8882_dropped,
                   protected_mutated, reboots>>

(* reconcile_startup() syncs Android pm, re-stops configured init services, and arms :8882 firewall *)
FinishReconcileStartup ==
    /\ agent_up /\ op = "Reconciling"
    /\ LET next_pm == IF config_tier2 THEN TRUE ELSE pm_kte_disabled
           next_svc == config_tier2
       IN
       /\ pm_kte_disabled' = next_pm
       /\ init_svc_stopped' = next_svc
       /\ IF AllowGhostStoppedSvcAfterRebootBug THEN
              (* Production bug (debloat.rs:196, 322-330, 412-426):
                 mem_pkgs only inserts from pm (never prunes stale WAL entries), and
                 mem_svcs retains stale stopped_services.list from pre-reboot WAL even
                 though RAM-only init services restarted on boot! *)
              /\ mem_pkgs' = (mem_pkgs \/ next_pm)
              /\ mem_svcs' = (mem_svcs \/ next_svc)
              /\ wal_pkgs' = (mem_pkgs \/ next_pm)
              /\ wal_svcs' = (mem_svcs \/ next_svc)
              /\ fw_8882_dropped' = ~(mem_pkgs \/ next_pm)
          ELSE
              /\ mem_pkgs' = next_pm
              /\ mem_svcs' = next_svc
              /\ wal_pkgs' = next_pm
              /\ wal_svcs' = next_svc
              /\ fw_8882_dropped' = (~next_pm)
       /\ reconciled' = TRUE
       /\ op' = "Idle"
    /\ UNCHANGED <<agent_up, target_tier2, config_tier2, protected_mutated, reboots>>

Next ==
    \/ AttemptProtectedTarget
    \/ BeginDisableTier2
    \/ DisableKteWriteWal
    \/ DisableKtePmOk
    \/ DisableKtePmFail
    \/ DisableSvcWriteWal
    \/ DisableSvcCtlOk
    \/ DisableSvcCtlFail
    \/ BeginEnableTier2
    \/ EnableKtePmOk
    \/ EnableKtePmFail
    \/ EnableSvcCtlOk
    \/ EnableSvcCtlFail
    \/ CommitUpdate
    \/ CrashAndReboot
    \/ StartAgentOnBoot
    \/ FinishReconcileStartup

Spec == Init /\ [][Next]_vars

(* === Safety Invariants === *)

StockKteNeverExposedOnLan ==
    (agent_up /\ reconciled /\ op = "Idle" /\ ~pm_kte_disabled) => fw_8882_dropped

ProtectedTargetNeverMutated ==
    ~protected_mutated

WalCoversAllDisabledApks ==
    pm_kte_disabled => wal_pkgs

ReconciledStateMatchesDevice ==
    (agent_up /\ reconciled /\ op = "Idle") =>
        /\ mem_pkgs = pm_kte_disabled
        /\ mem_svcs = init_svc_stopped

===============================================================================
