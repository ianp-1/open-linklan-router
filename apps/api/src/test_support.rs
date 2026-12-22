use std::fs;
use std::path::Path;
use std::sync::Arc;

use clap::Parser;
use tokio::sync::RwLock;

use crate::config::{AgentConfig, CliArgs};
use crate::config_store::ConfigStore;
use crate::esim::{EsimConfig, EsimService};
use crate::events::EventHub;
use crate::lifecycle::{ShutdownController, SubsystemRegistry};
use crate::modem::ModemService;
use crate::net::NetManager;
use crate::otel::OtelExporter;
use crate::plugins::PluginRegistry;
use crate::redact::LogRing;
use crate::services::ServicesManager;
use crate::shim_exec::BinRunner;
use crate::state::{AppState, AuthTokens};
use crate::sysfs::SysfsAdapter;
use crate::telemetry_history::TelemetryHistoryStore;
use crate::types::*;
use crate::updater::OtaUpdater;

#[cfg(unix)]
pub(crate) fn write_sh_stubs(bin_dir: &Path, scripts: &[(&str, &str)]) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(bin_dir).unwrap();
    for (name, body) in scripts {
        let p = bin_dir.join(name);
        fs::write(&p, body).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

pub(crate) fn test_app_state(dir: &Path) -> (AppState, AuthTokens) {
    let args = CliArgs::parse_from([
        "linklan-agent",
        "--data-dir",
        dir.to_str().unwrap(),
        "--bin-dir",
        dir.join("bin").to_str().unwrap(),
        "--rild-socket",
        dir.join("rild.sock").to_str().unwrap(),
        "--sysfs-root",
        dir.join("sys").to_str().unwrap(),
        "--doh-listen",
        "127.0.0.1:0",
    ]);
    let default_cfg = AgentConfig::default();
    let runner = BinRunner::new(&args.bin_dir);
    let otel = OtelExporter::new(&args, &default_cfg, runner.clone());
    let config = Arc::new(RwLock::new(default_cfg));
    let config_store = ConfigStore::new(args.data_dir.clone(), Arc::clone(&config));
    let events = Arc::new(EventHub::new());
    let rf_history = Arc::new(TelemetryHistoryStore::new(&args.data_dir));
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
    let plugins = Arc::new(PluginRegistry::new(args.data_dir.clone()));
    let updater = Arc::new(OtaUpdater::new(
        &args,
        Arc::clone(&config),
        Arc::clone(&events),
    ));
    let shutdown = ShutdownController::new();
    let subsystems = Arc::new(SubsystemRegistry::with_default_timeout());
    let tokens = AuthTokens {
        lcd_token: "lcd_test_tok_001".into(),
        stub_token: "stub_test_tok_001".into(),
    };
    let state = AppState {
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
        auth_tokens: Arc::new(tokens.clone()),
    };
    (state, tokens)
}

#[test]
fn contract_fixtures_deserialize_and_roundtrip() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/fixtures");
    let read =
        |name: &str| fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));

    fn check<T: serde::de::DeserializeOwned + serde::Serialize>(raw: &str, name: &str) {
        let parsed: T = serde_json::from_str(raw).unwrap_or_else(|e| panic!("decode {name}: {e}"));
        let enc = serde_json::to_value(&parsed).unwrap_or_else(|e| panic!("encode {name}: {e}"));
        assert!(enc.is_object() || enc.is_array(), "{name} round-trip shape");
    }

    check::<AuthTokenListResponse>(&read("auth-tokens.json"), "auth-tokens.json");
    check::<ClientsResponse>(&read("clients.json"), "clients.json");
    check::<ControlsState>(&read("controls.json"), "controls.json");
    check::<DiagnosticsBundle>(&read("diagnostics-bundle.json"), "diagnostics-bundle.json");
    check::<EuiccInfo>(&read("esim-euicc.json"), "esim-euicc.json");
    check::<EsimNotificationsResponse>(&read("esim-notifications.json"), "esim-notifications.json");
    check::<HealthStatus>(&read("health.json"), "health.json");
    check::<LcdSettings>(&read("lcd-settings.json"), "lcd-settings.json");
    check::<ApnListResponse>(&read("modem-apns.json"), "modem-apns.json");
    check::<AtCommandResponse>(&read("modem-at.json"), "modem-at.json");
    check::<ModemBandsState>(&read("modem-bands.json"), "modem-bands.json");
    check::<PlmnScanResponse>(&read("modem-plmn-scan.json"), "modem-plmn-scan.json");
    check::<SimSlotStatus>(&read("modem-sim-slot.json"), "modem-sim-slot.json");
    check::<ObservabilityStatus>(&read("observability.json"), "observability.json");
    check::<OtaStatus>(&read("ota-status.json"), "ota-status.json");
    check::<PowerChargingStatus>(&read("power-charging.json"), "power-charging.json");
    check::<PowerHardwareResponse>(&read("power-hardware.json"), "power-hardware.json");
    check::<ThermalGovernorResponse>(
        &read("power-thermal-governor.json"),
        "power-thermal-governor.json",
    );
    check::<PowerLedsStatus>(&read("power-leds.json"), "power-leds.json");
    check::<PowerThermalsStatus>(&read("power-thermals.json"), "power-thermals.json");
    check::<DohStatus>(&read("services-doh.json"), "services-doh.json");
    check::<SchedulerConfig>(&read("services-scheduler.json"), "services-scheduler.json");
    check::<TailscaleStatus>(&read("services-tailscale.json"), "services-tailscale.json");
    check::<SmsForwardingConfig>(&read("sms-forwarding.json"), "sms-forwarding.json");
    check::<SmsThreadsResponse>(&read("sms-threads.json"), "sms-threads.json");
    check::<RouterStatus>(&read("status.json"), "status.json");
    check::<DebloatStatus>(&read("system-debloat.json"), "system-debloat.json");
    check::<TelemetryHistory>(&read("telemetry-history.json"), "telemetry-history.json");
    check::<TrafficSummary>(&read("traffic.json"), "traffic.json");
    check::<SoftApConfig>(&read("wifi-softap.json"), "wifi-softap.json");
    check::<AutoSimPolicyResponse>(&read("esim-auto-policy.json"), "esim-auto-policy.json");
    check::<EsimMetadataListResponse>(&read("esim-metadata.json"), "esim-metadata.json");
    check::<RouterAlertsResponse>(&read("services-alerts.json"), "services-alerts.json");
    check::<WebPushVapidKeyResponse>(
        &read("services-push-vapid-key.json"),
        "services-push-vapid-key.json",
    );
    check::<WebPushSubscriptionsResponse>(
        &read("services-push-subscriptions.json"),
        "services-push-subscriptions.json",
    );
    check::<SpeedtestResponse>(
        &read("diagnostics-speedtest.json"),
        "diagnostics-speedtest.json",
    );

    let es10b: serde_json::Value = serde_json::from_str(&read("esim-es10b.json")).unwrap();
    let _: Es10bChallengeResponse = serde_json::from_value(es10b["challenge"].clone()).unwrap();
    let _: Es10bAuthenticateServerRequest =
        serde_json::from_value(es10b["authenticate_server"]["request"].clone()).unwrap();
    let _: Es10bAuthenticateServerResponse =
        serde_json::from_value(es10b["authenticate_server"]["response"].clone()).unwrap();
    let _: Es10bPrepareDownloadRequest =
        serde_json::from_value(es10b["prepare_download"]["request"].clone()).unwrap();
    let _: Es10bPrepareDownloadResponse =
        serde_json::from_value(es10b["prepare_download"]["response"].clone()).unwrap();
    let _: Es10bLoadBppRequest =
        serde_json::from_value(es10b["load_bpp"]["request"].clone()).unwrap();
    let _: Es10bLoadBppResponse =
        serde_json::from_value(es10b["load_bpp"]["response"].clone()).unwrap();
    let _: Es10bCancelRequest = serde_json::from_value(es10b["cancel"]["request"].clone()).unwrap();
    let _: Es10bCancelResponse =
        serde_json::from_value(es10b["cancel"]["response"].clone()).unwrap();

    // Verify all SSE fixture frames contain valid JSON matching SseEvent variants.
    for file in [
        "telemetry-and-heartbeat.txt",
        "esim-download-progress.txt",
        "sms-otp-and-ota.txt",
    ] {
        let content = fs::read_to_string(dir.join("sse").join(file)).unwrap();
        let mut cur_event = None;
        for line in content.lines() {
            if let Some(ev) = line.strip_prefix("event: ") {
                cur_event = Some(ev.trim().to_string());
            } else if let Some(data) = line.strip_prefix("data: ") {
                if let Some(ev_name) = cur_event.take() {
                    let parsed: SseEvent = serde_json::from_str(data)
                        .unwrap_or_else(|e| panic!("SSE {file} {ev_name}: {e}"));
                    assert_eq!(parsed.event_name(), ev_name);
                }
            }
        }
    }
}
