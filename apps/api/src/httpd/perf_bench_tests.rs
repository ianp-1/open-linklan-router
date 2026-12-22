use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, HeaderValue};
use clap::Parser;
use futures_util::StreamExt;

use crate::config::{AgentConfig, CliArgs};
use crate::events::EventHub;
use crate::otel::hostmetrics::{
    parse_proc_meminfo, parse_proc_net_dev, parse_proc_stat, CpuCoreTimes, HostMetricsSample,
};
use crate::otel::protocol::{
    build_logs_payload, build_metrics_payload, build_traces_payload, DeviceMetricsPoint,
    OtlpLogRecord, OtlpSpanRecord,
};
use crate::otel::syslog_sources::{kmsg_to_entry, logcat_to_entry};
use crate::otel::OtelExporter;
use crate::redact::LogRing;
use crate::shim_exec::{BinRunner, CommandFuture, CommandRunner};
use crate::sysfs::adc_pd::read_power_hardware_telemetry;
use crate::sysfs::battery::{read_charging_cached, SmartChargeCache, SMART_CHARGE_CACHE_TTL};
use crate::sysfs::thermals::{discover_thermal_zones, read_thermals_with_descs};
use crate::sysfs::SysfsAdapter;
use crate::types::{
    BootstrapSnapshot, ChargingState, ClientCategory, ClientConnection, ConnectedClient,
    ObservabilityLogLevel, SignalQuality, SseClientsData, SseEvent, SsePowerData, SseTelemetryData,
    ThermalSeverity, ThermalZone, ThermalZoneKey,
};

use super::bootstrap_cache::encode_snapshot;
use super::http_cache::{accepts_gzip, etag_matches, weak_fnv_etag};
use super::is_allowed_host_with_suffix;

fn run_sync_bench<F: FnMut() -> u64>(name: &str, iters: u64, mut f: F) {
    let mut warm = 0u64;
    for _ in 0..(iters / 10).max(1) {
        warm = warm.wrapping_add(black_box(f()));
    }
    black_box(warm);

    let start = Instant::now();
    let mut acc = 0u64;
    for _ in 0..iters {
        acc = acc.wrapping_add(black_box(f()));
    }
    let total_ns = start.elapsed().as_nanos() as u64;
    let ns_per_op = total_ns as f64 / iters as f64;
    println!(
        "BENCH {name} iters={iters} total_ns={total_ns} ns_per_op={ns_per_op:.2} checksum={acc} errors=0"
    );
}

fn sample_events() -> [SseEvent; 3] {
    let telemetry = SseEvent::Telemetry(SseTelemetryData {
        timestamp: "2026-12-17T12:00:00.000Z".into(),
        dl_mbps: 184.5,
        ul_mbps: 42.3,
        rsrp: -84.0,
        sinr: 22.5,
        rsrq: -9.0,
        rssi: -61.0,
        signal_quality: SignalQuality::from_rsrp(-84.0),
        ca_summary: "B66 + n41".into(),
        primary_band: "B66".into(),
        carrier_name: "T-Mobile".into(),
        network_mode: "5G NSA".into(),
        event_marker: None,
        rf_score: Some(88),
        ca_bandwidth_mhz: Some(120.0),
        serving_pci: Some(142),
        serving_arfcn: Some(66786),
        serving_rat: Some(11),
        lte_rsrp: Some(-95.0),
        lte_sinr: Some(18),
        nr_rsrp: Some(-84.0),
        nr_sinr: Some(23),
    });

    let zones: Vec<ThermalZone> = ThermalZoneKey::ALL
        .iter()
        .enumerate()
        .map(|(i, k)| ThermalZone {
            zone_id: i as u32,
            key: *k,
            label: k.label().to_string(),
            temp_c: 34.0 + (i as f64) * 2.5,
            elevated_c: 65.0,
            hot_c: 78.0,
            severity: ThermalSeverity::Normal,
            highlight: i == 7,
        })
        .collect();
    let power = SseEvent::Power(SsePowerData {
        timestamp: "2026-12-17T12:00:00.000Z".into(),
        battery_pct: 60,
        charging_state: ChargingState::Capped,
        charging_watts: 0.0,
        router_watts: Some(3.45),
        enable_sc: true,
        sc_tuisoc: 60,
        charge_full_design_anomaly: false,
        highest_temp_c: 51.5,
        thermals: zones,
    });

    let clients_vec: Vec<ConnectedClient> = (0..16u8)
        .map(|i| ConnectedClient {
            id: format!("cli_wifi_0211223344{i:02x}"),
            name: format!("Device-{i}"),
            category: ClientCategory::Laptop,
            connection: ClientConnection::Wifi5g,
            interface: "ap0".into(),
            ip: format!("192.168.43.{}", 10 + i),
            mac_masked: format!("02:11:**:**:44:{i:02x}"),
            channel: Some("149 (5 GHz)".into()),
            signal_dbm: Some(-48.0 - f64::from(i)),
            rx_mbps: Some(12.5),
            tx_mbps: Some(3.1),
            rx_bytes: 1_048_576 * u64::from(i + 1),
            tx_bytes: 524_288 * u64::from(i + 1),
            connected_s: 3600 + u64::from(i) * 120,
            blocked: false,
            hostname: Some(format!("host-{i}")),
            vendor: Some("Apple".into()),
            model: Some("MacBook Pro".into()),
            icon: Some("macbook".into()),
            mac_randomized: Some(true),
            custom_name: Some(false),
            rate_limit_mbps: None,
        })
        .collect();
    let clients = SseEvent::Clients(SseClientsData {
        timestamp: "2026-12-17T12:00:00.000Z".into(),
        total_count: clients_vec.len(),
        wifi_count: clients_vec.len(),
        usb_count: 0,
        clients: clients_vec,
    });

    [telemetry, power, clients]
}

async fn run_sse_fanout_once(
    subs_n: usize,
    events_n: usize,
    templates: &[SseEvent; 3],
) -> (u64, u64) {
    let hub = Arc::new(EventHub::new());
    let logs = LogRing::new();
    let mut streams = Vec::with_capacity(subs_n);
    for _ in 0..subs_n {
        let resp = super::sse::build_sse_response_for_hub(&hub, None, logs.clone());
        streams.push(resp.into_body().into_data_stream());
    }

    let mut total_bytes = 0u64;
    let mut errors = 0u64;
    // Publish in small batches < BROADCAST_CAPACITY (64) so no subscriber lags
    let batch_size = 16usize;
    let mut sent = 0usize;
    while sent < events_n {
        let n = (events_n - sent).min(batch_size);
        for k in 0..n {
            hub.publish(templates[(sent + k) % 3].clone());
        }
        for s in &mut streams {
            let mut got = 0usize;
            while got < n {
                match s.next().await {
                    Some(Ok(chunk)) if chunk.as_ref() == b": ping\n\n" => continue,
                    Some(Ok(chunk)) => {
                        if !chunk.starts_with(b"id: ") || !chunk.ends_with(b"\n\n") {
                            errors += 1;
                        }
                        total_bytes = total_bytes.wrapping_add(chunk.len() as u64);
                        got += 1;
                    }
                    _ => {
                        errors += 1;
                        break;
                    }
                }
            }
        }
        sent += n;
    }
    (total_bytes, errors)
}

fn write_node(root: &Path, rel: &str, val: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, format!("{val}\n")).unwrap();
}

fn seed_sysfs(root: &Path) {
    let caps = "\
Local Power Capabilities:\n\
0: 5000mV, 2000mA\n\
Remote Power Capabilities:\n\
0: 5000mV, 3000mA\n\
1: 9000mV, 2000mA\n\
2: APDO 3300-11000mV, 3000mA\n";
    for (rel, val) in [
        ("class/power_supply/battery/capacity", "60"),
        ("class/power_supply/battery/status", "Not charging"),
        ("class/power_supply/battery/voltage_now", "3980000"),
        ("class/power_supply/battery/current_now", "0"),
        ("class/power_supply/battery/temp", "322"),
        ("class/power_supply/battery/cycle_count", "12"),
        ("class/power_supply/battery/health", "Good"),
        ("class/power_supply/battery/charge_full", "2946000"),
        ("class/power_supply/battery/charge_full_design", "2940000"),
        ("devices/platform/charger/enable_sc", "1"),
        ("devices/platform/charger/sc_tuisoc", "60"),
        ("devices/platform/charger/sc_ibat_limit", "2000"),
        ("devices/platform/charger/sc_stime", "0"),
        ("devices/platform/charger/sc_etime", "86400"),
        ("devices/platform/charger/chg1_current", "4294967295"),
        ("devices/platform/charger/input_current", "4294967295"),
        ("devices/platform/charger/pdc_max_watt", "18000000"),
        ("bus/iio/devices/iio:device2/in_voltage1_input", "9000000"),
        ("bus/iio/devices/iio:device2/in_voltage3_input", "4050000"),
        ("bus/iio/devices/iio:device2/in_voltage4_input", "3960000"),
        ("bus/iio/devices/iio:device2/in_current5_input", "420000"),
        ("bus/iio/devices/iio:device2/in_current6_input", "-50000"),
        ("bus/iio/devices/iio:device2/in_temp8_input", "38500"),
        ("class/tcpc/type_c_port0/pe_ready", "1"),
        ("class/tcpc/type_c_port0/caps_info", caps),
        (
            "class/tcpc/type_c_port0/dual-role-type_c_port0/power_role",
            "sink",
        ),
        (
            "class/tcpc/type_c_port0/dual-role-type_c_port0/data_role",
            "device",
        ),
        ("class/tcpc/type_c_port0/dual-role-type_c_port0/mode", "ufp"),
        ("class/net/ccmni0/statistics/rx_bytes", "10000000"),
        ("class/net/ccmni0/statistics/tx_bytes", "2000000"),
        ("class/net/ccmni1/statistics/rx_bytes", "50000000"),
        ("class/net/ccmni1/statistics/tx_bytes", "9000000"),
        ("class/net/wlan0/statistics/rx_bytes", "4096"),
        ("class/net/wlan0/statistics/tx_bytes", "2048"),
        ("class/net/eth0/statistics/rx_bytes", "1024"),
        ("class/net/eth0/statistics/tx_bytes", "1024"),
    ] {
        write_node(root, rel, val);
    }
    for (id, ty, temp) in [
        (0, "mtktsbattery", "32000"),
        (1, "mtktsAP", "35343"),
        (2, "mtktsbtsmdpa", "32780"),
        (3, "mtktsbtsnrpa", "52000"),
        (4, "mtktscpu", "37872"),
        (5, "mtktspa", "-127000"),
        (6, "mtktspmic", "35707"),
        (7, "mtktswmt", "38000"),
        (21, "battery", "32200"),
        (22, "mtktscharger", "33000"),
    ] {
        write_node(root, &format!("class/thermal/thermal_zone{id}/type"), ty);
        write_node(root, &format!("class/thermal/thermal_zone{id}/temp"), temp);
    }
}

struct NoopRunner;

impl CommandRunner for NoopRunner {
    fn run(&self, _exe: PathBuf, _args: Vec<OsString>, _path_env: String) -> CommandFuture {
        Box::pin(async {
            #[cfg(unix)]
            let status = std::os::unix::process::ExitStatusExt::from_raw(0);
            #[cfg(windows)]
            let status = std::os::windows::process::ExitStatusExt::from_raw(0);
            Ok(Output {
                status,
                stdout: b"ok\n".to_vec(),
                stderr: Vec::new(),
            })
        })
    }
}

#[tokio::test]
#[ignore]
async fn perf_bench_api_all() {
    let templates = sample_events();

    // 1. SSE fan-out (16 subscribers x 192 events = 3072 delivered frames per iter)
    {
        let iters = 20u64;
        let _ = run_sse_fanout_once(16, 48, &templates).await;
        let start = Instant::now();
        let mut checksum = 0u64;
        let mut errors = 0u64;
        for _ in 0..iters {
            let (b, e) = run_sse_fanout_once(16, 192, &templates).await;
            checksum = checksum.wrapping_add(b);
            errors += e;
        }
        let total_ns = start.elapsed().as_nanos() as u64;
        let ns_per_op = total_ns as f64 / iters as f64;
        assert_eq!(errors, 0);
        println!("BENCH api_sse_fanout_16x192 iters={iters} total_ns={total_ns} ns_per_op={ns_per_op:.2} checksum={checksum} errors={errors}");
    }

    // 2. SSE single subscriber + 32-event replay
    {
        let iters = 100u64;
        let logs = LogRing::new();
        let start = Instant::now();
        let mut checksum = 0u64;
        let mut errors = 0u64;
        for _ in 0..iters {
            let hub = Arc::new(EventHub::new());
            for k in 0..32 {
                hub.publish(templates[k % 3].clone());
            }
            let resp = super::sse::build_sse_response_for_hub(&hub, Some(0), logs.clone());
            let mut stream = resp.into_body().into_data_stream();
            for _ in 0..32 {
                match stream.next().await {
                    Some(Ok(chunk)) => checksum = checksum.wrapping_add(chunk.len() as u64),
                    _ => errors += 1,
                }
            }
        }
        let total_ns = start.elapsed().as_nanos() as u64;
        let ns_per_op = total_ns as f64 / iters as f64;
        assert_eq!(errors, 0);
        println!("BENCH api_sse_replay_32 iters={iters} total_ns={total_ns} ns_per_op={ns_per_op:.2} checksum={checksum} errors={errors}");
    }

    // 3. Bootstrap snapshot encode (120 history samples)
    {
        let raw = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/fixtures/bootstrap.json"),
        )
        .expect("bootstrap fixture");
        let mut snap: BootstrapSnapshot = serde_json::from_str(&raw).unwrap();
        let tpl = snap.history.samples[0].clone();
        snap.history.capacity = 120;
        snap.history.samples = (0..120)
            .map(|i| {
                let mut s = tpl.clone();
                s.dl_mbps = i as f64;
                s.timestamp = format!("2026-12-17T09:{:02}:{:02}.000Z", i / 60, i % 60);
                s
            })
            .collect();
        run_sync_bench("api_bootstrap_encode_120", 1_000, || {
            let c = encode_snapshot(black_box(&mut snap), 42).unwrap();
            (c.raw_json.len() as u64)
                + (c.gz_json.as_ref().map_or(0, |b| b.len()) as u64)
                + (c.escaped_html_json.len() as u64)
                + (c.etag.len() as u64)
        });
    }

    // 4. HTTP allowlist + cache helpers
    {
        let hosts = [
            "127.0.0.1:9090",
            "192.168.43.1:9090",
            "100.64.100.45:9090",
            "la7-5g.tailnet.ts.net:9090",
            "la7-5g.clients.example.test:9090",
            "[fd7a:115c:a1e0::2d]:9090",
            "localhost:9090",
            "evil.example.com:9090",
        ];
        let mut hdrs = HeaderMap::new();
        hdrs.insert(
            "accept-encoding",
            HeaderValue::from_static("br, gzip;q=0.8, deflate"),
        );
        let body = vec![b'x'; 16 * 1024];
        run_sync_bench("api_http_host_and_cache", 20_000, || {
            let mut h = 0u64;
            for host in hosts {
                if is_allowed_host_with_suffix(black_box(host), false, Some("clients.example.test"))
                {
                    h += 1;
                }
            }
            if accepts_gzip(black_box(&hdrs)) {
                h += 10;
            }
            let etag = weak_fnv_etag(black_box(&body));
            if etag_matches(black_box(&etag), &etag) {
                h += 100;
            }
            h
        });
    }

    // 5. Sysfs polling cycle (in Linux tmpfs /tmp)
    {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        seed_sysfs(tmp.path());
        let sc_cache = SmartChargeCache::new();
        let _ = read_charging_cached(tmp.path(), &sc_cache, SMART_CHARGE_CACHE_TTL).unwrap();
        let descs = discover_thermal_zones(tmp.path());
        run_sync_bench("api_sysfs_sync_poll", 2_000, || {
            let chg =
                read_charging_cached(black_box(tmp.path()), &sc_cache, SMART_CHARGE_CACHE_TTL)
                    .unwrap();
            let therm = read_thermals_with_descs(black_box(&descs)).unwrap();
            let hw = read_power_hardware_telemetry(black_box(tmp.path()));
            u64::from(chg.battery_pct)
                + (therm.zones.len() as u64)
                + u64::from(hw.adc.vbus_mv)
                + (hw.usb_pd.remote_src_pdos.len() as u64)
        });

        let mut adapter = SysfsAdapter::new(tmp.path());
        adapter.set_net_rate_ttl_for_test(Duration::ZERO);
        let _ = adapter.read_net_rates().await;
        let iters = 1_000u64;
        let start = Instant::now();
        let mut checksum = 0u64;
        for _ in 0..iters {
            let (dl, ul) = adapter.read_net_rates().await;
            checksum = checksum.wrapping_add(dl.to_bits() ^ ul.to_bits());
        }
        let total_ns = start.elapsed().as_nanos() as u64;
        let ns_per_op = total_ns as f64 / iters as f64;
        println!("BENCH api_sysfs_net_rates iters={iters} total_ns={total_ns} ns_per_op={ns_per_op:.2} checksum={checksum} errors=0");
    }

    // 6. OTel payloads + proc parsers + syslog parsers + disabled fast path
    {
        let spans: Vec<OtlpSpanRecord> = (0..64u64)
            .map(|i| {
                let mut attrs = BTreeMap::new();
                attrs.insert("http.request.method".into(), "GET".into());
                attrs.insert("url.path".into(), format!("/api/status?seq={i}"));
                attrs.insert("http.response.status_code".into(), "200".into());
                attrs.insert("http.duration_ms".into(), format!("{}", i % 15));
                OtlpSpanRecord {
                    service_name: "linklan-agent".into(),
                    service_version: "1.2.0".into(),
                    trace_id: "4bf92f3577b34da6a3ce929d0e0e4736".into(),
                    span_id: format!("{i:016x}"),
                    parent_span_id: None,
                    name: "GET /api/status".into(),
                    kind: 2,
                    start_unix_ns: 1_797_600_000_000_000_000 + i * 1_000_000,
                    end_unix_ns: 1_797_600_000_002_000_000 + i * 1_000_000,
                    status_code: 1,
                    status_message: None,
                    attributes: attrs,
                }
            })
            .collect();
        let log_recs: Vec<OtlpLogRecord> = (0..64u64)
            .map(|i| {
                let mut attrs = BTreeMap::new();
                attrs.insert("module".into(), "httpd".into());
                attrs.insert("http.response.status_code".into(), "200".into());
                OtlpLogRecord {
                    service_name: "linklan-agent".into(),
                    service_version: "1.2.0".into(),
                    timestamp_unix_ns: 1_797_600_000_000_000_000 + i * 1_000_000,
                    severity: ObservabilityLogLevel::Info,
                    body: format!("GET /api/status -> 200 ({i}ms)"),
                    trace_id: Some("4bf92f3577b34da6a3ce929d0e0e4736".into()),
                    span_id: Some(format!("{i:016x}")),
                    attributes: attrs,
                }
            })
            .collect();
        let metric_pts: Vec<DeviceMetricsPoint> = (0..16u64)
            .map(|i| DeviceMetricsPoint {
                service_name: "linklan-agent".into(),
                timestamp_unix_ns: 1_797_600_000_000_000_000 + i * 15_000_000_000,
                carrier_name: "T-Mobile".into(),
                network_mode: "5G NSA".into(),
                rsrp_dbm: -85.0,
                rsrq_db: -9.0,
                sinr_db: 21.0,
                battery_pct: 60,
                battery_temp_c: 32.5,
                cpu_temp_c: 39.0,
                clients_active: 12,
                dl_mbps: 120.0,
                ul_mbps: 30.0,
                host: (i == 15).then(|| HostMetricsSample {
                    timestamp_unix_ns: 1_797_600_000_000_000_000,
                    load_1m: 0.42,
                    load_5m: 0.31,
                    load_15m: 0.25,
                    cpu_logical_count: 8,
                    cpu_cores: (0..8)
                        .map(|c| CpuCoreTimes {
                            cpu: format!("cpu{c}"),
                            user_s: 120.0,
                            system_s: 45.0,
                            idle_s: 900.0,
                            iowait_s: 3.0,
                        })
                        .collect(),
                    mem_used_bytes: 1_200_000_000,
                    mem_free_bytes: 500_000_000,
                    mem_buffered_bytes: 100_000_000,
                    mem_cached_bytes: 800_000_000,
                    mem_slab_reclaimable_bytes: 80_000_000,
                    mem_slab_unreclaimable_bytes: 40_000_000,
                    net_ifaces: vec![
                        ("ccmni1".into(), 50_000_000, 10_000_000),
                        ("ap0".into(), 10_000_000, 50_000_000),
                    ],
                    fs_used_bytes: Some(500_000_000),
                    fs_free_bytes: Some(2_000_000_000),
                }),
            })
            .collect();

        run_sync_bench("api_otel_build_payloads", 500, || {
            let t = serde_json::to_vec(&build_traces_payload("LA7-5G", black_box(&spans))).unwrap();
            let l =
                serde_json::to_vec(&build_logs_payload("LA7-5G", black_box(&log_recs))).unwrap();
            let m = serde_json::to_vec(&build_metrics_payload("LA7-5G", black_box(&metric_pts)))
                .unwrap();
            (t.len() + l.len() + m.len()) as u64
        });

        let proc_stat = "\
cpu  1000 200 500 10000 100 50 50 0 0 0\n\
cpu0 120 20 60 1250 12 6 6 0 0 0\n\
cpu1 130 25 65 1250 12 6 6 0 0 0\n\
cpu2 125 22 62 1250 12 6 6 0 0 0\n\
cpu3 125 23 63 1250 12 6 6 0 0 0\n\
cpu4 120 28 60 1250 12 6 6 0 0 0\n\
cpu5 125 27 62 1250 12 6 6 0 0 0\n\
cpu6 125 28 63 1250 14 7 7 0 0 0\n\
cpu7 130 27 65 1250 14 7 7 0 0 0\n\
intr 123456 0 0 0\n";
        let proc_mem = "\
MemTotal:        4000000 kB\n\
MemFree:          500000 kB\n\
MemAvailable:    1600000 kB\n\
Buffers:          100000 kB\n\
Cached:           900000 kB\n\
SwapCached:            0 kB\n\
Active:          1200000 kB\n\
Inactive:         800000 kB\n\
Slab:             150000 kB\n\
SReclaimable:     100000 kB\n\
SUnreclaim:        50000 kB\n";
        let proc_net = "\
Inter-|   Receive                                                |  Transmit\n\
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
    lo: 1000 10 0 0 0 0 0 0 1000 10 0 0 0 0 0 0\n\
ccmni0: 1000000 1000 0 0 0 0 0 0 200000 500 0 0 0 0 0 0\n\
ccmni1: 50000000 40000 0 0 0 0 0 0 9000000 12000 0 0 0 0 0 0\n\
   ap0: 9000000 12000 0 0 0 0 0 0 50000000 40000 0 0 0 0 0 0\n\
rndis0: 4096 12 0 0 0 0 0 0 8192 16 0 0 0 0 0 0\n\
 wlan0: 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n\
tailscale0: 120000 300 0 0 0 0 0 0 140000 310 0 0 0 0 0 0\n";
        let kmsg_line = "6,1042,512000000,-;mtk_charger: smart charge cap active\\x20tuisoc=60\n SUBSYSTEM=power_supply\n DEVICE=+power_supply:battery\n";
        let logcat_line = "1797600000.123456  1024  1048 W NetworkStack: DHCPREQUEST assignedLease ap0 192.168.43.10\n";

        run_sync_bench("api_otel_proc_and_syslog", 20_000, || {
            let c = parse_proc_stat(black_box(proc_stat), 100.0);
            let m = parse_proc_meminfo(black_box(proc_mem)).unwrap();
            let n = parse_proc_net_dev(black_box(proc_net));
            let k = kmsg_to_entry(black_box(kmsg_line)).unwrap();
            let l = logcat_to_entry(black_box(logcat_line)).unwrap();
            (c.len() as u64)
                + (m.used as u64 & 0xff)
                + (n.len() as u64)
                + (k.body.len() as u64)
                + (l.body.len() as u64)
        });

        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let args = CliArgs::parse_from([
            "linklan-agent",
            "--data-dir",
            tmp.path().to_str().unwrap(),
            "--bin-dir",
            tmp.path().join("bin").to_str().unwrap(),
            "--doh-listen",
            "127.0.0.1:0",
        ]);
        let mut cfg = AgentConfig::default();
        cfg.observability.enabled = false;
        let otel = OtelExporter::new(&args, &cfg, BinRunner::new(&args.bin_dir));
        run_sync_bench("api_otel_disabled_log", 200_000, || {
            otel.record_agent_log(
                black_box("INFO"),
                black_box("httpd"),
                black_box("GET /api/status -> 200"),
            );
            u64::from(otel.is_enabled())
        });
    }

    // 7. Shim exec overhead (with no-op CommandRunner)
    {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let runner = BinRunner::new(tmp.path().join("bin")).with_runner(Arc::new(NoopRunner));
        let iters = 5_000u64;
        let start = Instant::now();
        let mut checksum = 0u64;
        for _ in 0..iters {
            let out = runner
                .run_ok("ip", ["-4", "neigh", "show", "dev", "ap0"])
                .await
                .unwrap();
            checksum = checksum.wrapping_add(out.len() as u64);
        }
        let total_ns = start.elapsed().as_nanos() as u64;
        let ns_per_op = total_ns as f64 / iters as f64;
        println!("BENCH api_shim_exec_noop iters={iters} total_ns={total_ns} ns_per_op={ns_per_op:.2} checksum={checksum} errors=0");
    }
}
