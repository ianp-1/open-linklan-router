use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use base64::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;

use super::{EsimConfig, EsimService, B64};
use crate::error::AppError;
use crate::events::EventHub;
use crate::modem::RildClient;
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{
    Es10bCancelRequest, Es10bChallengeRequest, Es10bLoadBppRequest, EsimDownloadPhase,
    EsimDownloadRequest, SseEvent,
};
use linklan_modem::ber::{encode_iccid_bcd, encode_tlv};

fn mk_esim(
    dir: &std::path::Path,
    sock_path: std::path::PathBuf,
    smdp_url: Option<String>,
) -> Arc<EsimService> {
    let rild = RildClient::spawn(sock_path, LogRing::new());
    Arc::new(EsimService::new(
        rild,
        BinRunner::new(dir.join("bin")),
        EsimConfig {
            data_dir: dir.to_path_buf(),
            ca_der: None,
            smdp_url,
        },
        Arc::new(EventHub::new()),
        LogRing::new(),
    ))
}

fn cgla_ok(body_hex: &str) -> String {
    let h = format!("{body_hex}9000");
    format!("\r\n+CGLA: {},\"{h}\"\r\n\r\nOK\r\n", h.len())
}

fn sample_tlvs() -> (String, String, String, String) {
    let eid_bytes = hex::decode("89049032000000000000000000009012").unwrap();
    let bf3e_hex = hex::encode_upper(encode_tlv(0xBF3E, &encode_tlv(0x5A, &eid_bytes)));
    let iccid_bcd = encode_iccid_bcd("8901000000000000000F").unwrap();
    let mut e3_body = encode_tlv(0x5A, &iccid_bcd);
    e3_body.extend_from_slice(&encode_tlv(0x91, b"Carrier"));
    e3_body.extend_from_slice(&encode_tlv(0x9F70, &[0x01]));
    let bf2d_one = hex::encode_upper(encode_tlv(
        0xBF2D,
        &encode_tlv(0xA0, &encode_tlv(0xE3, &e3_body)),
    ));
    let bf2d_empty = hex::encode_upper(encode_tlv(0xBF2D, &encode_tlv(0xA0, &[])));
    let bf2b_empty = hex::encode_upper(encode_tlv(0xBF2B, &encode_tlv(0xA0, &[])));
    (bf3e_hex, bf2d_one, bf2d_empty, bf2b_empty)
}

async fn run_rild_loop<F, Fut>(listener: UnixListener, mut handler: F)
where
    F: FnMut(String) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = String> + Send,
{
    let Ok((mut stream, _)) = listener.accept().await else {
        return;
    };
    loop {
        let mut len_buf = [0u8; 4];
        if stream.read_exact(&mut len_buf).await.is_err() {
            break;
        }
        let len = u32::from_be_bytes(len_buf) as usize;
        let mut buf = vec![0u8; len];
        if stream.read_exact(&mut buf).await.is_err() {
            break;
        }
        let cmd = String::from_utf8_lossy(&buf).trim().to_string();
        let reply = handler(cmd).await;
        if stream.write_all(reply.as_bytes()).await.is_err() {
            break;
        }
    }
}

fn spawn_serialized_rild(
    listener: UnixListener,
) -> (
    tokio::task::JoinHandle<()>,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
) {
    let overlap_errors = Arc::new(AtomicUsize::new(0));
    let ccho_count = Arc::new(AtomicUsize::new(0));
    let (overlap_srv, ccho_srv) = (Arc::clone(&overlap_errors), Arc::clone(&ccho_count));
    let (bf3e_hex, bf2d_hex, _, bf2b_hex) = sample_tlvs();
    let mut channel_open = false;

    let srv = tokio::spawn(run_rild_loop(listener, move |cmd| {
        let (overlap_srv, ccho_srv) = (Arc::clone(&overlap_srv), Arc::clone(&ccho_srv));
        let (bf3e_hex, bf2d_hex, bf2b_hex) = (bf3e_hex.clone(), bf2d_hex.clone(), bf2b_hex.clone());
        let reply_state = if cmd.starts_with("AT+CCHO=") {
            ccho_srv.fetch_add(1, Ordering::SeqCst);
            if channel_open {
                overlap_srv.fetch_add(1, Ordering::SeqCst);
                Some("\r\nERROR\r\n".to_string())
            } else {
                channel_open = true;
                None
            }
        } else if cmd == "AT+CCHC=1" {
            channel_open = false;
            Some("\r\nOK\r\n".to_string())
        } else if cmd.contains("BF3E") {
            Some(cgla_ok(&bf3e_hex))
        } else if cmd.contains("BF2D") {
            Some(cgla_ok(&bf2d_hex))
        } else if cmd.contains("BF2B") {
            Some(cgla_ok(&bf2b_hex))
        } else {
            Some("\r\nOK\r\n".to_string())
        };
        async move {
            match reply_state {
                Some(s) => s,
                None => {
                    tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                    "\r\n+CCHO: 1\r\n\r\nOK\r\n".to_string()
                }
            }
        }
    }));
    (srv, overlap_errors, ccho_count)
}

#[tokio::test]
async fn concurrent_get_euicc_and_list_notifications_never_overlap_isdr_channels() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("rild-esim-serial.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let (srv, overlap_errors, ccho_count) = spawn_serialized_rild(listener);

    let svc = mk_esim(dir.path(), sock_path, None);
    let (euicc_res, notifs_res) = tokio::join!(svc.get_euicc(), svc.list_notifications());
    assert_eq!(euicc_res.unwrap().profiles.len(), 1);
    assert!(notifs_res.unwrap().notifications.is_empty());
    assert_eq!(overlap_errors.load(Ordering::SeqCst), 0);
    assert_eq!(ccho_count.load(Ordering::SeqCst), 1);
    srv.abort();
}

#[tokio::test]
async fn concurrent_euicc_and_flush_never_overlap_isdr_channels() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("rild-esim-flush-serial.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let (srv, overlap_errors, _) = spawn_serialized_rild(listener);

    let svc = mk_esim(dir.path(), sock_path, None);
    let (euicc_res, flush_res) = tokio::join!(svc.get_euicc(), svc.flush_notifications());
    assert_eq!(euicc_res.unwrap().profiles.len(), 1);
    assert_eq!(flush_res.unwrap().flushed, 0);
    assert_eq!(overlap_errors.load(Ordering::SeqCst), 0);
    srv.abort();
}

#[tokio::test]
async fn cancelled_isdr_request_recovers_and_closes_stale_channel() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("rild-esim-cancel.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let paused_once = Arc::new(AtomicBool::new(false));
    let gate = Arc::new(tokio::sync::Notify::new());
    let opened = Arc::new(tokio::sync::Notify::new());
    let (bf3e_hex, _, bf2d_hex, bf2b_hex) = sample_tlvs();
    let mut channel_open = false;
    let (pause_srv, gate_srv, opened_srv) = (
        Arc::clone(&paused_once),
        Arc::clone(&gate),
        Arc::clone(&opened),
    );

    let srv = tokio::spawn(run_rild_loop(listener, move |cmd| {
        let (pause_srv, gate_srv, opened_srv) = (
            Arc::clone(&pause_srv),
            Arc::clone(&gate_srv),
            Arc::clone(&opened_srv),
        );
        let (bf3e_hex, bf2d_hex, bf2b_hex) = (bf3e_hex.clone(), bf2d_hex.clone(), bf2b_hex.clone());
        let pause = cmd.contains("BF3E") && !pause_srv.swap(true, Ordering::SeqCst);
        let reply = if cmd.starts_with("AT+CCHO=") {
            if channel_open {
                "\r\n+CME ERROR: 23\r\n".to_string()
            } else {
                channel_open = true;
                "\r\n+CCHO: 1\r\n\r\nOK\r\n".to_string()
            }
        } else if cmd == "AT+CCHC=1" {
            channel_open = false;
            "\r\nOK\r\n".to_string()
        } else if cmd.contains("BF3E") {
            cgla_ok(&bf3e_hex)
        } else if cmd.contains("BF2D") {
            cgla_ok(&bf2d_hex)
        } else if cmd.contains("BF2B") {
            cgla_ok(&bf2b_hex)
        } else {
            "\r\nOK\r\n".to_string()
        };
        async move {
            if pause {
                opened_srv.notify_one();
                gate_srv.notified().await;
            }
            reply
        }
    }));

    let svc = mk_esim(dir.path(), sock_path, None);
    let svc_abort = Arc::clone(&svc);
    let h = tokio::spawn(async move { svc_abort.get_euicc().await });
    opened.notified().await;
    h.abort();
    let _ = h.await;
    gate.notify_one();
    assert_eq!(
        svc.get_euicc().await.unwrap().eid,
        "89049032000000000000000000009012"
    );
    srv.abort();
}

#[tokio::test]
async fn wedged_isdr_channel_sw_6d00_sweeps_and_recovers_once() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("rild-esim-6d00.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let swept_all = Arc::new(AtomicUsize::new(0));
    let swept_srv = Arc::clone(&swept_all);
    let (bf3e_hex, _, bf2d_hex, bf2b_hex) = sample_tlvs();
    let (mut wedged_euicc, mut wedged_notifs, mut ccho_calls) = (true, false, 0usize);

    let srv = tokio::spawn(run_rild_loop(listener, move |cmd| {
        let swept_srv = Arc::clone(&swept_srv);
        let reply = if cmd.starts_with("AT+CCHO=") {
            ccho_calls += 1;
            if ccho_calls == 3 {
                wedged_notifs = true;
            }
            "\r\n+CCHO: 1\r\n\r\nOK\r\n".to_string()
        } else if cmd == "AT+CCHC=4" {
            swept_srv.fetch_add(1, Ordering::SeqCst);
            (wedged_euicc, wedged_notifs) = (false, false);
            "\r\nOK\r\n".to_string()
        } else if cmd.contains("BF3E") {
            if wedged_euicc {
                "\r\n+CGLA: 4,\"6D00\"\r\n\r\nOK\r\n".to_string()
            } else {
                cgla_ok(&bf3e_hex)
            }
        } else if cmd.contains("BF2D") {
            cgla_ok(&bf2d_hex)
        } else if cmd.contains("BF2B") {
            if wedged_notifs {
                "\r\n+CGLA: 4,\"6E00\"\r\n\r\nOK\r\n".to_string()
            } else {
                cgla_ok(&bf2b_hex)
            }
        } else {
            "\r\nOK\r\n".to_string()
        };
        async move { reply }
    }));

    let svc = mk_esim(dir.path(), sock_path, None);
    assert_eq!(
        svc.get_euicc().await.unwrap().eid,
        "89049032000000000000000000009012"
    );
    svc.invalidate_cache();
    assert!(svc
        .list_notifications()
        .await
        .unwrap()
        .notifications
        .is_empty());
    assert_eq!(swept_all.load(Ordering::SeqCst), 2);
    srv.abort();
}

#[tokio::test]
async fn delete_idempotency_proxy_guards_and_error_event_release_lock_first() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("rild.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let cmds = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let cmds_srv = Arc::clone(&cmds);
    let gate = Arc::new(tokio::sync::Notify::new());
    let gate_srv = Arc::clone(&gate);
    let reached = Arc::new(tokio::sync::Notify::new());
    let reached_srv = Arc::clone(&reached);
    let pause_bf2e = Arc::new(AtomicBool::new(false));
    let pause_srv = Arc::clone(&pause_bf2e);

    let srv = tokio::spawn(run_rild_loop(listener, move |cmd| {
        cmds_srv.lock().unwrap().push(cmd.clone());
        let pause = cmd.starts_with("AT+CGLA=1,")
            && cmd.contains("80E2910003BF2E00")
            && pause_srv.load(Ordering::SeqCst);
        let gate_srv = Arc::clone(&gate_srv);
        let reached_srv = Arc::clone(&reached_srv);
        let reply = if cmd.starts_with("AT+CCHO=") {
            "\r\n+CCHO: 1\r\n\r\nOK\r\n".to_string()
        } else if cmd.contains("BF2D") {
            let mut e = encode_tlv(0x5A, &encode_iccid_bcd("8901000000000000001F").unwrap());
            e.extend_from_slice(&encode_tlv(0x9F70, &[0x00]));
            cgla_ok(&hex::encode_upper(encode_tlv(
                0xBF2D,
                &encode_tlv(0xA0, &encode_tlv(0xE3, &e)),
            )))
        } else if cmd.contains("BF33") {
            cgla_ok(&hex::encode_upper(encode_tlv(
                0xBF33,
                &encode_tlv(0x80, &[0x00]),
            )))
        } else if cmd.contains("80E2910003BF2E00") {
            "\r\n+CGLA: 18,\"BF2E048002AABB9000\"\r\n\r\nOK\r\n".to_string()
        } else if cmd.starts_with("AT+CGLA=1,") {
            "\r\n+CGLA: 18,\"BF20048002CCDD9000\"\r\n\r\nOK\r\n".to_string()
        } else {
            "\r\nOK\r\n".to_string()
        };
        async move {
            if pause {
                reached_srv.notify_one();
                gate_srv.notified().await;
            }
            reply
        }
    }));

    let svc = mk_esim(dir.path(), sock_path, Some("http://127.0.0.1:1".into()));

    let r1 = svc
        .delete_profile("8901000000000000001F", Some("del-key-0001"))
        .await
        .unwrap();
    let r2 = svc
        .delete_profile("8901000000000000001F", Some("del-key-0001"))
        .await
        .unwrap();
    assert_eq!(r1.message, r2.message);
    assert!(matches!(
        svc.delete_profile("8901000000000000002F", Some("del-key-0001"))
            .await,
        Err(AppError::Conflict(_))
    ));

    assert!(!svc
        .es10b_challenge(Es10bChallengeRequest { slot: Some(1) })
        .await
        .unwrap()
        .euicc_challenge
        .is_empty());
    assert!(matches!(svc.get_euicc().await, Err(AppError::Conflict(_))));
    assert!(matches!(
        svc.enable_profile("8901000000000000000F").await,
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        svc.delete_profile("8901000000000000000F", None).await,
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        svc.list_notifications().await,
        Err(AppError::Conflict(_))
    ));

    assert!(svc
        .es10b_load_bpp(Es10bLoadBppRequest {
            bound_profile_package: B64.encode([1, 2, 3])
        })
        .await
        .is_err());
    assert!(cmds.lock().unwrap().iter().any(|c| c == "AT+CCHC=1"));
    assert!(svc.lock.lock().await.active_key.is_none());

    pause_bf2e.store(true, Ordering::SeqCst);
    let svc_c = Arc::clone(&svc);
    let dl_fut = tokio::spawn(async move {
        svc_c
            .download_profile(
                EsimDownloadRequest {
                    activation_code: "LPA:1$127.0.0.1$M".into(),
                    confirmation_code: None,
                    ppr_confirmed: false,
                },
                "same-key-0001",
            )
            .await
    });
    reached.notified().await;
    for key in ["same-key-0001", "diff-key-0002"] {
        assert!(matches!(
            svc.download_profile(
                EsimDownloadRequest {
                    activation_code: "LPA:1$127.0.0.1$M".into(),
                    confirmation_code: None,
                    ppr_confirmed: false
                },
                key,
            )
            .await,
            Err(AppError::Conflict(_))
        ));
    }
    gate.notify_one();
    assert!(dl_fut.await.unwrap().is_err());
    srv.abort();

    // Error SSE event must fire only after lock release.
    let err_svc = mk_esim(
        dir.path(),
        dir.path().join("missing.sock"),
        Some("http://127.0.0.1:1".into()),
    );
    let (mut esub, _) = err_svc.events.subscribe(None);
    let obs_svc = Arc::clone(&err_svc);
    let obs = tokio::spawn(async move {
        while let Ok(env) = esub.rx.recv().await {
            if let SseEvent::EsimProgress(p) = env.event {
                if p.phase == EsimDownloadPhase::Error {
                    assert!(!p.active);
                    assert!(obs_svc.lock.lock().await.active_key.is_none());
                    return true;
                }
            }
        }
        false
    });
    assert!(err_svc
        .download_profile(
            EsimDownloadRequest {
                activation_code: "LPA:1$127.0.0.1$FAIL".into(),
                confirmation_code: None,
                ppr_confirmed: false
            },
            "err-order-01",
        )
        .await
        .is_err());
    assert!(obs.await.unwrap());
}

#[tokio::test]
async fn get_euicc_uses_5c_tag_falls_back_on_6a80_and_ignores_bf2b_error() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("rild-euicc.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let cmds = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let cmds_srv = Arc::clone(&cmds);
    let (_, bf2d_hex, _, _) = sample_tlvs();

    let srv = tokio::spawn(run_rild_loop(listener, move |cmd| {
        cmds_srv.lock().unwrap().push(cmd.clone());
        let reply = if cmd.starts_with("AT+CCHO=") {
            "\r\n1\r\nOK\r\n".to_string()
        } else if cmd.contains("BF3E035C015A") {
            "\r\n+CGLA: 4,\"6A80\"\r\n\r\nOK\r\n".to_string()
        } else if cmd.contains("BF3E025C00") {
            "\r\n+CGLA: 46,\"BF3E125A10890490320000000000000000000090129000\"\r\n\r\nOK\r\n"
                .to_string()
        } else if cmd.contains("BF2D") {
            cgla_ok(&bf2d_hex)
        } else if cmd.contains("BF2B00") {
            "\r\n+CGLA: 4,\"6A88\"\r\n\r\nOK\r\n".to_string()
        } else {
            "\r\nOK\r\n".to_string()
        };
        async move { reply }
    }));

    let svc = mk_esim(dir.path(), sock_path, None);
    let info = svc.get_euicc().await.unwrap();
    assert_eq!(info.eid, "89049032000000000000000000009012");
    assert_eq!(info.profiles.len(), 1);
    assert_eq!(info.profiles[0].service_provider_name, "Carrier");
    assert_eq!(info.pending_notifications_count, 0);
    let seen = cmds.lock().unwrap();
    assert!(seen.iter().any(|c| c.contains("BF3E035C015A")));
    assert!(seen.iter().any(|c| c.contains("BF3E025C00")));
    assert!(!seen.iter().any(|c| c.contains("BF3E00")));
    assert!(seen.iter().any(|c| c.contains("BF2D095C075A909192959F70")));
    srv.abort();
}

#[tokio::test]
async fn bf2d_taglist_fallback_is_sticky_and_eid_resets_only_on_hw_invalidate() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("rild-esim-taglist.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let cmds = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let cmds_srv = Arc::clone(&cmds);
    let taglist_mode = Arc::new(AtomicUsize::new(0));
    let mode_srv = Arc::clone(&taglist_mode);
    let (bf3e_hex, bf2d_hex, _, bf2b_hex) = sample_tlvs();

    let srv = tokio::spawn(run_rild_loop(listener, move |cmd| {
        cmds_srv.lock().unwrap().push(cmd.clone());
        let reply = if cmd.starts_with("AT+CCHO=") {
            "\r\n+CCHO: 1\r\n\r\nOK\r\n".to_string()
        } else if cmd.contains("BF3E") {
            cgla_ok(&bf3e_hex)
        } else if cmd.contains("BF2D095C075A909192959F70") {
            match mode_srv.load(Ordering::SeqCst) {
                0 => "\r\nERROR\r\n".to_string(),
                1 => cgla_ok(&hex::encode_upper(encode_tlv(
                    0xBF2D,
                    &encode_tlv(0x81, &[0x01]),
                ))),
                _ => "\r\n+CGLA: 4,\"6A80\"\r\n\r\nOK\r\n".to_string(),
            }
        } else if cmd.contains("BF2D00") {
            cgla_ok(&bf2d_hex)
        } else if cmd.contains("BF2B") {
            cgla_ok(&bf2b_hex)
        } else {
            "\r\nOK\r\n".to_string()
        };
        async move { reply }
    }));

    let svc = mk_esim(dir.path(), sock_path, None);
    assert!(svc.get_euicc().await.is_err());
    {
        let seen = cmds.lock().unwrap();
        assert!(seen.iter().any(|c| c.contains("BF2D095C075A909192959F70")));
        assert!(!seen.iter().any(|c| c.contains("BF2D00")));
    }

    cmds.lock().unwrap().clear();
    taglist_mode.store(1, Ordering::SeqCst);
    let info1 = svc.get_euicc().await.unwrap();
    assert_eq!(info1.profiles.len(), 1);
    {
        let seen = cmds.lock().unwrap();
        assert!(seen.iter().any(|c| c.contains("BF3E")));
        assert!(seen.iter().any(|c| c.contains("BF2D095C075A909192959F70")));
        assert!(seen.iter().any(|c| c.contains("BF2D00")));
    }

    cmds.lock().unwrap().clear();
    svc.invalidate_cache();
    let info2 = svc.get_euicc().await.unwrap();
    assert_eq!(info2.eid, info1.eid);
    {
        let seen = cmds.lock().unwrap();
        assert!(!seen.iter().any(|c| c.contains("BF3E")));
        assert!(!seen.iter().any(|c| c.contains("BF2D095C075A909192959F70")));
        assert!(seen.iter().any(|c| c.contains("BF2D00")));
    }

    cmds.lock().unwrap().clear();
    taglist_mode.store(2, Ordering::SeqCst);
    svc.invalidate_hardware_cache();
    let info3 = svc.get_euicc().await.unwrap();
    assert_eq!(info3.eid, info1.eid);
    {
        let seen = cmds.lock().unwrap();
        assert!(seen.iter().any(|c| c.contains("BF3E")));
        assert!(seen.iter().any(|c| c.contains("BF2D095C075A909192959F70")));
        assert!(seen.iter().any(|c| c.contains("BF2D00")));
    }
    srv.abort();
}

#[tokio::test]
async fn swr_serves_stale_snapshot_immediately_and_refreshes_in_background() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("rild-esim-swr.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let updated_mode = Arc::new(AtomicBool::new(false));
    let updated_srv = Arc::clone(&updated_mode);
    let started = Arc::new(tokio::sync::Notify::new());
    let started_srv = Arc::clone(&started);
    let proceed = Arc::new(tokio::sync::Notify::new());
    let proceed_srv = Arc::clone(&proceed);
    let (bf3e_hex, bf2d_initial, _, bf2b_hex) = sample_tlvs();
    let iccid_bcd = encode_iccid_bcd("8901000000000000000F").unwrap();
    let mut e3_updated = encode_tlv(0x5A, &iccid_bcd);
    e3_updated.extend_from_slice(&encode_tlv(0x91, b"Updated"));
    e3_updated.extend_from_slice(&encode_tlv(0x9F70, &[0x01]));
    let bf2d_updated = hex::encode_upper(encode_tlv(
        0xBF2D,
        &encode_tlv(0xA0, &encode_tlv(0xE3, &e3_updated)),
    ));

    let srv = tokio::spawn(run_rild_loop(listener, move |cmd| {
        let updated = updated_srv.load(Ordering::SeqCst);
        let pause = updated && cmd.contains("BF2D");
        let (started_srv, proceed_srv) = (Arc::clone(&started_srv), Arc::clone(&proceed_srv));
        let (bf3e_hex, bf2d_initial, bf2d_updated, bf2b_hex) = (
            bf3e_hex.clone(),
            bf2d_initial.clone(),
            bf2d_updated.clone(),
            bf2b_hex.clone(),
        );
        let reply = if cmd.starts_with("AT+CCHO=") {
            "\r\n+CCHO: 1\r\n\r\nOK\r\n".to_string()
        } else if cmd.contains("BF3E") {
            cgla_ok(&bf3e_hex)
        } else if cmd.contains("BF2D") {
            cgla_ok(if updated {
                &bf2d_updated
            } else {
                &bf2d_initial
            })
        } else if cmd.contains("BF2B") {
            cgla_ok(&bf2b_hex)
        } else {
            "\r\nOK\r\n".to_string()
        };
        async move {
            if pause {
                started_srv.notify_one();
                proceed_srv.notified().await;
            }
            reply
        }
    }));

    let svc = mk_esim(dir.path(), sock_path, None);
    let initial = svc.get_euicc().await.unwrap();
    assert_eq!(initial.profiles[0].service_provider_name, "Carrier");

    updated_mode.store(true, Ordering::SeqCst);
    svc.snapshot_cache
        .age_entry_for_test(std::time::Duration::from_secs(61));
    let stale = tokio::time::timeout(std::time::Duration::from_millis(200), svc.get_euicc())
        .await
        .expect("SWR should return stale snapshot without blocking")
        .unwrap();
    assert_eq!(stale.profiles[0].service_provider_name, "Carrier");

    tokio::time::timeout(std::time::Duration::from_secs(2), started.notified())
        .await
        .expect("background refresh should start");
    proceed.notify_one();

    let mut refreshed = false;
    for _ in 0..40 {
        if svc.get_euicc().await.unwrap().profiles[0].service_provider_name == "Updated" {
            refreshed = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(refreshed, "background refresh should update snapshot cache");
    srv.abort();
}

#[tokio::test]
async fn warm_cache_and_set_nickname_update_cache_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("rild-esim-warm-nick.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let cmds = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let cmds_srv = Arc::clone(&cmds);
    let (bf3e_hex, bf2d_hex, _, bf2b_hex) = sample_tlvs();
    let bf29_ok = hex::encode_upper(encode_tlv(0xBF29, &encode_tlv(0x80, &[0x00])));

    let srv = tokio::spawn(run_rild_loop(listener, move |cmd| {
        cmds_srv.lock().unwrap().push(cmd.clone());
        let reply = if cmd.starts_with("AT+CCHO=") {
            "\r\n+CCHO: 1\r\n\r\nOK\r\n".to_string()
        } else if cmd.contains("BF3E") {
            cgla_ok(&bf3e_hex)
        } else if cmd.contains("BF2D") {
            cgla_ok(&bf2d_hex)
        } else if cmd.contains("BF2B") {
            cgla_ok(&bf2b_hex)
        } else if cmd.contains("BF29") {
            cgla_ok(&bf29_ok)
        } else {
            "\r\nOK\r\n".to_string()
        };
        async move { reply }
    }));

    let svc = mk_esim(dir.path(), sock_path, None);
    svc.warm_cache().await;
    {
        let seen = cmds.lock().unwrap();
        assert!(seen.iter().any(|c| c.contains("BF3E")));
        assert!(seen.iter().any(|c| c.contains("BF2D")));
        assert!(seen
            .iter()
            .any(|c| c.contains("BF28") || c.contains("BF2B")));
    }

    cmds.lock().unwrap().clear();
    let warmed = svc.get_euicc().await.unwrap();
    assert_eq!(warmed.profiles.len(), 1);
    assert!(cmds.lock().unwrap().is_empty());

    let renamed = svc
        .set_nickname("8901000000000000000F", "Travel")
        .await
        .unwrap();
    assert_eq!(renamed.nickname.as_deref(), Some("Travel"));
    {
        let seen = cmds.lock().unwrap();
        assert!(seen.iter().any(|c| c.contains("BF29")));
        assert!(!seen.iter().any(|c| c.contains("BF2D")));
        assert!(!seen.iter().any(|c| c.contains("BF3E")));
        assert!(!seen
            .iter()
            .any(|c| c.contains("BF28") || c.contains("BF2B")));
    }

    cmds.lock().unwrap().clear();
    let after = svc.get_euicc().await.unwrap();
    assert_eq!(after.profiles[0].nickname.as_deref(), Some("Travel"));
    assert!(cmds.lock().unwrap().is_empty());
    srv.abort();
}

#[tokio::test]
async fn es10b_cancel_rejects_during_direct_download_and_direct_cancel_works() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("rild-esim-direct-cancel.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();
    let gate = Arc::new(tokio::sync::Notify::new());
    let gate_srv = Arc::clone(&gate);
    let reached = Arc::new(tokio::sync::Notify::new());
    let reached_srv = Arc::clone(&reached);

    let srv = tokio::spawn(run_rild_loop(listener, move |cmd| {
        let pause = cmd.starts_with("AT+CGLA=1,") && cmd.contains("BF2E");
        let gate_srv = Arc::clone(&gate_srv);
        let reached_srv = Arc::clone(&reached_srv);
        let reply = if cmd.starts_with("AT+CCHO=") {
            "\r\n+CCHO: 1\r\n\r\nOK\r\n".to_string()
        } else if cmd.contains("BF2E") {
            "\r\n+CGLA: 18,\"BF2E048002AABB9000\"\r\n\r\nOK\r\n".to_string()
        } else if cmd.contains("BF20") {
            "\r\n+CGLA: 18,\"BF20048002CCDD9000\"\r\n\r\nOK\r\n".to_string()
        } else {
            "\r\nOK\r\n".to_string()
        };
        async move {
            if pause {
                reached_srv.notify_one();
                gate_srv.notified().await;
            }
            reply
        }
    }));

    let svc = mk_esim(dir.path(), sock_path, Some("http://127.0.0.1:1".into()));
    let svc_dl = Arc::clone(&svc);
    let dl = tokio::spawn(async move {
        svc_dl
            .download_profile(
                EsimDownloadRequest {
                    activation_code: "LPA:1$127.0.0.1$CANCELME".into(),
                    confirmation_code: None,
                    ppr_confirmed: false,
                },
                "direct-cancel-01",
            )
            .await
    });
    reached.notified().await;

    // es10b_cancel must return 409 Conflict and NOT clear the Direct lock.
    let proxy_cancel = svc
        .es10b_cancel(Es10bCancelRequest {
            transaction_id: "01".into(),
            reason: "end_user_rejection".into(),
        })
        .await;
    assert!(matches!(proxy_cancel, Err(AppError::Conflict(_))));
    {
        let st = svc.lock.lock().await;
        assert_eq!(st.active_mode, Some("Direct"));
        assert_eq!(st.active_key.as_deref(), Some("direct-cancel-01"));
    }

    // Direct cancel endpoint sets cancellation flag and download exits cleanly as Cancelled.
    let c = svc.cancel_direct_download().await.unwrap();
    assert!(c.cancelled);
    gate.notify_one();

    let dl_resp = dl.await.unwrap().unwrap();
    assert_eq!(dl_resp.phase, EsimDownloadPhase::Cancelled);
    assert!(svc.lock.lock().await.active_mode.is_none());
    assert!(svc.lock.lock().await.active_key.is_none());

    // Calling cancel when idle reports cancelled: false.
    assert!(!svc.cancel_direct_download().await.unwrap().cancelled);
    srv.abort();
}
