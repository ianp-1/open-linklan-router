use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use clap::Parser;
use rcgen::{CertificateParams, KeyPair, PKCS_ECDSA_P256_SHA256};
use reqwest::header::{COOKIE, ORIGIN, SET_COOKIE};
use reqwest::{StatusCode, Version};
use tokio::net::TcpListener;

use super::*;
use crate::httpd::{build_router, HttpContext};
use crate::test_support::test_app_state;

fn encode_pem(label: &str, der: &[u8]) -> String {
    let b64 = STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn write_test_cert_pair(data_dir: &Path, extra_san: &str) -> Vec<u8> {
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
    let params = CertificateParams::new(vec![
        "127.0.0.1".to_string(),
        "localhost".to_string(),
        extra_san.to_string(),
    ])
    .unwrap();
    let cert = params.self_signed(&key).unwrap();
    let cert_der = cert.der().to_vec();
    let key_der = key.serialize_der();
    let (cert_path, key_path) = cert_paths(data_dir);
    fs::create_dir_all(cert_path.parent().unwrap()).unwrap();
    let key_label = ["PRIVATE", "KEY"].join(" ");
    fs::write(&cert_path, encode_pem("CERTIFICATE", &cert_der)).unwrap();
    fs::write(&key_path, encode_pem(&key_label, &key_der)).unwrap();
    cert_der
}

#[test]
fn resolve_tls_config_handles_missing_auto_and_explicit_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().to_str().unwrap();

    let args_missing = CliArgs::parse_from(["linklan-agent", "--data-dir", data]);
    assert!(resolve_tls_config(&args_missing).unwrap().is_none());

    let args_explicit_missing = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        data,
        "--tls-listen",
        "127.0.0.1:0",
    ]);
    assert!(resolve_tls_config(&args_explicit_missing).is_err());

    write_test_cert_pair(tmp.path(), "auto.local");

    let args_ephemeral = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        data,
        "--listen",
        "127.0.0.1:0",
    ]);
    assert!(resolve_tls_config(&args_ephemeral).unwrap().is_none());

    let args_auto = CliArgs::parse_from(["linklan-agent", "--data-dir", data]);
    let auto_binding = resolve_tls_config(&args_auto).unwrap().unwrap();
    assert_eq!(
        auto_binding.addr,
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, 443))
    );
    assert!(!auto_binding.explicit);
}

#[tokio::test]
async fn tls_listener_serves_http1_and_http2_with_host_and_csrf_validation() {
    crate::config::ensure_ring_tls();
    let tmp = tempfile::tempdir().unwrap();
    let cert_der = write_test_cert_pair(tmp.path(), "la7-5g.ts.net");
    let (mut state, _) = test_app_state(tmp.path());
    state.args.tls_listen = Some("127.0.0.1:0".parse().unwrap());

    let binding = resolve_tls_config(&state.args).unwrap().unwrap();
    assert!(binding.explicit);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shutdown = state.shutdown.clone();
    let logs = state.logs.clone();
    let ctx = HttpContext::new(state).unwrap();
    let router = build_router(ctx);

    let srv = tokio::spawn(serve_tls_on_listener(
        listener,
        binding.acceptor,
        router,
        shutdown.signal(),
        logs,
    ));

    let ca = reqwest::Certificate::from_der(&cert_der).unwrap();
    let h1 = reqwest::Client::builder()
        .no_proxy()
        .add_root_certificate(ca.clone())
        .http1_only()
        .build()
        .unwrap();
    let h2 = reqwest::Client::builder()
        .no_proxy()
        .add_root_certificate(ca)
        .build()
        .unwrap();
    let base = format!("https://127.0.0.1:{}", addr.port());

    let r_root_h1 = h1.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(r_root_h1.status(), StatusCode::OK);
    assert_eq!(r_root_h1.version(), Version::HTTP_11);
    let r_health_h1 = h1.get(format!("{base}/api/health")).send().await.unwrap();
    assert_eq!(r_health_h1.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(r_health_h1.version(), Version::HTTP_11);

    let r_root_h2 = h2.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(r_root_h2.status(), StatusCode::OK);
    assert_eq!(r_root_h2.version(), Version::HTTP_2);
    let r_health_h2 = h2.get(format!("{base}/api/health")).send().await.unwrap();
    assert_eq!(r_health_h2.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(r_health_h2.version(), Version::HTTP_2);

    let setup = h2
        .post(format!("{base}/api/auth/setup"))
        .json(&serde_json::json!({"password": "tls-h2-test-password"}))
        .send()
        .await
        .unwrap();
    assert_eq!(setup.status(), StatusCode::CREATED);
    assert_eq!(setup.version(), Version::HTTP_2);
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

    let obs_body = serde_json::json!({
        "enabled": false,
        "endpoint": "https://otel.example.com",
        "service_name": "linklan-tls-h2-test",
        "traces_enabled": false,
        "logs_enabled": false,
        "metrics_enabled": false,
        "log_level": "info",
        "metrics_interval_s": 60
    });
    let put_ok = h2
        .put(format!("{base}/api/settings/observability"))
        .header(COOKIE, &cookie_kv)
        .header(ORIGIN, &base)
        .json(&obs_body)
        .send()
        .await
        .unwrap();
    assert_eq!(put_ok.status(), StatusCode::OK);
    assert_eq!(put_ok.version(), Version::HTTP_2);

    let put_bad_origin = h2
        .put(format!("{base}/api/settings/observability"))
        .header(COOKIE, &cookie_kv)
        .header(ORIGIN, "https://evil.example")
        .json(&obs_body)
        .send()
        .await
        .unwrap();
    assert_eq!(put_bad_origin.status(), StatusCode::FORBIDDEN);
    assert_eq!(put_bad_origin.version(), Version::HTTP_2);

    shutdown.trigger();
    tokio::time::timeout(Duration::from_secs(2), srv)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn reloading_cert_resolver_reloads_and_preserves_prior_on_corrupt_files() {
    let tmp = tempfile::tempdir().unwrap();
    let der1 = write_test_cert_pair(tmp.path(), "v1.local");
    let (cert_path, key_path) = cert_paths(tmp.path());
    let resolver = ReloadingCertResolver::with_check_interval(
        cert_path.clone(),
        key_path.clone(),
        Duration::ZERO,
    )
    .unwrap();
    assert_eq!(resolver.resolve_current().cert[0].as_ref(), der1.as_slice());

    let der2 = write_test_cert_pair(tmp.path(), "v2-reloaded-longer-san.local");
    assert_ne!(der1, der2);
    assert_eq!(resolver.resolve_current().cert[0].as_ref(), der2.as_slice());

    fs::write(&cert_path, b"corrupted mid-write").unwrap();
    assert_eq!(resolver.resolve_current().cert[0].as_ref(), der2.as_slice());

    let der3 = write_test_cert_pair(tmp.path(), "v3-recovered.local");
    assert_ne!(der2, der3);
    assert_eq!(resolver.resolve_current().cert[0].as_ref(), der3.as_slice());
}
