---- MODULE AgentLifecycle ----

EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    MaxSseSubscribers,
    MaxQueue,
    MaxBlockingThreads,
    AllowZeroIdlePollingBug

ASSUME AllowZeroIdlePollingBug \in BOOLEAN

VARIABLES
    sse_subscribers,
    polling,
    sock_state,
    stale_bytes,
    active_callers,
    active_cmd_kind,
    esim_lock,
    queue,
    auth_tasks,
    sysfs_poll_busy,
    shim_busy

MaxAuthPermits == 2

sse_vars == <<sse_subscribers, polling>>
sock_vars == <<sock_state, stale_bytes, active_callers, active_cmd_kind>>
blocking_vars == <<auth_tasks, sysfs_poll_busy, shim_busy>>
actor_vars == <<esim_lock, queue, blocking_vars>>
vars == <<sse_vars, sock_vars, actor_vars>>

blocking_threads ==
    auth_tasks + (IF sysfs_poll_busy THEN 1 ELSE 0) + (IF shim_busy THEN 1 ELSE 0)

Lanes == {"fast", "slow", "esim", "user"}
CmdKinds == {"safe", "denylisted"}
SockStates == {"Disconnected", "Connected", "Desynced"}

QueueEntry(lane, kind) == [lane |-> lane, kind |-> kind]

HasLane(q, lane) == \E i \in 1..Len(q) : q[i].lane = lane

CanDispatchIndex(q, i) ==
    /\ i \in 1..Len(q)
    /\ LET entry == q[i] IN
       /\ (esim_lock => entry.lane = "esim")
       /\ (entry.lane = "user" => ~HasLane(q, "esim"))
       /\ (entry.lane = "fast" => ~HasLane(q, "esim") /\ ~HasLane(q, "user"))
       /\ (entry.lane = "slow" => ~HasLane(q, "esim") /\ ~HasLane(q, "user") /\ ~HasLane(q, "fast"))

RemoveAt(q, idx) ==
    [j \in 1..(Len(q) - 1) |-> IF j < idx THEN q[j] ELSE q[j + 1]]

Init ==
    /\ sse_subscribers = 0
    /\ polling = FALSE
    /\ sock_state = "Disconnected"
    /\ stale_bytes = FALSE
    /\ active_callers = {}
    /\ active_cmd_kind = "none"
    /\ esim_lock = FALSE
    /\ queue = <<>>
    /\ auth_tasks = 0
    /\ sysfs_poll_busy = FALSE
    /\ shim_busy = FALSE

SseSubscribe ==
    /\ sse_subscribers < MaxSseSubscribers
    /\ sse_subscribers' = sse_subscribers + 1
    /\ polling' = TRUE
    /\ UNCHANGED <<sock_vars, actor_vars>>

SseUnsubscribe ==
    /\ sse_subscribers > 0
    /\ sse_subscribers' = sse_subscribers - 1
    /\ IF AllowZeroIdlePollingBug THEN UNCHANGED polling ELSE polling' = (sse_subscribers' > 0)
    /\ UNCHANGED <<sock_vars, actor_vars>>

EnqueuePoll(lane) ==
    /\ lane \in {"fast", "slow"}
    /\ polling
    /\ sse_subscribers > 0
    /\ Len(queue) < MaxQueue
    /\ ~HasLane(queue, lane)
    /\ queue' = Append(queue, QueueEntry(lane, "safe"))
    /\ UNCHANGED <<sse_vars, sock_vars, esim_lock, blocking_vars>>

EnqueueUserOrEsim(lane, kind) ==
    /\ lane \in {"esim", "user"}
    /\ kind \in CmdKinds
    /\ Len(queue) < MaxQueue
    /\ queue' = Append(queue, QueueEntry(lane, kind))
    /\ UNCHANGED <<sse_vars, sock_vars, esim_lock, blocking_vars>>

RejectDenylisted ==
    \E i \in 1..Len(queue) :
        /\ queue[i].kind = "denylisted"
        /\ queue' = RemoveAt(queue, i)
        /\ UNCHANGED <<sse_vars, sock_vars, esim_lock, blocking_vars>>

AcquireEsimLock ==
    /\ ~esim_lock
    /\ active_callers = {}
    /\ esim_lock' = TRUE
    /\ UNCHANGED <<sse_vars, sock_vars, queue, blocking_vars>>

ReleaseEsimLock ==
    /\ esim_lock
    /\ "esim" \notin active_callers
    /\ esim_lock' = FALSE
    /\ UNCHANGED <<sse_vars, sock_vars, queue, blocking_vars>>

ConnectOrReconnect ==
    /\ sock_state \in {"Disconnected", "Desynced"}
    /\ active_callers = {}
    /\ sock_state' = "Connected"
    /\ stale_bytes' = FALSE
    /\ UNCHANGED <<sse_vars, active_callers, active_cmd_kind, actor_vars>>

DispatchFromQueue ==
    /\ sock_state = "Connected"
    /\ ~stale_bytes
    /\ active_callers = {}
    /\ \E i \in 1..Len(queue) :
        /\ queue[i].kind = "safe"
        /\ CanDispatchIndex(queue, i)
        /\ active_callers' = {queue[i].lane}
        /\ active_cmd_kind' = "safe"
        /\ queue' = RemoveAt(queue, i)
    /\ UNCHANGED <<sse_vars, sock_state, stale_bytes, esim_lock, blocking_vars>>

CompleteCallOk ==
    /\ sock_state = "Connected"
    /\ ~stale_bytes
    /\ active_callers /= {}
    /\ active_callers' = {}
    /\ active_cmd_kind' = "none"
    /\ UNCHANGED <<sse_vars, sock_state, stale_bytes, actor_vars>>

DesyncAbort ==
    /\ sock_state = "Connected"
    /\ active_callers /= {}
    /\ sock_state' = "Desynced"
    /\ stale_bytes' = TRUE
    /\ active_callers' = {}
    /\ active_cmd_kind' = "none"
    /\ UNCHANGED <<sse_vars, actor_vars>>

IdleDesync ==
    /\ sock_state = "Connected"
    /\ active_callers = {}
    /\ sock_state' = "Desynced"
    /\ stale_bytes' = TRUE
    /\ UNCHANGED <<sse_vars, active_callers, active_cmd_kind, actor_vars>>

StartAuthBlocking ==
    /\ auth_tasks < MaxAuthPermits
    /\ auth_tasks' = auth_tasks + 1
    /\ UNCHANGED <<sse_vars, sock_vars, esim_lock, queue, sysfs_poll_busy, shim_busy>>

FinishAuthBlocking ==
    /\ auth_tasks > 0
    /\ auth_tasks' = auth_tasks - 1
    /\ UNCHANGED <<sse_vars, sock_vars, esim_lock, queue, sysfs_poll_busy, shim_busy>>

StartSysfsPollBlocking ==
    /\ polling
    /\ sse_subscribers > 0
    /\ ~sysfs_poll_busy
    /\ sysfs_poll_busy' = TRUE
    /\ UNCHANGED <<sse_vars, sock_vars, esim_lock, queue, auth_tasks, shim_busy>>

FinishSysfsPollBlocking ==
    /\ sysfs_poll_busy
    /\ sysfs_poll_busy' = FALSE
    /\ UNCHANGED <<sse_vars, sock_vars, esim_lock, queue, auth_tasks, shim_busy>>

StartShimBlocking ==
    /\ ~shim_busy
    /\ shim_busy' = TRUE
    /\ UNCHANGED <<sse_vars, sock_vars, esim_lock, queue, auth_tasks, sysfs_poll_busy>>

FinishShimBlocking ==
    /\ shim_busy
    /\ shim_busy' = FALSE
    /\ UNCHANGED <<sse_vars, sock_vars, esim_lock, queue, auth_tasks, sysfs_poll_busy>>

Next ==
    \/ SseSubscribe
    \/ SseUnsubscribe
    \/ \E lane \in {"fast", "slow"} : EnqueuePoll(lane)
    \/ \E lane \in {"esim", "user"}, kind \in CmdKinds : EnqueueUserOrEsim(lane, kind)
    \/ RejectDenylisted
    \/ AcquireEsimLock
    \/ ReleaseEsimLock
    \/ ConnectOrReconnect
    \/ DispatchFromQueue
    \/ CompleteCallOk
    \/ DesyncAbort
    \/ IdleDesync
    \/ StartAuthBlocking
    \/ FinishAuthBlocking
    \/ StartSysfsPollBlocking
    \/ FinishSysfsPollBlocking
    \/ StartShimBlocking
    \/ FinishShimBlocking

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ sse_subscribers \in 0..MaxSseSubscribers
    /\ polling \in BOOLEAN
    /\ sock_state \in SockStates
    /\ stale_bytes \in BOOLEAN
    /\ active_callers \subseteq Lanes
    /\ active_cmd_kind \in ({"none"} \cup CmdKinds)
    /\ esim_lock \in BOOLEAN
    /\ Len(queue) \in 0..MaxQueue
    /\ \A i \in 1..Len(queue) : queue[i].lane \in Lanes /\ queue[i].kind \in CmdKinds
    /\ auth_tasks \in 0..MaxAuthPermits
    /\ sysfs_poll_busy \in BOOLEAN
    /\ shim_busy \in BOOLEAN
    /\ blocking_threads \in 0..MaxBlockingThreads

SingleFlightRild ==
    Cardinality(active_callers) <= 1

EsimLockExclusive ==
    esim_lock => (active_callers \subseteq {"esim"})

ZeroIdlePolling ==
    sse_subscribers = 0 => ~polling

NoStaleBytesOnDesync ==
    /\ (stale_bytes => active_callers = {} /\ sock_state /= "Connected")
    /\ (active_callers /= {} => ~stale_bytes /\ sock_state = "Connected")

BoundedQueueAndThreads ==
    /\ Len(queue) <= MaxQueue
    /\ blocking_threads <= MaxBlockingThreads

DenylistEnforced ==
    active_cmd_kind /= "denylisted"

====
