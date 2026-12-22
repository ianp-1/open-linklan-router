use super::*;
use axum::{routing::get, Router};
use clap::Parser;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::path::Path;
use tokio::net::TcpListener;

async fn ota(
    d: &Path,
    ch: &str,
    ver: &str,
    seq: u64,
    bad: u8,
) -> (OtaUpdater, tokio::task::JoinHandle<()>) {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let bin = b"#!/bin/sh\necho ok\n".to_vec();
    let sha = if bad == 2 {
        "0".repeat(64)
    } else {
        hex::encode(sha256_digest(&SHA256, &bin).as_ref())
    };
    let mb = format!(
        r#"{{"schema":1,"channel":"{ch}","version":"{ver}","build_seq":{seq},"min_compatible_version":"1.0.0","min_boot_stub_version":1,"binary_sha256":"{sha}","binary_size":{},"download_url":"{url}/b","key_id":"t"}}"#,
        bin.len()
    )
    .into_bytes();
    let mut sig = kp.sign(&mb).as_ref().to_vec();
    if bad == 1 {
        sig[0] ^= 0xff;
    }
    let app = Router::new()
        .route("/manifest.v1.json", get(move || async move { mb }))
        .route("/manifest.v1.json.sig", get(move || async move { sig }))
        .route("/b", get(move || async move { bin }));
    let h = tokio::spawn(async move {
        let _ = axum::serve(l, app).await;
    });
    let (ds, pk) = (d.to_str().unwrap(), hex::encode(kp.public_key().as_ref()));
    let a = CliArgs::parse_from([
        "x",
        "--data-dir",
        ds,
        "--ota-url",
        &url,
        "--ota-pubkey",
        &pk,
    ]);
    let cfg = Arc::new(RwLock::new(AgentConfig::default()));
    (OtaUpdater::new(&a, cfg, Arc::new(EventHub::new())), h)
}

#[test]
fn unconfigured_ota_pubkey_rejects_manifest() {
    let zero_kp = Ed25519KeyPair::from_seed_unchecked(&[0u8; 32]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let a = CliArgs::parse_from(["x", "--data-dir", dir.path().to_str().unwrap()]);
    let up = OtaUpdater::new(
        &a,
        Arc::new(RwLock::new(AgentConfig::default())),
        Arc::new(EventHub::new()),
    );
    let mb = br#"{"schema":1,"channel":"stable","version":"9.9.9","build_seq":99,"min_compatible_version":"1.0.0","min_boot_stub_version":1,"binary_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","binary_size":10,"download_url":"https://example.invalid/b","key_id":"user-key-1"}"#;
    let forged_sig = zero_kp.sign(mb);
    assert!(matches!(
        up.verify_manifest(mb, forged_sig.as_ref()),
        Err(AppError::BadRequest(_))
    ));
}

#[tokio::test]
async fn updater_verifies_ed25519_stages_promotes_enforces_anti_rollback_and_restores_version() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("slots/a")).unwrap();
    fs::write(tmp.path().join("slots/a/linklan-agent"), b"#!/bin/sh\n").unwrap();
    let cfg = tmp.path().join("config.toml");
    fs::write(&cfg, "device_name = \"orig\"\n").unwrap();

    let (up, h) = ota(tmp.path(), "stable", "1.2.0", 5, 0).await;
    let chk = up.check_ota(OtaCheckRequest::default()).await.unwrap();
    assert!(chk.update_available);
    let st = up
        .apply_ota(OtaApplyRequest::default(), Some("k1"))
        .await
        .unwrap();
    assert_eq!(st.trial_slot.as_deref(), Some("b"));
    assert!(tmp.path().join("slots/b/linklan-agent").is_file());

    // Simulate start.sh promoting trial slot b externally after /api/health passes.
    let st_dir = tmp.path().join("state");
    fs::remove_file(st_dir.join("trial_slot")).unwrap();
    state::write_state_kv(
        &st_dir,
        &[
            ("active_slot", "b"),
            ("current_version", "1.2.0"),
            ("current_build_seq", "5"),
            ("slot_b_version", "1.2.0"),
            ("trial_attempts", "0"),
        ],
    )
    .unwrap();
    let promoted = up.get_ota_status().await.unwrap();
    assert_eq!(promoted.active_slot, "b");
    assert_eq!(promoted.current_version, "1.2.0");
    assert_eq!(promoted.current_build_seq, 5);
    assert_eq!(promoted.trial_slot, None);
    assert!(up
        .apply_ota(OtaApplyRequest::default(), Some("k-downgrade"))
        .await
        .is_err());
    h.abort();

    // Mutate config.toml on slot B and verify rollback restores pre-OTA config.toml.bak (M20).
    fs::write(&cfg, "device_name = \"mutated-on-slot-b\"\n").unwrap();
    let rb = up.rollback_ota().await.unwrap();
    assert_eq!(rb.active_slot, "a");
    assert_eq!(rb.current_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(rb.current_build_seq, 5);
    assert_eq!(
        fs::read_to_string(&cfg).unwrap(),
        "device_name = \"orig\"\n"
    );

    let t2 = tempfile::tempdir().unwrap();
    let bads = [
        ("stable", "1.2.0", 5, 1),
        ("stable", "1.0.0", 1, 0),
        ("beta", "1.2.0", 5, 0),
        ("stable", "1.2.0", 5, 2),
    ];
    for (ch, ver, seq, bad) in bads {
        let (u, srv) = ota(t2.path(), ch, ver, seq, bad).await;
        assert!(u.apply_ota(OtaApplyRequest::default(), None).await.is_err());
        srv.abort();
    }
    assert!(!t2.path().join("slots/b/linklan-agent.tmp").exists());
}

#[test]
fn resolve_manifest_base_routes_channels_and_preserves_overrides() {
    let default_base = "https://ota.example.test/releases/download";
    assert_eq!(
        resolve_manifest_base(None, default_base, OtaChannel::Stable),
        "https://ota.example.test/releases/download/stable"
    );
    assert_eq!(
        resolve_manifest_base(None, default_base, OtaChannel::Beta),
        "https://ota.example.test/releases/download/beta"
    );
    assert_eq!(
        resolve_manifest_base(None, &format!("{default_base}/stable/"), OtaChannel::Beta),
        "https://ota.example.test/releases/download/stable"
    );
    assert_eq!(
        resolve_manifest_base(
            None,
            "https://github.com/ianp-1/open-linklan-router/releases/latest/download",
            OtaChannel::Stable,
        ),
        "https://github.com/ianp-1/open-linklan-router/releases/latest/download"
    );
    assert_eq!(
        resolve_manifest_base(
            Some("http://127.0.0.1:9999/"),
            default_base,
            OtaChannel::Beta
        ),
        "http://127.0.0.1:9999"
    );
}

#[tokio::test]
async fn start_sh_health_probe_preserves_crlf_terminator() {
    let script = include_str!("../../scripts/start.sh");
    assert!(
        !script.contains("req=\"$(printf"),
        "command substitution strips trailing \\n from HTTP/1.1 request terminator"
    );
    assert!(script.contains("send_health_req()"));

    #[cfg(unix)]
    {
        use axum::http::{header::AUTHORIZATION, HeaderMap, StatusCode};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let start = script
            .find("send_health_req() {")
            .expect("send_health_req function");
        let end = script[start..]
            .find("\n}\n")
            .expect("end of send_health_req")
            + start
            + 3;
        let fn_def = &script[start..end];
        let sh_out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("{fn_def}\nsend_health_req 'tok-abc-123'"))
            .output()
            .expect("run /bin/sh send_health_req");
        assert!(sh_out.status.success());
        let raw_req = sh_out.stdout;
        assert!(
            raw_req.ends_with(b"\r\n\r\n"),
            "HTTP/1.1 request must end with CRLFCRLF, got {:?}",
            &raw_req[raw_req.len().saturating_sub(8)..]
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/api/health",
            get(|headers: HeaderMap| async move {
                if headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok())
                    == Some("Bearer tok-abc-123")
                {
                    StatusCode::OK
                } else {
                    StatusCode::UNAUTHORIZED
                }
            }),
        );
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(&raw_req).await.unwrap();
        let mut resp = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            stream.read_to_end(&mut resp),
        )
        .await
        .expect("hyper HTTP/1.1 must respond promptly without EOF/timeout")
        .unwrap();
        let text = String::from_utf8_lossy(&resp);
        assert!(text.starts_with("HTTP/1.1 200 OK"), "got {text}");
        srv.abort();
    }
}

#[tokio::test]
async fn check_ota_returns_200_no_update_when_manifest_is_404() {
    let tmp = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let app = Router::new().route(
        "/manifest.v1.json",
        get(|| async { axum::http::StatusCode::NOT_FOUND }),
    );
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let args = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        tmp.path().to_str().unwrap(),
        "--ota-url",
        &url,
    ]);
    let up = OtaUpdater::new(
        &args,
        Arc::new(RwLock::new(AgentConfig::default())),
        Arc::new(EventHub::new()),
    );
    let resp = up.check_ota(OtaCheckRequest::default()).await.unwrap();
    assert!(!resp.update_available);
    assert!(resp.boot_stub_compatible);
    assert!(resp.latest_manifest.is_none());
    assert!(resp.message.contains("no release published"));
    srv.abort();
}

#[tokio::test]
async fn check_ota_reports_no_update_when_active_slot_sha_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let slot_a = tmp.path().join("slots/a");
    fs::create_dir_all(&slot_a).unwrap();
    fs::write(slot_a.join("linklan-agent"), b"#!/bin/sh\necho ok\n").unwrap();

    let (up, h) = ota(tmp.path(), "beta", "1.0.0-beta.newsha1", 99, 0).await;
    let resp = up
        .check_ota(OtaCheckRequest {
            channel: Some(OtaChannel::Beta),
        })
        .await
        .unwrap();
    assert!(!resp.update_available);
    assert!(resp.boot_stub_compatible);
    assert!(resp.latest_manifest.is_some());
    assert!(resp.message.contains("latest binary"));
    h.abort();
}

#[tokio::test]
async fn apply_ota_emits_monotonic_progress_events_and_resets_on_failure() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("slots/a")).unwrap();
    fs::write(tmp.path().join("slots/a/linklan-agent"), b"#!/bin/sh\n").unwrap();

    let (up, h) = ota(tmp.path(), "stable", "1.3.0", 6, 0).await;
    let (mut sub, _) = up.events.subscribe(None);
    let st = up
        .apply_ota(
            OtaApplyRequest {
                version: Some("1.3.0".into()),
                ..Default::default()
            },
            Some("prog-ok"),
        )
        .await
        .unwrap();
    let final_prog = st.progress.expect("restarting progress on apply_ota");
    assert_eq!(final_prog.phase, OtaProgressPhase::Restarting);
    assert_eq!(final_prog.percent, 94);

    let mut seen = Vec::new();
    while let Ok(seq) = sub.rx.try_recv() {
        if let SseEvent::OtaState(d) = seq.event {
            if let Some(p) = d.progress {
                seen.push((p.phase, p.percent));
            }
        }
    }
    assert!(
        seen.len() >= 4,
        "expected >=4 progress events, got {seen:?}"
    );
    assert_eq!(seen[0], (OtaProgressPhase::Checking, 3));
    assert!(seen
        .iter()
        .any(|(ph, _)| *ph == OtaProgressPhase::Downloading));
    assert!(seen
        .iter()
        .any(|(ph, pct)| *ph == OtaProgressPhase::Verifying && *pct == 86));
    assert_eq!(*seen.last().unwrap(), (OtaProgressPhase::Restarting, 94));
    for win in seen.windows(2) {
        assert!(win[0].1 <= win[1].1, "non-monotonic progress: {seen:?}");
    }
    assert_eq!(download_percent(0, 100), 5);
    assert_eq!(download_percent(100, 100), 82);
    assert_eq!(trial_percent(60, 60), 94);
    assert_eq!(trial_percent(60, 0), 99);
    h.abort();

    let tmp_fail = tempfile::tempdir().unwrap();
    let (up_fail, h_fail) = ota(tmp_fail.path(), "stable", "1.3.0", 6, 2).await;
    let (mut sub_fail, _) = up_fail.events.subscribe(None);
    assert!(up_fail
        .apply_ota(OtaApplyRequest::default(), None)
        .await
        .is_err());
    let mut saw_failed = false;
    while let Ok(seq) = sub_fail.rx.try_recv() {
        if let SseEvent::OtaState(d) = seq.event {
            if d.progress
                .is_some_and(|p| p.phase == OtaProgressPhase::Failed && p.percent == 0)
            {
                saw_failed = true;
            }
        }
    }
    assert!(saw_failed, "expected Failed SSE progress event");
    assert!(up_fail.get_ota_status().await.unwrap().progress.is_none());
    h_fail.abort();
}

#[test]
fn start_sh_protects_android_packages_without_holding_lock_fd() {
    let script = include_str!("../../scripts/start.sh");
    assert!(script.contains("protect_android_packages"));
    assert!(script.contains("duraspeed addwhitelist"));
    assert!(script.contains("deviceidle whitelist"));
    assert!(script.contains("RUN_ANY_IN_BACKGROUND"));
    assert!(script.contains(") 9>&- </dev/null >/dev/null 2>&1 &"));
}
