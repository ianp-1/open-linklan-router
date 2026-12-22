#![cfg(unix)]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, HOST, VARY};
use axum::http::{Request, StatusCode};
use clap::Parser;
use flate2::read::GzDecoder;
use proptest::prelude::*;
use tokio::sync::RwLock;
use tower_service::Service;

use linklan_agent::config::{AgentConfig, CliArgs};
use linklan_agent::config_store::ConfigStore;
use linklan_agent::esim::{EsimConfig, EsimService};
use linklan_agent::events::EventHub;
use linklan_agent::httpd::{build_router, HttpContext};
use linklan_agent::lifecycle::{ShutdownController, SubsystemRegistry};
use linklan_agent::modem::ModemService;
use linklan_agent::net::clients::ClientsManager;
use linklan_agent::net::wan::wifi_sta::{
    deduplicate_scan_networks, parse_scan_results, select_best_bssid,
};
use linklan_agent::net::NetManager;
use linklan_agent::net_plane::{TAILSCALE_FWMARK, WG_BYPASS_FWMARK};
use linklan_agent::otel::OtelExporter;
use linklan_agent::plugins::PluginRegistry;
use linklan_agent::redact::{LogRedactor, LogRing};
use linklan_agent::services::debloat::DebloatManager;
use linklan_agent::services::sms::SmsStore;
use linklan_agent::services::sms_forwarder::SmsForwarder;
use linklan_agent::services::web_push::WebPushManager;
use linklan_agent::services::ServicesManager;
use linklan_agent::shim_exec::BinRunner;
use linklan_agent::state::{AppState, AuthTokens};
use linklan_agent::sysfs::adc_pd::read_mt6360_adc;
use linklan_agent::sysfs::battery::read_charging;
use linklan_agent::sysfs::SysfsAdapter;
use linklan_agent::telemetry_history::TelemetryHistoryStore;
use linklan_agent::types::{ChargingState, DebloatUpdateRequest};
use linklan_agent::updater::OtaUpdater;

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn write_executable(path: &Path, script: &str) {
    write_file(path, script);
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn build_test_router(dir: &Path) -> axum::Router {
    fs::create_dir_all(dir.join("state")).unwrap();
    fs::create_dir_all(dir.join("bin")).unwrap();
    let sysfs_root = dir.join("sys");
    fs::create_dir_all(&sysfs_root).unwrap();

    let args = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        dir.to_str().unwrap(),
        "--bin-dir",
        dir.join("bin").to_str().unwrap(),
        "--rild-socket",
        dir.join("rild.sock").to_str().unwrap(),
        "--sysfs-root",
        sysfs_root.to_str().unwrap(),
        "--doh-listen",
        "127.0.0.1:0",
    ]);
    let default_cfg = AgentConfig::default();
    let runner = BinRunner::new(&args.bin_dir);
    let otel = OtelExporter::new(&args, &default_cfg, runner.clone());
    let config = Arc::new(RwLock::new(default_cfg));
    let events = Arc::new(EventHub::new());
    let logs = LogRing::new();
    let modem = Arc::new(ModemService::new(
        args.rild_socket.clone(),
        runner.clone(),
        args.data_dir.clone(),
        logs.clone(),
    ));
    let esim = Arc::new(EsimService::new(
        modem.rild_client(),
        runner.clone(),
        EsimConfig {
            data_dir: args.data_dir.clone(),
            ca_der: None,
            smdp_url: None,
        },
        Arc::clone(&events),
        logs.clone(),
    ));
    let sysfs = Arc::new(SysfsAdapter::new(&args.sysfs_root));
    let net = Arc::new(NetManager::new(
        &args,
        Arc::clone(&config),
        runner.clone(),
        logs.clone(),
    ));
    let services = Arc::new(ServicesManager::new(
        &args,
        Arc::clone(&config),
        runner.clone(),
        Arc::clone(&events),
        Arc::clone(&sysfs),
        logs.clone(),
    ));
    let updater = Arc::new(OtaUpdater::new(
        &args,
        Arc::clone(&config),
        Arc::clone(&events),
    ));
    let config_store = ConfigStore::new(args.data_dir.clone(), Arc::clone(&config));
    let rf_history = Arc::new(TelemetryHistoryStore::new(&args.data_dir));
    let plugins = Arc::new(PluginRegistry::new(args.data_dir.clone()));

    let state = AppState {
        args,
        config,
        config_store,
        runner,
        events,
        rf_history,
        logs,
        otel,
        modem,
        esim,
        sysfs,
        net,
        services,
        plugins,
        updater,
        shutdown: ShutdownController::new(),
        subsystems: Arc::new(SubsystemRegistry::with_default_timeout()),
        auth_tokens: Arc::new(AuthTokens {
            lcd_token: "lcd_test_tok_bug_inv".into(),
            stub_token: "stub_test_tok_bug_inv".into(),
        }),
    };
    let ctx = HttpContext::new(state).unwrap();
    build_router(ctx)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, .. ProptestConfig::default() })]

    /// Commit 586469a (#85): Wi-Fi repeater scan deduplication must collapse duplicate mesh /
    /// dual-band SSIDs to their highest-ranked representative without dropping any unique SSID
    /// or restricting raw BSSID selection.
    #[test]
    fn prop_wifi_scan_dedup_unique_ssids_and_preserves_ranking(
        rows in prop::collection::vec(
            (
                0u8..=5u8,
                prop_oneof![Just(2412u32), Just(2437u32), Just(2462u32), Just(5180u32), Just(5745u32)],
                -95i32..=-20i32,
            ),
            1..20,
        ),
        ap_channel in prop_oneof![Just(Some(6u16)), Just(Some(149u16))],
    ) {
        let mut raw = String::from(
            "    BSSID              Frequency      RSSI           Age(sec)     SSID                                 Flags\n",
        );
        for (idx, (ssid_id, freq, rssi)) in rows.iter().enumerate() {
            // Synthetic locally-administered MAC (02:aa:bb:cc:dd:XX).
            let bssid = format!("02:aa:bb:cc:dd:{:02x}", idx as u8);
            raw.push_str(&format!(
                "  {bssid}       {freq}        {rssi}              1.000      MeshNet-{ssid_id}                            [WPA2-PSK-CCMP][ESS]\n"
            ));
        }

        let entries = parse_scan_results(&raw, &[], ap_channel);
        prop_assert_eq!(entries.len(), rows.len());

        let deduped = deduplicate_scan_networks(&entries);
        let mut seen = HashSet::new();
        for net in &deduped {
            prop_assert!(seen.insert(net.ssid.clone()), "duplicate SSID in dedup output: {}", net.ssid);
        }

        let all_ssids: HashSet<String> = entries.iter().map(|e| e.network.ssid.clone()).collect();
        prop_assert_eq!(&seen, &all_ssids);

        // Each deduplicated network must match the exact first (highest-ranked) entry for its SSID.
        let mut first_by_ssid = HashMap::new();
        for e in &entries {
            first_by_ssid.entry(e.network.ssid.clone()).or_insert(&e.network);
        }
        for net in &deduped {
            prop_assert_eq!(net, first_by_ssid[&net.ssid]);
            // Raw BSSID selection across the full entries pool still succeeds for every SSID.
            prop_assert!(select_best_bssid(&entries, &net.ssid, None, false, ap_channel).is_some());
        }
    }

    /// Commit b28fac7 (#118) + Commit 04febba (#131):
    /// 1) MT6360 router_watts must subtract battery charging power (vbus_w - battery_w).max(0)
    ///    and fall back to fuel-gauge battery/current_now when IIO IBAT reads 0 during discharge.
    /// 2) derive_charging_state via read_charging must report Discharging before checking Smart
    ///    Cap thresholds, even when enable_sc=1 and battery_pct >= sc_tuisoc.
    #[test]
    fn prop_mt6360_power_separation_fg_fallback_and_discharging_before_cap(
        vbus_mv in 4500u32..=20_000u32,
        ibus_ma in 200i32..=3000i32,
        vbat_mv in 3400u32..=4350u32,
        ibat_charge_ma in 100i32..=2500i32,
        fg_drain_ma in 150i32..=2000i32,
        battery_pct in 50u8..=100u8,
        cap_step in 0u8..=10u8,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path();
        let iio = sys.join("bus/iio/devices/iio:device2");
        let bat = sys.join("class/power_supply/battery");
        let chg = sys.join("devices/platform/charger");

        // Case A: USB-C attached + battery charging => router_watts == (vbus_w - battery_w).max(0).
        write_file(&iio.join("in_voltage1_input"), &(i64::from(vbus_mv) * 1000).to_string());
        write_file(&iio.join("in_voltage3_input"), "4100000");
        write_file(&iio.join("in_voltage4_input"), &(i64::from(vbat_mv) * 1000).to_string());
        write_file(&iio.join("in_current5_input"), &(i64::from(ibus_ma) * 1000).to_string());
        write_file(&iio.join("in_current6_input"), &(i64::from(ibat_charge_ma) * 1000).to_string());
        let adc_chg = read_mt6360_adc(sys);
        let expected_vbus_w = round3((f64::from(vbus_mv) / 1000.0) * (f64::from(ibus_ma) / 1000.0));
        let expected_bat_w = round3((f64::from(vbat_mv) / 1000.0) * (f64::from(ibat_charge_ma) / 1000.0));
        let expected_router_w = round3((expected_vbus_w - expected_bat_w).max(0.0));
        prop_assert!((adc_chg.router_watts - expected_router_w).abs() < 1e-6);

        // Case B: Charger FET off (IIO IBAT == 0, USB-C detached) => fuel-gauge fallback reports draw.
        write_file(&iio.join("in_voltage1_input"), "0");
        write_file(&iio.join("in_current5_input"), "0");
        write_file(&iio.join("in_current6_input"), "0");
        write_file(&bat.join("current_now"), &(-i64::from(fg_drain_ma) * 1000).to_string());
        write_file(&bat.join("voltage_now"), &(i64::from(vbat_mv) * 1000).to_string());
        let adc_fg = read_mt6360_adc(sys);
        let expected_fg_w = round3((f64::from(vbat_mv) / 1000.0) * (f64::from(fg_drain_ma) / 1000.0));
        prop_assert!((adc_fg.router_watts - expected_fg_w).abs() < 1e-6);
        prop_assert!(adc_fg.router_watts > 0.0);

        // Case C: Discharging while enable_sc=1 and battery_pct >= sc_tuisoc must stay Discharging.
        let sc_tuisoc = 50 + cap_step * 5;
        let pct = battery_pct.max(sc_tuisoc);
        write_file(&bat.join("capacity"), &pct.to_string());
        write_file(&bat.join("status"), "Discharging");
        write_file(&chg.join("enable_sc"), "1");
        write_file(&chg.join("sc_tuisoc"), &sc_tuisoc.to_string());
        write_file(&chg.join("sc_ibat_limit"), "2000");
        write_file(&chg.join("sc_stime"), "0");
        write_file(&chg.join("sc_etime"), "86400");
        let chg_status = read_charging(sys).unwrap();
        prop_assert_eq!(chg_status.charging_state, ChargingState::Discharging);
        prop_assert_eq!(chg_status.charging_watts, 0.0);
    }

    /// Commit 7a5743c (#65): redact_text must recursively redact identifiers inside
    /// slash-delimited URL paths and mask F/f-padded 18-20 char ICCIDs without leaking raw digits.
    #[test]
    fn prop_redact_masks_url_path_segments_and_f_padded_iccids(
        iccid_tail in 100_000_000_000u64..=999_999_999_999u64,
        imei_tail in 100_000_000u64..=999_999_999u64,
        pad_upper in any::<bool>(),
        mac_last in 0x10u8..=0xefu8,
        action in prop_oneof![Just("enable"), Just("delete"), Just("status"), Just("inspect")],
    ) {
        // Strictly synthetic test identifiers (890000... ICCID, 350000... IMEI, 02:... MAC).
        let pad = if pad_upper { "F" } else { "f" };
        let iccid = format!("8900000{iccid_tail:012}{pad}");
        let imei = format!("350000{imei_tail:09}");
        let mac = format!("02:aa:bb:cc:dd:{mac_last:02x}");

        let path_line = format!(
            "POST /api/esim/profiles/{iccid}/{action} device=/api/modem/{imei}/client/{mac}"
        );
        let redacted = LogRedactor::redact(&path_line);
        prop_assert!(!redacted.contains(&iccid), "raw F-padded ICCID leaked: {redacted}");
        prop_assert!(!redacted.contains(&imei), "raw IMEI in URL path leaked: {redacted}");
        prop_assert!(!redacted.contains(&mac), "raw MAC in URL path leaked: {redacted}");
        // Path structure itself remains readable for debugging.
        prop_assert!(redacted.contains("/api/esim/profiles/"));
        let masked_mac = LogRedactor::mask_mac(&mac);
        let expected_suffix = format!("/client/{masked_mac}");
        prop_assert!(
            redacted.ends_with(&expected_suffix),
            "expected suffix {expected_suffix} in {redacted}"
        );
    }
}

/// Commit d1c0c56 (#80): Embedded assets must strictly honor HTTP Accept-Encoding negotiation
/// (never send raw gzip bytes to clients without gzip support or with gzip;q=0) and always
/// report exact Content-Length and round-trip identical bytes.
#[tokio::test]
async fn prop_embedded_assets_negotiate_gzip_strictly() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = build_test_router(tmp.path());

    // Pick a real pre-gzipped embedded asset (non-index so auth injection does not rewrite it).
    let asset = linklan_web_assets::embedded_assets()
        .iter()
        .find(|a| a.gzipped && a.path != "/index.html")
        .expect("embedded assets must include at least one pre-gzipped static asset");

    let mut expected_plain = Vec::new();
    GzDecoder::new(asset.bytes)
        .read_to_end(&mut expected_plain)
        .unwrap();
    assert!(!expected_plain.is_empty());

    let cases: &[(&str, Option<&str>, bool)] = &[
        ("missing header", None, false),
        ("identity only", Some("identity"), false),
        ("deflate only", Some("deflate"), false),
        ("br only", Some("br"), false),
        ("gzip q=0", Some("gzip;q=0"), false),
        ("gzip q=0.000 with br", Some("br;q=1, gzip;q=0.000"), false),
        ("gzip q=0 with wildcard", Some("gzip;q=0, *;q=0.5"), false),
        ("exact gzip", Some("gzip"), true),
        ("uppercase GZIP", Some("GZIP"), true),
        ("gzip with q=0.8", Some("br, gzip;q=0.8, deflate"), true),
        ("gzip with q=0.001", Some("deflate, gzip;q=0.001"), true),
        ("gzip with q=1.0", Some("gzip;q=1.0"), true),
        ("wildcard without explicit gzip", Some("*"), false),
    ];

    for &(label, accept_enc, should_gzip) in cases {
        let mut req_builder = Request::builder()
            .uri(asset.path)
            .header(HOST, "127.0.0.1:9090");
        if let Some(ae) = accept_enc {
            req_builder = req_builder.header(ACCEPT_ENCODING, ae);
        }
        let resp = app
            .call(req_builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "case {label}");
        assert_eq!(
            resp.headers().get(VARY).and_then(|v| v.to_str().ok()),
            Some("Accept-Encoding"),
            "case {label} missing Vary"
        );

        let content_enc = resp
            .headers()
            .get(CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let declared_len: usize = resp
            .headers()
            .get(CONTENT_LENGTH)
            .expect("Content-Length header required")
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(
            body.len(),
            declared_len,
            "case {label} Content-Length mismatch"
        );

        if should_gzip {
            assert_eq!(content_enc.as_deref(), Some("gzip"), "case {label}");
            let mut decoded = Vec::new();
            GzDecoder::new(&body[..]).read_to_end(&mut decoded).unwrap();
            assert_eq!(decoded, expected_plain, "case {label} gunzip mismatch");
        } else {
            assert_eq!(
                content_enc, None,
                "case {label} must not emit Content-Encoding: gzip"
            );
            assert_eq!(
                &body[..],
                &expected_plain[..],
                "case {label} plaintext mismatch"
            );
        }
    }
}

/// Commit d1c0c56 (#80): DebloatManager must persist targets write-ahead to
/// disabled_packages.list / stopped_services.list BEFORE invoking pm/setprop,
/// and must roll back the pending entry if the command fails.
#[tokio::test]
async fn prop_debloat_write_ahead_persists_before_exec_and_rolls_back_on_error() {
    let targets = [
        ("cn.kte.mifi", "disabled_packages.list", "pm"),
        ("com.android.launcher3", "disabled_packages.list", "pm"),
        (
            "vendor.vibrator-default",
            "stopped_services.list",
            "setprop",
        ),
        ("boa", "stopped_services.list", "setprop"),
        (
            "mtk_secure_element_hal_service",
            "stopped_services.list",
            "setprop",
        ),
    ];

    for (target_id, list_file, tool) in targets {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let bin_dir = tmp.path().join("bin");
        fs::create_dir_all(data_dir.join("state")).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();

        let wal_path = data_dir.join("state").join(list_file);
        let observed_path = tmp.path().join("observed_wal.txt");
        let fail_flag = tmp.path().join("fail_cmd");

        // Fake shim snapshots the WAL list AT THE EXACT INSTANT pm/setprop runs.
        let shim_script = format!(
            "#!/bin/sh\n\
             if [ -f \"{wal}\" ]; then cat \"{wal}\" > \"{obs}\"; else : > \"{obs}\"; fi\n\
             if [ -f \"{fail}\" ]; then exit 1; fi\n\
             exit 0\n",
            wal = wal_path.display(),
            obs = observed_path.display(),
            fail = fail_flag.display(),
        );
        write_executable(&bin_dir.join(tool), &shim_script);
        // Stub iptables/ip6tables so sync_kte_8882_firewall does not invoke host binaries.
        write_executable(&bin_dir.join("iptables"), "#!/bin/sh\nexit 0\n");
        write_executable(&bin_dir.join("ip6tables"), "#!/bin/sh\nexit 0\n");

        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let mgr = DebloatManager::new(
            BinRunner::new(&bin_dir),
            cfg,
            data_dir.clone(),
            LogRing::new(),
        );

        // 1) Failure case: WAL must contain target during execution, then roll back after failure.
        fs::write(&fail_flag, "1").unwrap();
        let err = mgr
            .update(DebloatUpdateRequest {
                tier1_enabled: None,
                tier2_enabled: None,
                target_id: Some(target_id.to_string()),
                disabled: Some(true),
            })
            .await;
        assert!(
            err.is_err(),
            "failing shim must propagate error for {target_id}"
        );
        let observed_during_fail = fs::read_to_string(&observed_path).unwrap_or_default();
        assert!(
            observed_during_fail.lines().any(|l| l.trim() == target_id),
            "WAL missing {target_id} at command invocation time (observed: {observed_during_fail:?})"
        );
        let after_rollback = fs::read_to_string(&wal_path).unwrap_or_default();
        assert!(
            !after_rollback.lines().any(|l| l.trim() == target_id),
            "failed disable must roll back {target_id} from {list_file}, got: {after_rollback:?}"
        );

        // 2) Success case: WAL must contain target during execution and retain it afterward.
        fs::remove_file(&fail_flag).unwrap();
        let _ = fs::remove_file(&observed_path);
        mgr.update(DebloatUpdateRequest {
            tier1_enabled: None,
            tier2_enabled: None,
            target_id: Some(target_id.to_string()),
            disabled: Some(true),
        })
        .await
        .expect("debloat disable should succeed");
        let observed_during_ok = fs::read_to_string(&observed_path).unwrap_or_default();
        assert!(
            observed_during_ok.lines().any(|l| l.trim() == target_id),
            "WAL missing {target_id} before command execution"
        );
        let final_wal = fs::read_to_string(&wal_path).unwrap_or_default();
        assert!(final_wal.lines().any(|l| l.trim() == target_id));
    }
}

/// Commit 6b56922 (#84): SmsStore deleted Android IDs must stay bounded at MAX_DELETED_ANDROID_IDS
/// (2048) using FIFO eviction so long-running routers never leak unbounded RAM/disk state.
#[tokio::test]
async fn prop_sms_deleted_android_ids_bounded_fifo() {
    const CAP: usize = 2048;

    for overflow in [1usize, 19, 128, 350] {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let bin_dir = tmp.path().join("bin");
        fs::create_dir_all(data_dir.join("state")).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();
        write_executable(&bin_dir.join("content"), "#!/bin/sh\nexit 0\n");

        let seeded: Vec<String> = (0..(CAP + overflow))
            .map(|i| format!("android_{i}"))
            .collect();
        write_file(
            &data_dir.join("state/sms_deleted_ids.json"),
            &serde_json::to_string(&seeded).unwrap(),
        );

        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let runner = BinRunner::new(&bin_dir);
        let logs = LogRing::new();
        let events = Arc::new(EventHub::new());
        let push = WebPushManager::new(&runner, data_dir.clone(), logs.clone());
        let forwarder =
            SmsForwarder::new(runner.clone(), cfg, data_dir.clone(), logs.clone(), push);
        let store = SmsStore::new(runner, data_dir.clone(), events, logs, forwarder);

        let newest = format!("android_{}", CAP + overflow + 99);
        let _ = store.delete_sms(None, Some(&newest)).await.unwrap();

        let persisted_raw =
            fs::read_to_string(data_dir.join("state/sms_deleted_ids.json")).unwrap();
        let persisted: Vec<String> = serde_json::from_str(&persisted_raw).unwrap();
        assert_eq!(
            persisted.len(),
            CAP,
            "overflow={overflow}: deleted IDs must stay capped at {CAP}, got {}",
            persisted.len()
        );
        assert!(
            !persisted.iter().any(|id| id == "android_0"),
            "oldest entry android_0 should have been evicted"
        );
        assert_eq!(
            persisted.last().map(String::as_str),
            Some(newest.as_str()),
            "newest deleted ID must be retained at FIFO tail"
        );
    }
}

/// Commit 78ba0d2 (#76): MediaTek /proc/net/wlan/driver reads must use a 32 KiB single-read
/// buffer with lossy UTF-8 decoding and NUL trimming (not std::fs::read_to_string), so large
/// driver payloads containing 0xff/NUL still yield valid client signal_dbm.
#[tokio::test]
async fn prop_clients_wlan_driver_proc_reads_large_lossy_nul_payloads() {
    for (idx, &(pad_bytes, rssi)) in [(1500usize, -39i32), (4096, -54), (12000, -71)]
        .iter()
        .enumerate()
    {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let sysfs_root = tmp.path().join("sys");
        let bin_dir = tmp.path().join("bin");
        let hostapd_dir = tmp.path().join("hostapd");
        let leases_path = tmp.path().join("dnsmasq.leases");
        let driver_path = tmp.path().join("driver");
        fs::create_dir_all(data_dir.join("state")).unwrap();
        fs::create_dir_all(&sysfs_root).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&hostapd_dir).unwrap();

        let mac = format!("02:aa:bb:cc:dd:{:02x}", 0x10 + idx);
        let ip = format!("192.0.2.{}", 20 + idx);
        write_file(
            &leases_path,
            &format!("1700000000 {mac} {ip} test-host *\n"),
        );

        write_executable(
            &bin_dir.join("ip"),
            &format!("#!/bin/sh\necho \"{ip} dev ap0 lladdr {mac} REACHABLE\"\n"),
        );
        write_executable(
            &bin_dir.join("hostapd_cli"),
            &format!(
                "#!/bin/sh\n\
                 case \"$*\" in\n\
                   *status*) printf 'state=ENABLED\\nchannel=149\\nfreq=5745\\n' ;;\n\
                   *all_sta*) printf '{mac}\\nflags=[AUTH][ASSOC][AUTHORIZED]\\nrx_bytes=4096\\ntx_bytes=8192\\n' ;;\n\
                 esac\n"
            ),
        );
        write_executable(&bin_dir.join("iptables"), "#!/bin/sh\nexit 0\n");
        write_executable(&bin_dir.join("ip6tables"), "#!/bin/sh\nexit 0\n");
        write_executable(&bin_dir.join("dumpsys"), "#!/bin/sh\nexit 0\n");

        // Pre-populate >1.5 KiB..12 KiB driver buffer with leading space for the written command,
        // valid STa Stat RSSI, plus invalid UTF-8 (0xff) and trailing NUL bytes.
        let mut payload = vec![b' '; 80];
        payload.extend_from_slice(b"\nSTa Stat:\nTx total cnt           = 8849\n");
        payload.extend(std::iter::repeat_n(b'x', pad_bytes));
        payload.extend_from_slice(
            format!("\nRSSI\t\t       = {rssi}\nLinkSpeed\t       = 458\n").as_bytes(),
        );
        payload.extend_from_slice(&[0xff, 0xfe, 0x00, 0x00]);
        fs::write(&driver_path, &payload).unwrap();

        let mgr = ClientsManager::new(
            BinRunner::new(&bin_dir),
            data_dir,
            sysfs_root,
            hostapd_dir,
            leases_path,
            driver_path,
            LogRing::new(),
            false,
        );
        let resp = mgr.list_clients().await.unwrap();
        let client = resp
            .clients
            .iter()
            .find(|c| c.ip == ip)
            .expect("expected Wi-Fi client in list_clients");
        assert_eq!(
            client.signal_dbm,
            Some(f64::from(rssi)),
            "pad_bytes={pad_bytes}: expected RSSI {rssi} from large lossy/NUL driver proc payload"
        );
    }
}

/// Commit 985927c (#112): WireGuard bypass fwmark must stay disjoint from Android 11 netd
/// bits 0..19 (0x000fffff) and Tailscale's mark (0x80000) under mask 0xff0000.
#[test]
fn invariant_wireguard_fwmark_disjoint_from_netd_and_tailscale() {
    const NETD_BITS_0_19: u32 = 0x000f_ffff;
    let parse_pair = |raw: &str| -> (u32, u32) {
        let (v, m) = raw.split_once('/').expect("fwmark must be value/mask");
        let val = u32::from_str_radix(v.trim_start_matches("0x"), 16).unwrap();
        let mask = u32::from_str_radix(m.trim_start_matches("0x"), 16).unwrap();
        (val, mask)
    };
    let (wg_val, wg_mask) = parse_pair(WG_BYPASS_FWMARK);
    let (ts_val, ts_mask) = parse_pair(TAILSCALE_FWMARK);

    assert_eq!(
        wg_val & NETD_BITS_0_19,
        0,
        "WG fwmark {WG_BYPASS_FWMARK} overlaps Android 11 netd bits 0..19"
    );
    assert_ne!(
        wg_val & wg_mask,
        0,
        "WG fwmark {WG_BYPASS_FWMARK} must have non-zero bits inside its mask"
    );
    assert_ne!(
        wg_val & wg_mask,
        ts_val & ts_mask,
        "WG fwmark {WG_BYPASS_FWMARK} collides with Tailscale {TAILSCALE_FWMARK}"
    );
}
