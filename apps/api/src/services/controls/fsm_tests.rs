use super::*;
use crate::types::ControlsPreset;

fn nav_bindings() -> ControlBindings {
    ControlBindings::for_preset(ControlsPreset::TwoButtonNav)
}

fn press(key: PhysicalKey, now_ms: u64) -> RawKeyEvent {
    RawKeyEvent {
        key,
        pressed: true,
        now_ms,
    }
}

fn release(key: PhysicalKey, now_ms: u64) -> RawKeyEvent {
    RawKeyEvent {
        key,
        pressed: false,
        now_ms,
    }
}

#[test]
fn asleep_display_wakes_only_and_never_fires_blind_action() {
    let mut fsm = ControlsFsm::new();
    let b = nav_bindings();
    let t = ControlTiming::default();

    for key in [PhysicalKey::Power, PhysicalKey::Side] {
        let out_down = fsm.on_key_event(press(key, 100), false, &b, &t, true);
        assert_eq!(out_down, vec![FsmOutput::WakeDisplay]);
        let out_hold = fsm.tick(100 + u64::from(t.hold_ms), &b, &t, true);
        assert!(out_hold.is_empty());
        let out_up = fsm.on_key_event(release(key, 1500), true, &b, &t, true);
        assert!(out_up.is_empty());
        let out_late = fsm.tick(2500, &b, &t, true);
        assert!(out_late.is_empty());
    }
}

#[test]
fn chord_short_and_chord_long_never_leak_power_short() {
    let mut fsm = ControlsFsm::new();
    let b = nav_bindings();
    let t = ControlTiming::default();

    // Short chord: Power @ 0, Side @ 100 (<= 240ms), release Power @ 250, release Side @ 300.
    assert!(fsm
        .on_key_event(press(PhysicalKey::Power, 0), true, &b, &t, true)
        .is_empty());
    assert!(fsm
        .on_key_event(press(PhysicalKey::Side, 100), true, &b, &t, true)
        .is_empty());
    assert_eq!(
        fsm.on_key_event(release(PhysicalKey::Power, 250), true, &b, &t, true),
        vec![FsmOutput::FireTrigger(ControlTrigger::ChordShort)]
    );
    assert!(fsm
        .on_key_event(release(PhysicalKey::Side, 300), true, &b, &t, true)
        .is_empty());
    assert!(fsm.tick(1000, &b, &t, true).is_empty());

    // Long chord (Side first): Side @ 2000, Power @ 2120, hold to 2120 + 1200 = 3320.
    assert!(fsm
        .on_key_event(press(PhysicalKey::Side, 2000), true, &b, &t, true)
        .is_empty());
    assert!(fsm
        .on_key_event(press(PhysicalKey::Power, 2120), true, &b, &t, true)
        .is_empty());
    assert_eq!(
        fsm.tick(3320, &b, &t, true),
        vec![FsmOutput::FireTrigger(ControlTrigger::ChordLong)]
    );
    // Holding chord does not leak PowerOff or duplicate triggers on release.
    assert!(fsm.tick(7000, &b, &t, true).is_empty());
    assert!(fsm
        .on_key_event(release(PhysicalKey::Power, 7100), true, &b, &t, true)
        .is_empty());
    assert!(fsm
        .on_key_event(release(PhysicalKey::Side, 7150), true, &b, &t, true)
        .is_empty());
}

#[test]
fn emergency_4s_poweroff_always_fires_even_with_stray_side_brush_after_chord_window() {
    let mut fsm = ControlsFsm::new();
    let b = nav_bindings();
    let t = ControlTiming::default();

    assert!(fsm
        .on_key_event(press(PhysicalKey::Power, 0), true, &b, &t, true)
        .is_empty());
    // Side brushed after chord_window_ms (240ms) must NOT latch chord or block emergency poweroff.
    assert!(fsm
        .on_key_event(press(PhysicalKey::Side, 400), true, &b, &t, true)
        .is_empty());
    assert!(fsm
        .on_key_event(release(PhysicalKey::Side, 480), true, &b, &t, true)
        .is_empty());

    // Power long fires at hold_ms (1200ms).
    assert_eq!(
        fsm.tick(1200, &b, &t, true),
        vec![FsmOutput::FireTrigger(ControlTrigger::PowerLong)]
    );
    // Continuing to hold Power to 4000ms ALWAYS forwards emergency poweroff.
    assert_eq!(
        fsm.tick(4000, &b, &t, true),
        vec![FsmOutput::ForwardPowerOff]
    );
    // Releasing Power afterward fires nothing extra.
    assert!(fsm
        .on_key_event(release(PhysicalKey::Power, 4200), true, &b, &t, true)
        .is_empty());
}

#[test]
fn emergency_poweroff_still_works_when_started_from_asleep_display() {
    let mut fsm = ControlsFsm::new();
    let b = nav_bindings();
    let t = ControlTiming::default();

    assert_eq!(
        fsm.on_key_event(press(PhysicalKey::Power, 10), false, &b, &t, true),
        vec![FsmOutput::WakeDisplay]
    );
    assert!(fsm.tick(1500, &b, &t, true).is_empty());
    assert_eq!(
        fsm.tick(4010, &b, &t, true),
        vec![FsmOutput::ForwardPowerOff]
    );
}

#[test]
fn zero_latency_short_when_double_tap_is_unbound_vs_delayed_when_bound() {
    let mut fsm = ControlsFsm::new();
    let mut b = nav_bindings();
    let t = ControlTiming::default();

    // With power_double == None, PowerShort fires immediately on release with 0ms wait.
    b.power_double = ControlAction::None;
    assert!(fsm
        .on_key_event(press(PhysicalKey::Power, 0), true, &b, &t, true)
        .is_empty());
    assert_eq!(
        fsm.on_key_event(release(PhysicalKey::Power, 60), true, &b, &t, true),
        vec![FsmOutput::FireTrigger(ControlTrigger::PowerShort)]
    );
    assert!(fsm.next_deadline_ms(&t, true).is_none());

    // With side_double bound, single tap waits double_tap_ms before firing SideShort.
    assert!(fsm
        .on_key_event(press(PhysicalKey::Side, 100), true, &b, &t, true)
        .is_empty());
    assert!(fsm
        .on_key_event(release(PhysicalKey::Side, 150), true, &b, &t, true)
        .is_empty());
    assert_eq!(
        fsm.next_deadline_ms(&t, true),
        Some(150 + u64::from(t.double_tap_ms))
    );
    assert!(fsm
        .tick(150 + u64::from(t.double_tap_ms) - 1, &b, &t, true)
        .is_empty());
    assert_eq!(
        fsm.tick(150 + u64::from(t.double_tap_ms), &b, &t, true),
        vec![FsmOutput::FireTrigger(ControlTrigger::SideShort)]
    );

    // Double tap within double_tap_ms fires SideDouble immediately on second release.
    assert!(fsm
        .on_key_event(press(PhysicalKey::Side, 1000), true, &b, &t, true)
        .is_empty());
    assert!(fsm
        .on_key_event(release(PhysicalKey::Side, 1050), true, &b, &t, true)
        .is_empty());
    assert!(fsm
        .on_key_event(press(PhysicalKey::Side, 1180), true, &b, &t, true)
        .is_empty());
    assert_eq!(
        fsm.on_key_event(release(PhysicalKey::Side, 1230), true, &b, &t, true),
        vec![FsmOutput::FireTrigger(ControlTrigger::SideDouble)]
    );
}

#[test]
fn hold_cancellation_and_stock_mode_suppression() {
    let mut fsm = ControlsFsm::new();
    let b = nav_bindings();
    let t = ControlTiming::default();

    // Release before hold_ms cancels hold.
    assert!(fsm
        .on_key_event(press(PhysicalKey::Side, 0), true, &b, &t, true)
        .is_empty());
    assert!(fsm
        .on_key_event(release(PhysicalKey::Side, 500), true, &b, &t, true)
        .is_empty());
    assert_eq!(
        fsm.tick(500 + u64::from(t.double_tap_ms), &b, &t, true),
        vec![FsmOutput::FireTrigger(ControlTrigger::SideShort)]
    );
    assert!(fsm.tick(5000, &b, &t, true).is_empty());

    // In stock mode (!intercept_power_button), Power never fires or latches chords.
    let stock = ControlBindings::for_preset(ControlsPreset::Stock);
    assert!(fsm
        .on_key_event(press(PhysicalKey::Power, 6000), true, &stock, &t, false)
        .is_empty());
    assert!(fsm.tick(11000, &stock, &t, false).is_empty());
    assert!(fsm
        .on_key_event(release(PhysicalKey::Power, 11100), true, &stock, &t, false)
        .is_empty());
}
