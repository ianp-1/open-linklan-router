---- MODULE EsimDownload ----

EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    MaxChannels,
    MaxCatBusyRetries,
    MaxPendingNotifs,
    AllowUnackedNotificationRemoval

ASSUME AllowUnackedNotificationRemoval \in BOOLEAN

VARIABLES
    phase,
    mode,
    channel,
    download_lock,
    active_workers,
    active_key,
    cat_busy_retries,
    refresh_flag,
    pending_notifs,
    notif_removed_without_ack,
    pending_outcome

lock_vars == <<download_lock, active_workers, active_key>>
euicc_vars == <<channel, cat_busy_retries, refresh_flag, pending_notifs, notif_removed_without_ack>>
vars == <<phase, mode, pending_outcome, lock_vars, euicc_vars>>

Workers == {"w1", "w2"}
Keys == {"k1", "k2"}
Modes == {"Direct", "PhoneProxy"}
Phases == {
    "Idle", "Recovering", "ChannelOpen", "AuthServer", "PrepareDownload",
    "WaitConfirmOrPpr", "LoadBpp", "RefreshPending",
    "NotifyingSmdp", "Cleanup", "Completed", "Failed", "Cancelled"
}
NotifKinds == {"BF2B_install", "BF30_delete"}
Outcomes == {"none", "Completed", "Failed", "Cancelled"}

RemoveAt(seq, idx) ==
    [j \in 1..(Len(seq) - 1) |-> IF j < idx THEN seq[j] ELSE seq[j + 1]]

Init ==
    /\ phase = "Idle"
    /\ mode = "Direct"
    /\ pending_outcome = "none"
    /\ download_lock = FALSE
    /\ active_workers = {}
    /\ active_key = "none"
    /\ channel = 0
    /\ cat_busy_retries = 0
    /\ refresh_flag = FALSE
    /\ pending_notifs = <<>>
    /\ notif_removed_without_ack = FALSE

StartDownload(w, key, m) ==
    /\ phase \in {"Idle", "Completed", "Failed", "Cancelled"}
    /\ ~download_lock
    /\ channel = 0
    /\ Len(pending_notifs) <= MaxPendingNotifs
    /\ phase' = "ChannelOpen"
    /\ mode' = m
    /\ pending_outcome' = "none"
    /\ download_lock' = TRUE
    /\ active_workers' = {w}
    /\ active_key' = key
    /\ cat_busy_retries' = 0
    /\ refresh_flag' = FALSE
    /\ UNCHANGED <<channel, pending_notifs, notif_removed_without_ack>>

RejectConcurrent409(w, key) ==
    /\ download_lock
    /\ w \notin active_workers
    /\ key /= active_key
    /\ UNCHANGED vars

ProcessCrash ==
    /\ download_lock
    /\ phase' = "Recovering"
    /\ pending_outcome' = "none"
    /\ download_lock' = FALSE
    /\ active_workers' = {}
    /\ active_key' = "none"
    /\ cat_busy_retries' = 0
    /\ refresh_flag' = FALSE
    /\ UNCHANGED <<mode, channel, pending_notifs, notif_removed_without_ack>>

StartupSweepChannels ==
    /\ phase = "Recovering"
    /\ ~download_lock
    /\ channel' = 0
    /\ phase' = "Idle"
    /\ UNCHANGED <<mode, pending_outcome, lock_vars, cat_busy_retries, refresh_flag, pending_notifs, notif_removed_without_ack>>

OpenLogicalChannel ==
    /\ phase = "ChannelOpen"
    /\ download_lock
    /\ channel = 0
    /\ channel' = 1
    /\ phase' = "AuthServer"
    /\ UNCHANGED <<mode, pending_outcome, lock_vars, cat_busy_retries, refresh_flag, pending_notifs, notif_removed_without_ack>>

StepAuthServer ==
    /\ phase = "AuthServer"
    /\ channel = 1
    /\ phase' = "PrepareDownload"
    /\ UNCHANGED <<mode, pending_outcome, lock_vars, euicc_vars>>

StepPrepareDownload(needs_confirm) ==
    /\ phase = "PrepareDownload"
    /\ channel = 1
    /\ phase' = IF needs_confirm THEN "WaitConfirmOrPpr" ELSE "LoadBpp"
    /\ UNCHANGED <<mode, pending_outcome, lock_vars, euicc_vars>>

ConfirmOrApprovePpr ==
    /\ phase = "WaitConfirmOrPpr"
    /\ channel = 1
    /\ phase' = "LoadBpp"
    /\ UNCHANGED <<mode, pending_outcome, lock_vars, euicc_vars>>

CatBusyRetry ==
    /\ phase \in {"AuthServer", "PrepareDownload", "LoadBpp"}
    /\ channel = 1
    /\ cat_busy_retries < MaxCatBusyRetries
    /\ cat_busy_retries' = cat_busy_retries + 1
    /\ UNCHANGED <<phase, mode, pending_outcome, lock_vars, channel, refresh_flag, pending_notifs, notif_removed_without_ack>>

CatBusyExhausted ==
    /\ phase \in {"AuthServer", "PrepareDownload", "LoadBpp"}
    /\ channel = 1
    /\ cat_busy_retries = MaxCatBusyRetries
    /\ phase' = "Cleanup"
    /\ pending_outcome' = "Failed"
    /\ UNCHANGED <<mode, lock_vars, euicc_vars>>

CompleteLoadBpp(has_refresh) ==
    /\ phase = "LoadBpp"
    /\ channel = 1
    /\ IF Len(pending_notifs) < MaxPendingNotifs THEN
           /\ refresh_flag' = has_refresh
           /\ pending_notifs' = Append(pending_notifs, [kind |-> "BF2B_install", acked |-> FALSE])
           /\ phase' = IF has_refresh THEN "RefreshPending"
                       ELSE IF mode = "Direct" THEN "NotifyingSmdp"
                       ELSE "Cleanup"
           /\ pending_outcome' = IF ~has_refresh /\ mode = "PhoneProxy" THEN "Completed" ELSE pending_outcome
       ELSE
           /\ phase' = "Cleanup"
           /\ pending_outcome' = "Failed"
           /\ UNCHANGED <<refresh_flag, pending_notifs>>
    /\ UNCHANGED <<mode, lock_vars, channel, cat_busy_retries, notif_removed_without_ack>>

RecoverRefreshFlag ==
    /\ phase = "RefreshPending"
    /\ refresh_flag
    /\ refresh_flag' = FALSE
    /\ phase' = IF mode = "Direct" THEN "NotifyingSmdp" ELSE "Cleanup"
    /\ pending_outcome' = IF mode = "PhoneProxy" THEN "Completed" ELSE pending_outcome
    /\ UNCHANGED <<mode, lock_vars, channel, cat_busy_retries, pending_notifs, notif_removed_without_ack>>

CancelDownload ==
    /\ phase \in {"ChannelOpen", "AuthServer", "PrepareDownload", "WaitConfirmOrPpr", "LoadBpp"}
    /\ download_lock
    /\ phase' = "Cleanup"
    /\ pending_outcome' = "Cancelled"
    /\ IF phase \in {"PrepareDownload", "WaitConfirmOrPpr", "LoadBpp"} /\ Len(pending_notifs) < MaxPendingNotifs THEN
           pending_notifs' = Append(pending_notifs, [kind |-> "BF30_delete", acked |-> FALSE])
       ELSE
           UNCHANGED pending_notifs
    /\ UNCHANGED <<mode, lock_vars, channel, cat_busy_retries, refresh_flag, notif_removed_without_ack>>

SmdpAckNotification ==
    \E i \in 1..Len(pending_notifs) :
        /\ ~pending_notifs[i].acked
        /\ pending_notifs' = [pending_notifs EXCEPT ![i].acked = TRUE]
        /\ UNCHANGED <<phase, mode, pending_outcome, lock_vars, channel, cat_busy_retries, refresh_flag, notif_removed_without_ack>>

RemoveNotification ==
    \E i \in 1..Len(pending_notifs) :
        /\ IF AllowUnackedNotificationRemoval THEN
               notif_removed_without_ack' = (notif_removed_without_ack \/ ~pending_notifs[i].acked)
           ELSE
               /\ pending_notifs[i].acked
               /\ UNCHANGED notif_removed_without_ack
        /\ pending_notifs' = RemoveAt(pending_notifs, i)
        /\ UNCHANGED <<phase, mode, pending_outcome, lock_vars, channel, cat_busy_retries, refresh_flag>>

FinishNotifying ==
    /\ phase = "NotifyingSmdp"
    /\ mode = "Direct"
    /\ phase' = "Cleanup"
    /\ pending_outcome' = "Completed"
    /\ UNCHANGED <<mode, lock_vars, euicc_vars>>

CloseChannelAndUnlock ==
    /\ phase = "Cleanup"
    /\ pending_outcome \in {"Completed", "Failed", "Cancelled"}
    /\ channel' = 0
    /\ download_lock' = FALSE
    /\ active_workers' = {}
    /\ active_key' = "none"
    /\ phase' = pending_outcome
    /\ pending_outcome' = "none"
    /\ UNCHANGED <<mode, cat_busy_retries, refresh_flag, pending_notifs, notif_removed_without_ack>>

Next ==
    \/ \E w \in Workers, k \in Keys, m \in Modes : StartDownload(w, k, m)
    \/ \E w \in Workers, k \in Keys : RejectConcurrent409(w, k)
    \/ ProcessCrash
    \/ StartupSweepChannels
    \/ OpenLogicalChannel
    \/ StepAuthServer
    \/ \E c \in BOOLEAN : StepPrepareDownload(c)
    \/ ConfirmOrApprovePpr
    \/ CatBusyRetry
    \/ CatBusyExhausted
    \/ \E r \in BOOLEAN : CompleteLoadBpp(r)
    \/ RecoverRefreshFlag
    \/ CancelDownload
    \/ SmdpAckNotification
    \/ RemoveNotification
    \/ FinishNotifying
    \/ CloseChannelAndUnlock

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ phase \in Phases
    /\ mode \in Modes
    /\ pending_outcome \in Outcomes
    /\ download_lock \in BOOLEAN
    /\ active_workers \subseteq Workers
    /\ active_key \in (Keys \cup {"none"})
    /\ channel \in 0..MaxChannels
    /\ cat_busy_retries \in 0..MaxCatBusyRetries
    /\ refresh_flag \in BOOLEAN
    /\ Len(pending_notifs) \in 0..MaxPendingNotifs
    /\ \A i \in 1..Len(pending_notifs) :
        /\ pending_notifs[i].kind \in NotifKinds
        /\ pending_notifs[i].acked \in BOOLEAN
    /\ notif_removed_without_ack \in BOOLEAN

AtMostOneActiveChannelOrDownload ==
    /\ channel <= 1
    /\ Cardinality(active_workers) <= 1
    /\ (channel > 0 /\ phase /= "Recovering") => (download_lock /\ active_workers /= {})
    /\ (download_lock <=> active_workers /= {})
    /\ (phase = "Recovering" => (~download_lock /\ active_workers = {}))

CleanupOnFailure ==
    (phase \in {"Idle", "Completed", "Failed", "Cancelled"}) =>
        /\ channel = 0
        /\ ~download_lock
        /\ active_workers = {}

NotificationRemovedOnlyAfterSmdpAck ==
    ~notif_removed_without_ack

BoundedCatBusyRetries ==
    cat_busy_retries <= MaxCatBusyRetries

====
