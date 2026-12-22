use linklan_modem::parser::{
    encode_e5gopt, format_emmchlck_set, parse_e5gopt, parse_ecsq, parse_ecsq_with_rat,
    parse_emmchlck, resolve_active_rat, ActiveRat,
};
use linklan_modem::rf_parsers::parse_clmutt_thermal;
use linklan_types::{CellLockRat, CellLockRequest, NrMode};
use proptest::prelude::*;

fn nr_mode_strategy() -> impl Strategy<Value = NrMode> {
    prop_oneof![
        Just(NrMode::LteOnly),
        Just(NrMode::SaOnly),
        Just(NrMode::NsaOnly),
        Just(NrMode::SaNsa),
        Just(NrMode::LteUmts),
        Just(NrMode::UmtsOnly),
    ]
}

fn cell_lock_rat_strategy() -> impl Strategy<Value = CellLockRat> {
    prop_oneof![
        Just(CellLockRat::Gsm),
        Just(CellLockRat::Umts),
        Just(CellLockRat::Lte),
        Just(CellLockRat::Nr),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, .. ProptestConfig::default() })]

    /// Commit e2cd7a3 (#78): +ECSQ must gate RAT selection on active +EGREG/+C5GREG state
    /// so stale NR (32768) rows cannot override active LTE (4096/8192), and LTE-CA (8192)
    /// must always be recognized as LTE rather than No Service.
    #[test]
    fn prop_ecsq_gates_stale_nr_when_egreg_is_lte_and_recognizes_lte_ca_8192(
        egreg_stat in prop_oneof![Just(1u8), Just(5u8)],
        lte_eact in prop_oneof![Just(4096u32), Just(8192u32)],
        unreg_c5g_stat in prop_oneof![Just(0u8), Just(2u8), Just(3u8), Just(4u8)],
        lte_rsrp_qdb in -520i32..=-240i32,
        lte_rsrq_qdb in -80i32..=-12i32,
        lte_sinr_qdb in -40i32..=120i32,
        lte_rssi_qdb in -440i32..=-160i32,
        nr_rsrp_qdb in -520i32..=-240i32,
        nr_rsrq_qdb in -80i32..=-12i32,
        nr_sinr_qdb in -40i32..=120i32,
        nr_rssi_qdb in -440i32..=-160i32,
        nr_first in any::<bool>(),
    ) {
        let egreg = format!("+EGREG: 3,{egreg_stat},\"0001\",\"00000101\",{lte_eact},0,0,0,0,0");
        let c5greg = format!("+C5GREG: 3,{unreg_c5g_stat}");
        let active_rat = resolve_active_rat(Some(&egreg), Some(&c5greg));
        prop_assert_eq!(active_rat, Some(ActiveRat::Lte));

        let lte_line = format!(
            "+ECSQ: 18,99,{lte_rssi_qdb},0,0,{lte_rsrq_qdb},{lte_rsrp_qdb},{lte_eact},{lte_sinr_qdb},66"
        );
        let nr_line = format!(
            "+ECSQ: 25,99,{nr_rssi_qdb},0,0,{nr_rsrq_qdb},{nr_rsrp_qdb},32768,{nr_sinr_qdb},78"
        );
        let ecsq_both = if nr_first {
            format!("{nr_line}\r\n{lte_line}\r\nOK\r\n")
        } else {
            format!("{lte_line}\r\n{nr_line}\r\nOK\r\n")
        };

        let gated = parse_ecsq_with_rat(&ecsq_both, active_rat);
        prop_assert_eq!(gated.network_mode, "LTE");
        prop_assert!((gated.rsrp - (lte_rsrp_qdb as f64 / 4.0)).abs() < 1e-6);
        prop_assert!((gated.rsrq - (lte_rsrq_qdb as f64 / 4.0)).abs() < 1e-6);
        prop_assert!((gated.sinr - (lte_sinr_qdb as f64 / 4.0)).abs() < 1e-6);
        prop_assert!((gated.rssi - (lte_rssi_qdb as f64 / 4.0)).abs() < 1e-6);

        // LTE-CA (ACT 8192) alone must never fall through to "No Service" even without RAT hint.
        let lte_ca_only = format!(
            "+ECSQ: 18,99,{lte_rssi_qdb},0,0,{lte_rsrq_qdb},{lte_rsrp_qdb},8192,{lte_sinr_qdb},66\r\nOK\r\n"
        );
        let ca_metrics = parse_ecsq(&lte_ca_only);
        prop_assert_eq!(ca_metrics.network_mode, "LTE");
        prop_assert!((ca_metrics.rsrp - (lte_rsrp_qdb as f64 / 4.0)).abs() < 1e-6);
    }

    /// Commit b28fac7 (#118): MediaTek clmutt thermal procfs nodes emit -1 (or negative values)
    /// when inactive; signed parsing must clamp <= 0 to 0 / unthrottled and never strip '-'
    /// into a positive throttle level.
    #[test]
    fn prop_clmutt_negative_values_are_always_unthrottled_and_nonneg_preserved(
        neg_lte in -500i32..=-1i32,
        neg_nr in -500i32..=-1i32,
        neg_flag in -100i32..=0i32,
        pos_lte in 0u8..=200u8,
        pos_nr in 0u8..=200u8,
        use_labeled in any::<bool>(),
    ) {
        let neg_cooler = if use_labeled {
            format!("[MUTT_LTE] = {neg_lte}\n[MUTT_NR] = {neg_nr}\n")
        } else {
            format!("{neg_lte} {neg_nr}\n")
        };
        let neg_tx = format!("lte:{neg_lte}, nr:{neg_nr}");
        let neg_flag_str = format!("{neg_flag}\n");
        let idle = parse_clmutt_thermal(
            Some(&neg_cooler),
            Some(&neg_flag_str),
            Some(&neg_flag_str),
            Some(&neg_tx),
            Some(&neg_flag_str),
        );
        prop_assert_eq!(idle.cooler_level_lte, 0);
        prop_assert_eq!(idle.cooler_level_nr, 0);
        prop_assert_eq!(idle.tx_backoff_lte_db, 0);
        prop_assert_eq!(idle.tx_backoff_nr_db, 0);
        prop_assert!(!idle.scg_off);
        prop_assert!(!idle.ca_throttled);
        prop_assert!(!idle.pa_throttled);
        prop_assert!(!idle.is_throttled());

        let pos_cooler = if use_labeled {
            format!("[MUTT_LTE] = {pos_lte}\n[MUTT_NR] = {pos_nr}\n")
        } else {
            format!("{pos_lte} {pos_nr}\n")
        };
        let active = parse_clmutt_thermal(Some(&pos_cooler), None, None, None, None);
        prop_assert_eq!(active.cooler_level_lte, pos_lte);
        prop_assert_eq!(active.cooler_level_nr, pos_nr);
        prop_assert_eq!(active.is_throttled(), pos_lte > 0 || pos_nr > 0);
    }

    /// Commit 985927c (#112): LA7-5G MediaTek AT+E5GOPT bitmask uses bit 0 = 1 (NR option flag),
    /// bit 1 = 2 (SA), bit 2 = 4 (NSA): 1=LTE-only, 3=SA-only, 5=NSA-only, 7=SA+NSA.
    #[test]
    fn prop_e5gopt_bitmask_parity_and_roundtrip(
        mode in nr_mode_strategy(),
        prefix_noise in "[A-Za-z0-9 :_]{0,16}",
        upper_cmd in any::<bool>(),
    ) {
        let code = encode_e5gopt(mode);
        // Bit 0 (NR option flag) is always set on LA7-5G.
        prop_assert_eq!(code & 1, 1);
        let sa_bit = (code & 2) != 0;
        let nsa_bit = (code & 4) != 0;
        match mode {
            NrMode::SaNsa => {
                prop_assert!(sa_bit && nsa_bit);
                prop_assert_eq!(code, 7);
            }
            NrMode::SaOnly => {
                prop_assert!(sa_bit && !nsa_bit);
                prop_assert_eq!(code, 3);
            }
            NrMode::NsaOnly => {
                prop_assert!(!sa_bit && nsa_bit);
                prop_assert_eq!(code, 5);
            }
            NrMode::LteOnly | NrMode::LteUmts | NrMode::UmtsOnly => {
                prop_assert!(!sa_bit && !nsa_bit);
                prop_assert_eq!(code, 1);
            }
        }

        let tag = if upper_cmd { "+E5GOPT:" } else { "+e5gopt:" };
        let raw = format!("{prefix_noise}\r\n{tag} {code}\r\nOK\r\n");
        let parsed = parse_e5gopt(&raw);
        let expected_mode = match mode {
            NrMode::LteUmts | NrMode::UmtsOnly => NrMode::LteOnly,
            other => other,
        };
        prop_assert_eq!(parsed, Some((code, expected_mode)));
    }

    /// Commit 376e290 (#116): MT6877 AT+EMMCHLCK RAT codes are 0=GSM, 2=UMTS, 7=LTE, 11=NR;
    /// formatting and parsing must round-trip losslessly, and unknown RAT codes must decode
    /// to None instead of fabricating Lte/Nr.
    #[test]
    fn prop_emmchlck_mt6877_rat_roundtrip_and_unknown_rat_rejection(
        rat in cell_lock_rat_strategy(),
        arfcn in 1u32..=1_000_000u32,
        pci in prop::option::of(0u32..=1007u32),
        lock_mode in prop_oneof![Just(0u8), Just(3u8)],
        gsm1900 in any::<bool>(),
        unknown_rat in (0u8..=255u8).prop_filter("non-MT6877 RAT", |r| !matches!(r, 0 | 2 | 7 | 11)),
    ) {
        let req = CellLockRequest {
            rat,
            arfcn,
            pci,
            lock_mode,
            gsm1900,
        };
        let expected_code = match rat {
            CellLockRat::Gsm => 0u8,
            CellLockRat::Umts => 2u8,
            CellLockRat::Lte => 7u8,
            CellLockRat::Nr => 11u8,
        };
        let effective_pci = pci.unwrap_or(0);
        let cmd = format_emmchlck_set(&req);
        if lock_mode == 3 && pci.is_none() {
            prop_assert!(cmd.is_err());
        } else {
            let cmd = cmd.expect("valid CellLockRequest must format");
            let payload = cmd
                .strip_prefix("AT+EMMCHLCK=")
                .expect("must start with AT+EMMCHLCK=");
            let parts: Vec<&str> = payload.split(',').collect();
            prop_assert_eq!(parts[1].parse::<u8>().ok(), Some(expected_code));

            let resp = format!("+EMMCHLCK: {payload}\r\nOK\r\n");
            let parsed = parse_emmchlck(&resp).expect("formatted response must parse");
            prop_assert!(parsed.locked);
            prop_assert_eq!(parsed.rat, Some(rat));
            prop_assert_eq!(parsed.arfcn, Some(arfcn));
            prop_assert_eq!(parsed.pci, Some(effective_pci));
            prop_assert_eq!(parsed.lock_mode, Some(lock_mode));
            prop_assert_eq!(parsed.gsm1900, Some(gsm1900));
        }

        let unknown_resp = format!("+EMMCHLCK: 1,{unknown_rat},0,{arfcn},42,3\r\nOK\r\n");
        let parsed_unknown = parse_emmchlck(&unknown_resp).expect("unknown RAT still parses state");
        prop_assert!(parsed_unknown.locked);
        prop_assert_eq!(parsed_unknown.rat, None);
    }
}
