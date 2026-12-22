use std::net::Ipv4Addr;
use std::path::Path;

use serde_json::Value;

use crate::error::{AppError, AppResult};
use crate::net::util::{is_valid_unicast_ipv4, read_trimmed};
use crate::redact::LogRedactor;
use crate::shim_exec::BinRunner;
use crate::types::{EthernetIpConfig, EthernetIpMode, EthernetRole, EthernetWanStatus, UsbRole};

const DUAL_ROLE_PATH: &str = "class/dual_role_usb/dual-role-type_c_port0/mode";
const DUAL_ROLE_DATA_PATH: &str = "class/dual_role_usb/dual-role-type_c_port0/data_role";
const USB_ONLINE_PATH: &str = "class/power_supply/usb/online";
const USB_TYPE_PATH: &str = "class/power_supply/usb/type";
const ANDROID_USB_STATE_PATH: &str = "class/android_usb/android0/state";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EthernetHardwareState {
    pub usb_role: UsbRole,
    pub usb_host_configured: bool,
    pub eth_present: bool,
    pub carrier: bool,
    pub operstate_up: bool,
    pub speed_mbps: Option<u32>,
    pub duplex: Option<String>,
    pub rndis_present: bool,
    pub rndis_up: bool,
    pub eth_ip: Option<String>,
}

impl EthernetHardwareState {
    pub fn to_status(
        &self,
        role: EthernetRole,
        quiet_ap: bool,
        ip_config: EthernetIpConfig,
        mac_clone: Option<String>,
    ) -> EthernetWanStatus {
        EthernetWanStatus {
            usb_role: self.usb_role,
            role,
            carrier: self.carrier,
            speed_mbps: self.speed_mbps,
            duplex: self.duplex.clone(),
            rndis_up: self.rndis_up,
            quiet_ap,
            ip_config,
            mac_clone,
        }
    }
}

pub fn read_ethernet_sysfs(sysfs_root: &Path) -> EthernetHardwareState {
    let usb_role = read_trimmed(&sysfs_root.join(DUAL_ROLE_PATH))
        .map(|s| parse_usb_role(&s))
        .unwrap_or(UsbRole::None);
    let data_role_device = read_trimmed(&sysfs_root.join(DUAL_ROLE_DATA_PATH))
        .is_some_and(|v| v.eq_ignore_ascii_case("device"));
    let usb_online = read_trimmed(&sysfs_root.join(USB_ONLINE_PATH)).is_some_and(|v| v == "1");
    let usb_type_data = read_trimmed(&sysfs_root.join(USB_TYPE_PATH))
        .is_some_and(|v| v.eq_ignore_ascii_case("USB") || v.eq_ignore_ascii_case("USB_CDP"));
    let android_usb_configured = read_trimmed(&sysfs_root.join(ANDROID_USB_STATE_PATH))
        .is_some_and(|v| v.eq_ignore_ascii_case("CONFIGURED"));
    let usb_host_configured = usb_role == UsbRole::Ufp
        && data_role_device
        && usb_online
        && usb_type_data
        && android_usb_configured;

    let eth_dir = sysfs_root.join("class/net/eth0");
    let eth_present = eth_dir.is_dir();
    let carrier = read_trimmed(&eth_dir.join("carrier")).is_some_and(|v| v == "1");
    let operstate_up =
        read_trimmed(&eth_dir.join("operstate")).is_some_and(|v| v.eq_ignore_ascii_case("up"));
    let speed_mbps = read_trimmed(&eth_dir.join("speed"))
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|&v| v > 0)
        .map(|v| v as u32);
    let duplex = read_trimmed(&eth_dir.join("duplex"))
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("unknown"))
        .map(|v| v.to_ascii_lowercase());

    let rndis_dir = sysfs_root.join("class/net/rndis0");
    let rndis_present = rndis_dir.is_dir();
    let rndis_carrier = read_trimmed(&rndis_dir.join("carrier")).is_some_and(|v| v == "1");
    let rndis_oper =
        read_trimmed(&rndis_dir.join("operstate")).is_some_and(|v| v.eq_ignore_ascii_case("up"));

    EthernetHardwareState {
        usb_role,
        usb_host_configured,
        eth_present,
        carrier,
        operstate_up,
        speed_mbps,
        duplex,
        rndis_present,
        rndis_up: rndis_carrier || rndis_oper,
        eth_ip: None,
    }
}

pub async fn probe_iface_ipv4(runner: &BinRunner, iface: &str) -> Option<String> {
    let out = runner
        .run_ok("ip", ["-4", "-o", "addr", "show", "dev", iface])
        .await
        .ok()?;
    parse_ipv4_from_ip_addr(&out)
}

pub async fn enable_rndis_tether(runner: &BinRunner) -> AppResult<()> {
    runner
        .run_ok("svc", ["usb", "setFunctions", "rndis"])
        .await?;
    Ok(())
}

pub async fn set_ethernet_role(runner: &BinRunner, role: EthernetRole) -> AppResult<()> {
    let enabled = match role {
        EthernetRole::LanTether => "true",
        EthernetRole::Wan => "false",
    };
    runner
        .run_ok(
            "am",
            [
                "broadcast",
                "-a",
                "com.openlinklan.bootstub.ACTION_SET_ETH_TETHER",
                "-n",
                "com.openlinklan.bootstub/.ControlReceiver",
                "--ez",
                "enabled",
                enabled,
            ],
        )
        .await?;
    Ok(())
}

pub fn validate_ethernet_ip_config(cfg: &EthernetIpConfig) -> AppResult<EthernetIpConfig> {
    if cfg.mode == EthernetIpMode::Dhcp {
        return Ok(EthernetIpConfig::default());
    }
    let raw_cidr = cfg
        .ipv4_cidr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::bad_request("ipv4_cidr is required for static mode"))?;
    let (ip_str, prefix_str) = raw_cidr
        .split_once('/')
        .ok_or_else(|| AppError::bad_request("ipv4_cidr must use IPv4/prefix format"))?;
    let ip: Ipv4Addr = ip_str
        .trim()
        .parse()
        .map_err(|_| AppError::bad_request("invalid IPv4 address in ipv4_cidr"))?;
    if !is_valid_unicast_ipv4(ip) {
        return Err(AppError::bad_request(
            "ipv4_cidr address must be a unicast IPv4 address",
        ));
    }
    let prefix: u8 = prefix_str
        .trim()
        .parse()
        .map_err(|_| AppError::bad_request("invalid prefix length in ipv4_cidr"))?;
    if !(1..=30).contains(&prefix) {
        return Err(AppError::bad_request(
            "ipv4_cidr prefix length must be 1..=30",
        ));
    }
    let ip_u32 = u32::from(ip);
    let mask = u32::MAX << (32 - prefix);
    let host = ip_u32 & !mask;
    if host == 0 || host == !mask {
        return Err(AppError::bad_request(
            "ipv4_cidr cannot be the subnet network or broadcast address",
        ));
    }

    let raw_gw = cfg
        .gateway
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::bad_request("gateway is required for static mode"))?;
    let gw: Ipv4Addr = raw_gw
        .parse()
        .map_err(|_| AppError::bad_request("gateway must be a valid IPv4 address"))?;
    if !is_valid_unicast_ipv4(gw) {
        return Err(AppError::bad_request(
            "gateway must be a unicast IPv4 address",
        ));
    }

    if cfg.dns_servers.is_empty() || cfg.dns_servers.len() > 4 {
        return Err(AppError::bad_request(
            "dns_servers must contain 1..=4 IPv4 addresses",
        ));
    }
    let mut dns_servers = Vec::with_capacity(cfg.dns_servers.len());
    for raw_dns in &cfg.dns_servers {
        let dns: Ipv4Addr = raw_dns
            .trim()
            .parse()
            .map_err(|_| AppError::bad_request("each dns server must be a valid IPv4 address"))?;
        if !is_valid_unicast_ipv4(dns) {
            return Err(AppError::bad_request(
                "dns servers cannot be loopback, multicast, unspecified, or broadcast",
            ));
        }
        dns_servers.push(dns.to_string());
    }

    let domains = match cfg
        .domains
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(d) => {
            if d.len() > 253 || d.contains(',') || d.chars().any(char::is_control) {
                return Err(AppError::bad_request(
                    "domains must be <= 253 chars without commas or control characters",
                ));
            }
            Some(d.to_string())
        }
        None => None,
    };

    Ok(EthernetIpConfig {
        mode: EthernetIpMode::Static,
        ipv4_cidr: Some(format!("{ip}/{prefix}")),
        gateway: Some(gw.to_string()),
        dns_servers,
        domains,
    })
}

pub async fn apply_ethernet_ip_config(
    runner: &BinRunner,
    data_dir: &Path,
    cfg: &EthernetIpConfig,
) -> AppResult<()> {
    let mode_str = match cfg.mode {
        EthernetIpMode::Dhcp => "dhcp",
        EthernetIpMode::Static => "static",
    };
    let dns_csv = cfg.dns_servers.join(",");
    let mut args = vec!["--es", "iface", "eth0", "--es", "mode", mode_str];
    if cfg.mode == EthernetIpMode::Static {
        if let Some(ref cidr) = cfg.ipv4_cidr {
            args.extend(["--es", "ipv4_cidr", cidr.as_str()]);
        }
        if let Some(ref gw) = cfg.gateway {
            args.extend(["--es", "gateway", gw.as_str()]);
        }
        args.extend(["--es", "dns_servers", dns_csv.as_str()]);
        if let Some(ref d) = cfg.domains {
            args.extend(["--es", "domains", d.as_str()]);
        }
    }
    let reply = runner
        .run_boot_stub_ipc(
            data_dir,
            "eth-ip",
            "com.openlinklan.bootstub.ACTION_SET_ETH_IP_CONFIG",
            &args,
        )
        .await
        .ok_or_else(|| {
            AppError::not_implemented("boot-stub v2 required for Ethernet static IP configuration")
        })?;
    let parsed: Value = serde_json::from_str(reply.trim()).map_err(|_| {
        AppError::internal("boot-stub returned invalid JSON for Ethernet IP configuration")
    })?;
    if parsed.get("ok").and_then(Value::as_bool) != Some(true) {
        let err = parsed
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("rejected");
        return Err(AppError::internal(format!(
            "Ethernet IP configuration failed: {}",
            LogRedactor::redact(err)
        )));
    }
    Ok(())
}

fn parse_usb_role(raw: &str) -> UsbRole {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ufp" => UsbRole::Ufp,
        "dfp" => UsbRole::Dfp,
        _ => UsbRole::None,
    }
}

pub fn parse_ipv4_from_ip_addr(out: &str) -> Option<String> {
    let mut tokens = out.split_whitespace();
    while let Some(tok) = tokens.next() {
        if tok == "inet" {
            let cidr = tokens.next()?;
            let ip = cidr.split('/').next()?;
            if ip.parse::<std::net::Ipv4Addr>().is_ok() {
                return Some(ip.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_dual_role_eth0_and_rndis_from_fake_sysfs() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path();

        let dual = sys.join(DUAL_ROLE_PATH);
        fs::create_dir_all(dual.parent().unwrap()).unwrap();
        fs::write(&dual, "dfp\n").unwrap();

        let eth = sys.join("class/net/eth0");
        fs::create_dir_all(&eth).unwrap();
        fs::write(eth.join("carrier"), "1\n").unwrap();
        fs::write(eth.join("operstate"), "up\n").unwrap();
        fs::write(eth.join("speed"), "1000\n").unwrap();
        fs::write(eth.join("duplex"), "Full\n").unwrap();

        let rndis = sys.join("class/net/rndis0");
        fs::create_dir_all(&rndis).unwrap();
        fs::write(rndis.join("carrier"), "0\n").unwrap();
        fs::write(rndis.join("operstate"), "down\n").unwrap();

        let hw = read_ethernet_sysfs(sys);
        assert_eq!(hw.usb_role, UsbRole::Dfp);
        assert!(hw.carrier);
        assert!(hw.operstate_up);
        assert_eq!(hw.speed_mbps, Some(1000));
        assert_eq!(hw.duplex.as_deref(), Some("full"));
        assert!(!hw.rndis_up);
        assert!(hw.rndis_present);
        assert!(!hw.usb_host_configured);

        // Negative speed / unknown duplex normalize to None.
        fs::write(&dual, "ufp\n").unwrap();
        fs::write(eth.join("speed"), "-1\n").unwrap();
        fs::write(eth.join("duplex"), "unknown\n").unwrap();
        fs::write(rndis.join("operstate"), "up\n").unwrap();

        let hw2 = read_ethernet_sysfs(sys);
        assert_eq!(hw2.usb_role, UsbRole::Ufp);
        assert_eq!(hw2.speed_mbps, None);
        assert_eq!(hw2.duplex, None);
        assert!(hw2.rndis_up);
        assert!(hw2.rndis_present);
    }

    #[test]
    fn detects_usb_host_configured_and_rejects_charger_dfp_disconnected() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path();
        let write_file = |rel: &str, val: &str| {
            let p = sys.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, val).unwrap();
        };

        let write_host_ready = |usb_type: &str| {
            write_file(DUAL_ROLE_PATH, "ufp\n");
            write_file(DUAL_ROLE_DATA_PATH, "device\n");
            write_file(USB_ONLINE_PATH, "1\n");
            write_file(USB_TYPE_PATH, &format!("{usb_type}\n"));
            write_file(ANDROID_USB_STATE_PATH, "CONFIGURED\n");
        };

        write_host_ready("USB");
        let hw = read_ethernet_sysfs(sys);
        assert!(hw.usb_host_configured);
        assert!(!hw.rndis_present);

        write_host_ready("USB_CDP");
        assert!(read_ethernet_sysfs(sys).usb_host_configured);

        // Charger (USB_DCP) must not trigger host configured.
        write_host_ready("USB_DCP");
        assert!(!read_ethernet_sysfs(sys).usb_host_configured);

        // DFP / host hub mode must not trigger host configured.
        write_host_ready("USB");
        write_file(DUAL_ROLE_PATH, "dfp\n");
        assert!(!read_ethernet_sysfs(sys).usb_host_configured);

        write_host_ready("USB");
        write_file(DUAL_ROLE_DATA_PATH, "host\n");
        assert!(!read_ethernet_sysfs(sys).usb_host_configured);

        // Disconnected gadget state must not trigger host configured.
        write_host_ready("USB");
        write_file(ANDROID_USB_STATE_PATH, "DISCONNECTED\n");
        assert!(!read_ethernet_sysfs(sys).usb_host_configured);

        // Offline power supply must not trigger host configured.
        write_host_ready("USB");
        write_file(USB_ONLINE_PATH, "0\n");
        assert!(!read_ethernet_sysfs(sys).usb_host_configured);

        // rndis0 directory toggles rndis_present independently of operstate/carrier.
        write_host_ready("USB");
        fs::create_dir_all(sys.join("class/net/rndis0")).unwrap();
        let hw_rndis = read_ethernet_sysfs(sys);
        assert!(hw_rndis.usb_host_configured);
        assert!(hw_rndis.rndis_present);
        assert!(!hw_rndis.rndis_up);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn enable_rndis_tether_calls_svc_without_setprop() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let svc_log = dir.path().join("svc.log");
        let setprop_log = dir.path().join("setprop.log");
        let svc_script = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
            svc_log.display()
        );
        let setprop_script = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
            setprop_log.display()
        );
        crate::test_support::write_sh_stubs(
            &bin,
            &[("svc", &svc_script), ("setprop", &setprop_script)],
        );
        let runner = BinRunner::new(&bin);

        enable_rndis_tether(&runner).await.unwrap();

        let calls = fs::read_to_string(&svc_log).unwrap();
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            ["usb setFunctions rndis"]
        );
        assert!(!setprop_log.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn set_ethernet_role_invokes_boot_stub_broadcast() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let log = dir.path().join("am.log");
        let am_script = format!("#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n", log.display());
        crate::test_support::write_sh_stubs(&bin, &[("am", &am_script)]);
        let runner = BinRunner::new(&bin);

        set_ethernet_role(&runner, EthernetRole::LanTether)
            .await
            .unwrap();
        set_ethernet_role(&runner, EthernetRole::Wan).await.unwrap();

        let calls = fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("ACTION_SET_ETH_TETHER"));
        assert!(lines[0].contains("--ez enabled true"));
        assert!(lines[1].contains("ACTION_SET_ETH_TETHER"));
        assert!(lines[1].contains("--ez enabled false"));
    }

    #[test]
    fn parses_ipv4_from_ip_addr_show() {
        let out = "12: wlan0    inet 198.51.100.24/24 brd 198.51.100.255 scope global wlan0\n";
        assert_eq!(
            parse_ipv4_from_ip_addr(out).as_deref(),
            Some("198.51.100.24")
        );
        assert_eq!(parse_ipv4_from_ip_addr(""), None);
    }

    #[test]
    fn validates_ethernet_ip_configs() {
        let dhcp_norm = validate_ethernet_ip_config(&EthernetIpConfig {
            mode: EthernetIpMode::Dhcp,
            ipv4_cidr: Some("192.0.2.2/24".into()),
            gateway: Some("192.0.2.1".into()),
            dns_servers: vec!["1.1.1.1".into()],
            domains: Some("lan".into()),
        })
        .unwrap();
        assert_eq!(dhcp_norm, EthernetIpConfig::default());

        let valid = validate_ethernet_ip_config(&EthernetIpConfig {
            mode: EthernetIpMode::Static,
            ipv4_cidr: Some(" 192.168.10.2/24 ".into()),
            gateway: Some(" 192.168.10.1 ".into()),
            dns_servers: vec![" 1.1.1.1 ".into(), "9.9.9.9".into()],
            domains: Some(" home.arpa ".into()),
        })
        .unwrap();
        assert_eq!(valid.ipv4_cidr.as_deref(), Some("192.168.10.2/24"));
        assert_eq!(valid.gateway.as_deref(), Some("192.168.10.1"));
        assert_eq!(valid.dns_servers, vec!["1.1.1.1", "9.9.9.9"]);
        assert_eq!(valid.domains.as_deref(), Some("home.arpa"));

        let static_cfg = |cidr: &str, gw: &str, dns: &[&str], dom: Option<&str>| EthernetIpConfig {
            mode: EthernetIpMode::Static,
            ipv4_cidr: Some(cidr.into()),
            gateway: Some(gw.into()),
            dns_servers: dns.iter().map(|s| (*s).into()).collect(),
            domains: dom.map(str::to_string),
        };
        for bad in [
            static_cfg("192.168.10.0/24", "192.168.10.1", &["1.1.1.1"], None),
            static_cfg("192.168.10.2/31", "192.168.10.1", &["1.1.1.1"], None),
            static_cfg("127.0.0.1/8", "192.168.10.1", &["1.1.1.1"], None),
            static_cfg("192.168.10.2/24", "224.0.0.1", &["1.1.1.1"], None),
            static_cfg("192.168.10.2/24", "192.168.10.1", &[], None),
            static_cfg("192.168.10.2/24", "192.168.10.1", &["127.0.0.1"], None),
            static_cfg(
                "192.168.10.2/24",
                "192.168.10.1",
                &["1.1.1.1"],
                Some("bad,domain"),
            ),
        ] {
            assert!(
                validate_ethernet_ip_config(&bad).is_err(),
                "expected err for {bad:?}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn apply_ethernet_ip_maps_v1_timeout_to_501() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        crate::test_support::write_sh_stubs(&bin, &[("am", "#!/bin/sh\nexit 0\n")]);
        let runner = BinRunner::new(&bin);
        let cfg = EthernetIpConfig {
            mode: EthernetIpMode::Static,
            ipv4_cidr: Some("192.168.10.2/24".into()),
            gateway: Some("192.168.10.1".into()),
            dns_servers: vec!["1.1.1.1".into()],
            domains: None,
        };
        let err = apply_ethernet_ip_config(&runner, dir.path(), &cfg)
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::NotImplemented(_)));
        assert!(err.to_string().contains("boot-stub v2 required"));
    }
}
