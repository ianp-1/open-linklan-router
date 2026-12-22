--------------------------- MODULE ControlsRemap ---------------------------
EXTENDS Naturals

CONSTANTS
    HoldTicks,
    ChordTicks,
    PowerOffTicks,
    AllowSwallowPowerOffBug,
    AllowLeakPowerSleepInChordBug,
    AllowGrabInStockBug

VARIABLES
    grab_enabled,
    agent_alive,
    grab_held,
    display_awake,
    power_down,
    side_down,
    power_ticks,
    side_ticks,
    chord_latched,
    poweroff_forwarded,
    power_sleep_leaked_in_chord,
    poweroff_blocked,
    blind_action_while_asleep,
    restarts

vars == <<
    grab_enabled, agent_alive, grab_held, display_awake,
    power_down, side_down, power_ticks, side_ticks, chord_latched,
    poweroff_forwarded, power_sleep_leaked_in_chord, poweroff_blocked,
    blind_action_while_asleep, restarts
>>

MaxRestarts == 2

TypeOK ==
    /\ grab_enabled \in BOOLEAN
    /\ agent_alive \in BOOLEAN
    /\ grab_held \in BOOLEAN
    /\ display_awake \in BOOLEAN
    /\ power_down \in BOOLEAN
    /\ side_down \in BOOLEAN
    /\ power_ticks \in 0..PowerOffTicks
    /\ side_ticks \in 0..HoldTicks
    /\ chord_latched \in BOOLEAN
    /\ poweroff_forwarded \in BOOLEAN
    /\ power_sleep_leaked_in_chord \in BOOLEAN
    /\ poweroff_blocked \in BOOLEAN
    /\ blind_action_while_asleep \in BOOLEAN
    /\ restarts \in 0..MaxRestarts

Init ==
    /\ grab_enabled = FALSE
    /\ agent_alive = TRUE
    /\ grab_held = FALSE
    /\ display_awake = TRUE
    /\ power_down = FALSE
    /\ side_down = FALSE
    /\ power_ticks = 0
    /\ side_ticks = 0
    /\ chord_latched = FALSE
    /\ poweroff_forwarded = FALSE
    /\ power_sleep_leaked_in_chord = FALSE
    /\ poweroff_blocked = FALSE
    /\ blind_action_while_asleep = FALSE
    /\ restarts = 0

(* Toggle config intercept_power_button while agent is running *)
SetGrabConfig(enable) ==
    /\ agent_alive
    /\ grab_enabled /= enable
    /\ ~power_down /\ ~side_down
    /\ grab_enabled' = enable
    /\ grab_held' = IF enable THEN TRUE ELSE AllowGrabInStockBug
    /\ poweroff_forwarded' = FALSE
    /\ UNCHANGED <<agent_alive, display_awake, power_down, side_down, power_ticks,
                   side_ticks, chord_latched, power_sleep_leaked_in_chord,
                   poweroff_blocked, blind_action_while_asleep, restarts>>

(* Display goes to sleep via idle timeout or screen_sleep action *)
DisplaySleep ==
    /\ display_awake
    /\ ~power_down /\ ~side_down
    /\ display_awake' = FALSE
    /\ power_ticks' = 0
    /\ side_ticks' = 0
    /\ chord_latched' = FALSE
    /\ UNCHANGED <<grab_enabled, agent_alive, grab_held, power_down, side_down,
                   poweroff_forwarded, power_sleep_leaked_in_chord,
                   poweroff_blocked, blind_action_while_asleep, restarts>>

(* Physical Power button press *)
PressPower ==
    /\ ~power_down
    /\ power_down' = TRUE
    /\ power_ticks' = 0
    /\ IF ~display_awake THEN
           (* Waking a sleeping screen always wakes display and never fires a blind remapped action *)
           /\ display_awake' = TRUE
           /\ chord_latched' = FALSE
           /\ UNCHANGED <<power_sleep_leaked_in_chord, blind_action_while_asleep>>
       ELSE IF grab_held /\ side_down /\ side_ticks <= ChordTicks THEN
           (* Both buttons pressed within chord window: latch chord, never leak KEY_POWER *)
           /\ chord_latched' = TRUE
           /\ power_sleep_leaked_in_chord' = (power_sleep_leaked_in_chord \/ AllowLeakPowerSleepInChordBug)
           /\ UNCHANGED <<display_awake, blind_action_while_asleep>>
       ELSE
           /\ UNCHANGED <<display_awake, chord_latched, power_sleep_leaked_in_chord, blind_action_while_asleep>>
    /\ UNCHANGED <<grab_enabled, agent_alive, grab_held, side_down, side_ticks,
                   poweroff_forwarded, poweroff_blocked, restarts>>

(* Physical Side button press *)
PressSide ==
    /\ ~side_down
    /\ side_down' = TRUE
    /\ side_ticks' = 0
    /\ IF ~display_awake THEN
           /\ display_awake' = TRUE
           /\ chord_latched' = FALSE
           /\ UNCHANGED <<power_sleep_leaked_in_chord, blind_action_while_asleep>>
       ELSE IF grab_held /\ power_down /\ power_ticks <= ChordTicks THEN
           /\ chord_latched' = TRUE
           /\ power_sleep_leaked_in_chord' = (power_sleep_leaked_in_chord \/ AllowLeakPowerSleepInChordBug)
           /\ UNCHANGED <<display_awake, blind_action_while_asleep>>
       ELSE
           /\ UNCHANGED <<display_awake, chord_latched, power_sleep_leaked_in_chord, blind_action_while_asleep>>
    /\ UNCHANGED <<grab_enabled, agent_alive, grab_held, power_down, power_ticks,
                   poweroff_forwarded, poweroff_blocked, restarts>>

(* Advance hold timers while at least one button is held *)
Tick ==
    /\ (power_down \/ side_down)
    /\ LET next_p == IF power_down /\ power_ticks < PowerOffTicks THEN power_ticks + 1 ELSE power_ticks
           next_s == IF side_down /\ side_ticks < HoldTicks THEN side_ticks + 1 ELSE side_ticks
           solo_power_emergency ==
               grab_held /\ power_down /\ ~chord_latched /\ next_p = PowerOffTicks
       IN
       /\ power_ticks' = next_p
       /\ side_ticks' = next_s
       /\ IF solo_power_emergency THEN
              IF AllowSwallowPowerOffBug THEN
                  /\ poweroff_blocked' = TRUE
                  /\ UNCHANGED poweroff_forwarded
              ELSE
                  /\ poweroff_forwarded' = TRUE
                  /\ UNCHANGED poweroff_blocked
          ELSE
              /\ UNCHANGED <<poweroff_forwarded, poweroff_blocked>>
       /\ UNCHANGED <<grab_enabled, agent_alive, grab_held, display_awake,
                      power_down, side_down, chord_latched,
                      power_sleep_leaked_in_chord, blind_action_while_asleep, restarts>>

(* Release Power button *)
ReleasePower ==
    /\ power_down
    /\ power_down' = FALSE
    /\ power_ticks' = 0
    /\ IF ~side_down THEN chord_latched' = FALSE ELSE UNCHANGED chord_latched
    /\ IF ~grab_held /\ display_awake THEN
           (* Stock Android path: bare Power release sleeps screen *)
           display_awake' = FALSE
       ELSE
           UNCHANGED display_awake
    /\ UNCHANGED <<grab_enabled, agent_alive, grab_held, side_down, side_ticks,
                   poweroff_forwarded, power_sleep_leaked_in_chord,
                   poweroff_blocked, blind_action_while_asleep, restarts>>

(* Release Side button *)
ReleaseSide ==
    /\ side_down
    /\ side_down' = FALSE
    /\ side_ticks' = 0
    /\ IF ~power_down THEN chord_latched' = FALSE ELSE UNCHANGED chord_latched
    /\ UNCHANGED <<grab_enabled, agent_alive, grab_held, display_awake,
                   power_down, power_ticks, poweroff_forwarded,
                   power_sleep_leaked_in_chord, poweroff_blocked,
                   blind_action_while_asleep, restarts>>

(* Agent crashes or stops: kernel closes evdev fd and automatically releases EVIOCGRAB *)
AgentCrash ==
    /\ agent_alive
    /\ restarts < MaxRestarts
    /\ agent_alive' = FALSE
    /\ grab_held' = FALSE
    /\ chord_latched' = FALSE
    /\ power_ticks' = 0
    /\ side_ticks' = 0
    /\ UNCHANGED <<grab_enabled, display_awake, power_down, side_down,
                   poweroff_forwarded, power_sleep_leaked_in_chord,
                   poweroff_blocked, blind_action_while_asleep, restarts>>

(* Agent restarts: reconciles EVIOCGRAB only once physical keys are idle (EVIOCGKEY check) *)
AgentRestart ==
    /\ ~agent_alive
    /\ agent_alive' = TRUE
    /\ restarts' = restarts + 1
    /\ grab_held' = IF grab_enabled /\ ~power_down /\ ~side_down THEN TRUE ELSE AllowGrabInStockBug
    /\ poweroff_forwarded' = FALSE
    /\ UNCHANGED <<grab_enabled, display_awake, power_down, side_down,
                   power_ticks, side_ticks, chord_latched,
                   power_sleep_leaked_in_chord, poweroff_blocked,
                   blind_action_while_asleep>>

(* Deferred grab acquisition once physical keys are released after restart *)
AcquireGrabIdle ==
    /\ agent_alive
    /\ grab_enabled
    /\ ~grab_held
    /\ ~power_down /\ ~side_down
    /\ grab_held' = TRUE
    /\ UNCHANGED <<grab_enabled, agent_alive, display_awake, power_down, side_down,
                   power_ticks, side_ticks, chord_latched, poweroff_forwarded,
                   power_sleep_leaked_in_chord, poweroff_blocked,
                   blind_action_while_asleep, restarts>>

Next ==
    \/ SetGrabConfig(TRUE)
    \/ SetGrabConfig(FALSE)
    \/ DisplaySleep
    \/ PressPower
    \/ PressSide
    \/ Tick
    \/ ReleasePower
    \/ ReleaseSide
    \/ AgentCrash
    \/ AgentRestart
    \/ AcquireGrabIdle

Spec == Init /\ [][Next]_vars

(* === Safety Invariants === *)
NoGrabWhenStockOrCrashed ==
    (~agent_alive \/ ~grab_enabled) => ~grab_held

NeverBlocksHardwarePowerOff ==
    ~poweroff_blocked

ChordNeverLeaksPowerSleep ==
    ~power_sleep_leaked_in_chord

WakeWhenDisplayAsleep ==
    ~blind_action_while_asleep

EmergencyPowerOffReachable ==
    (grab_held /\ power_down /\ ~side_down /\ ~chord_latched /\ power_ticks = PowerOffTicks)
        => poweroff_forwarded

=============================================================================
