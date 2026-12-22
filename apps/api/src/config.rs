use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use clap::Parser;
use serde::{Deserialize, Serialize};

use crate::error::AppResult;
use crate::types::{DohProvider, ObservabilityLogLevel, OtaChannel};

#[path = "config_sections.rs"]
mod config_sections;
pub(crate) use config_sections::fast_sync_enabled;
pub use config_sections::*;

pub const DEFAULT_STATE_DIR: &str = "/data/local/linklan-agent";
pub const DEFAULT_OTA_BASE_URL: &str = "";
pub use linklan_net::clients_parse::DEFAULT_DNSMASQ_LEASES;
pub const DEFAULT_SOFTAP_XML: &str =
    "/data/misc/apexdata/com.android.wifi/WifiConfigStoreSoftAp.xml";
pub const DEFAULT_HOSTAPD_CTRL_DIR: &str = "/data/vendor/wifi/hostapd/ctrl";
pub const DEFAULT_WLAN_DRIVER_PROC: &str = "/proc/net/wlan/driver";

#[derive(Debug, Clone, Parser)]
#[command(name = "linklan-agent", version = env!("CARGO_PKG_VERSION"))]
pub struct CliArgs {
    #[arg(long, default_value = "0.0.0.0:9090", env = "LINKLAN_LISTEN")]
    pub listen: SocketAddr,

    #[arg(long, env = "LINKLAN_TLS_LISTEN")]
    pub tls_listen: Option<SocketAddr>,

    #[arg(
        long,
        default_value = "/dev/socket/rild-atci",
        env = "LINKLAN_RILD_SOCKET"
    )]
    pub rild_socket: PathBuf,

    #[arg(long, default_value = "/sys", env = "LINKLAN_SYSFS_ROOT")]
    pub sysfs_root: PathBuf,

    #[arg(long, default_value = "/system/bin", env = "LINKLAN_BIN_DIR")]
    pub bin_dir: PathBuf,

    #[arg(long, default_value = DEFAULT_STATE_DIR, env = "LINKLAN_DATA_DIR")]
    pub data_dir: PathBuf,

    #[arg(
        long,
        default_value = DEFAULT_DNSMASQ_LEASES,
        env = "LINKLAN_DNSMASQ_LEASES"
    )]
    pub dnsmasq_leases: PathBuf,

    #[arg(
        long,
        default_value = DEFAULT_SOFTAP_XML,
        env = "LINKLAN_SOFTAP_XML"
    )]
    pub softap_xml: PathBuf,

    #[arg(
        long,
        default_value = DEFAULT_HOSTAPD_CTRL_DIR,
        env = "LINKLAN_HOSTAPD_CTRL_DIR"
    )]
    pub hostapd_ctrl_dir: PathBuf,

    #[arg(
        long,
        default_value = DEFAULT_WLAN_DRIVER_PROC,
        env = "LINKLAN_WLAN_DRIVER_PROC"
    )]
    pub wlan_driver_proc: PathBuf,

    #[arg(long, help = "Run in offline synthetic mock mode")]
    pub mock: bool,

    #[arg(long, help = "Probe local HTTP /api/health and exit")]
    pub healthcheck: bool,

    #[arg(
        long,
        help = "Best-effort restore unlocked cell & EN-DC defaults on rild-atci and exit"
    )]
    pub rf_restore_defaults: bool,

    #[arg(long, env = "LINKLAN_SMDP_URL")]
    pub smdp_url: Option<String>,

    #[arg(long, env = "LINKLAN_OTA_URL")]
    pub ota_url: Option<String>,

    #[arg(long, env = "LINKLAN_OTA_PUBKEY")]
    pub ota_pubkey: Option<String>,

    #[arg(long, env = "LINKLAN_CA_DER")]
    pub ca_der: Option<PathBuf>,

    #[arg(long, default_value_t = 60, env = "LINKLAN_TRIAL_TIMEOUT_S")]
    pub trial_timeout_s: u64,

    #[arg(
        long,
        default_value_t = u64::from(crate::types::WanProbeConfig::DEFAULT_INTERVAL_S) * 1000,
        env = "LINKLAN_WAN_PROBE_INTERVAL_MS"
    )]
    pub wan_probe_interval_ms: u64,

    #[arg(long, default_value = "0.0.0.0:5354", env = "LINKLAN_DOH_LISTEN")]
    pub doh_listen: SocketAddr,

    #[arg(long, default_value_t = false, env = "LINKLAN_SKIP_SETUP_WAIT")]
    pub allow_lan_hosts: bool,

    #[arg(long, env = "LINKLAN_OTLP_ENDPOINT")]
    pub otlp_endpoint: Option<String>,

    #[arg(long, env = "LINKLAN_OTLP_HEADERS")]
    pub otlp_headers: Option<String>,

    #[arg(long, env = "LINKLAN_OTLP_SERVICE_NAME")]
    pub otlp_service_name: Option<String>,

    #[arg(long, env = "LINKLAN_WEB_DIR")]
    pub web_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    pub schema_version: u32,
    pub device_name: String,
    pub ota_channel: OtaChannel,
    pub ota_base_url: String,
    pub doh_enabled: bool,
    pub doh_provider: DohProvider,
    pub doh_custom_url: Option<String>,
    pub doh_nextdns_id: Option<String>,
    pub tailscale_enabled: bool,
    pub tailscale_exit_node: bool,
    pub tailscale_exit_node_id: Option<String>,
    pub tailscale_advertise_routes: Vec<String>,
    pub tailscale_ipv6_leak_protection: bool,
    pub tailscale_login_server: Option<String>,
    pub tailscale_magic_dns_suffix: Option<String>,
    pub nightly_reboot_enabled: bool,
    pub nightly_reboot_time: String,
    pub timezone: String,
    pub lcd_otp_overlay: bool,
    pub lcd_stealth: bool,
    pub lcd_brightness: u8,
    pub lcd_screen_timeout_s: u16,
    pub debloat_stopped_services: Vec<String>,
    pub debloat_tier1_enabled: bool,
    pub debloat_tier2_enabled: bool,
    pub daily_quota_limit_bytes: Option<u64>,
    pub monthly_quota_limit_bytes: Option<u64>,
    pub billing_day: u8,
    pub observability: ObservabilityConfig,
    pub wan: WanConfig,
    pub rf_auto: crate::types::RfAutoConfig,
    pub qos: crate::types::QosConfig,
    pub ttl: crate::types::TtlConfig,
    pub vpn_kill_switch: bool,
    pub power: PowerConfig,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            schema_version: 2,
            device_name: "LA7-5G".to_string(),
            ota_channel: OtaChannel::Stable,
            ota_base_url: DEFAULT_OTA_BASE_URL.to_string(),
            doh_enabled: false,
            doh_provider: DohProvider::Cloudflare,
            doh_custom_url: None,
            doh_nextdns_id: None,
            tailscale_enabled: false,
            tailscale_exit_node: false,
            tailscale_exit_node_id: None,
            tailscale_advertise_routes: Vec::new(),
            tailscale_ipv6_leak_protection: true,
            tailscale_login_server: None,
            tailscale_magic_dns_suffix: None,
            nightly_reboot_enabled: false,
            nightly_reboot_time: "04:00".to_string(),
            timezone: "UTC".to_string(),
            lcd_otp_overlay: true,
            lcd_stealth: false,
            lcd_brightness: 102,
            lcd_screen_timeout_s: 60,
            debloat_stopped_services: Vec::new(),
            debloat_tier1_enabled: true,
            debloat_tier2_enabled: true,
            daily_quota_limit_bytes: Some(10 * 1024 * 1024 * 1024),
            monthly_quota_limit_bytes: Some(100 * 1024 * 1024 * 1024),
            billing_day: 1,
            observability: ObservabilityConfig::default(),
            wan: WanConfig::default(),
            rf_auto: crate::types::RfAutoConfig::default(),
            qos: crate::types::QosConfig::default(),
            ttl: crate::types::TtlConfig::default(),
            vpn_kill_switch: false,
            power: PowerConfig::default(),
        }
    }
}

impl AgentConfig {
    pub fn load_or_default(path: &Path) -> Self {
        let mut cfg: Self = fs::read_to_string(path)
            .ok()
            .and_then(|raw| toml::from_str(&raw).ok())
            .unwrap_or_default();
        if cfg.schema_version < 2 {
            if cfg.observability.log_level == ObservabilityLogLevel::Warn {
                cfg.observability.log_level = ObservabilityLogLevel::Info;
            }
            cfg.schema_version = 2;
        }
        cfg.ota_base_url = cfg.ota_base_url.trim().trim_end_matches('/').to_string();
        if let Some(parent) = path.parent() {
            let dev_path = parent.join("state/device_settings.json");
            if let Ok(raw_dev) = fs::read_to_string(dev_path) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw_dev) {
                    if let Some(name) = val
                        .get("device_name")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| {
                            !s.is_empty() && s.len() <= 32 && !s.chars().any(char::is_control)
                        })
                    {
                        cfg.device_name = name.to_string();
                    }
                }
            }
        }
        cfg
    }

    pub fn save_atomic(&self, path: &Path) -> AppResult<()> {
        let encoded = toml::to_string_pretty(self)
            .map_err(|e| crate::error::AppError::internal(format!("toml encode: {e}")))?;
        write_atomic_bytes(path, encoded.as_bytes(), 0o600)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{EthernetRole, WanMode, WanSource};

    #[test]
    fn config_ignores_unknown_fields_for_rollback_safety() {
        let raw = r#"
schema_version = 2
device_name = "LA7-5G"
future_unknown_field = "ignored-on-v1-rollback"
[future_nested_table]
x = 42
"#;
        let parsed: AgentConfig = toml::from_str(raw).unwrap();
        assert_eq!(parsed.device_name, "LA7-5G");
        assert_eq!(parsed.schema_version, 2);
        assert_eq!(parsed.wan, WanConfig::default());
    }

    #[test]
    fn wan_config_defaults_and_ignores_unknown_fields_for_rollback_safety() {
        let old_cfg: AgentConfig = toml::from_str("schema_version = 2\n").unwrap();
        assert_eq!(old_cfg.wan.mode, WanMode::AutoFailover);
        assert_eq!(
            old_cfg.wan.priority,
            vec![WanSource::Cellular, WanSource::Ethernet, WanSource::Wifi]
        );
        assert_eq!(old_cfg.wan.ethernet_role, EthernetRole::Wan);
        assert!(old_cfg.wan.quiet_ap_on_rndis);
        assert!(old_cfg.wan.auto_rndis_tether);
        assert_eq!(old_cfg.wan.captive_assist_ttl_s, 180);
        assert!(old_cfg.wan.auto_join_saved_wifi);

        let future_wan: AgentConfig = toml::from_str(
            r#"
schema_version = 2
[wan]
mode = "wifi_only"
priority = ["wifi", "ethernet", "cellular"]
ethernet_role = "lan_tether"
quiet_ap_on_rndis = true
auto_rndis_tether = false
captive_assist_ttl_s = 300
auto_join_saved_wifi = false
future_wan_flag = "ignored-on-rollback"
"#,
        )
        .unwrap();
        assert_eq!(future_wan.wan.mode, WanMode::WifiOnly);
        assert_eq!(
            future_wan.wan.priority,
            vec![WanSource::Wifi, WanSource::Ethernet, WanSource::Cellular]
        );
        assert_eq!(future_wan.wan.ethernet_role, EthernetRole::LanTether);
        assert!(future_wan.wan.quiet_ap_on_rndis);
        assert!(!future_wan.wan.auto_rndis_tether);
        assert_eq!(future_wan.wan.captive_assist_ttl_s, 300);
        assert!(!future_wan.wan.auto_join_saved_wifi);
    }

    #[test]
    fn cli_version_matches_cargo_pkg_version() {
        use clap::CommandFactory;
        assert_eq!(
            CliArgs::command().get_version(),
            Some(env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn cli_args_preserve_on_device_defaults_and_accept_path_overrides() {
        let defaults = CliArgs::parse_from(["linklan-agent"]);
        assert_eq!(defaults.dnsmasq_leases, Path::new(DEFAULT_DNSMASQ_LEASES));
        assert_eq!(defaults.softap_xml, Path::new(DEFAULT_SOFTAP_XML));
        assert_eq!(
            defaults.hostapd_ctrl_dir,
            Path::new(DEFAULT_HOSTAPD_CTRL_DIR)
        );
        assert_eq!(
            defaults.wlan_driver_proc,
            Path::new(DEFAULT_WLAN_DRIVER_PROC)
        );
        assert!(defaults.tls_listen.is_none());

        let overridden = CliArgs::parse_from([
            "linklan-agent",
            "--tls-listen",
            "127.0.0.1:8443",
            "--dnsmasq-leases",
            "/tmp/leases",
            "--softap-xml",
            "/tmp/softap.xml",
            "--hostapd-ctrl-dir",
            "/tmp/ctrl",
            "--wlan-driver-proc",
            "/tmp/wlan-driver",
        ]);
        assert_eq!(
            overridden.tls_listen,
            Some("127.0.0.1:8443".parse().unwrap())
        );
        assert_eq!(overridden.dnsmasq_leases, Path::new("/tmp/leases"));
        assert_eq!(overridden.softap_xml, Path::new("/tmp/softap.xml"));
        assert_eq!(overridden.hostapd_ctrl_dir, Path::new("/tmp/ctrl"));
        assert_eq!(overridden.wlan_driver_proc, Path::new("/tmp/wlan-driver"));
    }

    #[test]
    fn defaults_disable_otlp_and_enable_tier1_tier2_debloat_with_partial_toml_override() {
        let def = AgentConfig::default();
        assert!(def.debloat_tier1_enabled);
        assert!(def.debloat_tier2_enabled);
        assert!(!def.observability.enabled);
        assert!(def.observability.endpoint.is_empty());
        assert_eq!(def.observability.log_level, ObservabilityLogLevel::Info);
        assert_eq!(def.schema_version, 2);

        let partial: AgentConfig = toml::from_str("tailscale_enabled = true\n").unwrap();
        assert!(partial.tailscale_enabled);
        assert!(partial.debloat_tier1_enabled);
        assert!(partial.debloat_tier2_enabled);
        assert!(!partial.observability.enabled);
        assert!(partial.observability.endpoint.is_empty());
        assert_eq!(partial.observability.log_level, ObservabilityLogLevel::Info);

        let enabled: AgentConfig = toml::from_str(
            r#"
debloat_tier1_enabled = false
debloat_tier2_enabled = false
[observability]
enabled = true
endpoint = "https://otel.example.com"
"#,
        )
        .unwrap();
        assert!(!enabled.debloat_tier1_enabled);
        assert!(!enabled.debloat_tier2_enabled);
        assert!(enabled.observability.enabled);
        assert_eq!(enabled.observability.endpoint, "https://otel.example.com");
    }

    #[test]
    fn load_or_default_preserves_disabled_observability_and_migrates_v1_log_level() {
        let dir = tempfile::tempdir().unwrap();
        let disabled_empty_path = dir.path().join("disabled_empty.toml");
        fs::write(
            &disabled_empty_path,
            "[observability]\nenabled = false\nendpoint = \"\"\n",
        )
        .unwrap();
        let loaded = AgentConfig::load_or_default(&disabled_empty_path);
        assert!(!loaded.observability.enabled);
        assert!(loaded.observability.endpoint.is_empty());

        let opt_out_path = dir.path().join("opt_out.toml");
        fs::write(
            &opt_out_path,
            "[observability]\nenabled = false\nendpoint = \"https://otel.example.com\"\n",
        )
        .unwrap();
        let opt_out = AgentConfig::load_or_default(&opt_out_path);
        assert!(!opt_out.observability.enabled);
        assert_eq!(opt_out.observability.endpoint, "https://otel.example.com");

        let v1_warn_path = dir.path().join("v1_warn.toml");
        fs::write(
            &v1_warn_path,
            "schema_version = 1\n[observability]\nlog_level = \"warn\"\n",
        )
        .unwrap();
        let v1_migrated = AgentConfig::load_or_default(&v1_warn_path);
        assert_eq!(v1_migrated.schema_version, 2);
        assert_eq!(
            v1_migrated.observability.log_level,
            ObservabilityLogLevel::Info
        );

        let v2_warn_path = dir.path().join("v2_warn.toml");
        fs::write(
            &v2_warn_path,
            "schema_version = 2\n[observability]\nlog_level = \"warn\"\n",
        )
        .unwrap();
        let v2_preserved = AgentConfig::load_or_default(&v2_warn_path);
        assert_eq!(v2_preserved.schema_version, 2);
        assert_eq!(
            v2_preserved.observability.log_level,
            ObservabilityLogLevel::Warn
        );
    }

    #[test]
    fn load_or_default_keeps_blank_ota_base_url_empty_and_preserves_custom() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("blank.toml");
        fs::write(&p, "ota_base_url = \"   \"\n").unwrap();
        let loaded = AgentConfig::load_or_default(&p);
        assert_eq!(loaded.ota_base_url, "");

        let custom_path = dir.path().join("custom.toml");
        fs::write(
            &custom_path,
            "ota_base_url = \"https://ota.example.com/custom\"\n",
        )
        .unwrap();
        let custom = AgentConfig::load_or_default(&custom_path);
        assert_eq!(custom.ota_base_url, "https://ota.example.com/custom");
    }
}
