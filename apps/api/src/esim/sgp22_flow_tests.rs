use std::fs;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use base64::Engine;

use super::notifications::{try_background_flush_once, BackgroundFlushOutcome};
use super::sgp22_test_harness::{
    spawn_mock_smdp, spawn_sgp22_rild, write_prop_shims, MockSmdpState, RildRec, TEST_ICCID,
};
use super::smdp::compute_hash_cc;
use super::{EsimConfig, EsimService, B64};
use crate::error::AppError;
use crate::events::EventHub;
use crate::modem::{ModemService, RildClient};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{
    Es10bAuthenticateServerRequest, Es10bCancelRequest, Es10bChallengeRequest,
    Es10bPrepareDownloadRequest, EsimDownloadPhase, EsimDownloadRequest,
};
use linklan_modem::ber::{encode_tlv, find_child_bytes, parse_tlv, parse_tlv_header};

struct FlowFixture {
    _dir: tempfile::TempDir,
    smdp_st: Arc<Mutex<MockSmdpState>>,
    rec: Arc<Mutex<RildRec>>,
    svc: EsimService,
    smdp_srv: tokio::task::JoinHandle<()>,
    rild_srv: tokio::task::JoinHandle<()>,
}

impl Drop for FlowFixture {
    fn drop(&mut self) {
        self.smdp_srv.abort();
        self.rild_srv.abort();
    }
}

async fn setup_flow(smdp_state: MockSmdpState, rild_rec: RildRec) -> FlowFixture {
    let dir = tempfile::tempdir().unwrap();
    let smdp_st = Arc::new(Mutex::new(smdp_state));
    let (smdp_url, smdp_srv) = spawn_mock_smdp(Arc::clone(&smdp_st)).await;
    let rec = Arc::new(Mutex::new(rild_rec));
    let sock = dir.path().join("rild.sock");
    let rild_srv = spawn_sgp22_rild(&sock, Arc::clone(&rec));
    let svc = EsimService::new(
        RildClient::spawn(sock, LogRing::new()),
        BinRunner::new(dir.path().join("bin")),
        EsimConfig {
            data_dir: dir.path().into(),
            ca_der: None,
            smdp_url: Some(smdp_url),
        },
        Arc::new(EventHub::new()),
        LogRing::new(),
    );
    FlowFixture {
        _dir: dir,
        smdp_st,
        rec,
        svc,
        smdp_srv,
        rild_srv,
    }
}

fn dl_req(ac: &str, cc: Option<&str>) -> EsimDownloadRequest {
    EsimDownloadRequest {
        activation_code: ac.into(),
        confirmation_code: cc.map(str::to_string),
        ppr_confirmed: true,
    }
}

#[tokio::test]
async fn direct_download_happy_path_multisegment_and_signed_notification() {
    let f = setup_flow(MockSmdpState::default(), RildRec::default()).await;

    let res = f
        .svc
        .download_profile(dl_req("LPA:1$smdp.test$", None), "happy-eid-01")
        .await
        .unwrap();
    assert_eq!(res.phase, EsimDownloadPhase::Complete);

    let smdp = f.smdp_st.lock().unwrap();
    assert!(smdp.headers_seen.iter().all(|(_, ua, ap, ct)| {
        ua == "gsma-rsp-lpad" && ap == "gsma/rsp/v2.2.2" && ct.starts_with("application/json")
    }));
    assert_eq!(smdp.handled_notifs.len(), 1);
    assert_eq!(
        parse_tlv(&B64.decode(&smdp.handled_notifs[0]).unwrap())
            .unwrap()
            .0,
        0xBF37
    );

    let tlvs = &f.rec.lock().unwrap().tlvs;
    let bf38 = tlvs.iter().find(|t| t.starts_with(&[0xBF, 0x38])).unwrap();
    let (_, bf38_body, _) = parse_tlv(bf38).unwrap();
    let a0 = find_child_bytes(bf38_body, 0xA0).unwrap();
    assert!(find_child_bytes(a0, 0x80).is_none());
    let bpp_tags: Vec<u16> = tlvs
        .iter()
        .filter_map(|t| parse_tlv_header(t).ok().map(|(tg, _, _)| tg))
        .filter(|t| matches!(t, 0xBF36 | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0x88 | 0x86))
        .collect();
    assert_eq!(
        bpp_tags,
        vec![0xBF36, 0xA0, 0xA1, 0x88, 0x88, 0xA2, 0xA3, 0x86, 0x86]
    );
    assert!(tlvs
        .iter()
        .any(|t| *t == encode_tlv(0xBF30, &encode_tlv(0x80, &[0x00, 0x80]))));
}

#[tokio::test]
async fn cc_pause_postponed_retry_and_http200_failed_and_notif_nack() {
    let f = setup_flow(
        MockSmdpState {
            require_cc: true,
            ..Default::default()
        },
        RildRec::default(),
    )
    .await;

    let paused = f
        .svc
        .download_profile(dl_req("LPA:1$smdp.test$CC1", None), "cc-pause-01")
        .await
        .unwrap();
    assert_eq!(paused.phase, EsimDownloadPhase::CcRequired);
    assert!(f.smdp_st.lock().unwrap().cancel_reqs[0]["cancelSessionResponse"].is_string());
    assert!(f.rec.lock().unwrap().tlvs.iter().any(|t| {
        parse_tlv(t)
            .ok()
            .is_some_and(|(tag, v, _)| tag == 0xBF41 && find_child_bytes(v, 0x81) == Some(&[0x01]))
    }));

    let ok = f
        .svc
        .download_profile(dl_req("LPA:1$smdp.test$CC1", Some("1234")), "cc-retry-01")
        .await
        .unwrap();
    assert_eq!(ok.phase, EsimDownloadPhase::Complete);
    let expected_hash = compute_hash_cc("1234", &[0x0A, 0xBC]);
    assert!(f.rec.lock().unwrap().tlvs.iter().any(|t| {
        parse_tlv(t).ok().is_some_and(|(tag, v, _)| {
            tag == 0xBF21 && find_child_bytes(v, 0x04) == Some(expected_hash.as_slice())
        })
    }));

    f.smdp_st.lock().unwrap().fail_auth_client_http_200 = true;
    let err = f
        .svc
        .download_profile(dl_req("LPA:1$smdp.test$USED", Some("1234")), "cc-fail-01")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("code used"));
    assert_eq!(f.smdp_st.lock().unwrap().cancel_reqs.len(), 2);

    f.rec.lock().unwrap().pending_seq = Some(128);
    f.smdp_st.lock().unwrap().fail_handle_notif_http_200 = true;
    let flushed = f.svc.flush_notifications().await.unwrap();
    assert_eq!(
        (flushed.flushed, flushed.failed, flushed.remaining),
        (0, 1, 1)
    );
    assert_eq!(f.rec.lock().unwrap().pending_seq, Some(128));
}

#[tokio::test]
async fn intermediate_bf37_abort_es10c_policy_and_slot1_routing_guard() {
    let dir = tempfile::tempdir().unwrap();
    let slot_file = dir.path().join("slot");
    let writes_log = dir.path().join("writes");
    let bin_dir = dir.path().join("bin");
    fs::write(&slot_file, "0").unwrap();
    write_prop_shims(&bin_dir, &slot_file, &writes_log);

    let smdp_st = Arc::new(Mutex::new(MockSmdpState::default()));
    let (smdp_url, smdp_srv) = spawn_mock_smdp(Arc::clone(&smdp_st)).await;
    let rec = Arc::new(Mutex::new(RildRec {
        abort_after_seg: Some(2),
        delete_result: 3,
        ..Default::default()
    }));
    let sock = dir.path().join("rild3.sock");
    let rild_srv = spawn_sgp22_rild(&sock, Arc::clone(&rec));
    let runner = BinRunner::new(&bin_dir);
    let rild = RildClient::spawn(sock.clone(), LogRing::new());
    let svc = EsimService::new(
        rild,
        runner.clone(),
        EsimConfig {
            data_dir: dir.path().into(),
            ca_der: None,
            smdp_url: Some(smdp_url),
        },
        Arc::new(EventHub::new()),
        LogRing::new(),
    );

    let modem = ModemService::new(sock, runner.clone(), dir.path().into(), LogRing::new());
    let slot_status = modem.get_sim_slot().await.unwrap();
    assert_eq!(
        (
            slot_status.slot,
            slot_status.physical_sim_present,
            slot_status.euicc_present
        ),
        (0, true, true)
    );

    let res = svc
        .download_profile(
            EsimDownloadRequest {
                activation_code: "LPA:1$smdp.test$ABORT".into(),
                confirmation_code: None,
                ppr_confirmed: true,
            },
            "abort-seg-01",
        )
        .await
        .unwrap();
    assert_eq!(res.phase, EsimDownloadPhase::Complete);
    assert_eq!(rec.lock().unwrap().seg_count, 2);
    assert_eq!(fs::read_to_string(&slot_file).unwrap(), "0");
    assert_eq!(fs::read_to_string(&writes_log).unwrap(), "1\n0\n");

    svc.enable_profile(TEST_ICCID).await.unwrap();
    svc.disable_profile(TEST_ICCID).await.unwrap();
    {
        let tlvs = &rec.lock().unwrap().tlvs;
        for tag in [0xBF31u16, 0xBF32u16] {
            assert!(tlvs.iter().any(|t| {
                parse_tlv(t).ok().is_some_and(|(tg, v, _)| {
                    tg == tag
                        && find_child_bytes(v, 0xA0)
                            .and_then(|a0| find_child_bytes(a0, 0x5A))
                            .is_some()
                        && find_child_bytes(v, 0x81) == Some(&[0xFF])
                })
            }));
        }
    }
    let del_err = svc.delete_profile(TEST_ICCID, None).await.unwrap_err();
    assert!(matches!(del_err, AppError::Conflict(m) if m.contains("disallowedByPolicy")));
    assert_eq!(fs::read_to_string(&slot_file).unwrap(), "0");

    // Zero setprop writes when already on slot 1.
    fs::write(&slot_file, "1").unwrap();
    fs::write(&writes_log, "").unwrap();
    svc.es10b_challenge(Es10bChallengeRequest { slot: Some(1) })
        .await
        .unwrap();
    svc.es10b_authenticate_server(Es10bAuthenticateServerRequest {
        server_signed1: B64.encode(encode_tlv(0x30, &encode_tlv(0x80, &[0x0A, 0xBC]))),
        server_signature1: B64.encode(encode_tlv(0x5F37, b"S1")),
        euicc_ci_pk_id_to_be_used: B64.encode(encode_tlv(0x04, &[0x11u8; 20])),
        server_certificate: B64.encode(encode_tlv(0x30, b"C1")),
        matching_id: None,
    })
    .await
    .unwrap();
    svc.es10b_prepare_download(Es10bPrepareDownloadRequest {
        smdp_signed2: B64.encode(encode_tlv(0x30, &encode_tlv(0x80, &[0x0A, 0xBC]))),
        smdp_signature2: B64.encode(encode_tlv(0x5F37, b"S2")),
        smdp_certificate: B64.encode(encode_tlv(0x30, b"C2")),
        hash_cc: Some(hex::encode([0xCDu8; 32])),
    })
    .await
    .unwrap();
    let cancel = svc
        .es10b_cancel(Es10bCancelRequest {
            transaction_id: "".into(),
            reason: "postponed".into(),
        })
        .await
        .unwrap();
    assert!(cancel.channel_closed && !cancel.cancel_session_response.is_empty());
    assert_eq!(fs::read_to_string(&writes_log).unwrap(), "");
    smdp_srv.abort();
    rild_srv.abort();
}

#[tokio::test]
async fn enable_handles_sw_910b_cat_busy_and_background_flush_lifecycle() {
    let f = setup_flow(
        MockSmdpState::default(),
        RildRec {
            use_get_response_sw: Some(0x910B),
            cat_busy_on_get_response: 2,
            ..Default::default()
        },
    )
    .await;

    f.svc.enable_profile(TEST_ICCID).await.unwrap();
    assert!(f.smdp_st.lock().unwrap().handled_notifs.is_empty());
    assert!(f.svc.flush_pending.load(Ordering::Acquire));

    {
        let _busy = f.svc.isdr_apdu_lock.lock().await;
        assert_eq!(
            try_background_flush_once(&f.svc).await,
            BackgroundFlushOutcome::Busy
        );
    }

    assert_eq!(
        try_background_flush_once(&f.svc).await,
        BackgroundFlushOutcome::Drained
    );
    assert_eq!(f.smdp_st.lock().unwrap().handled_notifs.len(), 1);
    assert!(!f.svc.flush_pending.load(Ordering::Acquire));

    f.rec.lock().unwrap().pending_seq = Some(129);
    f.smdp_st.lock().unwrap().fail_handle_notif_http_200 = true;
    f.svc.schedule_notification_flush();
    assert_eq!(
        try_background_flush_once(&f.svc).await,
        BackgroundFlushOutcome::RetryLater
    );
    assert_eq!(f.rec.lock().unwrap().pending_seq, Some(129));
    assert!(f.svc.flush_pending.load(Ordering::Acquire));
}

#[tokio::test]
async fn failed_pir_iccid_exists_returns_conflict_and_notifies_smdp() {
    let f = setup_flow(
        MockSmdpState::default(),
        RildRec {
            abort_after_seg: Some(2),
            pir_error_reason: Some((2, 9)),
            ..Default::default()
        },
    )
    .await;

    let err = f
        .svc
        .download_profile(dl_req("LPA:1$smdp.test$DUP", None), "pir-err-01")
        .await
        .unwrap_err();
    assert!(
        matches!(err, AppError::Conflict(ref m) if m.contains("storeMetadata") && m.contains("iccidAlreadyExists")),
        "unexpected err: {err}"
    );
    let smdp = f.smdp_st.lock().unwrap();
    assert_eq!(smdp.handled_notifs.len(), 1);
    let raw = B64.decode(&smdp.handled_notifs[0]).unwrap();
    assert_eq!(parse_tlv(&raw).unwrap().0, 0xBF37);
}
