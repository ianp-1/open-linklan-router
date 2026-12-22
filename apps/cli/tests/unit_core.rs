use std::collections::BTreeMap;
use std::fs;
use std::sync::Mutex;

use linklan_cli::commands::auth::parse_pair_input;
use linklan_cli::config::{self, ConfigFile, ProfileConfig, TokenSource, TransportKind};
use linklan_cli::error::{
    status_to_exit_code, CliError, EXIT_AUTH, EXIT_CONFLICT, EXIT_ERROR, EXIT_GUARD_REFUSED,
    EXIT_OK, EXIT_SIGINT, EXIT_UNREACHABLE, EXIT_USAGE,
};
use linklan_cli::openapi::{self, IdempotencyHeader};
use linklan_cli::output::{
    confirm_guard, format_plain, project_fields, OutputConfig, OutputMode, SafetyTier,
};
use linklan_cli::redact;
use linklan_cli::sse::{event_matches_filter, parse_duration_arg, SseItem, SseParser};
use linklan_types::ApiError;
use serde_json::json;

static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn clap_command_tree_passes_debug_assert() {
    use clap::CommandFactory;
    linklan_cli::commands::Cli::command().debug_assert();
}

#[test]
fn exit_codes_match_specification() {
    assert_eq!(EXIT_OK, 0);
    assert_eq!(EXIT_ERROR, 1);
    assert_eq!(EXIT_USAGE, 2);
    assert_eq!(EXIT_AUTH, 3);
    assert_eq!(EXIT_UNREACHABLE, 4);
    assert_eq!(EXIT_CONFLICT, 5);
    assert_eq!(EXIT_GUARD_REFUSED, 6);
    assert_eq!(EXIT_SIGINT, 130);

    assert_eq!(status_to_exit_code(400), EXIT_USAGE);
    assert_eq!(status_to_exit_code(422), EXIT_USAGE);
    assert_eq!(status_to_exit_code(401), EXIT_AUTH);
    assert_eq!(status_to_exit_code(403), EXIT_AUTH);
    assert_eq!(status_to_exit_code(421), EXIT_UNREACHABLE);
    assert_eq!(status_to_exit_code(409), EXIT_CONFLICT);
    assert_eq!(status_to_exit_code(500), EXIT_ERROR);
    assert_eq!(status_to_exit_code(503), EXIT_ERROR);

    let err = CliError::from_api(
        409,
        ApiError {
            code: "busy".into(),
            message: "ISD-R lock active".into(),
            retryable: true,
            details: Some("retry later".into()),
            request_id: Some("req-42".into()),
        },
    );
    assert_eq!(err.exit_code(), EXIT_CONFLICT);
    let j = err.to_error_json();
    assert_eq!(j["code"], "busy");
    assert_eq!(j["retryable"], true);
    assert_eq!(j["request_id"], "req-42");
    assert_eq!(j["exit_code"], 5);
    assert_eq!(CliError::Interrupted.exit_code(), EXIT_SIGINT);
}

#[test]
fn fields_projection_and_plain_format() {
    let payload = json!({
        "device_name": "LA7-5G",
        "rsrp": -82.5,
        "sinr": 18.2,
        "nested": {
            "active_wan": "cellular",
            "deep": { "ok": true }
        },
        "extra": "dropped"
    });
    let fields = vec![
        "rsrp".to_string(),
        "nested.active_wan".to_string(),
        "nested.deep.ok".to_string(),
    ];
    let proj = project_fields(&payload, &fields);
    assert_eq!(proj["rsrp"], -82.5);
    assert_eq!(proj["nested"]["active_wan"], "cellular");
    assert_eq!(proj["nested"]["deep"]["ok"], true);
    assert!(proj.get("extra").is_none());
    assert!(proj.get("device_name").is_none());

    let plain = format_plain(&proj);
    assert!(plain.contains("rsrp=-82.5"));
    assert!(plain.contains("nested.active_wan=cellular"));
    assert!(plain.contains("nested.deep.ok=true"));

    let arr = json!([
        { "id": "a", "val": 1, "drop": "x" },
        { "id": "b", "val": 2, "drop": "y" }
    ]);
    let arr_proj = project_fields(&arr, &["id".into(), "val".into()]);
    let arr_plain = format_plain(&arr_proj);
    assert_eq!(arr_plain, "a\t1\nb\t2");
}

#[test]
fn safety_guards_enforce_read_only_destructive_and_typed_confirm() {
    let out_no_yes = OutputConfig {
        mode: OutputMode::Json,
        fields: None,
        quiet: false,
        reveal: false,
        dry_run: false,
        yes: false,
        no_color: true,
        is_tty: false,
    };
    let mut out_yes = out_no_yes.clone();
    out_yes.yes = true;

    let ro_err = confirm_guard(&out_yes, true, &SafetyTier::SafeWrite, None).unwrap_err();
    assert_eq!(ro_err.exit_code(), EXIT_GUARD_REFUSED);

    let dest = SafetyTier::Destructive {
        action: "reboot".into(),
        blast_radius: "severs links".into(),
    };
    let refused = confirm_guard(&out_no_yes, false, &dest, None).unwrap_err();
    assert_eq!(refused.exit_code(), EXIT_GUARD_REFUSED);
    assert!(confirm_guard(&out_yes, false, &dest, None).is_ok());

    let typed = SafetyTier::TypedConfirm {
        action: "delete esim".into(),
        blast_radius: "permanent".into(),
        expected: "8901000000000000099F".into(),
        flag_name: "--confirm-iccid".into(),
    };
    assert_eq!(
        confirm_guard(&out_yes, false, &typed, None)
            .unwrap_err()
            .exit_code(),
        EXIT_GUARD_REFUSED
    );
    assert_eq!(
        confirm_guard(&out_yes, false, &typed, Some("WRONG"))
            .unwrap_err()
            .exit_code(),
        EXIT_GUARD_REFUSED
    );
    assert!(confirm_guard(&out_yes, false, &typed, Some("8901000000000000099F")).is_ok());
}

#[test]
fn redaction_strips_headers_llk_tokens_bearer_and_json_secrets() {
    assert_eq!(
        redact::redact_header_value("Authorization", "Bearer llk_secret1234567890abcdef"),
        "[REDACTED]"
    );
    assert_eq!(
        redact::redact_header_value("Cookie", "linklan_session=abcdef"),
        "[REDACTED]"
    );
    assert_eq!(
        redact::redact_header_value("Set-Cookie", "linklan_session=abcdef; HttpOnly"),
        "[REDACTED]"
    );

    let json_secret = r#"{"token":"llk_aaaa_bbbb_cccc_9999","password":"my-admin-password","otp_code":"654321","private_key":"priv-xyz","activation_code":"LPA:1$smdp.test$MATCH"}"#;
    let cleaned = redact::redact_text(json_secret);
    for leaked in [
        "aaaa_bbbb_cccc_9999",
        "cccc_9999",
        "my-admin-password",
        "654321",
        "priv-xyz",
        "smdp.test",
        "MATCH",
    ] {
        assert!(!cleaned.contains(leaked), "leaked '{leaked}' in {cleaned}");
    }
    assert!(cleaned.contains(r#""token":"[REDACTED]""#), "got {cleaned}");

    let raw_llk = redact::redact_text("rejected token llk_aaaa_bbbb_cccc_9999 on router");
    assert!(!raw_llk.contains("cccc_9999"), "got {raw_llk}");
    assert!(
        raw_llk.contains("llk_aaaa_bbb...[REDACTED]"),
        "got {raw_llk}"
    );

    let bearer_line = "Authorization failed for Bearer non_llk_secret_token_999 on host";
    let cleaned_bearer = redact::redact_text(bearer_line);
    assert!(!cleaned_bearer.contains("non_llk_secret_token_999"));
    assert!(cleaned_bearer.contains("Bearer [REDACTED]"));

    let val = json!({
        "passphrase": "super-secret-wifi-pass",
        "token": "llk_aaaa_bbbb_cccc_dddd",
        "ssid": "Linklan-5G"
    });
    let rval = redact::redact_json_value(&val);
    assert_eq!(rval["ssid"], "Linklan-5G");
    assert_eq!(rval["passphrase"], "[REDACTED]");
    assert!(rval["token"]
        .as_str()
        .unwrap()
        .starts_with("llk_aaaa_bbb..."));
    assert!(!rval["token"].as_str().unwrap().contains("cccc_dddd"));
}

#[test]
fn openapi_index_covers_endpoints_and_idempotency_headers() {
    let all = openapi::all_endpoints();
    assert!(
        all.len() >= 100,
        "expected >=100 OpenAPI ops, got {}",
        all.len()
    );

    assert_eq!(
        openapi::idempotency_header_for("POST", "/api/sms"),
        IdempotencyHeader::Required("X-Idempotency-Key")
    );
    assert_eq!(
        openapi::idempotency_header_for("POST", "/api/esim/download"),
        IdempotencyHeader::Required("Idempotency-Key")
    );
    assert_eq!(
        openapi::idempotency_header_for("DELETE", "/api/esim/profiles/8901000000000000099F"),
        IdempotencyHeader::Optional("Idempotency-Key")
    );
    assert_eq!(
        openapi::idempotency_header_for("POST", "/api/ota/apply"),
        IdempotencyHeader::Optional("Idempotency-Key")
    );

    assert!(!openapi::is_path_idempotent("POST", "/api/modem/at"));
    assert!(!openapi::is_path_idempotent("POST", "/api/system/reboot"));
    assert!(openapi::is_path_idempotent("GET", "/api/status"));

    let matched = openapi::find_endpoint("POST", "/api/esim/profiles/8901000000000000099F/enable");
    assert!(matched.is_some());
    assert_eq!(matched.unwrap().operation_id, "enableEsimProfile");

    let revoke_ep = openapi::find_endpoint("DELETE", "/api/auth/tokens/tok_deadbeef");
    assert!(
        revoke_ep.is_some(),
        "expected DELETE /api/auth/tokens/{{id}} in embedded OpenAPI index"
    );
    assert_eq!(revoke_ep.unwrap().operation_id, "revokeAuthToken");
}

#[test]
fn sse_parser_handles_chunk_splits_comments_and_typed_events() {
    let mut parser = SseParser::new();
    let chunk1 =
        b": ping\r\n: lagged 4\nid: 99\nevent: SmsReceived\ndata: {\"type\":\"SmsReceived\",";
    let chunk2 = b"\"data\":{\"timestamp\":\"2026-12-20T12:00:00Z\",\"otp_code\":\"739104\",\"unread_count\":1,\"message\":{\"id\":\"m1\",\"thread_id\":\"t1\",\"address\":\"+15550199999\",\"body\":\"Code 739104\",\"direction\":\"incoming\",\"slot\":1,\"subscription_id\":1,\"timestamp\":\"2026-12-20T12:00:00Z\",\"unread\":true,\"is_flash\":false,\"otp_code\":\"739104\",\"delivery_status\":\"received\",\"segments\":1,\"encoding\":\"gsm7\"}}}\n\n";

    let mut items = parser.push_chunk(chunk1);
    items.extend(parser.push_chunk(chunk2));
    assert_eq!(items.len(), 3);
    assert!(matches!(items[0], SseItem::Ping));
    assert!(matches!(items[1], SseItem::Lagged(4)));

    match &items[2] {
        SseItem::Event {
            id, event, parsed, ..
        } => {
            assert_eq!(id.as_deref(), Some("99"));
            assert_eq!(event.as_deref(), Some("SmsReceived"));
            assert!(parsed.is_some());
            assert!(event_matches_filter(
                &["sms".into()],
                event.as_deref(),
                parsed.as_deref()
            ));
            assert!(!event_matches_filter(
                &["power".into()],
                event.as_deref(),
                parsed.as_deref()
            ));
        }
        other => panic!("expected event, got {other:?}"),
    }

    assert_eq!(parse_duration_arg("30s").unwrap().as_secs(), 30);
    assert_eq!(parse_duration_arg("500ms").unwrap().as_millis(), 500);
    assert_eq!(parse_duration_arg("2m").unwrap().as_secs(), 120);
}

#[test]
fn config_credentials_and_pair_uri_roundtrip() {
    let _guard = ENV_LOCK.lock().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LINKLAN_CONFIG_DIR", tmp.path().join("cfg"));
    std::env::set_var("LINKLAN_CACHE_DIR", tmp.path().join("cache"));
    std::env::remove_var("LINKLAN_TOKEN");
    std::env::remove_var("LINKLAN_TOKEN_FILE");
    std::env::remove_var("LINKLAN_PROFILE");
    std::env::remove_var("LINKLAN_URL");

    let mut cfg = ConfigFile {
        active_profile: Some("travel".into()),
        profiles: BTreeMap::new(),
    };
    cfg.profiles.insert(
        "travel".into(),
        ProfileConfig {
            transports: vec![
                TransportKind::Usb,
                TransportKind::Wifi,
                TransportKind::Tailscale,
            ],
            url: None,
            urls: BTreeMap::new(),
            tailscale_host: Some("100.64.0.9:9090".into()),
            read_only: true,
        },
    );
    config::save_config(&cfg).unwrap();
    let loaded = config::load_config().unwrap();
    assert_eq!(loaded.active_profile.as_deref(), Some("travel"));
    assert!(loaded.profiles["travel"].read_only);
    assert_eq!(
        loaded.profiles["travel"].transport_url(TransportKind::Tailscale),
        "http://100.64.0.9:9090"
    );

    let cred_path = config::save_token(
        "travel",
        "llk_testtoken_1234567890",
        Some("tok_1".into()),
        Some("cli".into()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&cred_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "credentials file must be 0600");
    }

    let (tok, src) = config::resolve_token("travel").unwrap();
    assert_eq!(tok.as_deref(), Some("llk_testtoken_1234567890"));
    assert_eq!(src, TokenSource::CredentialsFile);

    let tok_file = tmp.path().join("token.txt");
    fs::write(&tok_file, "llk_from_file_99999999\n").unwrap();
    std::env::set_var("LINKLAN_TOKEN_FILE", &tok_file);
    let (tok, src) = config::resolve_token("travel").unwrap();
    assert_eq!(tok.as_deref(), Some("llk_from_file_99999999"));
    assert_eq!(src, TokenSource::EnvFile);

    std::env::set_var("LINKLAN_TOKEN", "llk_from_env_88888888");
    let (tok, src) = config::resolve_token("travel").unwrap();
    assert_eq!(tok.as_deref(), Some("llk_from_env_88888888"));
    assert_eq!(src, TokenSource::Env);

    std::env::remove_var("LINKLAN_TOKEN");
    std::env::remove_var("LINKLAN_TOKEN_FILE");
    assert!(config::remove_token("travel").unwrap());

    assert_eq!(
        parse_pair_input("openlinklan://pair?token=llk_aaaa_bbbb_cccc").unwrap(),
        "llk_aaaa_bbbb_cccc"
    );
    assert_eq!(
        parse_pair_input("llk_rawtoken_987654").unwrap(),
        "llk_rawtoken_987654"
    );
}

#[test]
fn config_transport_env_overrides_and_defaults() {
    let _guard = ENV_LOCK.lock().unwrap();
    let prev_usb = std::env::var_os("LINKLAN_USB_URL");
    let prev_wifi = std::env::var_os("LINKLAN_WIFI_URL");
    let prev_ts = std::env::var_os("LINKLAN_TAILSCALE_URL");
    let prev_ts_host = std::env::var_os("LINKLAN_TAILSCALE_HOST");
    let prev_sim = std::env::var_os("LINKLAN_SIM_URL");

    std::env::set_var("LINKLAN_USB_URL", "192.168.42.99:9190/");
    std::env::set_var("LINKLAN_WIFI_URL", "http://192.168.43.99:9190");
    std::env::set_var("LINKLAN_TAILSCALE_HOST", "router.ts.example");
    std::env::remove_var("LINKLAN_TAILSCALE_URL");
    std::env::set_var("LINKLAN_SIM_URL", "http://127.0.0.1:29090");

    let prof = ProfileConfig::default();
    assert_eq!(prof.transports, config::default_transports());
    assert_eq!(
        prof.transport_url(TransportKind::Usb),
        "http://192.168.42.99:9190"
    );
    assert_eq!(
        prof.transport_url(TransportKind::Wifi),
        "http://192.168.43.99:9190"
    );
    assert_eq!(
        prof.transport_url(TransportKind::Tailscale),
        "http://router.ts.example:9090"
    );
    assert_eq!(
        prof.transport_url(TransportKind::Sim),
        "http://127.0.0.1:29090"
    );

    // Explicit URL map & tailscale_host override env vars.
    let mut custom = ProfileConfig {
        tailscale_host: Some("custom.ts.example:9292".into()),
        ..ProfileConfig::default()
    };
    custom
        .urls
        .insert("sim".into(), "http://127.0.0.1:39090".into());
    assert_eq!(
        custom.transport_url(TransportKind::Tailscale),
        "http://custom.ts.example:9292"
    );
    assert_eq!(
        custom.transport_url(TransportKind::Sim),
        "http://127.0.0.1:39090"
    );

    // LINKLAN_TAILSCALE_URL takes precedence over LINKLAN_TAILSCALE_HOST.
    std::env::set_var("LINKLAN_TAILSCALE_URL", "https://ts-override.example");
    assert_eq!(
        prof.transport_url(TransportKind::Tailscale),
        "https://ts-override.example"
    );

    // When no Tailscale env vars or profile host are set, no personal default is used.
    std::env::remove_var("LINKLAN_TAILSCALE_URL");
    std::env::remove_var("LINKLAN_TAILSCALE_HOST");
    assert_eq!(config::default_tailscale_url(), None);
    assert_eq!(prof.transport_url(TransportKind::Tailscale), "");

    assert_eq!(
        config::infer_transport_from_url(config::DEFAULT_USB_URL),
        TransportKind::Usb
    );
    assert_eq!(
        config::infer_transport_from_url(config::DEFAULT_WIFI_URL),
        TransportKind::Wifi
    );

    let restore = |k: &str, v: Option<std::ffi::OsString>| match v {
        Some(val) => std::env::set_var(k, val),
        None => std::env::remove_var(k),
    };
    restore("LINKLAN_USB_URL", prev_usb);
    restore("LINKLAN_WIFI_URL", prev_wifi);
    restore("LINKLAN_TAILSCALE_URL", prev_ts);
    restore("LINKLAN_TAILSCALE_HOST", prev_ts_host);
    restore("LINKLAN_SIM_URL", prev_sim);
}
