use super::*;
use crate::test_support::write_sh_stubs;
use crate::types::{
    DebloatUpdateRequest, LcdSettingsUpdateRequest, SchedulerUpdateRequest, SendSmsRequest,
    SmsForwardingUpdateRequest, SseEvent,
};
use clap::Parser;
use tempfile::TempDir;

fn test_services(
    dir: &TempDir,
    cfg: AgentConfig,
    pm_script: &str,
) -> (ServicesManager, Arc<EventHub>) {
    let bin_dir = dir.path().join("bin");
    #[cfg(unix)]
    write_sh_stubs(
        &bin_dir,
        &[
            ("pm", pm_script),
            ("setprop", "#!/bin/sh\nexit 0\n"),
            ("settings", "#!/bin/sh\nexit 0\n"),
            ("input", "#!/bin/sh\nexit 0\n"),
            ("iptables", "#!/bin/sh\nexit 0\n"),
            ("am", "#!/bin/sh\nexit 0\n"),
        ],
    );
    let args = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        dir.path().to_str().unwrap(),
        "--bin-dir",
        bin_dir.to_str().unwrap(),
    ]);
    let events = Arc::new(EventHub::new());
    let sysfs = Arc::new(crate::sysfs::SysfsAdapter::new(&args.sysfs_root));
    let mgr = ServicesManager::new(
        &args,
        Arc::new(RwLock::new(cfg)),
        BinRunner::new(&bin_dir),
        Arc::clone(&events),
        sysfs,
        LogRing::new(),
    );
    (mgr, events)
}

#[tokio::test]
async fn sms_ingest_send_idempotency_delivery_and_delete() {
    let dir = TempDir::new().unwrap();
    let (svc, events) = test_services(&dir, AgentConfig::default(), "#!/bin/sh\nexit 0\n");
    let (mut sub, _) = events.subscribe(None);

    svc.sms
        .ingest_boot_stub_sms(serde_json::json!({
            "address": "+15550199999",
            "body": "Login code: 739104",
            "slot": 1,
            "is_flash": true
        }))
        .await
        .unwrap();
    match sub.rx.try_recv().unwrap().event {
        SseEvent::SmsReceived(d) => assert_eq!(d.otp_code.as_deref(), Some("739104")),
        other => panic!("unexpected event: {other:?}"),
    }

    let req = || SendSmsRequest {
        recipient: "+15550199999".into(),
        body: "ACK".into(),
        slot: Some(1),
    };
    let m1 = svc.sms.send_sms(req(), "idem-sms-key-0001").await.unwrap();
    let m2 = svc.sms.send_sms(req(), "idem-sms-key-0001").await.unwrap();
    assert_eq!(m1.id, m2.id);

    svc.sms
        .ingest_boot_stub_delivery(
            serde_json::json!({ "message_id": m1.id, "status": "DELIVERED" }),
        )
        .await
        .unwrap();
    let threads = svc.sms.list().await.unwrap();
    let tid = threads
        .threads
        .iter()
        .find(|t| t.address == "+15550199999")
        .unwrap()
        .thread_id
        .clone();
    assert_eq!(
        svc.sms
            .delete_sms(Some(&tid), None)
            .await
            .unwrap()
            .deleted_count,
        2
    );
}

#[tokio::test]
async fn sms_mark_read_persists_across_reload_and_validates_request() {
    let dir = TempDir::new().unwrap();
    let (svc, _events) = test_services(&dir, AgentConfig::default(), "#!/bin/sh\nexit 0\n");

    svc.sms
        .ingest_boot_stub_sms(serde_json::json!({
            "address": "+15550177777",
            "body": "Unread check",
            "slot": 1
        }))
        .await
        .unwrap();
    let initial = svc.sms.list().await.unwrap();
    assert_eq!(initial.total_unread, 1);
    let tid = initial.threads[0].thread_id.clone();

    let after = svc.sms.mark_read(Some(&tid), None).await.unwrap();
    assert_eq!(after.total_unread, 0);
    assert_eq!(after.threads[0].unread_count, 0);
    assert!(!after.threads[0].messages[0].unread);

    let again = svc.sms.mark_read(Some(&tid), None).await.unwrap();
    assert_eq!(again.total_unread, 0);

    let (reloaded, _) = test_services(&dir, AgentConfig::default(), "#!/bin/sh\nexit 0\n");
    let listed = reloaded.sms.list().await.unwrap();
    assert_eq!(listed.total_unread, 0);
    assert_eq!(listed.threads[0].unread_count, 0);

    assert!(matches!(
        svc.sms.mark_read(None, None).await,
        Err(crate::error::AppError::BadRequest(_))
    ));
}

#[tokio::test]
async fn forwarding_compat_debloat_scheduler_and_lcd_settings() {
    let dir = TempDir::new().unwrap();
    let (svc, events) = test_services(&dir, AgentConfig::default(), "#!/bin/sh\nexit 0\n");
    let (mut sub, _) = events.subscribe(None);

    // Unknown legacy smtp/apns fields are ignored cleanly for backwards compatibility.
    let legacy_req: SmsForwardingUpdateRequest = serde_json::from_value(serde_json::json!({
        "enabled": true,
        "extract_otp": true,
        "bark_enabled": true,
        "bark_url": "https://bark.example.test/push",
        "bark_key": "supersecret32bytebarkkeyvalue123",
        "smtp_enabled": true,
        "apns_enabled": true
    }))
    .unwrap();
    let fwd = svc.forwarder.update_config(legacy_req).await.unwrap();
    assert!(fwd.sinks.bark.e2e_configured);
    assert!(!fwd.sinks.smtp.enabled && !fwd.sinks.apns.enabled);
    assert!(!serde_json::to_string(&fwd)
        .unwrap()
        .contains("supersecret32bytebarkkeyvalue123"));

    assert!(svc
        .debloat
        .update(DebloatUpdateRequest {
            target_id: Some("com.openlinklan.bootstub".into()),
            disabled: Some(true),
            ..Default::default()
        })
        .await
        .is_err());

    let deb = svc
        .debloat
        .update(DebloatUpdateRequest {
            tier1_enabled: Some(true),
            tier2_enabled: Some(true),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(deb.tier1_enabled && deb.tier2_enabled);
    let disabled = svc.debloat.disabled_packages().await;
    assert!(disabled.contains(&"cn.kte.mifi".to_string()));
    assert!(!disabled.contains(&"com.android.providers.media.module".to_string()));

    let sched = svc
        .scheduler
        .update_config(SchedulerUpdateRequest {
            nightly_reboot_enabled: true,
            nightly_reboot_time: "04:00".into(),
            timezone: Some("UTC".into()),
            rules: None,
        })
        .await
        .unwrap();
    assert!(sched.next_run_at.is_some());

    let lcd = svc
        .lcd
        .update_settings(LcdSettingsUpdateRequest {
            otp_overlay_enabled: Some(false),
            stealth: Some(true),
            brightness: Some(40),
            screen_timeout_s: Some(30),
        })
        .await
        .unwrap();
    assert!(lcd.stealth && !lcd.otp_overlay_enabled);
    assert!(matches!(
        sub.rx.try_recv().unwrap().event,
        SseEvent::LcdSettings(_)
    ));
}

#[test]
fn catalog_excludes_media_provider_from_tier1_and_audioserver_from_tier2() {
    let tier1: Vec<&debloat::TargetDef> = debloat::DEBLOAT_CATALOG
        .iter()
        .filter(|d| d.tier == 1)
        .collect();
    let tier2: Vec<&debloat::TargetDef> = debloat::DEBLOAT_CATALOG
        .iter()
        .filter(|d| d.tier == 2)
        .collect();
    assert!(!tier1.iter().any(|d| matches!(
        d.id,
        "com.android.providers.media.module"
            | "com.jintaiyi.update"
            | "gnss_service"
            | "lbs_hidl_service"
            | "media"
            | "media.swcodec"
            | "mediaextractor"
            | "mediacodec"
            | "mediametrics"
            | "drm"
    )));
    assert!(!tier2
        .iter()
        .any(|d| d.id == "audioserver" || d.id == "vendor.audio-hal"));
    for pkg in ["com.openlinklan.bootstub", "com.jintaiyi.update"] {
        assert!(debloat::is_protected_package(pkg));
    }
    for svc in [
        "audioserver",
        "gnss_service",
        "kted",
        "kteexeccmd",
        "kteexeccmd1",
        "nvram_daemon",
        "lbs_hidl_service",
        "media",
        "media.swcodec",
        "mediaextractor",
        "mediacodec",
        "mediametrics",
        "drm",
    ] {
        assert!(debloat::is_protected_daemon(svc));
    }
    let t1_sum: f64 = tier1.iter().map(|d| d.pss_mb).sum();
    let t2_sum: f64 = tier2.iter().map(|d| d.pss_mb).sum();
    assert!((t1_sum - 186.1).abs() < 0.25, "tier1 sum was {t1_sum}");
    let status = debloat::build_status_for_test(&AgentConfig::default());
    assert_eq!(
        status.presets[0].estimated_pss_mb,
        (t1_sum * 100.0).round() / 100.0
    );
    assert_eq!(
        status.presets[1].estimated_pss_mb,
        (t2_sum * 100.0).round() / 100.0
    );
}

#[cfg(unix)]
#[tokio::test]
async fn reconcile_startup_restores_protected_skips_already_disabled_and_persists_partial_error() {
    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("data");
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir_all(data_dir.join("state")).unwrap();
    std::fs::write(
        data_dir.join("state/stopped_services.list"),
        "gnss_service\nlbs_hidl_service\nmedia\ndrm\n",
    )
    .unwrap();
    let pm_log = dir.path().join("pm.log");
    let setprop_log = dir.path().join("setprop.log");
    let pm_script = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nif [ \"$1\" = \"list\" ] && [ \"$2\" = \"packages\" ] && [ \"$3\" = \"-d\" ]; then\n  echo \"package:com.jintaiyi.update\"\n  echo \"package:cn.kte.mifi\"\nfi\n",
        pm_log.display()
    );
    let setprop_script = format!("#!/bin/sh\necho \"$@\" >> \"{}\"\n", setprop_log.display());
    write_sh_stubs(
        &bin_dir,
        &[
            ("pm", &pm_script),
            ("setprop", &setprop_script),
            ("iptables", "#!/bin/sh\nexit 0\n"),
        ],
    );
    let args = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        data_dir.to_str().unwrap(),
        "--bin-dir",
        bin_dir.to_str().unwrap(),
    ]);
    let svc = ServicesManager::new(
        &args,
        Arc::new(RwLock::new(AgentConfig {
            debloat_stopped_services: vec!["media".into(), "drm".into()],
            ..Default::default()
        })),
        BinRunner::new(&bin_dir),
        Arc::new(EventHub::new()),
        Arc::new(crate::sysfs::SysfsAdapter::new(&args.sysfs_root)),
        LogRing::new(),
    );
    svc.debloat.reconcile_startup().await;

    let pm_calls = std::fs::read_to_string(&pm_log).unwrap();
    assert!(pm_calls.contains("enable --user 0 com.jintaiyi.update"));
    assert!(!pm_calls.contains("disable-user --user 0 com.jintaiyi.update"));
    assert!(!pm_calls.contains("disable-user --user 0 cn.kte.mifi"));
    assert!(pm_calls.contains("disable-user --user 0 com.android.launcher3"));
    let sp_calls = std::fs::read_to_string(&setprop_log).unwrap();
    assert!(
        sp_calls.contains("ctl.start gnss_service")
            && sp_calls.contains("ctl.start lbs_hidl_service")
            && sp_calls.contains("ctl.start media")
            && sp_calls.contains("ctl.start drm")
    );
    assert!(
        sp_calls.contains("ctl.stop boa")
            && !sp_calls.contains("ctl.stop gnss_service")
            && !sp_calls.contains("ctl.stop media")
            && !sp_calls.contains("ctl.stop drm")
    );
    let persisted_svcs =
        std::fs::read_to_string(data_dir.join("state/stopped_services.list")).unwrap();
    assert!(!persisted_svcs.lines().any(|l| l == "media" || l == "drm"));
    let persisted_cfg = std::fs::read_to_string(data_dir.join("config.toml")).unwrap();
    assert!(!persisted_cfg.contains("\"media\"") && !persisted_cfg.contains("\"drm\""));

    // Opt-out leaves reclaimed=0.0.
    let opt_dir = TempDir::new().unwrap();
    let (opt_svc, _) = test_services(
        &opt_dir,
        AgentConfig {
            debloat_tier1_enabled: false,
            debloat_tier2_enabled: false,
            ..Default::default()
        },
        "#!/bin/sh\nexit 0\n",
    );
    opt_svc.debloat.reconcile_startup().await;
    assert_eq!(
        opt_svc.debloat.get_status().await.unwrap().reclaimed_pss_mb,
        0.0
    );

    // Partial failure persists earlier disabled target.
    let fail_dir = TempDir::new().unwrap();
    let (fail_svc, _) = test_services(
        &fail_dir,
        AgentConfig::default(),
        "#!/bin/sh\nif [ \"$4\" = \"com.linksfield.android.euicc\" ]; then exit 1; fi\nexit 0\n",
    );
    assert!(fail_svc
        .debloat
        .update(DebloatUpdateRequest {
            tier2_enabled: Some(true),
            ..Default::default()
        })
        .await
        .is_err());
    assert!(
        std::fs::read_to_string(fail_dir.path().join("state/disabled_packages.list"))
            .unwrap()
            .contains("cn.kte.mifi")
    );
    assert!(
        !std::fs::read_to_string(fail_dir.path().join("state/disabled_packages.list"))
            .unwrap()
            .contains("com.linksfield.android.euicc")
    );

    // Write-ahead persists target before pm disable-user finishes (survives mid-command kill).
    let wa_dir = TempDir::new().unwrap();
    let wa_seen = wa_dir.path().join("seen.list");
    let wa_pm = format!(
        "#!/bin/sh\nif [ \"$1\" = \"disable-user\" ] && [ \"$4\" = \"cn.kte.mifi\" ]; then\n  cp \"{}\" \"{}\"\nfi\nexit 0\n",
        wa_dir.path().join("state/disabled_packages.list").display(),
        wa_seen.display()
    );
    let (wa_svc, _) = test_services(&wa_dir, AgentConfig::default(), &wa_pm);
    wa_svc
        .debloat
        .update(DebloatUpdateRequest {
            target_id: Some("cn.kte.mifi".into()),
            disabled: Some(true),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(std::fs::read_to_string(&wa_seen)
        .unwrap()
        .lines()
        .any(|l| l == "cn.kte.mifi"));
}

#[cfg(unix)]
#[tokio::test]
async fn lcd_settings_applies_android_system_settings_stealth_keyevents_and_reconciles_startup() {
    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("data");
    let bin_dir = dir.path().join("bin");
    let settings_log = dir.path().join("settings.log");
    let input_log = dir.path().join("input.log");
    let fail_flag = dir.path().join("fail_settings");
    let settings_script = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nif [ \"$1\" = \"get\" ] && [ \"$2\" = \"system\" ]; then\n  case \"$3\" in\n    screen_brightness) echo 102 ;;\n    screen_brightness_mode) echo 0 ;;\n    screen_off_timeout) echo 60000 ;;\n    *) echo null ;;\n  esac\n  exit 0\nfi\nif [ -f \"{}\" ]; then echo boom >&2; exit 1; fi\nexit 0\n",
        settings_log.display(),
        fail_flag.display()
    );
    let input_script = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
        input_log.display()
    );
    write_sh_stubs(
        &bin_dir,
        &[
            ("settings", &settings_script),
            ("input", &input_script),
            ("pm", "#!/bin/sh\nexit 0\n"),
        ],
    );
    let args = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        data_dir.to_str().unwrap(),
        "--bin-dir",
        bin_dir.to_str().unwrap(),
    ]);
    let svc = ServicesManager::new(
        &args,
        Arc::new(RwLock::new(AgentConfig::default())),
        BinRunner::new(&bin_dir),
        Arc::new(EventHub::new()),
        Arc::new(crate::sysfs::SysfsAdapter::new(&args.sysfs_root)),
        LogRing::new(),
    );

    // No state/lcd_settings.json yet -> startup reconcile leaves Android untouched.
    svc.lcd.reconcile_startup().await;
    assert!(!settings_log.exists());

    let updated = svc
        .lcd
        .update_settings(LcdSettingsUpdateRequest {
            otp_overlay_enabled: Some(true),
            stealth: Some(false),
            brightness: Some(180),
            screen_timeout_s: Some(25),
        })
        .await
        .unwrap();
    assert_eq!(updated.brightness, 180);
    assert_eq!(updated.screen_timeout_s, 25);

    let base = std::fs::read_to_string(data_dir.join("state/lcd_settings_base")).unwrap();
    assert!(base.contains("screen_brightness=102\n"));
    assert!(base.contains("screen_brightness_mode=0\n"));
    assert!(base.contains("screen_off_timeout=60000\n"));

    let s_calls = std::fs::read_to_string(&settings_log).unwrap();
    assert!(s_calls.contains("put system screen_brightness_mode 0"));
    assert!(s_calls.contains("put system screen_brightness 180"));
    assert!(s_calls.contains("put system screen_off_timeout 25000"));
    assert!(!input_log.exists());

    svc.lcd
        .update_settings(LcdSettingsUpdateRequest {
            otp_overlay_enabled: None,
            stealth: Some(true),
            brightness: None,
            screen_timeout_s: None,
        })
        .await
        .unwrap();
    let i_calls = std::fs::read_to_string(&input_log).unwrap();
    assert_eq!(i_calls.trim(), "keyevent 223");

    // Unrelated update while stealth is already true must not re-send KEYCODE_SLEEP.
    svc.lcd
        .update_settings(LcdSettingsUpdateRequest {
            otp_overlay_enabled: Some(false),
            stealth: Some(true),
            brightness: None,
            screen_timeout_s: None,
        })
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&input_log).unwrap().trim(),
        "keyevent 223"
    );

    svc.lcd
        .update_settings(LcdSettingsUpdateRequest {
            otp_overlay_enabled: None,
            stealth: Some(false),
            brightness: None,
            screen_timeout_s: None,
        })
        .await
        .unwrap();
    let i_calls2 = std::fs::read_to_string(&input_log).unwrap();
    assert_eq!(
        i_calls2.lines().collect::<Vec<_>>(),
        vec!["keyevent 223", "keyevent 224"]
    );

    // Failing settings command does not mutate in-memory state or persisted JSON.
    std::fs::write(&fail_flag, "1").unwrap();
    assert!(svc
        .lcd
        .update_settings(LcdSettingsUpdateRequest {
            otp_overlay_enabled: Some(false),
            stealth: Some(true),
            brightness: Some(50),
            screen_timeout_s: Some(15),
        })
        .await
        .is_err());
    let cur = svc.lcd.get_settings().await.unwrap();
    assert_eq!(cur.brightness, 180);
    assert_eq!(cur.screen_timeout_s, 25);
    assert!(!cur.stealth);
    let persisted: crate::types::LcdSettings = serde_json::from_str(
        &std::fs::read_to_string(data_dir.join("state/lcd_settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(persisted.brightness, 180);

    // Failing settings get must not poison state/lcd_settings_base with null.
    let fail_base_dir = TempDir::new().unwrap();
    let fail_base_bin = fail_base_dir.path().join("bin");
    write_sh_stubs(
        &fail_base_bin,
        &[
            ("settings", "#!/bin/sh\necho err >&2\nexit 1\n"),
            ("input", "#!/bin/sh\nexit 0\n"),
            ("pm", "#!/bin/sh\nexit 0\n"),
        ],
    );
    let fail_base_args = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        fail_base_dir.path().to_str().unwrap(),
        "--bin-dir",
        fail_base_bin.to_str().unwrap(),
    ]);
    let fail_base_svc = ServicesManager::new(
        &fail_base_args,
        Arc::new(RwLock::new(AgentConfig::default())),
        BinRunner::new(&fail_base_bin),
        Arc::new(EventHub::new()),
        Arc::new(crate::sysfs::SysfsAdapter::new(&fail_base_args.sysfs_root)),
        LogRing::new(),
    );
    assert!(fail_base_svc
        .lcd
        .update_settings(LcdSettingsUpdateRequest {
            otp_overlay_enabled: Some(true),
            stealth: Some(false),
            brightness: Some(120),
            screen_timeout_s: Some(30),
        })
        .await
        .is_err());
    assert!(!fail_base_dir
        .path()
        .join("state/lcd_settings_base")
        .exists());

    // Fresh manager reconciles persisted settings on startup without sending wake/sleep keyevent.
    std::fs::remove_file(&fail_flag).unwrap();
    std::fs::write(&settings_log, "").unwrap();
    std::fs::write(&input_log, "").unwrap();
    let reloaded = ServicesManager::new(
        &args,
        Arc::new(RwLock::new(AgentConfig::default())),
        BinRunner::new(&bin_dir),
        Arc::new(EventHub::new()),
        Arc::new(crate::sysfs::SysfsAdapter::new(&args.sysfs_root)),
        LogRing::new(),
    );
    reloaded.lcd.reconcile_startup().await;
    let r_calls = std::fs::read_to_string(&settings_log).unwrap();
    assert!(r_calls.contains("put system screen_brightness 180"));
    assert!(r_calls.contains("put system screen_off_timeout 25000"));
    assert!(std::fs::read_to_string(&input_log).unwrap().is_empty());
}

#[tokio::test]
async fn lcd_fallback_uses_config_sms_sub_id_follows_slot_and_alert_uses_device_name() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir_all(dir.path().join("state")).unwrap();
    std::fs::write(dir.path().join("state/lcd_settings.json"), "{invalid json").unwrap();
    let custom_cfg = AgentConfig {
        device_name: "FieldUnit-02".into(),
        lcd_otp_overlay: false,
        lcd_stealth: true,
        lcd_brightness: 77,
        lcd_screen_timeout_s: 45,
        ..Default::default()
    };
    let (svc, _) = test_services(&dir, custom_cfg, "#!/bin/sh\nexit 0\n");

    let lcd = svc.lcd.get_settings().await.unwrap();
    assert!(!lcd.otp_overlay_enabled);
    assert!(lcd.stealth);
    assert_eq!(lcd.brightness, 77);
    assert_eq!(lcd.screen_timeout_s, 45);

    svc.sms
        .ingest_boot_stub_sms(serde_json::json!({
            "address": "+15550100001",
            "body": "Slot zero message",
            "slot": 0
        }))
        .await
        .unwrap();
    let threads = svc.sms.list().await.unwrap();
    assert_eq!(threads.threads[0].messages[0].slot, 0);
    assert_eq!(threads.threads[0].messages[0].subscription_id, -1);

    svc.sms.set_sub_lookup(Arc::new(|| (Some(0), 12)));
    svc.sms
        .ingest_boot_stub_sms(serde_json::json!({
            "address": "+15550100002",
            "body": "Live sub message"
        }))
        .await
        .unwrap();
    let threads = svc.sms.list().await.unwrap();
    let live_msg = threads
        .threads
        .iter()
        .find(|t| t.address == "+15550100002")
        .unwrap()
        .messages[0]
        .clone();
    assert_eq!(live_msg.slot, 0);
    assert_eq!(live_msg.subscription_id, 12);

    let fwd_cfg: SmsForwardingUpdateRequest = serde_json::from_value(serde_json::json!({
        "enabled": true,
        "extract_otp": true,
        "web_push_enabled": true
    }))
    .unwrap();
    svc.forwarder.update_config(fwd_cfg).await.unwrap();
    let (_dispatched, queued, _err) = svc
        .forwarder
        .dispatch_router_alert(
            "al_dev_1",
            forward_sinks::AlertPushMeta {
                kind: "low_battery".into(),
                severity: "warn".into(),
                title: "Low Battery".into(),
                body: "12%".into(),
            },
            &["web_push".into()],
            true,
        )
        .await;
    assert_eq!(queued, 1);
    let q_raw = std::fs::read_to_string(dir.path().join("state/sms_forward_queue.json")).unwrap();
    assert!(
        q_raw.contains("\"FieldUnit-02:low_battery\""),
        "expected dynamic device_name in queued alert, got {q_raw}"
    );
}
