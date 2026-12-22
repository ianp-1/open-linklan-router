use super::*;

fn write_node(root: &Path, rel: &str, val: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, format!("{val}\n")).unwrap();
}

fn seed_charger_sysfs(root: &Path) {
    for (rel, val) in [
        ("class/power_supply/battery/capacity", "60"),
        ("class/power_supply/battery/status", "Not charging"),
        ("class/power_supply/battery/voltage_now", "3980000"),
        ("class/power_supply/battery/current_now", "0"),
        ("class/power_supply/battery/temp", "310"),
        ("class/power_supply/battery/cycle_count", "12"),
        ("class/power_supply/battery/health", "Good"),
        ("class/power_supply/battery/charge_full", "2950000"),
        ("class/power_supply/battery/charge_full_design", "2950000"),
        ("devices/platform/charger/enable_sc", "1"),
        ("devices/platform/charger/sc_tuisoc", "60"),
        ("devices/platform/charger/sc_ibat_limit", "2000"),
        ("devices/platform/charger/sc_stime", "0"),
        ("devices/platform/charger/sc_etime", "80000"),
        ("devices/platform/charger/chg1_current", "4294967295"),
    ] {
        write_node(root, rel, val);
    }
}

#[test]
fn smart_charge_cache_avoids_rereading_and_invalidates_on_write() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed_charger_sysfs(root);
    let cache = SmartChargeCache::new();

    let first = read_charging_cached(root, &cache, SMART_CHARGE_CACHE_TTL).unwrap();
    assert!(first.enable_sc);
    assert_eq!(first.sc_tuisoc, 60);

    // Mutate underlying sysfs behind the cache; within 60s TTL, cached values
    // are served without hitting enable_sc/sc_tuisoc (zero dmesg spam).
    write_node(root, "devices/platform/charger/sc_tuisoc", "90");
    write_node(root, "class/power_supply/battery/capacity", "58");
    let cached = read_charging_cached(root, &cache, SMART_CHARGE_CACHE_TTL).unwrap();
    assert_eq!(cached.sc_tuisoc, 60);
    assert_eq!(cached.battery_pct, 58);

    // After 60s TTL elapses, sysfs is re-read.
    cache.age_for_test(Duration::from_secs(61));
    let refreshed = read_charging_cached(root, &cache, SMART_CHARGE_CACHE_TTL).unwrap();
    assert_eq!(refreshed.sc_tuisoc, 90);

    // Writing invalidates cache immediately and writes full-day sc_stime/sc_etime.
    let updated = write_charging_with_cache(
        root,
        PowerChargingUpdateRequest {
            enable_sc: Some(true),
            sc_tuisoc: Some(50),
            sc_ibat_limit: Some(1500),
            desk_preset: None,
        },
        &cache,
    )
    .unwrap();
    assert_eq!(updated.sc_tuisoc, 50);
    assert_eq!(updated.sc_ibat_limit, 1500);
    assert_eq!(
        read_trimmed(&root.join("devices/platform/charger/sc_stime")).as_deref(),
        Some("0")
    );
    assert_eq!(
        read_trimmed(&root.join("devices/platform/charger/sc_etime")).as_deref(),
        Some("86400")
    );
    // Never touches current_cmd or overwrites chg1_current.
    assert!(!root.join("devices/platform/charger/current_cmd").exists());
    assert_eq!(
        read_trimmed(&root.join("devices/platform/charger/chg1_current")).as_deref(),
        Some("4294967295")
    );
}

#[test]
fn desk_charge_boot_reconcile_and_top_up_lifecycle_are_safe() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed_charger_sysfs(root);
    let cache = SmartChargeCache::new();
    let ctrl = DeskChargeController::new();

    // Boot reconcile Desk 50% fixes 22:13-23:59 sc_etime leak (80000 -> 86400).
    let state =
        reconcile_desk_charge_on_boot(root, &DeskChargeConfig::desk_50(), &ctrl, &cache).unwrap();
    assert!(state.desk_mode_active);
    assert!(state.full_day_window_active);
    assert_eq!(state.preset, DeskChargePreset::Desk50);
    assert_eq!(state.sc_tuisoc, 50);
    assert_eq!(state.sc_stime, 0);
    assert_eq!(state.sc_etime, 86_400);

    // 1-tap Top-Up 100% Before Travel disables cap and raises sc_tuisoc=100.
    let top_up = ctrl.start_top_up(root, Some(3600), 1000, &cache).unwrap();
    assert!(top_up.top_up.active);
    assert!(!top_up.enable_sc);
    assert_eq!(top_up.sc_tuisoc, 100);
    assert!(top_up.top_up.restore_enable_sc);
    assert_eq!(top_up.top_up.restore_sc_tuisoc, 50);
    assert_eq!(top_up.top_up.remaining_s, 3600);

    // Before 100% and before timeout: stays active.
    assert_eq!(ctrl.tick_top_up(root, 88, 2000, &cache).unwrap(), None);

    // Reaching 100% auto-restores Desk 50% cap with sc_etime=86400.
    assert_eq!(
        ctrl.tick_top_up(root, 100, 2100, &cache).unwrap(),
        Some(TopUpRestoreReason::ReachedFull)
    );
    let restored = read_smart_charge_uncached(root);
    assert!(restored.enable_sc);
    assert_eq!(restored.sc_tuisoc, 50);
    assert_eq!(restored.sc_etime, 86_400);

    // Timeout also auto-restores Desk cap.
    let _ = ctrl.start_top_up(root, Some(600), 5000, &cache).unwrap();
    assert_eq!(
        ctrl.tick_top_up(root, 85, 5600, &cache).unwrap(),
        Some(TopUpRestoreReason::TimedOut)
    );
    assert_eq!(read_smart_charge_uncached(root).sc_tuisoc, 50);

    // Cancel restores immediately.
    let _ = ctrl.start_top_up(root, Some(600), 6000, &cache).unwrap();
    let cancelled = ctrl.cancel_top_up(root, 6010, &cache).unwrap();
    assert!(!cancelled.top_up.active);
    assert_eq!(
        cancelled.top_up.last_restore_reason,
        Some(TopUpRestoreReason::Cancelled)
    );
    assert_eq!(cancelled.sc_tuisoc, 50);
    assert!(cancelled.enable_sc);

    // Thermal pause uses safe enable_sc=1 + sc_tuisoc=50 + sc_etime=86400.
    let paused = apply_thermal_charge_pause(root, true, None, &cache).unwrap();
    assert!(paused.enable_sc && paused.sc_tuisoc == 50 && paused.sc_etime == 86_400);
    assert!(!root.join("devices/platform/charger/current_cmd").exists());
    assert_eq!(
        read_trimmed(&root.join("devices/platform/charger/chg1_current")).as_deref(),
        Some("4294967295")
    );
}

#[test]
fn thermal_pause_has_priority_over_user_cap_and_top_up_and_restores_authoritative_cap() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed_charger_sysfs(root);
    let cache = SmartChargeCache::new();
    let ctrl = DeskChargeController::new();

    // User starts with Desk 60%, then activates Top-Up 100%, then Thermal Stage 1 triggers.
    ctrl.apply_desk_config(root, &DeskChargeConfig::desk_60(), &cache)
        .unwrap();
    ctrl.start_top_up(root, Some(600), 100, &cache).unwrap();
    assert!(!read_smart_charge_uncached(root).enable_sc);

    ctrl.set_thermal_pause(root, true, &cache).unwrap();
    let hw = read_smart_charge_uncached(root);
    assert!(hw.enable_sc && hw.sc_tuisoc == 50);

    // While thermally paused, top-up expiry must NOT overwrite pause50 on sysfs.
    assert_eq!(
        ctrl.tick_top_up(root, 100, 200, &cache).unwrap(),
        Some(TopUpRestoreReason::ReachedFull)
    );
    let hw2 = read_smart_charge_uncached(root);
    assert!(hw2.enable_sc && hw2.sc_tuisoc == 50);

    // User PUT /api/power/charging (Desk 80%) while hot records desired cap but keeps pause50 on sysfs.
    let _ = ctrl
        .update_charging(
            root,
            PowerChargingUpdateRequest {
                enable_sc: Some(true),
                sc_tuisoc: Some(80),
                sc_ibat_limit: None,
                desk_preset: Some(DeskChargePreset::Custom),
            },
            &cache,
        )
        .unwrap();
    let hw3 = read_smart_charge_uncached(root);
    assert!(hw3.enable_sc && hw3.sc_tuisoc == 50);
    assert_eq!(ctrl.desired_user_cap().unwrap().sc_tuisoc, 80);

    // Starting another Top-Up while hot also must NOT weaken pause50 on sysfs.
    ctrl.start_top_up(root, Some(600), 300, &cache).unwrap();
    let hw4 = read_smart_charge_uncached(root);
    assert!(hw4.enable_sc && hw4.sc_tuisoc == 50);

    // Cancel top-up, then thermal cools down -> hardware converges to authoritative Desk 80%.
    ctrl.cancel_top_up(root, 350, &cache).unwrap();
    ctrl.set_thermal_pause(root, false, &cache).unwrap();
    let restored = read_smart_charge_uncached(root);
    assert!(restored.enable_sc && restored.sc_tuisoc == 80);
}

#[test]
fn thermal_pause_projects_user_policy_and_keeps_hardware_pinned() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    seed_charger_sysfs(root);
    write_node(root, "class/power_supply/battery/capacity", "75");
    write_node(root, "class/power_supply/battery/status", "Charging");
    let cache = SmartChargeCache::new();
    let ctrl = DeskChargeController::new();

    ctrl.apply_desk_config(root, &DeskChargeConfig::desk_60(), &cache)
        .unwrap();
    ctrl.set_thermal_pause(root, true, &cache).unwrap();
    let hw = read_smart_charge_uncached(root);
    assert!(hw.enable_sc && hw.sc_tuisoc == 50);

    let updated_80 = ctrl
        .update_charging(
            root,
            PowerChargingUpdateRequest {
                enable_sc: Some(true),
                sc_tuisoc: Some(80),
                sc_ibat_limit: None,
                desk_preset: Some(DeskChargePreset::Daily80),
            },
            &cache,
        )
        .unwrap();
    assert!(updated_80.enable_sc);
    assert_eq!(updated_80.sc_tuisoc, 80);
    assert_eq!(updated_80.desk_preset, Some(DeskChargePreset::Daily80));
    assert_eq!(updated_80.charging_state, ChargingState::Capped);
    assert_eq!(updated_80.charging_watts, 0.0);
    assert_eq!(updated_80.thermal_cap_active, Some(true));
    let hw_after_80 = read_smart_charge_uncached(root);
    assert!(hw_after_80.enable_sc && hw_after_80.sc_tuisoc == 50);

    let updated_off = ctrl
        .update_charging(
            root,
            PowerChargingUpdateRequest {
                enable_sc: Some(false),
                sc_tuisoc: Some(100),
                sc_ibat_limit: None,
                desk_preset: Some(DeskChargePreset::Off),
            },
            &cache,
        )
        .unwrap();
    assert!(!updated_off.enable_sc);
    assert_eq!(updated_off.desk_preset, Some(DeskChargePreset::Off));
    assert_eq!(updated_off.charging_state, ChargingState::Capped);
    assert_eq!(updated_off.charging_watts, 0.0);
    assert_eq!(updated_off.thermal_cap_active, Some(true));
    let hw_after_off = read_smart_charge_uncached(root);
    assert!(hw_after_off.enable_sc && hw_after_off.sc_tuisoc == 50);

    ctrl.start_top_up(root, Some(600), 300, &cache).unwrap();
    let read_top_up = ctrl
        .read_charging(root, &cache, SMART_CHARGE_CACHE_TTL)
        .unwrap();
    assert!(!read_top_up.enable_sc);
    assert_eq!(read_top_up.sc_tuisoc, SC_TUISOC_MAX);
    assert_eq!(read_top_up.thermal_cap_active, Some(true));
    let hw_top_up = read_smart_charge_uncached(root);
    assert!(hw_top_up.enable_sc && hw_top_up.sc_tuisoc == 50);
    ctrl.cancel_top_up(root, 350, &cache).unwrap();

    ctrl.set_thermal_pause(root, false, &cache).unwrap();
    let restored = read_smart_charge_uncached(root);
    assert!(!restored.enable_sc && restored.sc_tuisoc == 100);
    let read_cool = ctrl
        .read_charging(root, &cache, SMART_CHARGE_CACHE_TTL)
        .unwrap();
    assert_eq!(read_cool.thermal_cap_active, Some(false));
}

#[test]
fn derive_charging_state_respects_discharging_and_below_cap_charging() {
    assert_eq!(
        derive_charging_state("Discharging", true, 75, 50),
        ChargingState::Discharging
    );
    assert_eq!(
        derive_charging_state("Charging", true, 35, 50),
        ChargingState::Charging
    );
    assert_eq!(
        derive_charging_state("Charging", true, 75, 50),
        ChargingState::Capped
    );
    assert_eq!(
        derive_charging_state("Not charging", true, 75, 50),
        ChargingState::Capped
    );
    assert_eq!(
        derive_charging_state("Not charging", false, 75, 50),
        ChargingState::Discharging
    );
    assert_eq!(
        derive_charging_state("Full", false, 100, 100),
        ChargingState::Full
    );
}

#[test]
fn sc_tuisoc_validation_accepts_50_to_100_step_5_and_rejects_out_of_range() {
    for valid in [50, 55, 60, 80, 100] {
        assert!(validate_sc_tuisoc(valid).is_ok(), "expected {valid} valid");
    }
    for invalid in [0, 45, 49, 51, 77, 105] {
        assert!(
            validate_sc_tuisoc(invalid).is_err(),
            "expected {invalid} invalid"
        );
    }
    assert!(read_charging(Path::new("/nonexistent/sysfs")).is_ok());
}
