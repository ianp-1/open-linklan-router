use std::collections::BTreeMap;

use clap::Parser;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::config::{AgentConfig, CliArgs};
use crate::shim_exec::BinRunner;
use crate::types::{ClientLogEvent, ClientSpanEvent, ObservabilityLogLevel, TelemetryClientSource};

use super::protocol::{new_span_id, new_trace_id};
use super::OtelExporter;

async fn spawn_mock_collector() -> (
    String,
    tokio::sync::mpsc::UnboundedReceiver<(String, Option<String>, String)>,
) {
    use std::io::Read;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(4096);
                let mut tmp = [0u8; 2048];
                let mut header_end = None;
                let mut content_len = 0usize;
                let mut content_encoding: Option<String> = None;
                loop {
                    let n = stream.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let hdrs = String::from_utf8_lossy(&buf[..pos]);
                            for line in hdrs.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    } else if k.trim().eq_ignore_ascii_case("content-encoding") {
                                        content_encoding = Some(v.trim().to_ascii_lowercase());
                                    }
                                }
                            }
                        }
                    }
                    if let Some(he) = header_end {
                        if buf.len() >= he + content_len {
                            break;
                        }
                    }
                }
                let req_line = String::from_utf8_lossy(&buf)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let raw_body = header_end
                    .map(|he| &buf[he..buf.len().min(he + content_len)])
                    .unwrap_or(&[]);
                let body = if content_encoding.as_deref() == Some("gzip") {
                    let mut dec = flate2::read::GzDecoder::new(raw_body);
                    let mut out = String::new();
                    let _ = dec.read_to_string(&mut out);
                    out
                } else {
                    String::from_utf8_lossy(raw_body).to_string()
                };
                let _ = tx.send((req_line, content_encoding, body));
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                    )
                    .await;
            });
        }
    });
    (format!("http://{addr}"), rx)
}

#[tokio::test]
async fn exporter_sends_traces_logs_and_client_batch_to_collector() {
    let (endpoint, mut rx) = spawn_mock_collector().await;
    let args = CliArgs::parse_from([
        "linklan-agent",
        "--otlp-endpoint",
        &endpoint,
        "--otlp-headers",
        "X-Test-Key=secret-val",
    ]);
    let cfg = AgentConfig::default();
    let runner = BinRunner::new("/system/bin");
    let otel = OtelExporter::new(&args, &cfg, runner);

    assert!(otel.status().enabled);
    assert!(otel.status().headers_configured);
    assert_eq!(otel.status().header_keys, vec!["X-Test-Key".to_string()]);

    let res = otel.send_test_telemetry().await;
    assert!(res.ok, "test telemetry failed: {:?}", res.error);

    let (line1, _, _) = rx.recv().await.unwrap();
    let (line2, _, _) = rx.recv().await.unwrap();
    assert!(line1.contains("/v1/traces"));
    assert!(line2.contains("/v1/logs"));

    let ingest = otel.ingest_client_batch(crate::types::ClientTelemetryBatch {
        source: TelemetryClientSource::Web,
        app_version: Some("1.0.0".to_string()),
        spans: vec![ClientSpanEvent {
            trace_id: new_trace_id(),
            span_id: new_span_id(),
            parent_span_id: None,
            name: "GET /api/status".to_string(),
            kind: Some("client".to_string()),
            start_unix_ns: 1000,
            end_unix_ns: 2000,
            status_code: Some("ok".to_string()),
            status_message: None,
            attributes: BTreeMap::new(),
        }],
        logs: vec![ClientLogEvent {
            timestamp_unix_ns: 1500,
            severity: ObservabilityLogLevel::Error,
            body: "boom password=hidden".to_string(),
            trace_id: Some(new_trace_id()),
            span_id: None,
            attributes: BTreeMap::new(),
        }],
    });
    assert_eq!(ingest.accepted_spans, 1);
    assert_eq!(ingest.accepted_logs, 1);
    assert!(otel.flush_once().await);

    let (l3, _, b3) = rx.recv().await.unwrap();
    let (l4, _, b4) = rx.recv().await.unwrap();
    assert!(l3.contains("/v1/traces") && b3.contains("linklan-web"));
    assert!(l4.contains("/v1/logs") && !b4.contains("hidden"));
}

#[test]
fn otel_exporter_defaults_and_explicit_disable() {
    let cfg = AgentConfig::default();
    let runner = BinRunner::new("/system/bin");

    let default_otel = OtelExporter::new(
        &CliArgs::parse_from(["linklan-agent"]),
        &cfg,
        runner.clone(),
    );
    let st = default_otel.status();
    assert!(!st.enabled);
    assert!(st.endpoint.is_empty());
    assert_eq!(st.log_level, ObservabilityLogLevel::Info);
    assert!(!st.env_override);
    assert_eq!(super::FLUSH_INTERVAL_SECS, 15);

    let off_otel = OtelExporter::new(
        &CliArgs::parse_from(["linklan-agent", "--otlp-endpoint", "off"]),
        &cfg,
        runner,
    );
    let off_st = off_otel.status();
    assert!(!off_st.enabled);
    assert!(off_st.endpoint.is_empty());
    assert!(off_st.env_override);
}

#[tokio::test]
async fn update_config_keeps_empty_endpoint_empty() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.toml");
    let args = CliArgs::parse_from(["linklan-agent", "--data-dir", dir.path().to_str().unwrap()]);
    let cfg = AgentConfig::default();
    let runner = BinRunner::new("/system/bin");
    let otel = OtelExporter::new(&args, &cfg, runner);
    let cfg_lock = std::sync::Arc::new(tokio::sync::RwLock::new(cfg));

    let enabled = otel
        .update_config(
            crate::types::ObservabilityUpdateRequest {
                enabled: true,
                endpoint: "   ".to_string(),
                service_name: None,
                traces_enabled: true,
                logs_enabled: true,
                metrics_enabled: true,
                log_level: ObservabilityLogLevel::Warn,
                metrics_interval_s: 60,
                headers: None,
            },
            &cfg_lock,
            &cfg_path,
        )
        .await
        .unwrap();
    assert!(enabled.enabled);
    assert!(enabled.endpoint.is_empty());

    let disabled = otel
        .update_config(
            crate::types::ObservabilityUpdateRequest {
                enabled: false,
                endpoint: "".to_string(),
                service_name: None,
                traces_enabled: true,
                logs_enabled: true,
                metrics_enabled: true,
                log_level: ObservabilityLogLevel::Warn,
                metrics_interval_s: 60,
                headers: None,
            },
            &cfg_lock,
            &cfg_path,
        )
        .await
        .unwrap();
    assert!(!disabled.enabled);
    assert!(disabled.endpoint.is_empty());
}

#[tokio::test]
async fn default_info_level_filters_debug_and_explicit_debug_accepts_all() {
    let (endpoint, mut rx) = spawn_mock_collector().await;
    let args = CliArgs::parse_from(["linklan-agent", "--otlp-endpoint", &endpoint]);
    let cfg = AgentConfig::default();
    let runner = BinRunner::new("/system/bin");
    let otel = OtelExporter::new(&args, &cfg, runner);
    assert_eq!(otel.status().log_level, ObservabilityLogLevel::Info);

    let dbg_res = otel.ingest_client_batch(crate::types::ClientTelemetryBatch {
        source: TelemetryClientSource::Web,
        app_version: Some("1.0.0".to_string()),
        spans: vec![],
        logs: vec![ClientLogEvent {
            timestamp_unix_ns: 2000,
            severity: ObservabilityLogLevel::Debug,
            body: "debug dropped at default info".to_string(),
            trace_id: None,
            span_id: None,
            attributes: BTreeMap::new(),
        }],
    });
    assert_eq!(dbg_res.accepted_logs, 0);
    assert_eq!(dbg_res.dropped, 1);

    for (source, sev) in [
        (TelemetryClientSource::Ios, ObservabilityLogLevel::Info),
        (TelemetryClientSource::Lcd, ObservabilityLogLevel::Warn),
    ] {
        let res = otel.ingest_client_batch(crate::types::ClientTelemetryBatch {
            source,
            app_version: Some("1.0.0".to_string()),
            spans: vec![],
            logs: vec![ClientLogEvent {
                timestamp_unix_ns: 2000,
                severity: sev,
                body: "hello token=lcdsecret".to_string(),
                trace_id: None,
                span_id: None,
                attributes: BTreeMap::new(),
            }],
        });
        assert_eq!(res.accepted_logs, 1);
    }
    otel.record_agent_log("DEBUG", "test", "agent debug dropped");
    otel.record_agent_log("INFO", "test", "agent info msg");
    assert!(otel.flush_once().await);

    let (line, _, body) = rx.recv().await.unwrap();
    assert!(line.contains("/v1/logs"));
    assert!(body.contains("linklan-agent"));
    assert!(body.contains("agent info msg"));
    assert!(!body.contains("agent debug dropped"));
    assert!(!body.contains("linklan-web"));
    assert!(body.contains("linklan-ios"));
    assert!(body.contains("linklan-lcd"));
    assert!(!body.contains("lcdsecret"));

    let mut debug_cfg = AgentConfig::default();
    debug_cfg.observability.log_level = ObservabilityLogLevel::Debug;
    let debug_otel = OtelExporter::new(&args, &debug_cfg, BinRunner::new("/system/bin"));
    debug_otel.record_agent_log("DEBUG", "test", "agent debug kept");
    assert!(debug_otel.flush_once().await);
    let (_, _, dbg_body) = rx.recv().await.unwrap();
    assert!(dbg_body.contains("agent debug kept"));
}

#[tokio::test]
async fn flush_once_chunks_logs_and_spans_at_128_and_gzips_large_bodies() {
    let (endpoint, mut rx) = spawn_mock_collector().await;
    let args = CliArgs::parse_from(["linklan-agent", "--otlp-endpoint", &endpoint]);
    let mut cfg = AgentConfig::default();
    cfg.observability.enabled = true;
    cfg.observability.endpoint = "https://otel.example.com".to_string();
    let otel = OtelExporter::new(&args, &cfg, BinRunner::new("/system/bin"));

    for i in 0..260 {
        otel.record_system_log(
            "INFO",
            "sys::test",
            &format!("line {i}"),
            Some(1_700_000_000_000_000_000 + i),
            BTreeMap::new(),
        );
    }
    assert!(otel.flush_once().await);
    assert_eq!(otel.status().exported_logs, 260);

    let mut counts = Vec::new();
    while let Ok((line, encoding, body)) = rx.try_recv() {
        assert!(line.contains("/v1/logs"));
        assert_eq!(encoding.as_deref(), Some("gzip"));
        let val: serde_json::Value = serde_json::from_str(&body).unwrap();
        let n = val["resourceLogs"][0]["scopeLogs"][0]["logRecords"]
            .as_array()
            .unwrap()
            .len();
        counts.push(n);
    }
    assert_eq!(counts, vec![128, 128, 4]);

    let small = br#"{"resourceLogs":[]}"#.to_vec();
    let (encoded_small, small_gz) = super::worker::encode_otlp_body(small.clone());
    assert!(!small_gz);
    assert_eq!(encoded_small, small);

    let large = serde_json::json!({ "body": "a".repeat(1024) })
        .to_string()
        .into_bytes();
    let (encoded_large, large_gz) = super::worker::encode_otlp_body(large.clone());
    assert!(large_gz);
    assert!(encoded_large.len() < large.len());
}

#[test]
fn parses_kmsg_logcat_filters_and_rate_limiter() {
    use std::time::{Duration, Instant};

    use super::syslog_sources::SyslogRateLimiter;
    use super::syslogs::{
        infer_text_severity, is_filtered_system_line, parse_kmsg_record, parse_logcat_epoch_line,
    };

    let kmsg = parse_kmsg_record(
        "28,42,12345678,-;wlan0: link\\x20up\\x2fdown\n SUBSYSTEM=net\n DEVICE=+net:wlan0\n",
    )
    .unwrap();
    assert_eq!(kmsg.level, "WARN");
    assert_eq!(kmsg.seq, 42);
    assert_eq!(kmsg.facility, 3);
    assert_eq!(kmsg.message, "wlan0: link up/down");
    assert_eq!(kmsg.subsystem.as_deref(), Some("net"));
    assert_eq!(kmsg.device.as_deref(), Some("+net:wlan0"));
    assert_eq!(parse_kmsg_record("11,1,0,-;err").unwrap().level, "ERROR");
    assert_eq!(parse_kmsg_record("15,2,0,-;dbg").unwrap().level, "DEBUG");
    assert!(parse_kmsg_record("bad header").is_none());

    let lc = parse_logcat_epoch_line(
        "         1700000000.123  1234  5678 F AndroidRuntime: FATAL EXCEPTION: main",
    )
    .unwrap();
    assert_eq!(lc.timestamp_unix_ns, 1_700_000_000_123_000_000);
    assert_eq!(lc.pid, 1234);
    assert_eq!(lc.tid, 5678);
    assert_eq!(lc.level, "ERROR");
    assert_eq!(lc.tag, "AndroidRuntime");
    assert_eq!(lc.message, "FATAL EXCEPTION: main");
    assert_eq!(
        parse_logcat_epoch_line("1700000001.5 10 20 W LinklanLcd : dim")
            .unwrap()
            .level,
        "WARN"
    );
    assert!(parse_logcat_epoch_line("--------- beginning of main").is_none());

    for dropped in [
        "",
        "   ",
        "POST /v1/logs HTTP/1.1",
        "hit /v1/traces ok",
        "push /v1/metrics",
        "chatty  : identical 12 lines",
    ] {
        assert!(
            is_filtered_system_line(dropped),
            "expected filter: {dropped:?}"
        );
    }
    assert!(!is_filtered_system_line("hostapd: ap0 AP-STA-CONNECTED"));
    assert_eq!(infer_text_severity("kernel panic: oops"), "ERROR");
    assert_eq!(infer_text_severity("WARN retry"), "WARN");
    assert_eq!(infer_text_severity("debug probe"), "DEBUG");
    assert_eq!(infer_text_severity("started ok"), "INFO");

    let t0 = Instant::now();
    let mut rl = SyslogRateLimiter::new(2, Duration::from_secs(10), t0);
    assert_eq!(rl.allow(t0), (true, None));
    assert_eq!(rl.allow(t0), (true, None));
    assert_eq!(rl.allow(t0), (false, None));
    assert_eq!(rl.allow(t0), (false, None));
    assert_eq!(rl.allow(t0 + Duration::from_secs(11)), (true, Some(2)));
    assert_eq!(rl.flush_rollover(t0 + Duration::from_secs(25)), None);
}

#[tokio::test]
async fn file_tailer_handles_initial_tail_increment_truncation_rotation_and_cap() {
    use super::syslog_sources::FileTailer;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("supervisor.log");
    let mut initial = String::new();
    for i in 0..30 {
        initial.push_str(&format!("line {i}\n"));
    }
    tokio::fs::write(&path, &initial).await.unwrap();

    let mut tailer = FileTailer::new(path.clone(), "supervisor.log", "sys::supervisor");
    let first = tailer.poll().await;
    assert_eq!(first.len(), 24);
    assert_eq!(first[0].body, "line 6");
    assert_eq!(first[23].body, "line 29");
    assert!(tailer.poll().await.is_empty());

    let mut burst = String::new();
    burst.push_str("skip /v1/logs self loop\n");
    for i in 0..70 {
        burst.push_str(&format!("WARN burst {i}\n"));
    }
    let mut all = initial;
    all.push_str(&burst);
    tokio::fs::write(&path, &all).await.unwrap();
    let tick1 = tailer.poll().await;
    assert_eq!(tick1.len(), 63);
    assert_eq!(tick1[0].level, "WARN");
    let tick2 = tailer.poll().await;
    assert_eq!(tick2.len(), 7);
    assert_eq!(tick2[6].body, "WARN burst 69");

    // Truncation resets offset to 0.
    tokio::fs::write(&path, "ERROR after truncate\n")
        .await
        .unwrap();
    let after_trunc = tailer.poll().await;
    assert_eq!(after_trunc.len(), 1);
    assert_eq!(after_trunc[0].level, "ERROR");
    assert_eq!(after_trunc[0].body, "ERROR after truncate");

    // Rename-and-recreate rotation resets offset via inode on Unix.
    #[cfg(unix)]
    {
        let rotated = dir.path().join("supervisor.log.1");
        tokio::fs::rename(&path, &rotated).await.unwrap();
        tokio::fs::write(&path, "INFO rotated-line-with-longer-content\n")
            .await
            .unwrap();
        let after_rot = tailer.poll().await;
        assert_eq!(after_rot.len(), 1);
        assert_eq!(after_rot[0].body, "INFO rotated-line-with-longer-content");
    }
}

#[test]
fn metric_alert_tracker_applies_hysteresis_and_transitions() {
    use super::alerts::MetricAlertTracker;
    use crate::types::{
        PowerThermalsStatus, ThermalSeverity, ThermalThresholds, ThermalZone, ThermalZoneKey,
    };

    let args = CliArgs::parse_from([
        "linklan-agent",
        "--otlp-endpoint",
        "https://otel.example.com",
    ]);
    let mut cfg = AgentConfig::default();
    cfg.observability.enabled = true;
    cfg.observability.endpoint = "https://otel.example.com".to_string();
    let otel = OtelExporter::new(&args, &cfg, BinRunner::new("/system/bin"));
    let mk_therm = |cpu_c: f64| PowerThermalsStatus {
        thresholds: ThermalThresholds {
            elevated_c: 65.0,
            hot_c: 80.0,
        },
        highest_temp_c: cpu_c,
        overall_severity: ThermalSeverity::from_temp_c(cpu_c),
        zones: vec![ThermalZone {
            zone_id: 1,
            key: ThermalZoneKey::MtktsCpu,
            label: "CPU".into(),
            temp_c: cpu_c,
            elevated_c: 65.0,
            hot_c: 80.0,
            severity: ThermalSeverity::from_temp_c(cpu_c),
            highlight: true,
        }],
    };

    let mut tracker = MetricAlertTracker::default();
    tracker.observe(
        &otel,
        "CarrierA",
        "5G SA",
        -95.0,
        Some(80),
        35.0,
        Some(&mk_therm(50.0)),
    );
    tracker.observe(
        &otel,
        "CarrierB",
        "LTE",
        -116.0,
        Some(14),
        46.0,
        Some(&mk_therm(81.0)),
    );
    // Still inside hysteresis deadband: must NOT emit clear logs.
    tracker.observe(
        &otel,
        "CarrierB",
        "LTE",
        -110.0,
        Some(18),
        42.0,
        Some(&mk_therm(76.0)),
    );
    let mid_count = otel.inner.state.lock().unwrap().logs.len();
    assert_eq!(mid_count, 5); // carrier, mode, thermal_alert, low_battery, poor_rsrp

    // Cross clear thresholds: emits 3 clear INFO logs.
    tracker.observe(
        &otel,
        "CarrierB",
        "LTE",
        -107.0,
        Some(20),
        41.0,
        Some(&mk_therm(74.0)),
    );
    let final_count = otel.inner.state.lock().unwrap().logs.len();
    assert_eq!(final_count, 8);
}

#[test]
fn cpu_temp_lookup_ignores_zone_order_alert_uses_live_hot_c_and_client_version_defaults_unknown() {
    use super::alerts::{cpu_temp_c, MetricAlertTracker};
    use crate::types::{
        PowerThermalsStatus, ThermalSeverity, ThermalThresholds, ThermalZone, ThermalZoneKey,
    };

    let thermals = PowerThermalsStatus {
        thresholds: ThermalThresholds {
            elevated_c: 55.0,
            hot_c: 70.0,
        },
        highest_temp_c: 72.0,
        overall_severity: ThermalSeverity::Hot,
        zones: vec![
            ThermalZone {
                zone_id: 0,
                key: ThermalZoneKey::MtktsBattery,
                label: "Battery".into(),
                temp_c: 32.0,
                elevated_c: 40.0,
                hot_c: 45.0,
                severity: ThermalSeverity::Normal,
                highlight: false,
            },
            ThermalZone {
                zone_id: 1,
                key: ThermalZoneKey::MtktsCpu,
                label: "CPU".into(),
                temp_c: 72.0,
                elevated_c: 55.0,
                hot_c: 70.0,
                severity: ThermalSeverity::Hot,
                highlight: true,
            },
        ],
    };
    assert_eq!(cpu_temp_c(Some(&thermals)), Some(72.0));

    let args = CliArgs::parse_from([
        "linklan-agent",
        "--otlp-endpoint",
        "https://otel.example.com",
    ]);
    let otel = OtelExporter::new(
        &args,
        &AgentConfig::default(),
        BinRunner::new("/system/bin"),
    );
    let mut tracker = MetricAlertTracker::default();
    tracker.observe(
        &otel,
        "CarrierA",
        "5G SA",
        -90.0,
        Some(80),
        32.0,
        Some(&thermals),
    );
    let logs = otel.test_queued().1;
    assert!(
        logs.iter().any(|l| l.body.contains("thermal alert active")),
        "expected thermal alert using live hot_c=70.0, got {logs:?}"
    );

    let res = otel.ingest_client_batch(crate::types::ClientTelemetryBatch {
        source: TelemetryClientSource::Web,
        app_version: None,
        spans: vec![],
        logs: vec![ClientLogEvent {
            timestamp_unix_ns: 2000,
            severity: ObservabilityLogLevel::Info,
            body: "missing version check".into(),
            trace_id: None,
            span_id: None,
            attributes: BTreeMap::new(),
        }],
    });
    assert_eq!(res.accepted_logs, 1);
    let all_logs = otel.test_queued().1;
    assert_eq!(all_logs.last().unwrap().service_version, "unknown");

    use super::alerts::battery_hot_threshold_c;
    assert_eq!(battery_hot_threshold_c(None), 45.0);
    let mut custom_batt = thermals;
    custom_batt.zones[0].hot_c = 42.5;
    assert_eq!(battery_hot_threshold_c(Some(&custom_batt)), 42.5);
}

#[tokio::test]
async fn lazy_queues_start_empty_and_shrink_when_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.toml");
    let args = CliArgs::parse_from(["linklan-agent", "--data-dir", dir.path().to_str().unwrap()]);
    let mut cfg = AgentConfig::default();
    cfg.observability.enabled = true;
    cfg.observability.endpoint = "https://otel.example.com".to_string();
    let otel = OtelExporter::new(&args, &cfg, BinRunner::new("/system/bin"));
    let cfg_lock = std::sync::Arc::new(tokio::sync::RwLock::new(cfg));

    // Must not pre-allocate queue buffers at startup.
    {
        let s = otel.inner.state.lock().unwrap();
        assert_eq!(s.spans.capacity(), 0);
        assert_eq!(s.logs.capacity(), 0);
        assert_eq!(s.metrics.capacity(), 0);
    }

    otel.record_agent_log("INFO", "test", "queued before disable");
    assert_eq!(otel.inner.state.lock().unwrap().logs.len(), 1);
    assert!(otel.inner.state.lock().unwrap().logs.capacity() > 0);

    otel.update_config(
        crate::types::ObservabilityUpdateRequest {
            enabled: false,
            endpoint: "".to_string(),
            service_name: None,
            traces_enabled: true,
            logs_enabled: true,
            metrics_enabled: true,
            log_level: ObservabilityLogLevel::Info,
            metrics_interval_s: 60,
            headers: None,
        },
        &cfg_lock,
        &cfg_path,
    )
    .await
    .unwrap();

    let s = otel.inner.state.lock().unwrap();
    assert!(s.spans.is_empty() && s.spans.capacity() == 0);
    assert!(s.logs.is_empty() && s.logs.capacity() == 0);
    assert!(s.metrics.is_empty() && s.metrics.capacity() == 0);
}
