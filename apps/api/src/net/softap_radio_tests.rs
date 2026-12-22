use super::*;
use crate::shim_exec::FakeCommandRunner;
use std::sync::Arc;

fn base_req() -> SoftApUpdateRequest {
    SoftApUpdateRequest {
        enabled: Some(true),
        ssid: "RouterAP".to_string(),
        passphrase: Some("ValidPass123!".to_string()),
        security_type: Some(SoftApSecurityType::Wpa2),
        band: SoftApBand::FiveGhz,
        channel: 149,
        hidden: false,
        max_clients: 16,
        ap_isolate: None,
        auto_shutdown_minutes: Some(0),
        tx_power: None,
        channel_width: Some(SoftApChannelWidth::Auto),
        hw_mode: Some(SoftApHwMode::Auto),
        country_code: None,
        bandwidth_80mhz: None,
        auto_country: None,
    }
}

fn test_existing_cfg() -> SoftApConfig {
    let pass = "ExistingPass123!".to_string();
    let mut cfg = default_softap_config();
    cfg.enabled = true;
    cfg.ssid = "RouterAP".to_string();
    cfg.passphrase_masked = mask_softap_passphrase(&pass);
    cfg.passphrase = pass;
    cfg
}

#[test]
fn validates_security_modes_and_keep_current_passphrase() {
    let blank = default_softap_config();
    assert!(blank.ssid.is_empty() && blank.passphrase.is_empty() && !blank.enabled);
    let existing = test_existing_cfg();

    let mut req = base_req();
    req.security_type = Some(SoftApSecurityType::Open);
    req.passphrase = Some("ignored-pass".to_string());
    let open = validate_softap_update(&req, &existing, false).unwrap();
    assert_eq!(
        (
            open.security_type,
            open.passphrase.as_str(),
            open.passphrase_masked.as_str()
        ),
        (SoftApSecurityType::Open, "", "")
    );

    for empty_pass in [None, Some(String::new())] {
        for sec in [
            SoftApSecurityType::Wpa2,
            SoftApSecurityType::Wpa3,
            SoftApSecurityType::Wpa2Wpa3,
        ] {
            let mut r = base_req();
            r.security_type = Some(sec);
            r.passphrase = empty_pass.clone();
            let cfg = validate_softap_update(&r, &existing, false).unwrap();
            assert_eq!(
                (cfg.security_type, cfg.passphrase),
                (sec, existing.passphrase.clone())
            );
        }
    }

    let mut open_existing = existing.clone();
    open_existing.security_type = SoftApSecurityType::Open;
    open_existing.passphrase.clear();
    let mut r = base_req();
    r.security_type = Some(SoftApSecurityType::Wpa3);
    r.passphrase = None;
    assert!(validate_softap_update(&r, &open_existing, false).is_err());

    for bad_pass in ["badpass\n123", "cafépass123"] {
        let mut bad = base_req();
        bad.passphrase = Some(bad_pass.to_string());
        assert!(validate_softap_update(&bad, &existing, false).is_err());
    }
}

#[test]
fn validates_band_channels_width_hw_mode_country_and_auto_shutdown() {
    let existing = test_existing_cfg();
    for (band, ok_chs, bad_chs) in [
        (
            SoftApBand::TwoFourGhz,
            &[0u16, 1, 6, 13][..],
            &[14u16, 36, 149][..],
        ),
        (
            SoftApBand::FiveGhz,
            &[0, 36, 40, 44, 48, 149, 153, 157, 161][..],
            &[1, 6, 52, 165][..],
        ),
        (SoftApBand::Dual, &[0, 6, 36, 149][..], &[100][..]),
    ] {
        for &ch in ok_chs {
            let mut r = base_req();
            r.band = band;
            r.channel = ch;
            assert!(validate_softap_update(&r, &existing, false).is_ok());
        }
        for &ch in bad_chs {
            let mut r = base_req();
            r.band = band;
            r.channel = ch;
            assert!(validate_softap_update(&r, &existing, false).is_err());
        }
    }

    let mut w80 = base_req();
    w80.band = SoftApBand::TwoFourGhz;
    w80.channel = 6;
    w80.channel_width = Some(SoftApChannelWidth::Mhz80);
    assert!(validate_softap_update(&w80, &existing, false).is_err());

    let mut ac = base_req();
    ac.band = SoftApBand::TwoFourGhz;
    ac.channel = 6;
    ac.hw_mode = Some(SoftApHwMode::Mode11ac);
    assert!(validate_softap_update(&ac, &existing, false).is_err());

    for mins in [0, 10, 20, 30, 60, 120] {
        let mut r = base_req();
        r.auto_shutdown_minutes = Some(mins);
        assert_eq!(
            validate_softap_update(&r, &existing, false)
                .unwrap()
                .auto_shutdown_minutes,
            mins
        );
    }
    let mut bad_mins = base_req();
    bad_mins.auto_shutdown_minutes = Some(15);
    assert!(validate_softap_update(&bad_mins, &existing, false).is_err());

    let mut cc = base_req();
    cc.country_code = Some("US".to_string());
    let with_cc = validate_softap_update(&cc, &existing, false).unwrap();
    assert_eq!(with_cc.country_code.as_deref(), Some("US"));
    cc.country_code = Some(String::new());
    assert_eq!(
        validate_softap_update(&cc, &with_cc, false)
            .unwrap()
            .country_code,
        None
    );
    for bad_cc in ["us", "USA", "U1", "1A"] {
        cc.country_code = Some(bad_cc.to_string());
        assert!(validate_softap_update(&cc, &existing, false).is_err());
    }

    let mut tx = base_req();
    tx.tx_power = Some(SoftApTxPower::Max);
    let res = validate_softap_update(&tx, &existing, false).unwrap();
    assert!(!res.tx_power_supported && res.tx_power == SoftApTxPower::Normal);

    let mut existing_hw = existing.clone();
    existing_hw.tx_power_dbm = Some(20);
    for (lvl, expected_dbm) in [(SoftApTxPower::Low, 15), (SoftApTxPower::Max, 20)] {
        let mut r = base_req();
        r.tx_power = Some(lvl);
        let out = validate_softap_update(&r, &existing_hw, true).unwrap();
        assert!(
            out.tx_power_supported && out.tx_power == lvl && out.tx_power_dbm == Some(expected_dbm)
        );
    }
}

#[test]
fn mt6635_tx_power_writes_ram_only_set_pwr_ctrl_commands() {
    assert_eq!(
        mt6635_tx_power_command(SoftApTxPower::Low),
        "SET_PWR_CTRL _G_Scenario 1 [ALL,30]"
    );
    assert_eq!(
        mt6635_tx_power_command(SoftApTxPower::Normal),
        "SET_PWR_CTRL _G_Scenario 1 [ALL,36]"
    );
    assert_eq!(
        mt6635_tx_power_command(SoftApTxPower::Max),
        "SET_PWR_CTRL _G_Scenario 0"
    );
    for (lvl, sup, hw, exp) in [
        (SoftApTxPower::Low, true, Some(20), Some(15)),
        (SoftApTxPower::Low, true, Some(12), Some(12)),
        (SoftApTxPower::Normal, true, Some(20), Some(18)),
        (SoftApTxPower::Max, true, Some(20), Some(20)),
        (SoftApTxPower::Max, true, None, None),
        (SoftApTxPower::Low, false, Some(20), Some(20)),
    ] {
        assert_eq!(effective_tx_power_dbm(lvl, sup, hw), exp);
    }

    let dir = tempfile::tempdir().unwrap();
    let lock = std::sync::Mutex::new(());
    let missing = dir.path().join("driver");
    assert!(!is_wlan_driver_proc_writable(&missing));
    assert!(!apply_mt6635_tx_power(&missing, &lock, SoftApTxPower::Low).unwrap());

    std::fs::write(&missing, "").unwrap();
    assert!(is_wlan_driver_proc_writable(&missing));
    assert!(apply_mt6635_tx_power(&missing, &lock, SoftApTxPower::Low).unwrap());
    assert_eq!(
        std::fs::read_to_string(&missing).unwrap(),
        "SET_PWR_CTRL _G_Scenario 1 [ALL,30]"
    );
    assert!(apply_mt6635_tx_power(&missing, &lock, SoftApTxPower::Max).unwrap());
    assert_eq!(
        std::fs::read_to_string(&missing).unwrap(),
        "SET_PWR_CTRL _G_Scenario 0"
    );
}

#[test]
fn parses_softap_xml_and_hostapd_max_txpower() {
    let mut cfg = default_softap_config();
    let xml = r#"<SoftApConfiguration>
  <string name="SSID">Travel5G</string><string name="Passphrase">SecretPass99</string>
  <int name="ApBand" value="2" /><int name="Channel" value="36" />
  <boolean name="HiddenSSID" value="true" /><int name="SecurityType" value="3" />
  <int name="MaxNumberOfClients" value="12" />
  <boolean name="AutoShutdownEnabled" value="true" /><long name="ShutdownTimeoutMillis" value="1800000" />
</SoftApConfiguration>"#;
    apply_softap_xml(&mut cfg, xml);
    assert_eq!(
        (
            cfg.ssid.as_str(),
            cfg.passphrase.as_str(),
            cfg.band,
            cfg.channel
        ),
        ("Travel5G", "SecretPass99", SoftApBand::FiveGhz, 36)
    );
    assert!(cfg.hidden && cfg.security_type == SoftApSecurityType::Wpa3 && cfg.max_clients == 12);
    assert!(cfg.auto_shutdown_minutes == 30 && !cfg.tx_power_supported);

    apply_softap_xml(
        &mut cfg,
        r#"<SoftApConfiguration><int name="SecurityType" value="0" /><boolean name="AutoShutdownEnabled" value="false" /><int name="ShutdownTimeoutMillis" value="600000" /></SoftApConfiguration>"#,
    );
    assert_eq!(
        (
            cfg.security_type,
            cfg.passphrase.as_str(),
            cfg.passphrase_masked.as_str(),
            cfg.auto_shutdown_minutes
        ),
        (SoftApSecurityType::Open, "", "", 0)
    );

    assert!(apply_hostapd_status(
        &mut cfg,
        "state=ENABLED\nssid[0]=LiveAP\nchannel=149\nmax_txpower=20\n"
    ));
    assert!(
        cfg.enabled
            && cfg.ssid == "LiveAP"
            && cfg.channel == 149
            && cfg.tx_power_dbm == Some(20)
            && !cfg.tx_power_supported
    );
}

#[test]
fn mt6635_wlan_cfg_read_and_write_updates_ram_keys() {
    let dir = tempfile::tempdir().unwrap();
    assert!(apply_mt6635_wlan_cfg(
        dir.path(),
        SoftApBand::FiveGhz,
        SoftApChannelWidth::Mhz40,
        SoftApHwMode::Mode11ac
    )
    .unwrap()
    .is_empty());

    let cfg_path = dir.path().join("cfg");
    std::fs::write(&cfg_path, "Ap2gBw 1\nAp5gBw 2\nUnrelatedKey 42\n").unwrap();
    assert!(!apply_mt6635_wlan_cfg(
        dir.path(),
        SoftApBand::FiveGhz,
        SoftApChannelWidth::Mhz40,
        SoftApHwMode::Mode11ac
    )
    .unwrap()
    .is_empty());

    let map = read_mt6635_wlan_cfg(dir.path());
    for (k, v) in [
        ("Ap5gBw", "1"),
        ("ApHT", "1"),
        ("ApVHT", "1"),
        ("ApHE", "0"),
        ("UnrelatedKey", "42"),
    ] {
        assert_eq!(map.get(k).map(String::as_str), Some(v));
    }
}

#[tokio::test]
async fn ap_isolation_toggles_ipv4_and_ipv6_chain_and_hostapd_cli() {
    let fake_on = Arc::new(FakeCommandRunner::new());
    for tool in ["iptables", "ip6tables"] {
        fake_on.push_exit(tool, 1, "", "No chain");
        fake_on.push_ok(tool, "");
        fake_on.push_exit(tool, 1, "", "");
        fake_on.push_ok(tool, "");
        fake_on.push_exit(tool, 1, "", "");
        fake_on.push_ok(tool, "");
    }
    fake_on.push_ok("hostapd_cli", "OK\n");

    apply_ap_isolation(
        &BinRunner::new("/nonexistent").with_runner(fake_on.clone()),
        "/ctrl",
        true,
    )
    .await
    .unwrap();
    let calls = fake_on.calls();
    for tool in ["iptables", "ip6tables"] {
        assert!(calls.iter().any(|c| c.exe.ends_with(tool)
            && c.args
                == [
                    "-w",
                    "5",
                    "-A",
                    AP_ISOLATE_CHAIN,
                    "-i",
                    "ap0",
                    "-o",
                    "ap0",
                    "-j",
                    "DROP"
                ]));
    }
    assert!(calls.iter().any(|c| c.exe.ends_with("hostapd_cli")
        && c.args == ["-p", "/ctrl", "-i", "ap0", "set", "ap_isolate", "1"]));

    let fake_off = Arc::new(FakeCommandRunner::new());
    for tool in ["iptables", "ip6tables"] {
        fake_off.push_ok(tool, "");
        fake_off.push_exit(tool, 1, "", "");
        fake_off.push_ok(tool, "-N LINKLAN_AP_ISOLATE\n");
        fake_off.push_ok(tool, "-N LINKLAN_AP_ISOLATE\n");
        fake_off.push_ok(tool, "");
        fake_off.push_exit(tool, 1, "", "");
        fake_off.push_ok(tool, "");
    }
    fake_off.push_ok("hostapd_cli", "OK\n");

    apply_ap_isolation(
        &BinRunner::new("/nonexistent").with_runner(fake_off.clone()),
        "/ctrl",
        false,
    )
    .await
    .unwrap();
    let off_calls = fake_off.calls();
    assert!(off_calls.iter().any(|c| c.exe.ends_with("iptables")
        && c.args
            == [
                "-w",
                "5",
                "-D",
                AP_ISOLATE_CHAIN,
                "-i",
                "ap0",
                "-o",
                "ap0",
                "-j",
                "DROP"
            ]));
    assert!(off_calls
        .iter()
        .any(|c| c.exe.ends_with("ip6tables") && c.args == ["-w", "5", "-X", AP_ISOLATE_CHAIN]));
    assert!(off_calls.iter().any(|c| c.exe.ends_with("hostapd_cli")
        && c.args == ["-p", "/ctrl", "-i", "ap0", "set", "ap_isolate", "0"]));
}

#[test]
fn maps_kte_softap_hostapd_oneshot_properties_for_all_bands() {
    let mut cfg = default_softap_config();
    cfg.ap_isolate = true;
    cfg.band = SoftApBand::FiveGhz;
    cfg.hw_mode = SoftApHwMode::Mode11ac;
    cfg.channel_width = SoftApChannelWidth::Mhz40;
    assert_eq!(
        kte_softap_hostapd_props(&cfg),
        vec![
            ("kte.softap.ap_isolate", "1"),
            ("kte.softap.force_band", "2"),
            ("kte.softap.hw_mode", "12"),
            ("kte.softap.channel_width", "2"),
        ]
    );

    cfg.ap_isolate = false;
    cfg.band = SoftApBand::TwoFourGhz;
    cfg.hw_mode = SoftApHwMode::Mode11n;
    cfg.channel_width = SoftApChannelWidth::Auto;
    assert_eq!(
        kte_softap_hostapd_props(&cfg),
        vec![
            ("kte.softap.ap_isolate", "0"),
            ("kte.softap.force_band", "1"),
            ("kte.softap.hw_mode", "8"),
            ("kte.softap.channel_width", "4"),
        ]
    );

    cfg.band = SoftApBand::Dual;
    assert_eq!(
        kte_softap_hostapd_props(&cfg),
        vec![("kte.softap.ap_isolate", "0")]
    );
}

#[test]
fn mt6635_country_parse_and_ram_only_apply_updates_country_and_driver() {
    assert_eq!(
        parse_mt6635_country_proc("Current Country Code: 12336\n").as_deref(),
        Some("00")
    );
    assert_eq!(
        parse_mt6635_country_proc("Current Country Code: 18507\n").as_deref(),
        Some("HK")
    );
    assert_eq!(
        parse_mt6635_country_proc("Current Country Code: 21843").as_deref(),
        Some("US")
    );
    assert_eq!(parse_mt6635_country_proc("hk\n").as_deref(), Some("HK"));

    let dir = tempfile::tempdir().unwrap();
    let lock = std::sync::Mutex::new(());
    let driver = dir.path().join("driver");
    assert!(!apply_mt6635_country(dir.path(), &driver, &lock, "HK").unwrap());
    assert!(apply_mt6635_country(dir.path(), &driver, &lock, "00").is_err());

    std::fs::write(dir.path().join("country"), "Current Country Code: 12336\n").unwrap();
    std::fs::write(&driver, "").unwrap();
    assert!(apply_mt6635_country(dir.path(), &driver, &lock, "hk").unwrap());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("country")).unwrap(),
        "HK\n"
    );
    assert_eq!(std::fs::read_to_string(&driver).unwrap(), "COUNTRY HK");
}

#[test]
fn mt6635_perf_mode_toggles_auto_perf_cfg_safely_in_ram() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!apply_mt6635_perf_mode(dir.path(), true).unwrap());

    let node = dir.path().join("autoPerfCfg");
    std::fs::write(&node, "").unwrap();
    assert!(apply_mt6635_perf_mode(dir.path(), true).unwrap());
    assert_eq!(std::fs::read_to_string(&node).unwrap(), "ForceEnable:1\n");
    assert!(apply_mt6635_perf_mode(dir.path(), false).unwrap());
    assert_eq!(std::fs::read_to_string(&node).unwrap(), "ForceEnable:0\n");
}

#[test]
fn five_ghz_chan_switch_and_vht_recovery_preserve_80211ac_alongside_80211ax() {
    let args_161 = build_chan_switch_args(
        "/ctrl",
        "5",
        161,
        5805,
        SoftApChannelWidth::Auto,
        SoftApHwMode::Auto,
    );
    assert_eq!(
        args_161,
        vec![
            "-p",
            "/ctrl",
            "-i",
            "ap0",
            "chan_switch",
            "5",
            "5805",
            "center_freq1=5775",
            "bandwidth=80",
            "sec_channel_offset=-1",
            "ht",
            "vht",
        ]
    );

    let args_36_40 = build_chan_switch_args(
        "/ctrl",
        "5",
        36,
        5180,
        SoftApChannelWidth::Mhz40,
        SoftApHwMode::Mode11ac,
    );
    assert!(args_36_40.contains(&"center_freq1=5190".to_string()));
    assert!(args_36_40.contains(&"bandwidth=40".to_string()));
    assert!(args_36_40.contains(&"sec_channel_offset=1".to_string()));
    assert!(args_36_40.contains(&"vht".to_string()));

    let args_11n = build_chan_switch_args(
        "/ctrl",
        "5",
        149,
        5745,
        SoftApChannelWidth::Auto,
        SoftApHwMode::Mode11n,
    );
    assert!(args_11n.contains(&"bandwidth=40".to_string()));
    assert!(!args_11n.contains(&"vht".to_string()));

    let mut cfg = default_softap_config();
    cfg.enabled = true;
    cfg.band = SoftApBand::FiveGhz;
    cfg.hw_mode = SoftApHwMode::Auto;

    let broken =
        "state=ENABLED\nchannel=161\nfreq=5805\nieee80211n=1\nieee80211ac=0\nieee80211ax=1\n";
    assert_eq!(
        hostapd_5ghz_vht_recovery_target(broken, &cfg),
        Some((161, 5805))
    );

    let healthy =
        "state=ENABLED\nchannel=161\nfreq=5805\nieee80211n=1\nieee80211ac=1\nieee80211ax=1\n";
    assert_eq!(hostapd_5ghz_vht_recovery_target(healthy, &cfg), None);

    let minimal = "state=ENABLED\nchannel=149\nmax_txpower=20\n";
    assert_eq!(hostapd_5ghz_vht_recovery_target(minimal, &cfg), None);

    cfg.hw_mode = SoftApHwMode::Mode11n;
    assert_eq!(hostapd_5ghz_vht_recovery_target(broken, &cfg), None);

    cfg.hw_mode = SoftApHwMode::Mode11ax;
    let entries =
        mt6635_wlan_cfg_entries(SoftApBand::FiveGhz, SoftApChannelWidth::Auto, cfg.hw_mode);
    assert!(entries.contains(&("Ap5gBw", "2")));
    assert!(entries.contains(&("ApHT", "1")));
    assert!(entries.contains(&("ApVHT", "1")));
    assert!(entries.contains(&("ApHE", "1")));
    assert!(kte_softap_hostapd_props(&cfg).contains(&("kte.softap.hw_mode", "13")));
}
