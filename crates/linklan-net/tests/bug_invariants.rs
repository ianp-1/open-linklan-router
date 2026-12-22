use linklan_net::clients_parse::{parse_hostapd_status, parse_wlan_sta_stats_rssi};
use linklan_net::vpn_config::WireGuardConfig;
use linklan_types::ClientConnection;
use proptest::prelude::*;

fn valid_wg_b64_key() -> String {
    // Synthetic 32-byte key (zeroed + index marker), never a real credential.
    "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_string()
}

fn valid_5ghz_channel_freq() -> impl Strategy<Value = (u16, u32)> {
    prop_oneof![
        Just((36u16, 5180u32)),
        Just((40, 5200)),
        Just((44, 5220)),
        Just((48, 5240)),
        Just((149, 5745)),
        Just((153, 5765)),
        Just((157, 5785)),
        Just((161, 5805)),
        Just((165, 5825)),
    ]
}

fn valid_2g4_channel_freq() -> impl Strategy<Value = (u16, u32)> {
    (1u16..=14u16).prop_map(|ch| {
        let freq = if ch == 14 {
            2484
        } else {
            2407 + u32::from(ch) * 5
        };
        (ch, freq)
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, .. ProptestConfig::default() })]

    /// Commit f20353d (#77): MediaTek GET_STA_STATISTICS RSSI parser must accept finite
    /// negative dBm values strictly within (-105, 0) regardless of surrounding counters or
    /// whitespace/casing, and reject sentinels (0, >= 0, <= -105) or missing STa Stat headers.
    #[test]
    fn prop_wlan_sta_stats_rssi_bounds_and_sentinel_rejection(
        valid_rssi in -104i32..=-1i32,
        invalid_low in -300i32..=-105i32,
        invalid_high in 0i32..=200i32,
        tx_total in 0u64..=10_000_000u64,
        link_speed in 6u32..=2400u32,
        pad_spaces in 1usize..=8usize,
        lowercase_key in any::<bool>(),
    ) {
        let pad = " ".repeat(pad_spaces);
        let key = if lowercase_key { "rssi" } else { "RSSI" };

        let good_payload = format!(
            "STa Stat:\nTx total cnt{pad}= {tx_total}\n{key}{pad}= {valid_rssi}\nLinkSpeed{pad}= {link_speed}\n"
        );
        prop_assert_eq!(parse_wlan_sta_stats_rssi(&good_payload), Some(f64::from(valid_rssi)));

        let too_low = format!("STa Stat:\n{key}{pad}= {invalid_low}\n");
        prop_assert_eq!(parse_wlan_sta_stats_rssi(&too_low), None);

        let too_high = format!("STa Stat:\n{key}{pad}= {invalid_high}\n");
        prop_assert_eq!(parse_wlan_sta_stats_rssi(&too_high), None);

        let no_header = format!("No STA Stat:\n{key}{pad}= {valid_rssi}\n");
        prop_assert_eq!(parse_wlan_sta_stats_rssi(&no_header), None);
    }

    /// Commit 985927c (#112): WireGuardConfig::render_wg_conf_with_fwmark must emit
    /// `FwMark = 0x<hex>` strictly inside [Interface] (before [Peer]) whenever Some(mark)
    /// is passed, and omit FwMark when None.
    #[test]
    fn prop_wireguard_render_fwmark_section_placement(
        fwmark in 1u32..=u32::MAX,
        port in 1024u16..=65535u16,
        keepalive in prop::option::of(5u16..=120u16),
    ) {
        let cfg = WireGuardConfig {
            interface_name: "wg0".into(),
            private_key: valid_wg_b64_key(),
            addresses: vec!["198.51.100.2/32".into()],
            dns: vec!["198.51.100.1".into()],
            mtu: 1420,
            peer_public_key: valid_wg_b64_key(),
            preshared_key: None,
            endpoint: format!("203.0.113.10:{port}"),
            allowed_ips: vec!["0.0.0.0/0".into()],
            persistent_keepalive: keepalive,
        };

        let with_mark = cfg.render_wg_conf_with_fwmark(Some(fwmark));
        let expected_line = format!("FwMark = 0x{fwmark:x}");
        let mark_pos = with_mark.find(&expected_line);
        let iface_pos = with_mark.find("[Interface]");
        let peer_pos = with_mark.find("[Peer]");
        prop_assert!(mark_pos.is_some(), "missing {expected_line} in:\n{with_mark}");
        prop_assert!(iface_pos.unwrap() < mark_pos.unwrap());
        prop_assert!(mark_pos.unwrap() < peer_pos.unwrap());

        let without_mark = cfg.render_wg_conf();
        prop_assert!(!without_mark.contains("FwMark"));
    }

    /// Commit 20db0a9 (#145): parse_hostapd_status must never fabricate channel 149 / 5 GHz
    /// when channel= or freq= is omitted; 2.4 GHz channel-only input must stay Wifi2g4,
    /// freq-only input must derive the exact IEEE channel, and missing fields leave channel_label empty.
    #[test]
    fn prop_hostapd_status_never_fabricates_channel_149(
        (ch24, freq24) in valid_2g4_channel_freq(),
        (ch5, freq5) in valid_5ghz_channel_freq(),
        extra_key in "[a-z_]{3,12}",
        extra_val in "[a-z0-9_-]{1,12}",
    ) {
        // Channel-only 2.4 GHz must NOT inherit a hardcoded freq=5745 -> 5 GHz.
        let only_ch24 = parse_hostapd_status(&format!("state=ENABLED\nchannel={ch24}\n"));
        prop_assert_eq!(only_ch24.connection, ClientConnection::Wifi2g4);
        prop_assert_eq!(only_ch24.channel_label, format!("{ch24} (2.4 GHz)"));

        // Freq-only 2.4 GHz must derive the exact channel and NOT inherit hardcoded channel=149.
        let only_freq24 = parse_hostapd_status(&format!("state=ENABLED\nfreq={freq24}\n"));
        prop_assert_eq!(only_freq24.connection, ClientConnection::Wifi2g4);
        prop_assert_eq!(only_freq24.channel_label, format!("{ch24} (2.4 GHz)"));

        // Freq-only 5 GHz must derive the exact 5 GHz channel (not always 149).
        let only_freq5 = parse_hostapd_status(&format!("state=ENABLED\nfreq={freq5}\n"));
        prop_assert_eq!(only_freq5.connection, ClientConnection::Wifi5g);
        prop_assert_eq!(only_freq5.channel_label, format!("{ch5} (5 GHz)"));

        // Unrelated or zeroed fields must never fabricate channel 149.
        let safe_key = if extra_key == "channel" || extra_key == "freq" {
            "ssid_state"
        } else {
            extra_key.as_str()
        };
        let empty = parse_hostapd_status(&format!("{safe_key}={extra_val}\nchannel=0\nfreq=0\n"));
        prop_assert_eq!(empty.channel_label, "");
    }
}
