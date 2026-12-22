use crate::types::{ControlAction, ControlBindings, ControlTiming, ControlTrigger};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysicalKey {
    Power,
    Side,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawKeyEvent {
    pub key: PhysicalKey,
    pub pressed: bool,
    pub now_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsmOutput {
    ForwardPowerOff,
    WakeDisplay,
    FireTrigger(ControlTrigger),
}

#[derive(Debug, Clone, Copy, Default)]
struct KeyDownState {
    pressed_at_ms: u64,
    suppressed: bool,
    hold_fired: bool,
    poweroff_forwarded: bool,
    second_tap: bool,
    in_chord: bool,
}

#[derive(Debug, Clone, Copy)]
struct ChordState {
    started_ms: u64,
    long_fired: bool,
    resolved: bool,
}

#[derive(Debug, Clone, Copy)]
struct PendingTap {
    key: PhysicalKey,
    deadline_ms: u64,
}

/// Pure deterministic state machine for LA7-5G Power + Side hardware buttons.
///
/// Mirrors the formal safety invariants in `formal/ControlsRemap.tla`:
/// - Never fires a remapped action when waking a sleeping display.
/// - Latches a chord when Power + Side overlap within `chord_window_ms` without leaking PowerShort.
/// - Always emits `ForwardPowerOff` when Power (un-chorded) is held for `poweroff_hold_ms`.
#[derive(Debug, Default)]
pub struct ControlsFsm {
    power: Option<KeyDownState>,
    side: Option<KeyDownState>,
    chord: Option<ChordState>,
    pending_tap: Option<PendingTap>,
}

impl ControlsFsm {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.power = None;
        self.side = None;
        self.chord = None;
        self.pending_tap = None;
    }

    pub fn is_any_key_down(&self) -> bool {
        self.power.is_some() || self.side.is_some()
    }

    pub fn on_key_event(
        &mut self,
        ev: RawKeyEvent,
        display_awake: bool,
        bindings: &ControlBindings,
        timing: &ControlTiming,
        intercept_power_button: bool,
    ) -> Vec<FsmOutput> {
        let mut out = Vec::new();
        self.flush_expired_pending_tap(ev.now_ms, bindings, &mut out);

        if ev.pressed {
            self.handle_press(
                ev,
                display_awake,
                bindings,
                timing,
                intercept_power_button,
                &mut out,
            );
        } else {
            self.handle_release(ev, bindings, timing, intercept_power_button, &mut out);
        }
        out
    }

    pub fn tick(
        &mut self,
        now_ms: u64,
        bindings: &ControlBindings,
        timing: &ControlTiming,
        intercept_power_button: bool,
    ) -> Vec<FsmOutput> {
        let mut out = Vec::new();

        if let Some(p) = self.pending_tap {
            if now_ms >= p.deadline_ms {
                self.pending_tap = None;
                push_if_bound(bindings, short_trigger(p.key), &mut out);
            }
        }

        if let Some(ref mut chord) = self.chord {
            if !chord.long_fired
                && !chord.resolved
                && self.power.is_some()
                && self.side.is_some()
                && now_ms.saturating_sub(chord.started_ms) >= u64::from(timing.hold_ms)
            {
                chord.long_fired = true;
                chord.resolved = true;
                push_if_bound(bindings, ControlTrigger::ChordLong, &mut out);
            }
        }

        if let Some(ref mut ps) = self.power {
            if !ps.in_chord && intercept_power_button {
                let elapsed = now_ms.saturating_sub(ps.pressed_at_ms);
                if !ps.poweroff_forwarded && elapsed >= u64::from(timing.poweroff_hold_ms) {
                    ps.poweroff_forwarded = true;
                    ps.hold_fired = true;
                    ps.second_tap = false;
                    out.push(FsmOutput::ForwardPowerOff);
                } else if !ps.suppressed && !ps.hold_fired && elapsed >= u64::from(timing.hold_ms) {
                    ps.hold_fired = true;
                    ps.second_tap = false;
                    push_if_bound(bindings, ControlTrigger::PowerLong, &mut out);
                }
            }
        }

        if let Some(ref mut ss) = self.side {
            if !ss.in_chord
                && !ss.suppressed
                && !ss.hold_fired
                && now_ms.saturating_sub(ss.pressed_at_ms) >= u64::from(timing.hold_ms)
            {
                ss.hold_fired = true;
                ss.second_tap = false;
                push_if_bound(bindings, ControlTrigger::SideLong, &mut out);
            }
        }

        out
    }

    pub fn next_deadline_ms(
        &self,
        timing: &ControlTiming,
        intercept_power_button: bool,
    ) -> Option<u64> {
        let mut min_dl: Option<u64> = None;
        let mut consider = |dl: u64| {
            min_dl = Some(match min_dl {
                Some(cur) => cur.min(dl),
                None => dl,
            });
        };

        if let Some(p) = self.pending_tap {
            consider(p.deadline_ms);
        }
        if let Some(chord) = self.chord {
            if !chord.long_fired && !chord.resolved && self.power.is_some() && self.side.is_some() {
                consider(chord.started_ms.saturating_add(u64::from(timing.hold_ms)));
            }
        }
        if let Some(ps) = self.power {
            if !ps.in_chord && intercept_power_button {
                if !ps.suppressed && !ps.hold_fired {
                    consider(ps.pressed_at_ms.saturating_add(u64::from(timing.hold_ms)));
                }
                if !ps.poweroff_forwarded {
                    consider(
                        ps.pressed_at_ms
                            .saturating_add(u64::from(timing.poweroff_hold_ms)),
                    );
                }
            }
        }
        if let Some(ss) = self.side {
            if !ss.in_chord && !ss.suppressed && !ss.hold_fired {
                consider(ss.pressed_at_ms.saturating_add(u64::from(timing.hold_ms)));
            }
        }
        min_dl
    }

    fn flush_expired_pending_tap(
        &mut self,
        now_ms: u64,
        bindings: &ControlBindings,
        out: &mut Vec<FsmOutput>,
    ) {
        if let Some(p) = self.pending_tap {
            if now_ms > p.deadline_ms {
                self.pending_tap = None;
                push_if_bound(bindings, short_trigger(p.key), out);
            }
        }
    }

    fn handle_press(
        &mut self,
        ev: RawKeyEvent,
        display_awake: bool,
        bindings: &ControlBindings,
        timing: &ControlTiming,
        intercept_power_button: bool,
        out: &mut Vec<FsmOutput>,
    ) {
        if self.key_slot(ev.key).is_some() {
            return;
        }

        if !display_awake {
            self.pending_tap = None;
            out.push(FsmOutput::WakeDisplay);
            *self.key_slot_mut(ev.key) = Some(KeyDownState {
                pressed_at_ms: ev.now_ms,
                suppressed: true,
                ..Default::default()
            });
            return;
        }

        if ev.key == PhysicalKey::Power && !intercept_power_button {
            *self.key_slot_mut(ev.key) = Some(KeyDownState {
                pressed_at_ms: ev.now_ms,
                suppressed: true,
                ..Default::default()
            });
            return;
        }

        let other_key = match ev.key {
            PhysicalKey::Power => PhysicalKey::Side,
            PhysicalKey::Side => PhysicalKey::Power,
        };
        if let Some(other) = self.key_slot(other_key) {
            let can_latch_chord = intercept_power_button
                && self.chord.is_none()
                && !other.suppressed
                && !other.hold_fired
                && !other.poweroff_forwarded
                && ev.now_ms.saturating_sub(other.pressed_at_ms)
                    <= u64::from(timing.chord_window_ms);

            if can_latch_chord {
                self.pending_tap = None;
                if let Some(ref mut other_mut) = self.key_slot_mut(other_key) {
                    other_mut.in_chord = true;
                    other_mut.second_tap = false;
                }
                *self.key_slot_mut(ev.key) = Some(KeyDownState {
                    pressed_at_ms: ev.now_ms,
                    in_chord: true,
                    ..Default::default()
                });
                self.chord = Some(ChordState {
                    started_ms: ev.now_ms,
                    long_fired: false,
                    resolved: false,
                });
            } else {
                // Stray secondary key press while primary key is already held past chord_window_ms:
                // suppress remapped trigger without latching a chord or blocking emergency poweroff.
                *self.key_slot_mut(ev.key) = Some(KeyDownState {
                    pressed_at_ms: ev.now_ms,
                    suppressed: true,
                    ..Default::default()
                });
            }
            return;
        }

        let mut second_tap = false;
        if let Some(p) = self.pending_tap {
            self.pending_tap = None;
            if p.key == ev.key {
                second_tap = true;
            } else {
                push_if_bound(bindings, short_trigger(p.key), out);
            }
        }

        *self.key_slot_mut(ev.key) = Some(KeyDownState {
            pressed_at_ms: ev.now_ms,
            second_tap,
            ..Default::default()
        });
    }

    fn handle_release(
        &mut self,
        ev: RawKeyEvent,
        bindings: &ControlBindings,
        timing: &ControlTiming,
        intercept_power_button: bool,
        out: &mut Vec<FsmOutput>,
    ) {
        let Some(ks) = self.key_slot_mut(ev.key).take() else {
            return;
        };

        if ks.in_chord {
            if let Some(ref mut chord) = self.chord {
                if !chord.resolved && !chord.long_fired {
                    chord.resolved = true;
                    let elapsed = ev.now_ms.saturating_sub(chord.started_ms);
                    let trigger = if elapsed >= u64::from(timing.hold_ms) {
                        chord.long_fired = true;
                        ControlTrigger::ChordLong
                    } else {
                        ControlTrigger::ChordShort
                    };
                    push_if_bound(bindings, trigger, out);
                }
            }
            if !self.is_any_key_down() {
                self.chord = None;
            }
            return;
        }

        let elapsed = ev.now_ms.saturating_sub(ks.pressed_at_ms);
        if ev.key == PhysicalKey::Power
            && intercept_power_button
            && !ks.poweroff_forwarded
            && elapsed >= u64::from(timing.poweroff_hold_ms)
        {
            out.push(FsmOutput::ForwardPowerOff);
            return;
        }

        if ks.suppressed || ks.hold_fired || ks.poweroff_forwarded {
            return;
        }

        if elapsed >= u64::from(timing.hold_ms) {
            push_if_bound(bindings, long_trigger(ev.key), out);
            return;
        }

        if ks.second_tap {
            push_if_bound(bindings, double_trigger(ev.key), out);
            return;
        }

        if bindings.action_for(double_trigger(ev.key)) != ControlAction::None {
            self.pending_tap = Some(PendingTap {
                key: ev.key,
                deadline_ms: ev.now_ms.saturating_add(u64::from(timing.double_tap_ms)),
            });
        } else {
            push_if_bound(bindings, short_trigger(ev.key), out);
        }
    }

    fn key_slot(&self, key: PhysicalKey) -> Option<KeyDownState> {
        match key {
            PhysicalKey::Power => self.power,
            PhysicalKey::Side => self.side,
        }
    }

    fn key_slot_mut(&mut self, key: PhysicalKey) -> &mut Option<KeyDownState> {
        match key {
            PhysicalKey::Power => &mut self.power,
            PhysicalKey::Side => &mut self.side,
        }
    }
}

fn push_if_bound(bindings: &ControlBindings, trigger: ControlTrigger, out: &mut Vec<FsmOutput>) {
    if bindings.action_for(trigger) != ControlAction::None {
        out.push(FsmOutput::FireTrigger(trigger));
    }
}

fn short_trigger(key: PhysicalKey) -> ControlTrigger {
    match key {
        PhysicalKey::Power => ControlTrigger::PowerShort,
        PhysicalKey::Side => ControlTrigger::SideShort,
    }
}

fn double_trigger(key: PhysicalKey) -> ControlTrigger {
    match key {
        PhysicalKey::Power => ControlTrigger::PowerDouble,
        PhysicalKey::Side => ControlTrigger::SideDouble,
    }
}

fn long_trigger(key: PhysicalKey) -> ControlTrigger {
    match key {
        PhysicalKey::Power => ControlTrigger::PowerLong,
        PhysicalKey::Side => ControlTrigger::SideLong,
    }
}

#[cfg(test)]
#[path = "fsm_tests.rs"]
mod tests;
