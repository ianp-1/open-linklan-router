use base64::Engine;
use serde_json::json;

use super::notifications::extract_pending_notification_tlv;
use super::sgp22::{
    build_authenticate_server_tlv, build_prepare_download_tlv, check_authenticate_server_resp,
    check_es10c_result, check_prepare_download_resp, decode_b64_clean, decode_cipk_id_tlv,
    encode_cancel_session_tlv, encode_min_der_uint, extract_pir_notif_address, extract_tx_bytes,
    iccid_eq, is_cc_required, parse_profile_installation_result, parse_profile_metadata_bf25,
};
use super::smdp::{
    check_es9_status, parse_activation_code, AuthenticateClientResp, InitiateAuthResp,
};
use super::B64;
use crate::error::AppError;
use crate::modem::at_cmds::parse_sim_presence_csv;
use crate::types::EsimProfileClass;
use linklan_modem::ber::{
    decode_be_u64, encode_iccid_bcd, encode_tlv, find_child_bytes, parse_tlv,
};

#[test]
fn parses_empty_matching_id_and_whitespace_b64() {
    let a = parse_activation_code("LPA:1$smdp.example.test$").unwrap();
    assert_eq!(
        (a.smdp_address.as_str(), a.matching_id.as_str()),
        ("smdp.example.test", "")
    );
    let b = parse_activation_code("LPA:1$smdp.example.test").unwrap();
    assert_eq!(
        (b.smdp_address.as_str(), b.matching_id.as_str()),
        ("smdp.example.test", "")
    );
    let c = parse_activation_code("LPA:1$smdp.example.test$CODE-1").unwrap();
    assert_eq!(c.matching_id, "CODE-1");
    assert_eq!(
        decode_b64_clean(" A Q I \n D \r\t ", "test").unwrap(),
        vec![1, 2, 3]
    );
}

#[test]
fn builds_bf38_with_and_without_matching_id_and_cipk_variants() {
    let tx = [0x0A, 0xBC];
    let signed1 = encode_tlv(0x30, &encode_tlv(0x80, &tx));
    let sig1 = encode_tlv(0x5F37, b"SIG1");
    let cert = encode_tlv(0x30, b"CERT");

    let cipk_raw_hex = "A0112233445566778899AABBCCDDEEFF00112233";
    let cipk_tlv = encode_tlv(0x04, &hex::decode(cipk_raw_hex).unwrap());
    let cipk_tlv_b64 = B64.encode(&cipk_tlv);
    assert_eq!(decode_cipk_id_tlv(cipk_raw_hex).unwrap(), cipk_tlv);
    assert_eq!(decode_cipk_id_tlv(&cipk_tlv_b64).unwrap(), cipk_tlv);
    assert_eq!(
        decode_cipk_id_tlv(&hex::encode_upper(&cipk_tlv)).unwrap(),
        cipk_tlv
    );

    let with_mid =
        build_authenticate_server_tlv(&signed1, &sig1, &cipk_tlv_b64, &cert, "MATCH-1", None)
            .unwrap();
    let (tag, body, rest) = parse_tlv(&with_mid).unwrap();
    assert_eq!((tag, rest.is_empty()), (0xBF38, true));
    assert_eq!(find_child_bytes(body, 0x04).unwrap().len(), 20);
    assert!(find_child_bytes(body, 0x5F37).is_some());
    let a0 = find_child_bytes(body, 0xA0).unwrap();
    assert_eq!(find_child_bytes(a0, 0x80), Some(b"MATCH-1".as_slice()));
    let dev = find_child_bytes(a0, 0xA1).unwrap();
    assert_eq!(
        find_child_bytes(dev, 0x80),
        Some([0x35, 0x29, 0x06, 0x11].as_slice())
    );
    assert_eq!(find_child_bytes(dev, 0xA1), Some([].as_slice()));

    let eid_bound =
        build_authenticate_server_tlv(&signed1, &sig1, cipk_raw_hex, &cert, "", None).unwrap();
    let (_, ebody, _) = parse_tlv(&eid_bound).unwrap();
    let ea0 = find_child_bytes(ebody, 0xA0).unwrap();
    assert!(find_child_bytes(ea0, 0x80).is_none());

    assert_eq!(extract_tx_bytes(&signed1, "").unwrap(), vec![0x0A, 0xBC]);
    assert_eq!(extract_tx_bytes(&[], "ABC").unwrap(), vec![0x0A, 0xBC]);

    let auth_err = encode_tlv(0xBF38, &encode_tlv(0xA1, &encode_tlv(0x80, &[0x06])));
    assert!(check_authenticate_server_resp(&auth_err)
        .unwrap_err()
        .to_string()
        .contains("ciPKUnknown"));
}

#[test]
fn parses_bf25_and_legacy_profile_metadata_and_cc_flag() {
    let iccid = "8901000000000000001F";
    let mut bf25_body = encode_tlv(0x5A, &encode_iccid_bcd(iccid).unwrap());
    bf25_body.extend_from_slice(&encode_tlv(0x92, b"Fallback SPN"));
    bf25_body.extend_from_slice(&encode_tlv(0x95, &[0x02]));
    bf25_body.extend_from_slice(&encode_tlv(0x99, &[0x05, 0x60]));
    let bf25 = encode_tlv(0xBF25, &bf25_body);
    let parsed = parse_profile_metadata_bf25(&bf25).unwrap();
    assert_eq!(parsed.iccid, iccid);
    assert_eq!(parsed.service_provider_name, "Fallback SPN");
    assert_eq!(parsed.profile_class, Some(EsimProfileClass::Operational));
    assert_eq!(parsed.profile_policy_rules, vec!["ppr1", "ppr2"]);

    let resp_b64 = AuthenticateClientResp::from_value(&json!({
        "transactionId": "0102",
        "profileMetadata": B64.encode(&bf25)
    }))
    .unwrap();
    assert_eq!(resp_b64.resolved_metadata().unwrap().unwrap().iccid, iccid);

    let resp_json = AuthenticateClientResp::from_value(&json!({
        "transactionId": "0102",
        "confirmationCodeRequired": true,
        "profileMetadata": {
            "iccid": iccid,
            "serviceProviderName": "Legacy Carrier",
            "profilePolicyRules": ["ppr2"]
        }
    }))
    .unwrap();
    let leg = resp_json.resolved_metadata().unwrap().unwrap();
    assert_eq!(leg.service_provider_name, "Legacy Carrier");
    assert!(is_cc_required(&[], resp_json.confirmation_code_required));

    let mut s2_body = encode_tlv(0x80, &[0x01, 0x02]);
    s2_body.extend_from_slice(&encode_tlv(0x01, &[0xFF]));
    let s2_true = encode_tlv(0x30, &s2_body);
    assert!(is_cc_required(&s2_true, false));

    let s2_false = encode_tlv(0x30, &encode_tlv(0x01, &[0x00]));
    assert!(!is_cc_required(&s2_false, false));
}

#[test]
fn builds_bf21_with_tag_04_hash_cc_and_checks_a1_error() {
    let s2 = encode_tlv(0x30, &encode_tlv(0x80, &[0x01]));
    let sig2 = encode_tlv(0x5F37, b"SIG2");
    let cert = encode_tlv(0x30, b"CERT2");
    let hash = [0xABu8; 32];
    let bf21 = build_prepare_download_tlv(&s2, &sig2, Some(&hash), &cert);
    let (tag, body, _) = parse_tlv(&bf21).unwrap();
    assert_eq!(tag, 0xBF21);
    assert_eq!(find_child_bytes(body, 0x04), Some(hash.as_slice()));
    assert!(find_child_bytes(body, 0x81).is_none());

    let err_resp = encode_tlv(0xBF21, &encode_tlv(0xA1, &encode_tlv(0x80, &[0x05])));
    assert!(check_prepare_download_resp(&err_resp)
        .unwrap_err()
        .to_string()
        .contains("invalidTransactionId"));
}

#[test]
fn parses_bf37_success_error_and_legacy_fallback() {
    let iccid = "8901000000000000002F";
    let mut bf2f = encode_tlv(0x80, &encode_min_der_uint(128));
    bf2f.extend_from_slice(&encode_tlv(0x81, &[0x00, 0x80]));
    bf2f.extend_from_slice(&encode_tlv(0x0C, b"smdp.example.test"));
    bf2f.extend_from_slice(&encode_tlv(0x5A, &encode_iccid_bcd(iccid).unwrap()));

    let mut ok_bf27 = encode_tlv(0x80, &[0x01, 0x02]);
    ok_bf27.extend_from_slice(&encode_tlv(0xBF2F, &bf2f));
    let a0 = encode_tlv(0xA0, &encode_tlv(0x81, &[0xFF]));
    ok_bf27.extend_from_slice(&encode_tlv(0xA2, &a0));
    let mut ok_pir = encode_tlv(0xBF27, &ok_bf27);
    ok_pir.extend_from_slice(&encode_tlv(0x5F37, b"PIRSIG"));
    let outcome = parse_profile_installation_result(&encode_tlv(0xBF37, &ok_pir)).unwrap();
    assert_eq!(outcome.iccid.as_deref(), Some(iccid));
    assert_eq!(outcome.seq_number, Some(128));
    assert!(outcome.refresh_required);

    let mut err_a1 = encode_tlv(0x80, &[0x05]);
    err_a1.extend_from_slice(&encode_tlv(0x81, &[0x0A]));
    let mut err_bf27 = encode_tlv(0x80, &[0x01, 0x02]);
    err_bf27.extend_from_slice(&encode_tlv(0xBF2F, &bf2f));
    err_bf27.extend_from_slice(&encode_tlv(0xA2, &encode_tlv(0xA1, &err_a1)));
    let err_res =
        parse_profile_installation_result(&encode_tlv(0xBF37, &encode_tlv(0xBF27, &err_bf27)))
            .unwrap_err();
    assert!(
        matches!(err_res, AppError::Conflict(ref m) if m.contains("loadProfileElements") && m.contains("insufficientMemory"))
    );

    for (code, is_conflict, is_bad, needle) in [
        (9u8, true, false, "iccidAlreadyExists"),
        (
            14u8,
            false,
            true,
            "testProfileInstallFailedDueToInvalidNaaKey",
        ),
        (127u8, false, false, "unknownError"),
    ] {
        let mut a1 = encode_tlv(0x80, &[0x02]);
        a1.extend_from_slice(&encode_tlv(0x81, &[code]));
        let mut bf27 = encode_tlv(0x80, &[0x01, 0x02]);
        bf27.extend_from_slice(&encode_tlv(0xBF2F, &bf2f));
        bf27.extend_from_slice(&encode_tlv(0xA2, &encode_tlv(0xA1, &a1)));
        let raw_pir = encode_tlv(0xBF37, &encode_tlv(0xBF27, &bf27));
        assert_eq!(
            extract_pir_notif_address(&raw_pir).as_deref(),
            Some("smdp.example.test")
        );
        let mapped = parse_profile_installation_result(&raw_pir).unwrap_err();
        assert!(mapped.to_string().contains(needle), "got {mapped}");
        if is_conflict {
            assert!(matches!(mapped, AppError::Conflict(_)));
        } else if is_bad {
            assert!(matches!(mapped, AppError::BadRequest(_)));
        } else {
            assert!(matches!(mapped, AppError::Internal(_)));
        }
    }

    let legacy_ok = encode_tlv(0xBF37, &encode_tlv(0x80, &[0x00]));
    assert!(parse_profile_installation_result(&legacy_ok).is_ok());
}

#[test]
fn der_uint_es10c_codes_iccid_eq_es9_status_and_sim_state_csv() {
    assert_eq!(encode_min_der_uint(0), vec![0x00]);
    assert_eq!(encode_min_der_uint(127), vec![0x7F]);
    assert_eq!(encode_min_der_uint(128), vec![0x00, 0x80]);
    assert_eq!(encode_min_der_uint(256), vec![0x01, 0x00]);
    for n in [0u64, 1, 7, 127, 128, 255, 256, 65535, u64::MAX] {
        assert_eq!(decode_be_u64(&encode_min_der_uint(n)).unwrap(), n);
    }

    let cancel = encode_cancel_session_tlv(&[0x01, 0x02], 1);
    let (ctag, cbody, _) = parse_tlv(&cancel).unwrap();
    assert_eq!(ctag, 0xBF41);
    assert_eq!(find_child_bytes(cbody, 0x80), Some([0x01, 0x02].as_slice()));
    assert_eq!(find_child_bytes(cbody, 0x81), Some([0x01].as_slice()));

    let signed_notif = encode_tlv(0x30, &encode_tlv(0xBF2F, &encode_tlv(0x80, &[0x07])));
    let bf2b = encode_tlv(0xBF2B, &encode_tlv(0xA0, &signed_notif));
    assert_eq!(
        extract_pending_notification_tlv(&bf2b).unwrap(),
        signed_notif
    );

    assert!(check_es10c_result(
        &encode_tlv(0xBF31, &encode_tlv(0x80, &[0x00])),
        0xBF31,
        "en"
    )
    .is_ok());
    assert!(matches!(
        check_es10c_result(
            &encode_tlv(0xBF32, &encode_tlv(0x80, &[0x01])),
            0xBF32,
            "dis"
        ),
        Err(AppError::NotFound(_))
    ));
    let pol = check_es10c_result(
        &encode_tlv(0xBF33, &encode_tlv(0x80, &[0x03])),
        0xBF33,
        "del",
    );
    assert!(matches!(pol, Err(AppError::Conflict(m)) if m.contains("disallowedByPolicy")));

    assert!(iccid_eq("8901000000000000001F", "8901000000000000001"));
    assert!(iccid_eq("8901000000000000001f", "8901000000000000001F"));
    assert!(!iccid_eq("8901000000000000001F", "8901000000000000002F"));

    assert!(check_es9_status("op", &json!({})).is_ok());
    assert!(check_es9_status(
        "op",
        &json!({"header":{"functionExecutionStatus":{"status":"Executed-WithWarning"}}}),
    )
    .is_ok());
    let err = check_es9_status(
        "auth",
        &json!({"header":{"functionExecutionStatus":{"status":"Failed","statusCodeData":{
            "subjectCode":"8.2.6","reasonCode":"3.8","subjectIdentifier":"MID","message":"refused"
        }}}}),
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("8.2.6")
            && err.contains("3.8")
            && err.contains("MID")
            && err.contains("refused")
    );

    assert_eq!(parse_sim_presence_csv("LOADED,LOADED"), Some((true, true)));
    assert_eq!(parse_sim_presence_csv("ABSENT,LOADED"), Some((false, true)));
    assert_eq!(parse_sim_presence_csv("LOADED,ABSENT"), Some((true, false)));
    assert_eq!(
        parse_sim_presence_csv("NOT_READY,LOADED"),
        Some((false, true))
    );
    assert_eq!(parse_sim_presence_csv(""), None);

    let init_canonical = InitiateAuthResp::from_value(&json!({
        "transactionId": "0102",
        "serverSigned1": "MA==",
        "serverSignature1": "Xw==",
        "euiccCiPKIdToBeUsed": "BB==",
        "serverCertificate": "MA=="
    }))
    .unwrap();
    assert_eq!(init_canonical.euicc_ci_pk_id_to_be_used, "BB==");
    let init_legacy = InitiateAuthResp::from_value(&json!({
        "transactionId": "0102",
        "serverSigned1": "MA==",
        "serverSignature1": "Xw==",
        "euiccCiPkIdToBeUsed": "AA==",
        "serverCertificate": "MA=="
    }))
    .unwrap();
    assert_eq!(init_legacy.euicc_ci_pk_id_to_be_used, "AA==");
}
