use super::*;
use crate::shim_exec::FakeCommandRunner;

fn test_mgr() -> (tempfile::TempDir, Arc<FakeCommandRunner>, DebloatManager) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCommandRunner::new());
    fake.set_fallback_ok("");
    let runner = BinRunner::new(dir.path().join("bin")).with_runner(fake.clone());
    let cfg = Arc::new(RwLock::new(AgentConfig::default()));
    let mgr = DebloatManager::new(runner, cfg, dir.path().to_path_buf(), LogRing::new());
    (dir, fake, mgr)
}

fn target_req(id: &str, disabled: bool) -> DebloatUpdateRequest {
    DebloatUpdateRequest {
        target_id: Some(id.into()),
        disabled: Some(disabled),
        ..Default::default()
    }
}

#[tokio::test]
async fn tier3_zygote_secondary_uses_strictly_ctl_stop_start_and_vibrator_alias_works() {
    let (_dir, fake, mgr) = test_mgr();

    assert!(requires_ctl_stop_only("zygote_secondary"));
    assert!(!is_protected_daemon("zygote_secondary"));
    assert!(!is_protected_daemon("vendor.vibrator-default"));
    assert!(is_protected_daemon("zygote") && is_protected_daemon("zygote64"));

    let status = mgr
        .update(target_req("zygote_secondary", true))
        .await
        .unwrap();
    let z = status
        .targets
        .iter()
        .find(|t| t.id == "zygote_secondary")
        .unwrap();
    assert_eq!(z.tier, 3);
    assert!(z.disabled && (z.pss_mb - 46.7).abs() < 0.01);

    let status2 = mgr
        .update(target_req("zygote_secondary", false))
        .await
        .unwrap();
    assert!(
        !status2
            .targets
            .iter()
            .find(|t| t.id == "zygote_secondary")
            .unwrap()
            .disabled
    );

    let status3 = mgr
        .update(target_req(
            "android.hardware.vibrator-service.mediatek",
            true,
        ))
        .await
        .unwrap();
    let v = status3
        .targets
        .iter()
        .find(|t| t.id == "vendor.vibrator-default")
        .unwrap();
    assert_eq!(v.tier, 2);
    assert!(v.disabled && (v.pss_mb - 4.8).abs() < 0.01);

    // Verify exact commands dispatched: strictly `setprop ctl.stop`/`ctl.start`, NEVER `kill`.
    let calls = fake.calls();
    let z_calls: Vec<_> = calls
        .iter()
        .filter(|c| c.args.iter().any(|a| a.contains("zygote_secondary")))
        .collect();
    assert_eq!(z_calls.len(), 2);
    assert_eq!(z_calls[0].exe.file_name().unwrap(), "setprop");
    assert_eq!(z_calls[0].args, vec!["ctl.stop", "zygote_secondary"]);
    assert_eq!(z_calls[1].exe.file_name().unwrap(), "setprop");
    assert_eq!(z_calls[1].args, vec!["ctl.start", "zygote_secondary"]);
    assert!(
        !calls.iter().any(|c| {
            matches!(
                c.exe.file_name().unwrap().to_string_lossy().as_ref(),
                "kill" | "pkill" | "killall"
            )
        }),
        "debloat must NEVER invoke kill/pkill/killall on zygote_secondary"
    );

    let v_calls: Vec<_> = calls
        .iter()
        .filter(|c| c.args.iter().any(|a| a.contains("vibrator")))
        .collect();
    assert_eq!(v_calls.len(), 1);
    assert_eq!(v_calls[0].args, vec!["ctl.stop", "vendor.vibrator-default"]);
}

#[tokio::test]
async fn presets_recompute_dynamic_pss_enable_tier2_and_keep_tier3_opt_in() {
    let (dir, _fake, mgr) = test_mgr();

    let (t1_est, t2_est, t3_est) = (
        tier_estimated_pss_mb(1),
        tier_estimated_pss_mb(2),
        tier_estimated_pss_mb(3),
    );
    assert!((t1_est - 185.9).abs() < 0.01, "tier1={t1_est}");
    assert!((t2_est - 123.52).abs() < 0.01, "tier2={t2_est}");
    assert!((t3_est - 212.7).abs() < 0.01, "tier3={t3_est}");

    let status = mgr
        .update(DebloatUpdateRequest {
            tier1_enabled: Some(true),
            tier2_enabled: Some(true),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(status.presets[0].estimated_pss_mb, t1_est);
    assert_eq!(status.presets[1].estimated_pss_mb, t2_est);
    assert!((status.reclaimed_pss_mb - (t1_est + t2_est)).abs() < 0.01);

    let vib = status
        .targets
        .iter()
        .find(|t| t.id == "vendor.vibrator-default")
        .unwrap();
    assert_eq!(vib.tier, 2);
    assert!(vib.disabled);
    for id in [
        "zygote_secondary",
        "com.android.providers.media.module",
        "com.android.systemui",
        "com.mediatek.ims",
        "com.android.se",
        "mtk_secure_element_hal_service",
    ] {
        let t = status.targets.iter().find(|t| t.id == id).unwrap();
        assert_eq!(t.tier, 3);
        assert!(
            !t.disabled && t.warning.is_some(),
            "Tier 3 {id} must stay opt-in"
        );
    }

    for id in [
        "zygote_secondary",
        "com.android.systemui",
        "com.mediatek.ims",
        "com.android.se",
        "mtk_secure_element_hal_service",
    ] {
        let on = mgr.update(target_req(id, true)).await.unwrap();
        assert!(on.targets.iter().find(|t| t.id == id).unwrap().disabled);
    }
    let pkgs = std::fs::read_to_string(dir.path().join("state/disabled_packages.list")).unwrap();
    let svcs = std::fs::read_to_string(dir.path().join("state/stopped_services.list")).unwrap();
    for pkg in ["com.android.systemui", "com.mediatek.ims", "com.android.se"] {
        assert!(
            pkgs.lines().any(|l| l == pkg),
            "{pkg} missing from disabled_packages.list"
        );
    }
    for svc in [
        "zygote_secondary",
        "vendor.vibrator-default",
        "mtk_secure_element_hal_service",
    ] {
        assert!(
            svcs.lines().any(|l| l == svc),
            "{svc} missing from stopped_services.list"
        );
    }
    for id in ["com.android.systemui", "mtk_secure_element_hal_service"] {
        let off = mgr.update(target_req(id, false)).await.unwrap();
        assert!(!off.targets.iter().find(|t| t.id == id).unwrap().disabled);
    }
}

#[tokio::test]
async fn protected_targets_are_rejected_and_never_in_catalog() {
    for def in DEBLOAT_CATALOG {
        assert!(
            !is_protected_package(def.id) && !is_protected_daemon(def.id),
            "protected in catalog: {}",
            def.id
        );
    }
    let (_dir, fake, mgr) = test_mgr();
    for protected in [
        "surfaceflinger",
        "vendor.hwcomposer-2-1",
        "vendor.gralloc-4-0",
        "gnss_service",
        "lbs_hidl_service",
        "com.jintaiyi.update",
        "audioserver",
        "vendor.audio-hal",
        "zygote",
        "zygote64",
        "com.android.phone",
        "com.android.wifi",
    ] {
        assert!(
            mgr.update(target_req(protected, true)).await.is_err(),
            "expected rejection for {protected}"
        );
    }
    assert!(
        fake.calls().is_empty(),
        "protected rejection must dispatch zero commands"
    );
}

#[tokio::test]
async fn firewall_8882_reconciled_on_partial_tier2_failure_and_wal_crash_reboot() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeCommandRunner::new());
    fake.set_fallback_ok("");
    let runner = BinRunner::new(dir.path().join("bin")).with_runner(fake.clone());
    let cfg = Arc::new(RwLock::new(AgentConfig::default()));
    let mgr = DebloatManager::new(
        runner.clone(),
        Arc::clone(&cfg),
        dir.path().to_path_buf(),
        LogRing::new(),
    );

    // First disable Tier 2 cleanly.
    mgr.update(DebloatUpdateRequest {
        tier2_enabled: Some(true),
        ..Default::default()
    })
    .await
    .unwrap();

    // Simulate partial re-enable failure: pm enable cn.kte.mifi succeeds, but the first
    // Tier-2 init_service ctl.start fails. :8882 DROP rules MUST still be applied!
    fake.push_exit("setprop", 1, "", "init fail");
    // Both ap0 and rndis0 iptables -C checks return 1 (missing) so -A rules get appended.
    fake.push_exit("iptables", 1, "", "");
    fake.push_ok("iptables", "");
    fake.push_exit("iptables", 1, "", "");
    fake.push_ok("iptables", "");
    let res = mgr
        .update(DebloatUpdateRequest {
            tier2_enabled: Some(false),
            ..Default::default()
        })
        .await;
    assert!(res.is_err());
    let calls = fake.calls();
    assert!(
        calls.iter().any(|c| {
            c.exe.file_name().is_some_and(|n| n == "iptables")
                && c.args.iter().any(|a| a == "-A")
                && c.args.iter().any(|a| a == "8882")
                && c.args.iter().any(|a| a == "ap0")
        }),
        "expected iptables -A DROP :8882 on ap0 after partial Tier-2 re-enable failure"
    );

    // Crash-after-WAL reboot: stale disabled_packages.list contains cn.kte.mifi and
    // stopped_services.list contains boa, while device `pm list packages -d` is empty.
    let dir2 = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir2.path().join("state")).unwrap();
    std::fs::write(
        dir2.path().join("state/disabled_packages.list"),
        "cn.kte.mifi\n",
    )
    .unwrap();
    std::fs::write(dir2.path().join("state/stopped_services.list"), "boa\n").unwrap();
    let fake2 = Arc::new(FakeCommandRunner::new());
    fake2.set_fallback_ok("");
    fake2.push_exit("iptables", 1, "", "");
    fake2.push_ok("iptables", "");
    fake2.push_exit("iptables", 1, "", "");
    fake2.push_ok("iptables", "");
    let runner2 = BinRunner::new(dir2.path().join("bin")).with_runner(fake2.clone());
    let cfg2 = AgentConfig {
        debloat_tier1_enabled: false,
        debloat_tier2_enabled: false,
        ..AgentConfig::default()
    };
    let mgr2 = DebloatManager::new(
        runner2,
        Arc::new(RwLock::new(cfg2)),
        dir2.path().to_path_buf(),
        LogRing::new(),
    );
    mgr2.reconcile_startup().await;
    let st2 = mgr2.get_status().await.unwrap();
    assert!(
        !st2.targets
            .iter()
            .find(|t| t.id == "cn.kte.mifi")
            .unwrap()
            .disabled
    );
    assert!(!st2.targets.iter().find(|t| t.id == "boa").unwrap().disabled);
    assert!(fake2.calls().iter().any(|c| {
        c.exe.file_name().is_some_and(|n| n == "iptables")
            && c.args.iter().any(|a| a == "-A")
            && c.args.iter().any(|a| a == "8882")
    }));
}

#[tokio::test]
async fn reconcile_startup_never_truncates_stopped_services_wal_mid_loop() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let state_dir = dir.path().join("state");
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir_all(&state_dir).unwrap();
    std::fs::create_dir_all(&bin_dir).unwrap();
    std::fs::write(
        state_dir.join("stopped_services.list"),
        "boa\ncamdd\nmdlogger\n",
    )
    .unwrap();

    // Snapshot stopped_services.list on the very first `setprop ctl.stop` call.
    let snap = dir.path().join("first_wal_snapshot.txt");
    let setprop_sh = format!(
        "#!/bin/sh\nif [ \"$1\" = \"ctl.stop\" ] && [ ! -f \"{}\" ]; then\n  cp \"{}\" \"{}\"\nfi\nexit 0\n",
        snap.display(),
        state_dir.join("stopped_services.list").display(),
        snap.display()
    );
    for (name, body) in [
        ("setprop", setprop_sh.as_str()),
        ("pm", "#!/bin/sh\nexit 0\n"),
        ("iptables", "#!/bin/sh\nexit 0\n"),
        ("ip6tables", "#!/bin/sh\nexit 0\n"),
    ] {
        let p = bin_dir.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let cfg = AgentConfig {
        debloat_tier1_enabled: true,
        debloat_tier2_enabled: true,
        ..AgentConfig::default()
    };
    let mgr = DebloatManager::new(
        BinRunner::new(bin_dir),
        Arc::new(RwLock::new(cfg)),
        dir.path().to_path_buf(),
        LogRing::new(),
    );
    mgr.reconcile_startup().await;

    let first_wal = std::fs::read_to_string(&snap).expect("expected first ctl.stop WAL snapshot");
    for svc in ["boa", "camdd", "mdlogger"] {
        assert!(
            first_wal.lines().any(|l| l.trim() == svc),
            "WAL truncated mid-reconcile: missing {svc} in:\n{first_wal}"
        );
    }
}
