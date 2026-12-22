use std::fs;
use std::path::Path;

use axum::http::header::{COOKIE, HOST, ORIGIN, SET_COOKIE};
use reqwest::StatusCode;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use super::sessions::{StoredSessionsFile, REMEMBER_ME_TTL_SECS};
use super::*;
use crate::clock::boottime_secs;
use crate::httpd::spawn_test_server;
use crate::test_support::test_app_state;

fn extract_cookie_kv(set_cookie: &str) -> String {
    set_cookie
        .split(';')
        .next()
        .expect("Set-Cookie must have key=value")
        .to_string()
}

fn extract_raw_cookie_value(cookie_kv: &str) -> &str {
    cookie_kv
        .split_once('=')
        .expect("cookie key=value must contain '='")
        .1
}

async fn setup_password(client: &reqwest::Client, base: &str, password: &str) {
    let resp = client
        .post(format!("{base}/api/auth/setup"))
        .json(&serde_json::json!({ "password": password }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
}

async fn health_status(client: &reqwest::Client, base: &str, cookie_kv: &str) -> StatusCode {
    client
        .get(format!("{base}/api/health"))
        .header(COOKIE, cookie_kv)
        .send()
        .await
        .unwrap()
        .status()
}

fn sessions_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("state/sessions.json")
}

#[tokio::test]
async fn ephemeral_login_omits_max_age_skips_disk_and_expires_on_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    setup_password(&client, &base, "ephemeral-pass-01").await;
    assert!(!sessions_path(tmp.path()).exists());

    for payload in [
        serde_json::json!({ "password": "ephemeral-pass-01" }),
        serde_json::json!({ "password": "ephemeral-pass-01", "remember_me": false }),
    ] {
        let resp = client
            .post(format!("{base}/api/auth/login"))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let set_cookie = resp
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(
            !set_cookie.to_ascii_lowercase().contains("max-age"),
            "ephemeral cookie must omit Max-Age, got: {set_cookie}"
        );
        assert!(!sessions_path(tmp.path()).exists());

        let cookie_kv = extract_cookie_kv(&set_cookie);
        assert_eq!(
            health_status(&client, &base, &cookie_kv).await,
            StatusCode::OK
        );

        let (restarted_state, _) = test_app_state(tmp.path());
        let (restarted_base, restarted_handle) = spawn_test_server(restarted_state).await;
        assert_eq!(
            health_status(&client, &restarted_base, &cookie_kv).await,
            StatusCode::UNAUTHORIZED
        );
        restarted_handle.abort();
    }

    handle.abort();
}

#[tokio::test]
async fn remembered_login_sets_max_age_hashes_on_disk_and_survives_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    setup_password(&client, &base, "remember-pass-02").await;

    let before = OffsetDateTime::now_utc();
    let resp = client
        .post(format!("{base}/api/auth/login"))
        .json(&serde_json::json!({ "password": "remember-pass-02", "remember_me": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let set_cookie = resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        set_cookie.contains(&format!("Max-Age={REMEMBER_ME_TTL_SECS}")),
        "expected Max-Age={REMEMBER_ME_TTL_SECS}, got: {set_cookie}"
    );
    let body: AuthSessionResponse = resp.json().await.unwrap();
    assert!(body.authenticated);
    let exp_dt = OffsetDateTime::parse(body.expires_at.as_deref().unwrap(), &Rfc3339).unwrap();
    assert!(exp_dt > before + Duration::days(29));
    assert!(exp_dt < before + Duration::days(31));

    let cookie_kv = extract_cookie_kv(&set_cookie);
    let raw_val = extract_raw_cookie_value(&cookie_kv);
    let file_text = fs::read_to_string(sessions_path(tmp.path())).unwrap();
    assert!(
        !file_text.contains(raw_val),
        "sessions.json must store only hashed tokens, never raw cookies"
    );
    let stored: StoredSessionsFile = serde_json::from_str(&file_text).unwrap();
    assert_eq!(stored.sessions.len(), 1);
    assert_eq!(
        stored.sessions[0].token_hash_hex,
        sha256_hex(raw_val.as_bytes())
    );

    handle.abort();

    let (restarted_state, _) = test_app_state(tmp.path());
    let (restarted_base, restarted_handle) = spawn_test_server(restarted_state).await;
    assert_eq!(
        health_status(&client, &restarted_base, &cookie_kv).await,
        StatusCode::OK
    );
    restarted_handle.abort();
}

#[tokio::test]
async fn setup_with_remember_me_persists_across_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    let resp = client
        .post(format!("{base}/api/auth/setup"))
        .json(&serde_json::json!({ "password": "setup-remember-03", "remember_me": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let set_cookie = resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(set_cookie.contains(&format!("Max-Age={REMEMBER_ME_TTL_SECS}")));

    let cookie_kv = extract_cookie_kv(&set_cookie);
    let raw_val = extract_raw_cookie_value(&cookie_kv);
    let file_text = fs::read_to_string(sessions_path(tmp.path())).unwrap();
    assert!(!file_text.contains(raw_val));
    handle.abort();

    let (restarted_state, _) = test_app_state(tmp.path());
    let (restarted_base, restarted_handle) = spawn_test_server(restarted_state).await;
    assert_eq!(
        health_status(&client, &restarted_base, &cookie_kv).await,
        StatusCode::OK
    );
    restarted_handle.abort();
}

#[tokio::test]
async fn logout_clears_cookie_revokes_remembered_session_and_removes_empty_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    setup_password(&client, &base, "logout-remember-04").await;
    let login = client
        .post(format!("{base}/api/auth/login"))
        .json(&serde_json::json!({ "password": "logout-remember-04", "remember_me": true }))
        .send()
        .await
        .unwrap();
    let cookie_kv = extract_cookie_kv(login.headers().get(SET_COOKIE).unwrap().to_str().unwrap());
    assert!(sessions_path(tmp.path()).exists());

    let logout = client
        .post(format!("{base}/api/auth/logout"))
        .header(HOST, "127.0.0.1:9090")
        .header(COOKIE, &cookie_kv)
        .header(ORIGIN, "http://127.0.0.1:9090")
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::OK);
    let cleared = logout.headers().get(SET_COOKIE).unwrap().to_str().unwrap();
    assert!(
        cleared.contains("Max-Age=0"),
        "expected Max-Age=0, got: {cleared}"
    );

    assert_eq!(
        health_status(&client, &base, &cookie_kv).await,
        StatusCode::UNAUTHORIZED
    );
    assert!(
        !sessions_path(tmp.path()).exists(),
        "empty sessions.json should be removed on logout"
    );
    handle.abort();

    let (restarted_state, _) = test_app_state(tmp.path());
    let (restarted_base, restarted_handle) = spawn_test_server(restarted_state).await;
    assert_eq!(
        health_status(&client, &restarted_base, &cookie_kv).await,
        StatusCode::UNAUTHORIZED
    );
    restarted_handle.abort();
}

#[tokio::test]
async fn password_change_revokes_other_remembered_sessions_but_keeps_caller() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    setup_password(&client, &base, "old-password-05").await;
    let login1 = client
        .post(format!("{base}/api/auth/login"))
        .json(&serde_json::json!({ "password": "old-password-05", "remember_me": true }))
        .send()
        .await
        .unwrap();
    let caller_cookie =
        extract_cookie_kv(login1.headers().get(SET_COOKIE).unwrap().to_str().unwrap());

    let login2 = client
        .post(format!("{base}/api/auth/login"))
        .json(&serde_json::json!({ "password": "old-password-05", "remember_me": true }))
        .send()
        .await
        .unwrap();
    let other_cookie =
        extract_cookie_kv(login2.headers().get(SET_COOKIE).unwrap().to_str().unwrap());

    let pw_resp = client
        .put(format!("{base}/api/auth/password"))
        .header(HOST, "127.0.0.1:9090")
        .header(COOKIE, &caller_cookie)
        .header(ORIGIN, "http://127.0.0.1:9090")
        .json(&serde_json::json!({
            "current_password": "old-password-05",
            "new_password": "new-password-05"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pw_resp.status(), StatusCode::OK);
    handle.abort();

    let (restarted_state, _) = test_app_state(tmp.path());
    let (restarted_base, restarted_handle) = spawn_test_server(restarted_state).await;
    assert_eq!(
        health_status(&client, &restarted_base, &caller_cookie).await,
        StatusCode::OK
    );
    assert_eq!(
        health_status(&client, &restarted_base, &other_cookie).await,
        StatusCode::UNAUTHORIZED
    );
    restarted_handle.abort();
}

#[tokio::test]
async fn expired_wall_clock_remembered_session_rejected_even_with_future_boottime() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("state")).unwrap();
    let expired_raw = "expired_wall_clock_session_token_value";
    let stored = StoredSessionsFile {
        sessions: vec![sessions::StoredSessionRecord {
            token_hash_hex: sha256_hex(expired_raw.as_bytes()),
            created_at: "2025-01-01T00:00:00.000Z".into(),
            expires_at: Some("2025-01-31T00:00:00.000Z".into()),
            expires_boottime_s: boottime_secs().saturating_add(REMEMBER_ME_TTL_SECS),
            issued_boottime_s: None,
            boot_id: None,
        }],
    };
    fs::write(
        sessions_path(tmp.path()),
        serde_json::to_vec_pretty(&stored).unwrap(),
    )
    .unwrap();

    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    let cookie_kv = format!("linklan_session={expired_raw}");
    assert_eq!(
        health_status(&client, &base, &cookie_kv).await,
        StatusCode::UNAUTHORIZED
    );
    handle.abort();
}

#[tokio::test]
async fn issuing_over_32_remembered_sessions_caps_file_and_evicts_oldest() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    setup_password(&client, &base, "cap-remember-07").await;
    let mut cookies = Vec::with_capacity(35);
    for _ in 0..35 {
        let resp = client
            .post(format!("{base}/api/auth/login"))
            .json(&serde_json::json!({ "password": "cap-remember-07", "remember_me": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        cookies.push(extract_cookie_kv(
            resp.headers().get(SET_COOKIE).unwrap().to_str().unwrap(),
        ));
    }

    let stored: StoredSessionsFile =
        serde_json::from_slice(&fs::read(sessions_path(tmp.path())).unwrap()).unwrap();
    assert_eq!(stored.sessions.len(), 32);

    for old_cookie in &cookies[..3] {
        assert_eq!(
            health_status(&client, &base, old_cookie).await,
            StatusCode::UNAUTHORIZED
        );
    }
    for live_cookie in &cookies[3..] {
        assert_eq!(
            health_status(&client, &base, live_cookie).await,
            StatusCode::OK
        );
    }
    handle.abort();
}

#[tokio::test]
async fn expired_boottime_remembered_session_rejected_with_future_or_none_wall_clock() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("state")).unwrap();
    let expired_future_wall = "expired_boottime_future_wall_session_tok";
    let expired_no_wall = "expired_boottime_no_wall_session_tok";
    let now_boot = boottime_secs();
    let stored = StoredSessionsFile {
        sessions: vec![
            sessions::StoredSessionRecord {
                token_hash_hex: sha256_hex(expired_future_wall.as_bytes()),
                created_at: "2026-01-01T00:00:00.000Z".into(),
                expires_at: Some("2099-01-01T00:00:00.000Z".into()),
                expires_boottime_s: now_boot.saturating_sub(1),
                issued_boottime_s: Some(0),
                boot_id: sessions::current_boot_id(),
            },
            sessions::StoredSessionRecord {
                token_hash_hex: sha256_hex(expired_no_wall.as_bytes()),
                created_at: "1970-01-01T00:00:00.000Z".into(),
                expires_at: None,
                expires_boottime_s: now_boot,
                issued_boottime_s: Some(0),
                boot_id: sessions::current_boot_id(),
            },
        ],
    };
    fs::write(
        sessions_path(tmp.path()),
        serde_json::to_vec_pretty(&stored).unwrap(),
    )
    .unwrap();

    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    assert_eq!(
        health_status(
            &client,
            &base,
            &format!("linklan_session={expired_future_wall}")
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        health_status(
            &client,
            &base,
            &format!("linklan_session={expired_no_wall}")
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
    handle.abort();
}

#[test]
fn pre_ntp_remembered_session_invalidated_on_boot_id_or_clock_reset() {
    let pre_ntp_utc = time::OffsetDateTime::from_unix_timestamp(1000).unwrap();
    let rec = sessions::StoredSessionRecord {
        token_hash_hex: "h".into(),
        created_at: "1970-01-01T00:16:40.000Z".into(),
        expires_at: None,
        expires_boottime_s: 500 + REMEMBER_ME_TTL_SECS,
        issued_boottime_s: Some(500),
        boot_id: Some("boot-epoch-1".into()),
    };
    // Valid in same boot epoch before expiry.
    assert!(sessions::is_session_unexpired_for_boot(
        &rec,
        600,
        pre_ntp_utc,
        Some("boot-epoch-1")
    ));
    // Rejected if boot_id changes (reboot).
    assert!(!sessions::is_session_unexpired_for_boot(
        &rec,
        600,
        pre_ntp_utc,
        Some("boot-epoch-2")
    ));
    // Rejected if CLOCK_BOOTTIME reset below issuance time.
    assert!(!sessions::is_session_unexpired_for_boot(
        &rec,
        10,
        pre_ntp_utc,
        Some("boot-epoch-1")
    ));
    // Legacy pre-NTP record without boot_id/issued_boottime_s still rejected on clock reset.
    let legacy = sessions::StoredSessionRecord {
        issued_boottime_s: None,
        boot_id: None,
        ..rec
    };
    assert!(!sessions::is_session_unexpired_for_boot(
        &legacy,
        10,
        pre_ntp_utc,
        None
    ));
}

#[tokio::test]
async fn corrupt_or_empty_auth_json_quarantined_and_setup_recovers() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("state")).unwrap();
    let auth_file = tmp.path().join("state/auth.json");
    fs::write(&auth_file, b"").unwrap();

    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    // 0-byte auth.json must be quarantined rather than locking out /api/auth/setup.
    let setup = client
        .post(format!("{base}/api/auth/setup"))
        .json(&serde_json::json!({ "password": "recovered-pass-1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(setup.status(), StatusCode::CREATED);
    assert!(tmp.path().join("state/auth.json.corrupt").is_file());

    // Corrupt JSON after initial setup also quarantines cleanly on login/status.
    fs::write(&auth_file, b"{corrupt").unwrap();
    let login = client
        .post(format!("{base}/api/auth/login"))
        .json(&serde_json::json!({ "password": "recovered-pass-1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::UNAUTHORIZED);
    let setup2 = client
        .post(format!("{base}/api/auth/setup"))
        .json(&serde_json::json!({ "password": "recovered-pass-2" }))
        .send()
        .await
        .unwrap();
    assert_eq!(setup2.status(), StatusCode::CREATED);
    handle.abort();
}
