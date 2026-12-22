use super::*;
use proptest::prelude::*;

#[test]
fn parses_ecsq_ecell_cops_reg_epbseh_cgcontrdp_and_denylist() {
    let m = parse_ecsq("\r\n+ECSQ: 19,55,-302,1,1,-42,-344,4096,23,28\r\n+ECSQ: 58,57,-341,1,1,-57,-398,32768,13,78,32767,32767,32767\r\nOK\r\n");
    assert_eq!(
        (
            m.primary_band.as_str(),
            m.ca_summary.as_str(),
            m.network_mode.as_str(),
            m.rsrp
        ),
        ("B28", "B28 + n78", "5G NSA", -99.5)
    );
    assert_eq!(
        parse_ecell("+ECELL: 3,4,\"01\",\"01\",001,01,101,0,0,0,0,0,0,,0,300").pci,
        Some(101)
    );
    assert_eq!(
        parse_cops_current("+COPS: 0,2,\"00101\",13"),
        Some(("00101".into(), Some(13)))
    );
    assert_eq!(
        parse_reg_state("+EGREG: 3,1,\"01\",\"01\",8192,0", "+EGREG:"),
        Some((1, Some(8192)))
    );
    assert_eq!(parse_reg_state("+C5GREG: 0", "+C5GREG:"), Some((0, None)));

    let masks = parse_epbseh_read("+EPBSEH: \"00000002\",\"00000091\",\"880800D5000007A0\",\"080800D5000001A000003000\",\"080000D50000008000003000\"").unwrap();
    let nums: Vec<u32> = decode_band_mask(&masks.nr_mask, "n", &masks.nr_mask)
        .iter()
        .map(|b| b.band)
        .collect();
    assert!(
        nums.contains(&77)
            && nums.contains(&78)
            && encode_band_mask(&nums, 3).unwrap() == masks.nr_mask
    );

    let pdns = parse_cgcontrdp("+CGCONTRDP: 0,0,\"internet\",\"203.0.113.10\",\"\",\"198.51.100.1\",\"\"\n+CGCONTRDP: 1,0,\"ims\",\"32.1.13.184.0.0.0.0.0.0.0.0.0.0.0.1\",\"\",\"\",\"\"");
    assert_eq!(
        pdns[1].ipv6_dotted_raw.as_deref(),
        Some("32.1.13.184.0.0.0.0.0.0.0.0.0.0.0.1")
    );
    assert_eq!(
        pdns[1].local_ip,
        Some(IpAddr::V6(Ipv6Addr::from([
            32, 1, 13, 184, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1
        ])))
    );

    assert!(
        is_at_denylisted("at+egmr=1,7,\"0\"")
            && is_at_denylisted("AT+EMACW")
            && is_at_denylisted("AT+EIMEI")
            && is_at_denylisted("AT+EUSBMODE=1")
            && is_at_denylisted("AT+X=\"WIFIPA=a\"")
            && !is_at_denylisted("AT+ECSQ")
    );
    assert_eq!(
        parse_cops_scan("+COPS: (2,\"TestNet\",\"TEST\",\"00101\",13)")[0].rat,
        "5G_NSA"
    );
    assert_eq!(
        parse_emmchlck("+EMMCHLCK: 1,7,0,300,42,3").unwrap().pci,
        Some(42)
    );
    assert_eq!(
        parse_cusd("+CUSD: 0,\"Balance: 10.00\",15")
            .unwrap()
            .response,
        "Balance: 10.00"
    );
    assert_eq!(
        parse_ecbandcfg("+ECBANDCFG:0x1,0x1,"),
        Some(("0x1".into(), "0x1".into()))
    );

    // M04: MTK 32767 sentinel in active RSRP/RSRQ/SINR/RSSI columns must map to 0.0 / None.
    let sentinel = parse_ecsq("+ECSQ: 19,55,32767,1,1,32767,32767,4096,32767,28\r\nOK\r\n");
    assert_eq!(
        (sentinel.rsrp, sentinel.rsrq, sentinel.sinr, sentinel.rssi),
        (0.0, 0.0, 0.0, 0.0)
    );
    assert_eq!((sentinel.lte_rsrp, sentinel.lte_sinr), (None, None));

    // M05: Roaming 5G SA (+C5GREG: 2,5) and roaming LTE (+EGREG: 2,5) must resolve active RAT.
    assert_eq!(
        resolve_active_rat(None, Some("+C5GREG: 2,5,\"01\",\"01\",32768")),
        Some(ActiveRat::NrSa)
    );
    assert_eq!(
        resolve_active_rat(Some("+EGREG: 2,5,\"01\",\"01\",4096,0"), None),
        Some(ActiveRat::Lte)
    );
}

proptest! {
    #[test]
    fn prop_16_octet_ipv6_roundtrips(octets in proptest::array::uniform16(0u8..=255u8)) {
        let dotted = octets.iter().map(u8::to_string).collect::<Vec<_>>().join(".");
        let (ip, raw) = parse_mtk_dotted_ip(&dotted).unwrap();
        prop_assert_eq!(ip, IpAddr::V6(Ipv6Addr::from(octets)));
        prop_assert_eq!(raw, Some(dotted));
    }

    #[test]
    fn prop_band_mask_roundtrips(bands in prop::collection::btree_set(1u32..=96u32, 0..16)) {
        let list: Vec<u32> = bands.into_iter().collect();
        let enc = encode_band_mask(&list, 3).unwrap();
        let dec: Vec<u32> = decode_band_mask(&enc, "n", &enc).into_iter().map(|b| b.band).collect();
        prop_assert_eq!(dec, list);
    }

    #[test]
    fn prop_parsers_never_panic(s in ".*") {
        let _ = (
            parse_ecsq(&s),
            parse_ecell(&s),
            parse_ecell_full(&s),
            parse_ecainfo(&s),
            parse_ecasw(&s),
            parse_elce(&s),
            parse_egmc_endc(&s),
            parse_clmutt_thermal(Some(&s), Some(&s), Some(&s), Some(&s), Some(&s)),
            parse_cops_scan(&s),
            parse_cgcontrdp(&s),
        );
    }
}

#[test]
fn auto_selects_loaded_esim_slot() {
    assert_eq!(select_loaded_sim_slot("ABSENT,LOADED", 0), Some(1));
    assert_eq!(select_loaded_sim_slot("ABSENT,LOADED", 1), None);
    assert_eq!(select_loaded_sim_slot("LOADED,ABSENT", 0), None);
    assert_eq!(select_loaded_sim_slot("ABSENT,ABSENT", 0), None);
}

#[test]
fn extracts_carrier_name_by_slot() {
    assert_eq!(extract_slot_prop(",Club", 1).as_deref(), Some("Club"));
    assert_eq!(extract_slot_prop(",Club", 0), None);
    assert_eq!(
        extract_slot_prop("TestNet,AltNet", 0).as_deref(),
        Some("TestNet")
    );
}

#[test]
fn prefers_alpha_prop_over_numeric_cops_and_parses_settings_and_ip() {
    assert_eq!(
        select_carrier_name(Some("45400".into()), ",Club", "", 1).as_deref(),
        Some("Club")
    );
    assert_eq!(
        select_carrier_name(Some("45400".into()), "", "", 1).as_deref(),
        Some("45400")
    );
    assert_eq!(
        select_carrier_name(Some("TestCarrier".into()), ",Club", "", 1).as_deref(),
        Some("TestCarrier")
    );
    assert_eq!(parse_android_bool_setting("1\n"), Some(true));
    assert_eq!(parse_android_bool_setting("0"), Some(false));
    assert_eq!(parse_android_bool_setting("null\n"), None);
    assert_eq!(
        parse_ip_addr_show(
            "3: ccmni1    inet 10.169.10.2/8 scope global ccmni1\\       valid_lft forever\n"
        )
        .as_deref(),
        Some("10.169.10.2")
    );
    assert_eq!(
        parse_ip_addr_show("2: ccmni0    inet6 fe80::1/64 scope link\n"),
        None
    );
}

#[test]
fn resolves_active_rat_from_egreg_and_c5greg() {
    assert_eq!(
        resolve_active_rat(
            Some("+EGREG: 3,1,\"0001\",\"00000101\",4096,0,0,0,0,0"),
            None
        ),
        Some(ActiveRat::Lte)
    );
    assert_eq!(
        resolve_active_rat(
            Some("+EGREG: 3,1,\"0001\",\"00000101\",8192,0,0,0,0,0"),
            None
        ),
        Some(ActiveRat::Lte)
    );
    assert_eq!(
        resolve_active_rat(
            Some("+EGREG: 3,1,\"0001\",\"00000101\",16384,0,0,0,0,0"),
            None
        ),
        Some(ActiveRat::NrNsa)
    );
    assert_eq!(
        resolve_active_rat(
            Some("+EGREG: 3,5,\"0001\",\"00000101\",16384,0,0,0,0,0"),
            None
        ),
        Some(ActiveRat::NrNsa)
    );
    assert_eq!(
        resolve_active_rat(
            Some("+EGREG: 3,1,\"0001\",\"00000101\",32768,0,0,0,0,0"),
            None
        ),
        Some(ActiveRat::NrSa)
    );
    assert_eq!(
        resolve_active_rat(
            Some("+EGREG: 3,1,\"0001\",\"00000101\",256,0,0,0,0,0"),
            None
        ),
        Some(ActiveRat::Legacy)
    );
    assert_eq!(
        resolve_active_rat(Some("+EGREG: 3,0"), Some("+C5GREG: 0")),
        None
    );
    assert_eq!(
        resolve_active_rat(
            Some("+EGREG: 3,0"),
            Some("+C5GREG: 2,1,\"0001\",\"00000101\",11")
        ),
        Some(ActiveRat::NrSa)
    );
}

#[test]
fn parse_ecsq_with_rat_gates_stale_rows_and_accepts_lte_ca_eact() {
    let dual = concat!(
        "\r\n+ECSQ: 21,60,-284,1,1,-37,-321,4096,130,7\r\n",
        "+ECSQ: 57,44,-391,1,1,-60,-451,32768,21,78,32767,32767,32767\r\n",
        "+ECSQ: 0,0,0,0,0,0,0,256,0,0\r\n",
        "+ECSQ: 0,0,0,0,0,0,0,512,0,0\r\nOK\r\n"
    );

    let lte = parse_ecsq_with_rat(dual, Some(ActiveRat::Lte));
    assert_eq!(lte.network_mode, "LTE");
    assert_eq!(lte.primary_band, "B7");
    assert_eq!(lte.ca_summary, "B7");
    assert_eq!(
        (lte.rsrp, lte.sinr, lte.rsrq, lte.rssi),
        (-80.25, 32.5, -9.25, -71.0)
    );

    let nsa = parse_ecsq_with_rat(dual, Some(ActiveRat::NrNsa));
    assert_eq!(nsa.network_mode, "5G NSA");
    assert_eq!(nsa.primary_band, "B7");
    assert_eq!(nsa.ca_summary, "B7 + n78");
    assert_eq!(
        (nsa.rsrp, nsa.sinr, nsa.rsrq, nsa.rssi),
        (-112.75, 5.25, -15.0, -97.75)
    );

    let sa = parse_ecsq_with_rat(dual, Some(ActiveRat::NrSa));
    assert_eq!(sa.network_mode, "5G SA");
    assert_eq!(sa.primary_band, "n78");
    assert_eq!(sa.ca_summary, "n78");
    assert_eq!(
        (sa.rsrp, sa.sinr, sa.rsrq, sa.rssi),
        (-112.75, 5.25, -15.0, -97.75)
    );

    let with_umts = concat!(
        "\r\n+ECSQ: 21,60,-284,1,1,-37,-321,4096,130,7\r\n",
        "+ECSQ: 57,44,-391,1,1,-60,-451,32768,21,78,32767,32767,32767\r\n",
        "+ECSQ: 10,20,-340,1,1,-40,-360,256,12,1\r\nOK\r\n"
    );
    let legacy = parse_ecsq_with_rat(with_umts, Some(ActiveRat::Legacy));
    assert_eq!(legacy.network_mode, "3G");
    assert_eq!(legacy.primary_band, "B1");

    let lte_ca_row = parse_ecsq_with_rat(
        "\r\n+ECSQ: 21,60,-284,1,1,-37,-321,8192,130,7\r\nOK\r\n",
        Some(ActiveRat::Lte),
    );
    assert_eq!(lte_ca_row.network_mode, "LTE");
    assert_eq!(lte_ca_row.primary_band, "B7");
    assert_eq!(lte_ca_row.rsrp, -80.25);
    assert!(lte_ca_row.lte_anchor.is_some());
    assert!(lte_ca_row.nr_leg.is_none());
    assert_eq!(lte_ca_row.lte_rsrp, Some(-80));
    assert_eq!(lte_ca_row.lte_sinr, Some(33));
    assert_eq!(lte_ca_row.nr_rsrp, None);
    assert_eq!(lte_ca_row.nr_sinr, None);
    assert_eq!((nsa.lte_rsrp, nsa.nr_rsrp), (Some(-80), Some(-113)));
    assert_eq!((nsa.lte_sinr, nsa.nr_sinr), (Some(33), Some(5)));
    assert_eq!((sa.lte_rsrp, sa.nr_rsrp), (None, Some(-113)));

    // Dual-leg NSA preserves BOTH LTE anchor and NR SCG metrics.
    assert!(nsa.lte_anchor.is_some());
    assert!(nsa.nr_leg.is_some());
    assert_eq!(nsa.lte_anchor.as_ref().unwrap().band, "B7");
    assert_eq!(nsa.lte_anchor.as_ref().unwrap().rsrp, -80.25);
    assert_eq!(nsa.nr_leg.as_ref().unwrap().band, "n78");
    assert_eq!(nsa.nr_leg.as_ref().unwrap().rsrp, -112.75);
    assert!(lte.nr_leg.is_none());
    assert!(sa.lte_anchor.is_none());
    assert!(sa.nr_leg.is_some());
}

#[test]
fn parses_ecell_full_ecainfo_ecasw_elce_egmc_and_clmutt() {
    let raw_ecell = "\r\n+ECELL: 3,4,\"00000101\",\"0001\",001,01,101,15,54,-344,-42,4,23,,0,300,4,-1,-1,-1,-1,102,0,55,-344,-44,0,20,,0,3125,4,-1,-1,-1,-1,103,0,50,-368,-54,0,8,,0,1500\r\n\r\nOK\r\n";
    let full = parse_ecell_full(raw_ecell);
    assert_eq!(full.summary.cell_count, 3);
    assert_eq!(full.summary.pci, Some(101));
    assert_eq!(full.summary.arfcn, Some(300));
    assert_eq!(full.cells.len(), 3);
    assert!(full.cells[0].serving);
    assert!(!full.cells[1].serving);
    assert!(!full.cells[2].serving);
    assert_eq!(full.cells[0].band.as_deref(), Some("B1"));
    assert_eq!(full.cells[1].band.as_deref(), Some("B7"));
    assert_eq!(full.cells[2].band.as_deref(), Some("B3"));
    assert_eq!(full.cells[0].rsrp, -86.0);
    assert_eq!(full.cells[2].rsrp, -92.0);
    assert_eq!(full.serving_cid.as_deref(), Some("00000101"));
    assert_eq!(full.serving_tac.as_deref(), Some("0001"));
    assert_eq!(full.serving_plmn.as_deref(), Some("00101"));

    let ca = parse_ecainfo("\r\n+ECAINFO: 0,100,200,0,0,0\r\n\r\nOK\r\n").unwrap();
    assert_eq!(ca.carriers_mhz, vec![10.0, 20.0]);
    assert_eq!(ca.total_bandwidth_mhz, 30.0);
    assert!(ca.ca_active);

    assert_eq!(parse_ecasw("\r\n+ECASW: 1\r\n\r\nOK\r\n"), Some(true));
    assert_eq!(parse_ecasw("\r\n+ECASW: 0\r\n\r\nOK\r\n"), Some(false));

    let elce = parse_elce("\r\n+ELCE: 0\r\n\r\nOK\r\n").unwrap();
    assert_eq!(elce.mode, 0);
    assert_eq!(elce.dl_kbps, None);

    assert_eq!(
        parse_egmc_endc("\r\n+EGMC: \"endc_deactivation\",0,0\r\n\r\nOK\r\n"),
        Some(false)
    );
    assert_eq!(
        parse_egmc_endc("\r\n+EGMC: \"endc_deactivation\",1,0\r\n\r\nOK\r\n"),
        Some(true)
    );

    let th = parse_clmutt_thermal(
        Some("lte: 1, nr: 2"),
        Some("1"),
        Some("1"),
        Some("3,6"),
        Some("0"),
    );
    assert_eq!(th.cooler_level_lte, 1);
    assert_eq!(th.cooler_level_nr, 2);
    assert_eq!(th.tx_backoff_lte_db, 3);
    assert_eq!(th.tx_backoff_nr_db, 6);
    assert!(th.scg_off);
    assert!(th.ca_throttled);
    assert!(!th.pa_throttled);
    assert!(th.is_throttled());
}

#[test]
fn clmutt_negative_one_is_inactive_not_throttled() {
    // Exact MT6877 LA7-5G /proc/driver/thermal/clmutt_* idle output.
    let idle = parse_clmutt_thermal(
        Some("cooler lv setting:\n[MUTT_LTE] = -1\n[MUTT_NR] = -1\n"),
        Some("scg off: 0\n"),
        Some("CA ctrl: 0\n"),
        Some("Reduce tx power: (unit: db)\n[MUTT_LTE] = 0\n[MUTT_NR] = 0\n"),
        Some("PA ctrl: 0\n"),
    );
    assert_eq!(idle.cooler_level_lte, 0);
    assert_eq!(idle.cooler_level_nr, 0);
    assert_eq!(idle.tx_backoff_lte_db, 0);
    assert_eq!(idle.tx_backoff_nr_db, 0);
    assert!(!idle.scg_off);
    assert!(!idle.ca_throttled);
    assert!(!idle.pa_throttled);
    assert!(!idle.is_throttled());

    // Negative flag and positional "-1,-1" must also stay unthrottled.
    let neg_positional = parse_clmutt_thermal(
        Some("-1,-1"),
        Some("-1"),
        Some("CA ctrl: -1"),
        Some("-1,0"),
        Some("0"),
    );
    assert_eq!(neg_positional.cooler_level_lte, 0);
    assert_eq!(neg_positional.cooler_level_nr, 0);
    assert!(!neg_positional.is_throttled());

    // Active MT6877 bracket format with positive NR cooler level still triggers.
    let active = parse_clmutt_thermal(
        Some("cooler lv setting:\n[MUTT_LTE] = -1\n[MUTT_NR] = 2\n"),
        Some("scg off: 0\n"),
        Some("CA ctrl: 0\n"),
        Some("Reduce tx power: (unit: db)\n[MUTT_LTE] = 0\n[MUTT_NR] = 4\n"),
        Some("PA ctrl: 0\n"),
    );
    assert_eq!(active.cooler_level_lte, 0);
    assert_eq!(active.cooler_level_nr, 2);
    assert_eq!(active.tx_backoff_lte_db, 0);
    assert_eq!(active.tx_backoff_nr_db, 4);
    assert!(active.is_throttled());
}

#[test]
fn cops_scan_rat_matches_openapi_enum() {
    let allowed = ["5G_NR", "5G_NSA", "LTE", "UMTS", "GSM", "UNKNOWN"];
    let scan = concat!(
        "+COPS: ",
        "(2,\"A\",\"A\",\"00101\",11),",
        "(1,\"B\",\"B\",\"00102\",12),",
        "(1,\"C\",\"C\",\"00103\",13),",
        "(1,\"D\",\"D\",\"00104\",7),",
        "(1,\"E\",\"E\",\"00105\",2),",
        "(1,\"F\",\"F\",\"00106\",0),",
        "(3,\"G\",\"G\",\"00107\",99)"
    );
    let nets = parse_cops_scan(scan);
    assert_eq!(nets.len(), 7);
    let rats: Vec<&str> = nets.iter().map(|n| n.rat.as_str()).collect();
    assert_eq!(
        rats,
        vec!["5G_NR", "5G_NR", "5G_NSA", "LTE", "UMTS", "GSM", "UNKNOWN"]
    );
    for rat in rats {
        assert!(allowed.contains(&rat), "unexpected rat enum: {rat}");
    }
}

#[test]
fn emmchlck_supports_all_rats_gsm1900_and_optional_pci() {
    let gsm = parse_emmchlck("+EMMCHLCK: 1,0,1,512,0,0").unwrap();
    assert_eq!(gsm.rat, Some(CellLockRat::Gsm));
    assert_eq!(gsm.gsm1900, Some(true));
    assert_eq!(gsm.arfcn, Some(512));
    assert_eq!(gsm.lock_mode, Some(0));

    let umts = parse_emmchlck("+EMMCHLCK: 1,2,0,10700,12,3").unwrap();
    assert_eq!(umts.rat, Some(CellLockRat::Umts));
    assert_eq!(umts.gsm1900, Some(false));

    let lte = parse_emmchlck("+EMMCHLCK: 1,7,0,1850,42,3").unwrap();
    assert_eq!(lte.rat, Some(CellLockRat::Lte));
    assert_eq!(lte.arfcn, Some(1850));
    assert_eq!(lte.pci, Some(42));

    let nr = parse_emmchlck("+EMMCHLCK: 1,11,0,633984,500,3").unwrap();
    assert_eq!(nr.rat, Some(CellLockRat::Nr));
    assert_eq!(nr.arfcn, Some(633984));
    assert_eq!(nr.pci, Some(500));

    let unknown_rat = parse_emmchlck("+EMMCHLCK: 1,99,0,1850,42,3").unwrap();
    assert!(unknown_rat.locked);
    assert_eq!(unknown_rat.rat, None);

    let unlocked = parse_emmchlck("+EMMCHLCK: 0").unwrap();
    assert!(!unlocked.locked);
    assert_eq!(unlocked.gsm1900, None);

    assert_eq!(
        format_emmchlck_set(&CellLockRequest {
            rat: CellLockRat::Gsm,
            arfcn: 512,
            pci: None,
            lock_mode: 0,
            gsm1900: true,
        })
        .unwrap(),
        "AT+EMMCHLCK=1,0,1,512,0,0"
    );
    assert_eq!(
        format_emmchlck_set(&CellLockRequest {
            rat: CellLockRat::Umts,
            arfcn: 10700,
            pci: Some(42),
            lock_mode: 3,
            gsm1900: false,
        })
        .unwrap(),
        "AT+EMMCHLCK=1,2,0,10700,42,3"
    );
    assert_eq!(
        format_emmchlck_set(&CellLockRequest {
            rat: CellLockRat::Lte,
            arfcn: 1850,
            pci: Some(42),
            lock_mode: 3,
            gsm1900: false,
        })
        .unwrap(),
        "AT+EMMCHLCK=1,7,0,1850,42,3"
    );
    assert_eq!(
        format_emmchlck_set(&CellLockRequest {
            rat: CellLockRat::Nr,
            arfcn: 633984,
            pci: Some(500),
            lock_mode: 3,
            gsm1900: false,
        })
        .unwrap(),
        "AT+EMMCHLCK=1,11,0,633984,500,3"
    );
    assert!(format_emmchlck_set(&CellLockRequest {
        rat: CellLockRat::Lte,
        arfcn: 300,
        pci: None,
        lock_mode: 3,
        gsm1900: false,
    })
    .is_err());
    assert!(format_emmchlck_set(&CellLockRequest {
        rat: CellLockRat::Nr,
        arfcn: 633984,
        pci: Some(1008),
        lock_mode: 0,
        gsm1900: false,
    })
    .is_err());
}

#[test]
fn erat_and_e5gopt_cover_all_nr_modes() {
    assert_eq!(encode_e5gopt(NrMode::SaNsa), 7);
    assert_eq!(encode_e5gopt(NrMode::SaOnly), 3);
    assert_eq!(encode_e5gopt(NrMode::NsaOnly), 5);
    assert_eq!(encode_e5gopt(NrMode::LteOnly), 1);
    assert_eq!(encode_e5gopt(NrMode::LteUmts), 1);
    assert_eq!(encode_e5gopt(NrMode::UmtsOnly), 1);

    assert_eq!(parse_e5gopt("+E5GOPT: 7\r\nOK"), Some((7, NrMode::SaNsa)));
    assert_eq!(parse_e5gopt("+E5GOPT: 3\r\nOK"), Some((3, NrMode::SaOnly)));
    assert_eq!(parse_e5gopt("+E5GOPT: 5\r\nOK"), Some((5, NrMode::NsaOnly)));
    assert_eq!(parse_e5gopt("+E5GOPT: 1\r\nOK"), Some((1, NrMode::LteOnly)));
    assert_eq!(parse_e5gopt("+E5GOPT: 0\r\nOK"), Some((0, NrMode::LteOnly)));

    assert_eq!(encode_erat(NrMode::SaNsa), 21);
    assert_eq!(encode_erat(NrMode::SaOnly), 21);
    assert_eq!(encode_erat(NrMode::NsaOnly), 21);
    assert_eq!(encode_erat(NrMode::LteOnly), 3);
    assert_eq!(encode_erat(NrMode::LteUmts), 5);
    assert_eq!(encode_erat(NrMode::UmtsOnly), 1);
}

#[test]
fn cops_scan_missing_act_reports_unknown_instead_of_lte() {
    let nets = parse_cops_scan("+COPS: (1,\"TestNet\",\"TEST\",\"00101\")");
    assert_eq!(nets.len(), 1);
    assert_eq!(nets[0].rat, "UNKNOWN");
    let with_lte = parse_cops_scan("+COPS: (2,\"TestNet\",\"TEST\",\"00101\",7)");
    assert_eq!(with_lte[0].rat, "LTE");
}
