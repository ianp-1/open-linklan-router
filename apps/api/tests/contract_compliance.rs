use std::collections::BTreeSet;
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use clap::Parser;
use reqwest::header::{COOKIE, SET_COOKIE};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::sync::RwLock;

use linklan_agent::config::{AgentConfig, CliArgs};
use linklan_agent::config_store::ConfigStore;
use linklan_agent::esim::{EsimConfig, EsimService};
use linklan_agent::events::EventHub;
use linklan_agent::httpd::{build_router, HttpContext};
use linklan_agent::lifecycle::{ShutdownController, SubsystemRegistry};
use linklan_agent::modem::ModemService;
use linklan_agent::net::NetManager;
use linklan_agent::otel::OtelExporter;
use linklan_agent::plugins::PluginRegistry;
use linklan_agent::redact::LogRing;
use linklan_agent::services::ServicesManager;
use linklan_agent::shim_exec::BinRunner;
use linklan_agent::state::{AppState, AuthTokens};
use linklan_agent::sysfs::SysfsAdapter;
use linklan_agent::telemetry_history::TelemetryHistoryStore;
use linklan_agent::updater::OtaUpdater;

const CORE_GET_ENDPOINTS: &[&str] = &[
    "/api/health",
    "/api/status",
    "/api/bootstrap",
    "/api/telemetry/history",
    "/api/clients",
    "/api/traffic",
    "/api/services/doh",
    "/api/services/tailscale",
    "/api/services/scheduler",
    "/api/power/charging",
    "/api/power/hardware",
    "/api/power/thermal-governor",
    "/api/power/thermals",
    "/api/power/leds",
    "/api/net/dataplane",
    "/api/services/adblock",
    "/api/vpn/wireguard/profiles",
    "/api/system/debloat",
    "/api/ota/status",
    "/api/lcd/settings",
    "/api/diagnostics/bundle",
    "/api/settings/observability",
    "/api/wan",
    "/api/plugins",
    "/api/vpn",
    "/api/diagnostics/net",
    "/api/modem/rf-diagnostics",
    "/api/modem/rf-auto",
    "/api/esim/auto-policy",
    "/api/esim/metadata",
    "/api/config/profiles",
    "/api/config/backup",
    "/api/services/alerts",
    "/api/services/push/vapid-key",
    "/api/services/push/subscriptions",
];

fn write_node(root: &Path, rel: &str, val: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, format!("{val}\n")).unwrap();
}

fn seed_minimal_sysfs(sysfs_root: &Path) {
    for (rel, val) in [
        ("class/power_supply/battery/capacity", "80"),
        ("class/power_supply/battery/status", "Not charging"),
        ("class/power_supply/battery/voltage_now", "4300000"),
        ("class/power_supply/battery/current_now", "0"),
        ("class/power_supply/battery/temp", "322"),
        ("class/power_supply/battery/cycle_count", "7"),
        ("class/power_supply/battery/health", "Good"),
        ("class/power_supply/battery/charge_full", "2946000"),
        ("class/power_supply/battery/charge_full_design", "2940000"),
        ("devices/platform/charger/enable_sc", "1"),
        ("devices/platform/charger/sc_tuisoc", "80"),
        ("devices/platform/charger/sc_ibat_limit", "2000"),
        ("devices/platform/charger/chg1_current", "0"),
        ("devices/platform/charger/input_current", "0"),
        ("devices/platform/charger/pdc_max_watt", "13113000"),
        ("bus/iio/devices/iio:device2/in_voltage1_input", "5050000"),
        ("bus/iio/devices/iio:device2/in_voltage3_input", "4200000"),
        ("bus/iio/devices/iio:device2/in_voltage4_input", "4185000"),
        ("bus/iio/devices/iio:device2/in_current5_input", "720000"),
        ("bus/iio/devices/iio:device2/in_current6_input", "0"),
        ("bus/iio/devices/iio:device2/in_temp8_input", "36000"),
        ("class/tcpc/type_c_port0/pe_ready", "1"),
        (
            "class/tcpc/type_c_port0/dual-role-type_c_port0/power_role",
            "sink",
        ),
        (
            "class/tcpc/type_c_port0/dual-role-type_c_port0/data_role",
            "device",
        ),
        ("class/tcpc/type_c_port0/dual-role-type_c_port0/mode", "ufp"),
        (
            "class/tcpc/type_c_port0/caps_info",
            "Remote Cap:\n0: 5000mV 3000mA\nLocal Cap:\n0: 5000mV 3000mA",
        ),
        ("bus/usb/devices/usb1/idVendor", "1d6b"),
        ("bus/usb/devices/usb1/idProduct", "0002"),
        ("bus/usb/devices/usb1/product", "xHCI Host Controller"),
        ("bus/usb/devices/usb1/bDeviceClass", "09"),
        ("bus/usb/devices/usb1:1.0/driver", "hub"),
        (
            "devices/system/cpu/cpufreq/policy0/scaling_cur_freq",
            "1200000",
        ),
        (
            "devices/system/cpu/cpufreq/policy0/scaling_max_freq",
            "2000000",
        ),
        (
            "devices/system/cpu/cpufreq/policy0/cpuinfo_max_freq",
            "2000000",
        ),
        (
            "devices/system/cpu/cpufreq/policy6/scaling_cur_freq",
            "1800000",
        ),
        (
            "devices/system/cpu/cpufreq/policy6/scaling_max_freq",
            "2400000",
        ),
        (
            "devices/system/cpu/cpufreq/policy6/cpuinfo_max_freq",
            "2400000",
        ),
        ("proc/driver/thermal/clmutt_cooler_lv", "0"),
        ("proc/driver/thermal/clmutt_scg_off", "0"),
        ("proc/driver/thermal/clmutt_ca_ctrl", "0"),
        ("proc/driver/thermal/clmutt_tx_pwr", "0"),
        ("proc/driver/thermal/clmutt_pa_ctrl", "0"),
        ("proc/ppm/thermal_cur_power", "3450"),
        ("class/net/ccmni1/statistics/rx_bytes", "1000000"),
        ("class/net/ccmni1/statistics/tx_bytes", "200000"),
        ("class/net/ccmni1/statistics/rx_packets", "1000"),
        ("class/net/ccmni1/statistics/tx_packets", "400"),
    ] {
        write_node(sysfs_root, rel, val);
    }

    for (id, ty, temp) in [
        (0, "mtktsbattery", "32000"),
        (1, "mtktsAP", "35343"),
        (2, "mtktsbtsmdpa", "32780"),
        (3, "mtktsbtsnrpa", "41000"),
        (4, "mtktscpu", "37872"),
        (6, "mtktspmic", "35707"),
        (7, "mtktswmt", "38000"),
        (22, "mtktscharger", "33000"),
    ] {
        write_node(
            sysfs_root,
            &format!("class/thermal/thermal_zone{id}/type"),
            ty,
        );
        write_node(
            sysfs_root,
            &format!("class/thermal/thermal_zone{id}/temp"),
            temp,
        );
    }
}

fn build_test_app_state(dir: &Path) -> AppState {
    fs::create_dir_all(dir.join("state")).unwrap();
    fs::create_dir_all(dir.join("bin")).unwrap();
    let sysfs_root = dir.join("sys");
    seed_minimal_sysfs(&sysfs_root);

    let args = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        dir.to_str().unwrap(),
        "--bin-dir",
        dir.join("bin").to_str().unwrap(),
        "--rild-socket",
        dir.join("rild.sock").to_str().unwrap(),
        "--sysfs-root",
        sysfs_root.to_str().unwrap(),
        "--dnsmasq-leases",
        dir.join("dnsmasq.leases").to_str().unwrap(),
        "--softap-xml",
        dir.join("softap.xml").to_str().unwrap(),
        "--hostapd-ctrl-dir",
        dir.join("hostapd-ctrl").to_str().unwrap(),
        "--doh-listen",
        "127.0.0.1:0",
    ]);
    let default_cfg = AgentConfig::default();
    let runner = BinRunner::new(&args.bin_dir);
    let otel = OtelExporter::new(&args, &default_cfg, runner.clone());
    let config = Arc::new(RwLock::new(default_cfg));
    let events = Arc::new(EventHub::new());
    let logs = LogRing::new();
    let modem = Arc::new(ModemService::new(
        args.rild_socket.clone(),
        runner.clone(),
        args.data_dir.clone(),
        logs.clone(),
    ));
    let esim = Arc::new(EsimService::new(
        modem.rild_client(),
        runner.clone(),
        EsimConfig {
            data_dir: args.data_dir.clone(),
            ca_der: None,
            smdp_url: None,
        },
        Arc::clone(&events),
        logs.clone(),
    ));
    let sysfs = Arc::new(SysfsAdapter::new(&args.sysfs_root));
    let net = Arc::new(NetManager::new(
        &args,
        Arc::clone(&config),
        runner.clone(),
        logs.clone(),
    ));
    let services = Arc::new(ServicesManager::new(
        &args,
        Arc::clone(&config),
        runner.clone(),
        Arc::clone(&events),
        Arc::clone(&sysfs),
        logs.clone(),
    ));
    let updater = Arc::new(OtaUpdater::new(
        &args,
        Arc::clone(&config),
        Arc::clone(&events),
    ));

    let config_store = ConfigStore::new(args.data_dir.clone(), Arc::clone(&config));
    let rf_history = Arc::new(TelemetryHistoryStore::new(&args.data_dir));
    let plugins = Arc::new(PluginRegistry::new(args.data_dir.clone()));
    let shutdown = ShutdownController::new();
    let subsystems = Arc::new(SubsystemRegistry::with_default_timeout());

    AppState {
        args,
        config,
        config_store,
        runner,
        events,
        rf_history,
        logs,
        otel,
        modem,
        esim,
        sysfs,
        net,
        services,
        plugins,
        updater,
        shutdown,
        subsystems,
        auth_tokens: Arc::new(AuthTokens {
            lcd_token: "lcd_test_tok_contract".into(),
            stub_token: "stub_test_tok_contract".into(),
        }),
    }
}

fn load_openapi() -> Value {
    let spec_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/openapi.json");
    let raw = fs::read_to_string(&spec_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", spec_path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse openapi.json: {e}"))
}

fn resolve_ref<'a>(spec: &'a Value, ref_str: &str) -> &'a Value {
    let ptr = ref_str
        .strip_prefix('#')
        .unwrap_or_else(|| panic!("unsupported $ref: {ref_str}"));
    spec.pointer(ptr)
        .unwrap_or_else(|| panic!("unresolvable $ref: {ref_str}"))
}

fn response_schema_ref(spec: &Value, endpoint: &str) -> String {
    spec["paths"][endpoint]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
        ["$ref"]
        .as_str()
        .unwrap_or_else(|| panic!("missing 200 JSON schema $ref for GET {endpoint}"))
        .to_string()
}

fn json_type_name(val: &Value) -> &'static str {
    match val {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn matches_type(val: &Value, expected: &str) -> bool {
    match expected {
        "null" => val.is_null(),
        "boolean" => val.is_boolean(),
        "integer" => match val {
            Value::Number(n) => n.is_i64() || n.is_u64(),
            _ => false,
        },
        "number" => val.is_number(),
        "string" => val.is_string(),
        "array" => val.is_array(),
        "object" => val.is_object(),
        other => panic!("unsupported JSON Schema type: {other}"),
    }
}

fn validate_value(spec: &Value, schema: &Value, val: &Value, path: &str, errs: &mut Vec<String>) {
    if let Some(ref_str) = schema.get("$ref").and_then(Value::as_str) {
        let target = resolve_ref(spec, ref_str);
        validate_value(spec, target, val, path, errs);
        return;
    }

    if let Some(branches) = schema
        .get("anyOf")
        .or_else(|| schema.get("oneOf"))
        .and_then(Value::as_array)
    {
        let matched = branches.iter().any(|branch| {
            let mut probe = Vec::new();
            validate_value(spec, branch, val, path, &mut probe);
            probe.is_empty()
        });
        if !matched {
            errs.push(format!("{path}: value {val} matched no union branch"));
        }
        return;
    }

    if let Some(ty_val) = schema.get("type") {
        let ok = match ty_val {
            Value::String(expected) => matches_type(val, expected),
            Value::Array(list) => list
                .iter()
                .filter_map(Value::as_str)
                .any(|expected| matches_type(val, expected)),
            _ => false,
        };
        if !ok {
            errs.push(format!(
                "{path}: expected type {ty_val}, got {} ({val})",
                json_type_name(val)
            ));
            return;
        }
    }

    if let Some(enum_vals) = schema.get("enum").and_then(Value::as_array) {
        if !enum_vals.iter().any(|cand| cand == val) {
            errs.push(format!(
                "{path}: value {val} not in enum {}",
                Value::Array(enum_vals.clone())
            ));
        }
    }

    match val {
        Value::String(s) => {
            let char_len = s.chars().count();
            if let Some(min_len) = schema.get("minLength").and_then(Value::as_u64) {
                if (char_len as u64) < min_len {
                    errs.push(format!(
                        "{path}: string length {char_len} < minLength {min_len}"
                    ));
                }
            }
            if let Some(max_len) = schema.get("maxLength").and_then(Value::as_u64) {
                if (char_len as u64) > max_len {
                    errs.push(format!(
                        "{path}: string length {char_len} > maxLength {max_len}"
                    ));
                }
            }
        }
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                if let Some(min) = schema.get("minimum").and_then(Value::as_f64) {
                    if f < min {
                        errs.push(format!("{path}: number {f} < minimum {min}"));
                    }
                }
                if let Some(max) = schema.get("maximum").and_then(Value::as_f64) {
                    if f > max {
                        errs.push(format!("{path}: number {f} > maximum {max}"));
                    }
                }
                if let Some(mult) = schema.get("multipleOf").and_then(Value::as_f64) {
                    if mult > 0.0 && (f % mult).abs() > 1e-9 && (mult - (f % mult).abs()) > 1e-9 {
                        errs.push(format!("{path}: number {f} not multipleOf {mult}"));
                    }
                }
            }
        }
        Value::Array(items) => {
            if let Some(min_items) = schema.get("minItems").and_then(Value::as_u64) {
                if (items.len() as u64) < min_items {
                    errs.push(format!(
                        "{path}: array len {} < minItems {min_items}",
                        items.len()
                    ));
                }
            }
            if let Some(max_items) = schema.get("maxItems").and_then(Value::as_u64) {
                if (items.len() as u64) > max_items {
                    errs.push(format!(
                        "{path}: array len {} > maxItems {max_items}",
                        items.len()
                    ));
                }
            }
            if let Some(item_schema) = schema.get("items") {
                for (idx, item) in items.iter().enumerate() {
                    validate_value(spec, item_schema, item, &format!("{path}[{idx}]"), errs);
                }
            }
        }
        Value::Object(map) => {
            let props = schema.get("properties").and_then(Value::as_object);
            let mut known = BTreeSet::new();
            if let Some(req) = schema.get("required").and_then(Value::as_array) {
                for key in req.iter().filter_map(Value::as_str) {
                    if !map.contains_key(key) {
                        errs.push(format!("{path}: missing required field '{key}'"));
                    }
                }
            }
            if let Some(props_map) = props {
                for (k, prop_schema) in props_map {
                    known.insert(k.as_str());
                    if let Some(field_val) = map.get(k) {
                        validate_value(spec, prop_schema, field_val, &format!("{path}.{k}"), errs);
                    }
                }
            }
            if let Some(addl) = schema.get("additionalProperties") {
                for (k, field_val) in map {
                    if known.contains(k.as_str()) {
                        continue;
                    }
                    match addl {
                        Value::Bool(false) => {
                            errs.push(format!("{path}: unexpected field '{k}'"));
                        }
                        Value::Object(_) => {
                            validate_value(spec, addl, field_val, &format!("{path}.{k}"), errs);
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
}

fn extract_session_cookie(resp: &reqwest::Response) -> String {
    resp.headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|hv| hv.to_str().ok())
        .filter_map(|raw| raw.split(';').next())
        .find(|kv| kv.trim_start().starts_with("linklan_session="))
        .map(|kv| kv.trim().to_string())
        .expect("POST /api/auth/setup must return linklan_session cookie")
}

#[tokio::test]
async fn core_get_endpoints_comply_with_openapi_contract() {
    let tmp = tempfile::tempdir().unwrap();
    let app = build_test_app_state(tmp.path());
    let ctx = HttpContext::new(app).unwrap();
    let router = build_router(ctx);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let setup_resp = client
        .post(format!("{base}/api/auth/setup"))
        .json(&serde_json::json!({ "password": "test-contract-pass-01" }))
        .send()
        .await
        .expect("POST /api/auth/setup");
    assert_eq!(setup_resp.status().as_u16(), 201);
    let cookie = extract_session_cookie(&setup_resp);
    let setup_json: Value = setup_resp.json().await.unwrap();

    let spec = load_openapi();
    let mut setup_errs = Vec::new();
    validate_value(
        &spec,
        resolve_ref(&spec, "#/components/schemas/AuthSetupResponse"),
        &setup_json,
        "POST /api/auth/setup",
        &mut setup_errs,
    );
    assert!(setup_errs.is_empty(), "setup drift: {setup_errs:#?}");

    let mut verified_count = 0usize;
    let mut failures = Vec::new();
    for endpoint in CORE_GET_ENDPOINTS {
        let resp = client
            .get(format!("{base}{endpoint}"))
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap_or_else(|e| panic!("GET {endpoint}: {e}"));
        let status = resp.status().as_u16();
        let body_text = resp.text().await.unwrap();
        if status != 200 {
            failures.push(format!("GET {endpoint}: HTTP {status} body={body_text}"));
            continue;
        }
        let body: Value = serde_json::from_str(&body_text)
            .unwrap_or_else(|e| panic!("GET {endpoint} invalid JSON: {e}: {body_text}"));
        let schema_ref = response_schema_ref(&spec, endpoint);
        let schema = resolve_ref(&spec, &schema_ref);
        let mut errs = Vec::new();
        validate_value(&spec, schema, &body, endpoint, &mut errs);
        if !errs.is_empty() {
            failures.push(format!(
                "GET {endpoint} ({schema_ref}):\n  - {}",
                errs.join("\n  - ")
            ));
        } else {
            verified_count += 1;
        }
    }

    server.abort();
    assert!(
        failures.is_empty(),
        "OpenAPI compliance failures ({verified_count}/{} strict):\n{}",
        CORE_GET_ENDPOINTS.len(),
        failures.join("\n")
    );
    assert_eq!(verified_count, CORE_GET_ENDPOINTS.len());
}
