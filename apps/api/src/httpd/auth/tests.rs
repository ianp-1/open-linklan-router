use super::*;
use crate::httpd::spawn_test_server;
use crate::state::AuthTokens;
use crate::test_support::test_app_state;
use argon2::Params;
use reqwest::StatusCode;
use std::sync::Arc;

#[test]
fn prod_argon2_params_stay_hardened() {
    assert_eq!(store::PROD_ARGON2_M_COST, 16_384);
    assert_eq!(store::PROD_ARGON2_T_COST, 2);
    assert_eq!(store::PROD_ARGON2_P_COST, 1);
    assert!(Params::new(
        store::PROD_ARGON2_M_COST,
        store::PROD_ARGON2_T_COST,
        store::PROD_ARGON2_P_COST,
        None
    )
    .is_ok());
}

#[test]
fn argon2_concurrency_is_serialized_with_single_permit() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    assert_eq!(store::PROD_ARGON2_M_COST, 16_384);

    let tmp = tempfile::tempdir().unwrap();
    let mgr = AuthManager::new(
        tmp.path(),
        Arc::new(AuthTokens {
            lcd_token: "lcd_t".into(),
            stub_token: "stub_t".into(),
        }),
    );
    assert_eq!(mgr.argon_sem.available_permits(), 1);

    // Holding the process-wide Argon2 serialization mutex must block hash_password_blocking.
    let guard = store::argon2_serialize_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let done = Arc::new(AtomicBool::new(false));
    let done_bg = Arc::clone(&done);
    let h = std::thread::spawn(move || {
        let hashed = hash_password_blocking("serialized-pw-123".to_string()).unwrap();
        done_bg.store(true, Ordering::Release);
        hashed
    });
    std::thread::sleep(Duration::from_millis(30));
    assert!(
        !done.load(Ordering::Acquire),
        "hash_password_blocking must wait while Argon2 mutex is held"
    );
    drop(guard);
    let hashed = h.join().unwrap();
    assert!(done.load(Ordering::Acquire));

    // verify_password_blocking must also serialize on the same mutex.
    let guard = store::argon2_serialize_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let v_done = Arc::new(AtomicBool::new(false));
    let v_done_bg = Arc::clone(&v_done);
    let vh = std::thread::spawn(move || {
        let ok = verify_password_blocking("serialized-pw-123".to_string(), hashed).unwrap();
        v_done_bg.store(true, Ordering::Release);
        ok
    });
    std::thread::sleep(Duration::from_millis(30));
    assert!(
        !v_done.load(Ordering::Acquire),
        "verify_password_blocking must wait while Argon2 mutex is held"
    );
    drop(guard);
    assert!(vh.join().unwrap());
}

#[tokio::test]
async fn concurrent_setup_allows_only_one_and_concurrent_token_rmw_keeps_all_tokens() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    let (r1, r2) = tokio::join!(
        client
            .post(format!("{base}/api/auth/setup"))
            .json(&serde_json::json!({"password": "first-password-123"}))
            .send(),
        client
            .post(format!("{base}/api/auth/setup"))
            .json(&serde_json::json!({"password": "second-password-456"}))
            .send(),
    );
    let s1 = r1.unwrap().status();
    let s2 = r2.unwrap().status();
    assert!(
        (s1 == StatusCode::CREATED && s2 == StatusCode::CONFLICT)
            || (s2 == StatusCode::CREATED && s1 == StatusCode::CONFLICT),
        "expected one 201 and one 409, got {s1} and {s2}"
    );
    let winner_pw = if s1 == StatusCode::CREATED {
        "first-password-123"
    } else {
        "second-password-456"
    };
    let login_resp = client
        .post(format!("{base}/api/auth/login"))
        .json(&serde_json::json!({"password": winner_pw}))
        .send()
        .await
        .unwrap();
    assert_eq!(login_resp.status(), StatusCode::OK);
    let cookie_kv = login_resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let tok0: AuthTokenCreatedResponse = client
        .post(format!("{base}/api/auth/tokens"))
        .header(HOST, "127.0.0.1:9090")
        .header(COOKIE, &cookie_kv)
        .header(ORIGIN, "http://127.0.0.1:9090")
        .header("content-type", "application/json")
        .body(r#"{"label":"t0"}"#)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let mut futs = Vec::new();
    for i in 0..8 {
        let c = client.clone();
        let b = base.clone();
        let t0 = tok0.token.clone();
        futs.push(tokio::spawn(async move {
            c.post(format!("{b}/api/auth/tokens"))
                .header(AUTHORIZATION, format!("Bearer {t0}"))
                .header("content-type", "application/json")
                .body(format!(r#"{{"label":"c{i}"}}"#))
                .send()
                .await
                .unwrap()
                .status()
        }));
    }
    for f in futs {
        assert_eq!(f.await.unwrap(), StatusCode::CREATED);
    }

    let list: AuthTokenListResponse = client
        .get(format!("{base}/api/auth/tokens"))
        .header(AUTHORIZATION, format!("Bearer {}", tok0.token))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list.tokens.len(), 9);
    handle.abort();
}

#[tokio::test]
async fn bearer_store_throttles_writes_enforces_wall_clock_expiry_and_protects_corrupt_json() {
    let tmp = tempfile::tempdir().unwrap();
    let mgr = AuthManager::new(
        tmp.path(),
        Arc::new(AuthTokens {
            lcd_token: "lcd_t".into(),
            stub_token: "stub_t".into(),
        }),
    );

    let live_raw = "llk_valid_throttle_token_001";
    mgr.append_token_record(StoredTokenRecord {
        id: "tok_live".into(),
        label: "live".into(),
        token_prefix: "llk_valid_th".into(),
        token_hash_hex: sha256_hex(live_raw.as_bytes()),
        scope: TokenScope::Admin,
        created_at: now_rfc3339(),
        expires_at: Some("2099-01-01T00:00:00.000Z".into()),
        expires_boottime_s: Some(boottime_secs().saturating_add(3600)),
        last_used_at: None,
    })
    .await
    .unwrap();

    // First verify flushes last_used_at; immediate second verify is throttled (no disk rewrite).
    assert_eq!(
        mgr.verify_and_touch_bearer(live_raw).await,
        Some(TokenScope::Admin)
    );
    let mtime1 = fs::metadata(mgr.tokens_path()).unwrap().modified().unwrap();
    let content1 = fs::read_to_string(mgr.tokens_path()).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    assert_eq!(
        mgr.verify_and_touch_bearer(live_raw).await,
        Some(TokenScope::Admin)
    );
    let mtime2 = fs::metadata(mgr.tokens_path()).unwrap().modified().unwrap();
    let content2 = fs::read_to_string(mgr.tokens_path()).unwrap();
    assert_eq!(mtime1, mtime2);
    assert_eq!(content1, content2);

    // Wall-clock expired token is rejected even when expires_boottime_s is in the future (post-reboot).
    let expired_raw = "llk_expired_after_reboot_002";
    mgr.append_token_record(StoredTokenRecord {
        id: "tok_exp".into(),
        label: "expired".into(),
        token_prefix: "llk_expired_".into(),
        token_hash_hex: sha256_hex(expired_raw.as_bytes()),
        scope: TokenScope::Admin,
        created_at: "2025-01-01T00:00:00.000Z".into(),
        expires_at: Some("2025-01-02T00:00:00.000Z".into()),
        expires_boottime_s: Some(boottime_secs().saturating_add(86_400)),
        last_used_at: None,
    })
    .await
    .unwrap();
    assert!(mgr.verify_and_touch_bearer(expired_raw).await.is_none());

    // Corrupt tokens.json must NOT be wiped on append.
    fs::write(mgr.tokens_path(), b"{corrupt json").unwrap();
    let err = mgr
        .append_token_record(StoredTokenRecord {
            id: "tok_new".into(),
            label: "new".into(),
            token_prefix: "llk_new_0000".into(),
            token_hash_hex: sha256_hex(b"llk_new"),
            scope: TokenScope::Admin,
            created_at: now_rfc3339(),
            expires_at: None,
            expires_boottime_s: None,
            last_used_at: None,
        })
        .await;
    assert!(err.is_err());
    assert_eq!(fs::read(mgr.tokens_path()).unwrap(), b"{corrupt json");
}

#[tokio::test]
async fn bearer_cache_picks_up_external_tokens_json_updates() {
    let tmp = tempfile::tempdir().unwrap();
    let mgr = AuthManager::new(
        tmp.path(),
        Arc::new(AuthTokens {
            lcd_token: "lcd_t".into(),
            stub_token: "stub_t".into(),
        }),
    );

    let first_raw = "llk_first_cached_token_001";
    mgr.append_token_record(StoredTokenRecord {
        id: "tok_first".into(),
        label: "first".into(),
        token_prefix: "llk_first_ca".into(),
        token_hash_hex: sha256_hex(first_raw.as_bytes()),
        scope: TokenScope::Admin,
        created_at: now_rfc3339(),
        expires_at: None,
        expires_boottime_s: None,
        last_used_at: None,
    })
    .await
    .unwrap();
    assert_eq!(
        mgr.verify_and_touch_bearer(first_raw).await,
        Some(TokenScope::Admin)
    );

    let ext_raw = "llk_external_append_token_002";
    let mut file: store::StoredTokensFile =
        serde_json::from_slice(&fs::read(mgr.tokens_path()).unwrap()).unwrap();
    file.tokens.insert(
        0,
        StoredTokenRecord {
            id: "tok_ext".into(),
            label: "external".into(),
            token_prefix: "llk_external".into(),
            token_hash_hex: sha256_hex(ext_raw.as_bytes()),
            scope: TokenScope::ReadOnly,
            created_at: now_rfc3339(),
            expires_at: None,
            expires_boottime_s: None,
            last_used_at: None,
        },
    );
    fs::write(mgr.tokens_path(), serde_json::to_vec(&file).unwrap()).unwrap();
    assert_eq!(
        mgr.verify_and_touch_bearer(ext_raw).await,
        Some(TokenScope::ReadOnly)
    );
    assert_eq!(
        mgr.verify_and_touch_bearer(first_raw).await,
        Some(TokenScope::Admin)
    );
}

#[tokio::test]
async fn login_failures_and_last_used_cache_stay_bounded_and_prune_deleted_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let mgr = AuthManager::new(
        tmp.path(),
        Arc::new(AuthTokens {
            lcd_token: "lcd_t".into(),
            stub_token: "stub_t".into(),
        }),
    );

    // Expired failure entries are pruned and active distinct IPs stay capped at 256.
    for i in 0..300u32 {
        let ip = IpAddr::V4(Ipv4Addr::new(
            10,
            0,
            ((i >> 8) & 0xff) as u8,
            (i & 0xff) as u8,
        ));
        mgr.record_login_failure_at(ip, 100);
    }
    assert_eq!(mgr.test_map_lens().0, 256);

    let fresh_ip = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
    mgr.record_login_failure_at(fresh_ip, 200);
    assert_eq!(mgr.test_map_lens().0, 1);

    // Deleted token IDs are pruned from last_used_cache on tokens.json reload.
    let raw1 = "llk_prune_one_0001";
    let raw2 = "llk_prune_two_0002";
    for (id, raw) in [("tok_1", raw1), ("tok_2", raw2)] {
        mgr.append_token_record(StoredTokenRecord {
            id: id.into(),
            label: id.into(),
            token_prefix: "llk_prune_".into(),
            token_hash_hex: sha256_hex(raw.as_bytes()),
            scope: TokenScope::Admin,
            created_at: now_rfc3339(),
            expires_at: None,
            expires_boottime_s: None,
            last_used_at: None,
        })
        .await
        .unwrap();
    }
    assert!(mgr.verify_and_touch_bearer(raw1).await.is_some());
    assert!(mgr.verify_and_touch_bearer(raw2).await.is_some());
    assert_eq!(mgr.test_map_lens().1, 2);

    let mut file: store::StoredTokensFile =
        serde_json::from_slice(&fs::read(mgr.tokens_path()).unwrap()).unwrap();
    file.tokens.retain(|r| r.id == "tok_2");
    fs::write(mgr.tokens_path(), serde_json::to_vec(&file).unwrap()).unwrap();
    let listed = mgr.read_tokens_async().await;
    assert_eq!(listed.tokens.len(), 1);
    assert_eq!(mgr.test_map_lens().1, 1);
}

#[tokio::test]
async fn legacy_tokens_json_without_scope_defaults_to_admin() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("state")).unwrap();
    let legacy_raw = "llk_legacy_pre_scope_token_001";
    let legacy_json = serde_json::json!({
        "tokens": [
            {
                "id": "tok_legacy_01",
                "label": "legacy-ios",
                "token_prefix": "llk_legacy_p",
                "token_hash_hex": sha256_hex(legacy_raw.as_bytes()),
                "created_at": "2026-01-01T00:00:00.000Z",
                "expires_at": null,
                "expires_boottime_s": null,
                "last_used_at": null
            }
        ]
    });
    fs::write(
        tmp.path().join("state/tokens.json"),
        serde_json::to_vec_pretty(&legacy_json).unwrap(),
    )
    .unwrap();

    let mgr = AuthManager::new(
        tmp.path(),
        Arc::new(AuthTokens {
            lcd_token: "lcd_t".into(),
            stub_token: "stub_t".into(),
        }),
    );
    assert_eq!(
        mgr.verify_and_touch_bearer(legacy_raw).await,
        Some(TokenScope::Admin)
    );
    let listed = mgr.read_tokens_async().await;
    assert_eq!(listed.tokens.len(), 1);
    assert_eq!(listed.tokens[0].scope, TokenScope::Admin);
}

#[tokio::test]
async fn bearer_scopes_enforce_read_only_and_delete_revokes_immediately() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = test_app_state(tmp.path());
    let (base, handle) = spawn_test_server(state).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    let setup = client
        .post(format!("{base}/api/auth/setup"))
        .json(&serde_json::json!({"password": "scope-revoke-pass-01"}))
        .send()
        .await
        .unwrap();
    assert_eq!(setup.status(), StatusCode::CREATED);
    let cookie_kv = setup
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // Default scope (omitted) creates an admin token.
    let admin_tok: AuthTokenCreatedResponse = client
        .post(format!("{base}/api/auth/tokens"))
        .header(HOST, "127.0.0.1:9090")
        .header(COOKIE, &cookie_kv)
        .header(ORIGIN, "http://127.0.0.1:9090")
        .json(&serde_json::json!({"label": "admin-cli"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(admin_tok.scope, TokenScope::Admin);

    // Explicit read_only scope creates a read-only token.
    let ro_resp = client
        .post(format!("{base}/api/auth/tokens"))
        .header(AUTHORIZATION, format!("Bearer {}", admin_tok.token))
        .json(&serde_json::json!({"label": "monitor-ro", "scope": "read_only"}))
        .send()
        .await
        .unwrap();
    assert_eq!(ro_resp.status(), StatusCode::CREATED);
    let ro_tok: AuthTokenCreatedResponse = ro_resp.json().await.unwrap();
    assert_eq!(ro_tok.scope, TokenScope::ReadOnly);

    // GET /api/auth/tokens reports accurate scopes for both tokens.
    let listed: AuthTokenListResponse = client
        .get(format!("{base}/api/auth/tokens"))
        .header(AUTHORIZATION, format!("Bearer {}", ro_tok.token))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed.tokens.len(), 2);
    assert_eq!(
        listed
            .tokens
            .iter()
            .find(|t| t.id == admin_tok.id)
            .unwrap()
            .scope,
        TokenScope::Admin
    );
    assert_eq!(
        listed
            .tokens
            .iter()
            .find(|t| t.id == ro_tok.id)
            .unwrap()
            .scope,
        TokenScope::ReadOnly
    );

    // ReadOnly token can perform GET and HEAD requests.
    let get_health = client
        .get(format!("{base}/api/health"))
        .header(AUTHORIZATION, format!("Bearer {}", ro_tok.token))
        .send()
        .await
        .unwrap();
    assert_eq!(get_health.status(), StatusCode::OK);
    let head_health = client
        .head(format!("{base}/api/health"))
        .header(AUTHORIZATION, format!("Bearer {}", ro_tok.token))
        .send()
        .await
        .unwrap();
    assert_eq!(head_health.status(), StatusCode::OK);

    // ReadOnly token is rejected with 403 Forbidden ApiError on all mutations,
    // including POST/DELETE /api/auth/tokens and normal API mutations.
    for resp in [
        client
            .post(format!("{base}/api/auth/tokens"))
            .header(AUTHORIZATION, format!("Bearer {}", ro_tok.token))
            .json(&serde_json::json!({"label": "escalate"}))
            .send()
            .await
            .unwrap(),
        client
            .delete(format!("{base}/api/auth/tokens/{}", admin_tok.id))
            .header(AUTHORIZATION, format!("Bearer {}", ro_tok.token))
            .send()
            .await
            .unwrap(),
        client
            .put(format!("{base}/api/lcd/settings"))
            .header(AUTHORIZATION, format!("Bearer {}", ro_tok.token))
            .json(&serde_json::json!({"stealth": true}))
            .send()
            .await
            .unwrap(),
        client
            .post(format!("{base}/api/auth/logout"))
            .header(AUTHORIZATION, format!("Bearer {}", ro_tok.token))
            .send()
            .await
            .unwrap(),
    ] {
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let err: crate::types::ApiError = resp.json().await.unwrap();
        assert_eq!(err.code, "forbidden");
        assert!(err.message.contains("read_only"), "got {}", err.message);
    }

    // Admin token revokes the read_only token immediately.
    let revoke_resp = client
        .delete(format!("{base}/api/auth/tokens/{}", ro_tok.id))
        .header(AUTHORIZATION, format!("Bearer {}", admin_tok.token))
        .send()
        .await
        .unwrap();
    assert_eq!(revoke_resp.status(), StatusCode::OK);
    let revoked: AuthTokenRevokedResponse = revoke_resp.json().await.unwrap();
    assert_eq!(
        revoked,
        AuthTokenRevokedResponse {
            id: ro_tok.id.clone(),
            revoked: true,
        }
    );

    // Revoked token is immediately rejected with 401 (cache invalidated).
    let after_revoke = client
        .get(format!("{base}/api/health"))
        .header(AUTHORIZATION, format!("Bearer {}", ro_tok.token))
        .send()
        .await
        .unwrap();
    assert_eq!(after_revoke.status(), StatusCode::UNAUTHORIZED);

    // Second delete of the same id returns 404 Not Found.
    let second_delete = client
        .delete(format!("{base}/api/auth/tokens/{}", ro_tok.id))
        .header(AUTHORIZATION, format!("Bearer {}", admin_tok.token))
        .send()
        .await
        .unwrap();
    assert_eq!(second_delete.status(), StatusCode::NOT_FOUND);

    // Admin token can revoke itself; subsequent use fails with 401.
    let self_revoke = client
        .delete(format!("{base}/api/auth/tokens/{}", admin_tok.id))
        .header(AUTHORIZATION, format!("Bearer {}", admin_tok.token))
        .send()
        .await
        .unwrap();
    assert_eq!(self_revoke.status(), StatusCode::OK);
    let after_self = client
        .get(format!("{base}/api/auth/tokens"))
        .header(AUTHORIZATION, format!("Bearer {}", admin_tok.token))
        .send()
        .await
        .unwrap();
    assert_eq!(after_self.status(), StatusCode::UNAUTHORIZED);

    // Cookie session confirms tokens list is now empty.
    let final_list: AuthTokenListResponse = client
        .get(format!("{base}/api/auth/tokens"))
        .header(COOKIE, &cookie_kv)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(final_list.tokens.is_empty());

    handle.abort();
}
