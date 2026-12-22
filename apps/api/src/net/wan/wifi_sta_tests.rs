use super::*;

#[test]
fn parses_scan_results_masks_bssid_and_prefers_opposite_band() {
    let raw = "\
    BSSID              Frequency      RSSI           Age(sec)     SSID                                 Flags\n\
  02:aa:bb:cc:dd:01       5180        -52              1.200      Hotel Wifi                           [WPA2-PSK-CCMP][ESS]\n\
  02:aa:bb:cc:dd:02       2437        -61              1.200      Hotel Wifi                           [WPA2-PSK-CCMP][RSN-SAE-CCMP][ESS]\n\
  02:aa:bb:cc:dd:03       2412        -75              1.500                                           [ESS]\n\
  02:aa:bb:cc:dd:04       2462        -70              0.900      Lobby_Open                           [ESS]\n";
    let entries = parse_scan_results(raw, &["Hotel Wifi".into()], Some(149));
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].network.freq_mhz, 2437);
    assert!(entries[0].network.dbdc_preferred);
    assert!(entries[0].network.saved);
    assert_eq!(entries[0].network.security, WifiSecurity::Wpa2Wpa3);
    assert_eq!(entries[0].network.bssid_masked, "02:aa:**:**:dd:02");
    assert!(!entries[2].network.dbdc_preferred);
    let best = select_best_bssid(&entries, "Hotel Wifi", None, true, Some(149));
    assert_eq!(best.as_deref(), Some("02:aa:bb:cc:dd:02"));
    let strongest = select_best_bssid(&entries, "Hotel Wifi", None, false, Some(149));
    assert_eq!(strongest.as_deref(), Some("02:aa:bb:cc:dd:01"));
}

#[test]
fn deduplicates_mesh_and_dual_band_scan_results_without_dropping_raw_entries() {
    let raw = "\
    BSSID              Frequency      RSSI           Age(sec)     SSID                                 Flags\n\
  02:aa:bb:cc:dd:10       2412        -65              1.100      MeshNet                              [WPA2-PSK-CCMP][ESS]\n\
  02:aa:bb:cc:dd:11       2462        -20              0.800      MeshNet                              [WPA2-PSK-CCMP][ESS]\n\
  02:aa:bb:cc:dd:01       5180        -52              1.200      Hotel Wifi                           [WPA2-PSK-CCMP][ESS]\n\
  02:aa:bb:cc:dd:02       2437        -61              1.200      Hotel Wifi                           [WPA2-PSK-CCMP][RSN-SAE-CCMP][ESS]\n";
    let entries = parse_scan_results(raw, &[], Some(149));
    assert_eq!(entries.len(), 4);

    let deduped = deduplicate_scan_networks(&entries);
    assert_eq!(deduped.len(), 2);

    assert_eq!(deduped[0].ssid, "MeshNet");
    assert_eq!(deduped[0].freq_mhz, 2462);
    assert_eq!(deduped[0].rssi_dbm, -20);
    assert!(deduped[0].dbdc_preferred);

    assert_eq!(deduped[1].ssid, "Hotel Wifi");
    assert_eq!(deduped[1].freq_mhz, 2437);
    assert_eq!(deduped[1].rssi_dbm, -61);
    assert!(deduped[1].dbdc_preferred);

    let strongest_hotel = select_best_bssid(&entries, "Hotel Wifi", None, false, Some(149));
    assert_eq!(strongest_hotel.as_deref(), Some("02:aa:bb:cc:dd:01"));
}

#[test]
fn detects_dbdc_scc_mcc_and_idle() {
    assert_eq!(
        detect_concurrency(None, Some(149)),
        WifiConcurrencyMode::Idle
    );
    assert_eq!(
        detect_concurrency(Some(2437), Some(149)),
        WifiConcurrencyMode::Dbdc
    );
    assert_eq!(
        detect_concurrency(Some(5180), Some(36)),
        WifiConcurrencyMode::Scc
    );
    assert_eq!(
        detect_concurrency(Some(5745), Some(36)),
        WifiConcurrencyMode::Mcc
    );
    assert_eq!(
        detect_concurrency(Some(5180), Some(6)),
        WifiConcurrencyMode::Dbdc
    );
}

#[test]
fn sanitize_redacts_passphrase_and_profiles_omit_psk() {
    let leaked = sanitize_with_secret("failed arg=MySuperSecret99", Some("MySuperSecret99"));
    assert!(!leaked.contains("MySuperSecret99"));
    assert!(leaked.contains("[REDACTED]"));

    let stored = StoredWifiWanProfile {
        id: "wp_001".into(),
        ssid: "Hotel".into(),
        security: WifiSecurity::Wpa2,
        passphrase: Some("MySuperSecret99".into()),
        auto_join: true,
        priority: 100,
        prefer_opposite_band: true,
        auto_randomize_mac: false,
        hidden: true,
        last_connected_at: None,
    };
    let pub_json = serde_json::to_string(&stored.to_public()).unwrap();
    assert!(!pub_json.contains("MySuperSecret99"));
    assert!(!format!("{stored:?}").contains("MySuperSecret99"));
    assert!(pub_json.contains("\"psk_saved\":true"));
    assert!(pub_json.contains("\"hidden\":true"));
}

#[cfg(unix)]
fn make_ctrl(dir: &Path, stubs: &[(&str, &str)]) -> WifiStaController {
    let bin = dir.join("bin");
    crate::test_support::write_sh_stubs(&bin, stubs);
    WifiStaController::new(
        BinRunner::new(&bin),
        dir.to_path_buf(),
        dir.join("ctrl"),
        LogRing::new(),
    )
}

#[cfg(unix)]
fn am_ipc_script(log: Option<&Path>, reply_json: &str) -> String {
    let log_line = log
        .map(|p| format!("echo \"$@\" >> \"{}\"\n", p.display()))
        .unwrap_or_default();
    format!(
        "#!/bin/sh\n{log_line}out=\"\"; prev=\"\"\nfor arg in \"$@\"; do [ \"$prev\" = \"out_file\" ] && out=\"$arg\"; prev=\"$arg\"; done\n[ -n \"$out\" ] && printf '%s' '{reply_json}' > \"$out\"\nexit 0\n"
    )
}

#[cfg(unix)]
#[tokio::test]
async fn wifi_controller_saves_base_runs_connect_and_forgets() {
    let dir = tempfile::tempdir().unwrap();
    let cmd_log = dir.path().join("cmd.log");
    let cmd_script = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nif [ \"$2\" = \"list-networks\" ]; then echo 'Network Id SSID Security type\n0 Hotel wpa2-psk'; fi\nexit 0\n",
        cmd_log.display()
    );
    let ctrl = make_ctrl(
        dir.path(),
        &[("cmd", &cmd_script), ("settings", "#!/bin/sh\necho 1\n")],
    );
    ctrl.set_radio_enabled(false).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("state/wifi_on_base")).unwrap(),
        "1"
    );

    let ssid = ctrl
        .connect(
            WifiWanConnectRequest {
                ssid: Some("Hotel".into()),
                security: Some(WifiSecurity::Wpa2),
                passphrase: Some("SecretPass123!".into()),
                ..Default::default()
            },
            60,
            false,
        )
        .await
        .unwrap();
    assert_eq!(ssid, "Hotel");
    let profiles = ctrl.list_profiles().await;
    assert_eq!(profiles.profiles.len(), 1);
    assert!(profiles.profiles[0].psk_saved && !profiles.profiles[0].hidden);

    assert!(ctrl
        .forget_profile(&profiles.profiles[0].id)
        .await
        .unwrap()
        .profiles
        .is_empty());
    let logged = std::fs::read_to_string(&cmd_log).unwrap();
    assert!(logged.contains("set-connected-score 60") && logged.contains("forget-network 0"));
}

#[cfg(unix)]
#[tokio::test]
async fn hidden_connect_uses_boot_stub_ipc_persists_hidden_and_reuses_it() {
    let dir = tempfile::tempdir().unwrap();
    let (am_log, cmd_log) = (dir.path().join("am.log"), dir.path().join("cmd.log"));
    let am_script = am_ipc_script(Some(&am_log), r#"{"ok":true,"network_id":7}"#);
    let cmd_script = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
        cmd_log.display()
    );
    let ctrl = make_ctrl(dir.path(), &[("am", &am_script), ("cmd", &cmd_script)]);

    let ssid = ctrl
        .connect(
            WifiWanConnectRequest {
                ssid: Some("SecretBackhaul".into()),
                security: Some(WifiSecurity::Wpa2),
                passphrase: Some("HiddenKey99!".into()),
                hidden: Some(true),
                bssid: Some("02:aa:bb:cc:dd:ee".into()),
                ..Default::default()
            },
            60,
            false,
        )
        .await
        .unwrap();
    assert_eq!(ssid, "SecretBackhaul");
    let am_calls = std::fs::read_to_string(&am_log).unwrap();
    for needle in [
        "ACTION_WIFI_CONNECT",
        "--ez hidden true",
        "--es ssid SecretBackhaul",
        "--es bssid 02:aa:bb:cc:dd:ee",
    ] {
        assert!(am_calls.contains(needle));
    }
    assert!(!std::fs::read_to_string(&cmd_log)
        .unwrap_or_default()
        .contains("connect-network"));

    let profiles = ctrl.list_profiles().await;
    assert!(profiles.profiles.len() == 1 && profiles.profiles[0].hidden);

    // Reconnecting by profile_id without repeating `hidden` still routes via boot-stub IPC.
    std::fs::write(&am_log, "").unwrap();
    ctrl.connect(
        WifiWanConnectRequest {
            profile_id: Some(profiles.profiles[0].id.clone()),
            ..Default::default()
        },
        60,
        false,
    )
    .await
    .unwrap();
    let reconnect_calls = std::fs::read_to_string(&am_log).unwrap();
    assert!(
        reconnect_calls.contains("ACTION_WIFI_CONNECT")
            && reconnect_calls.contains("--ez hidden true")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn hidden_connect_falls_back_when_ipc_missing_and_scrubs_rejected_secret() {
    let dir = tempfile::tempdir().unwrap();
    let cmd_log = dir.path().join("cmd.log");
    let cmd_script = format!(
        "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
        cmd_log.display()
    );
    let ctrl = make_ctrl(
        dir.path(),
        &[("am", "#!/bin/sh\nexit 1\n"), ("cmd", &cmd_script)],
    );
    ctrl.connect(
        WifiWanConnectRequest {
            ssid: Some("FallbackHidden".into()),
            security: Some(WifiSecurity::Wpa3),
            passphrase: Some("FallbackKey9!".into()),
            hidden: Some(true),
            ..Default::default()
        },
        60,
        false,
    )
    .await
    .unwrap();
    assert!(std::fs::read_to_string(&cmd_log)
        .unwrap()
        .contains("connect-network FallbackHidden wpa3"));

    // When boot-stub replies ok:false with echoed secret, error and log ring scrub passphrase.
    let reject_dir = tempfile::tempdir().unwrap();
    let reject_am = am_ipc_script(None, r#"{"ok":false,"error":"bad psk SuperSecretLeak!"}"#);
    let reject_ctrl = make_ctrl(
        reject_dir.path(),
        &[("am", &reject_am), ("cmd", "#!/bin/sh\nexit 0\n")],
    );
    let err_msg = reject_ctrl
        .connect(
            WifiWanConnectRequest {
                ssid: Some("RejectHidden".into()),
                security: Some(WifiSecurity::Wpa2),
                passphrase: Some("SuperSecretLeak!".into()),
                hidden: Some(true),
                ..Default::default()
            },
            60,
            false,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(!err_msg.contains("SuperSecretLeak!") && err_msg.contains("[REDACTED]"));
}

#[cfg(unix)]
#[tokio::test]
async fn mac_clone_connect_uses_boot_stub_disable_mac_rand_even_when_visible() {
    let dir = tempfile::tempdir().unwrap();
    let am_log = dir.path().join("am.log");
    let am_script = am_ipc_script(Some(&am_log), r#"{"ok":true,"network_id":3}"#);
    let ctrl = make_ctrl(
        dir.path(),
        &[("am", &am_script), ("cmd", "#!/bin/sh\nexit 0\n")],
    );
    ctrl.connect(
        WifiWanConnectRequest {
            ssid: Some("VisibleMacClone".into()),
            security: Some(WifiSecurity::Wpa2),
            passphrase: Some("VisibleKey99!".into()),
            hidden: Some(false),
            ..Default::default()
        },
        60,
        true,
    )
    .await
    .unwrap();
    let calls = std::fs::read_to_string(&am_log).unwrap();
    assert!(
        calls.contains("ACTION_WIFI_CONNECT")
            && calls.contains("--ez disable_mac_rand true")
            && !calls.contains("--ez hidden true")
    );
}
