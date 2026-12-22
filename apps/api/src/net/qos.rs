use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};

use crate::config::AgentConfig;
use crate::error::{AppError, AppResult};
use crate::net::firewall::{ensure_chain_jump_for, ensure_rule, flush_chain_if_exists};
use crate::net::util::save_agent_config;
use crate::net_plane::{RoutingCoordinator, WAN_CANDIDATES};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{QosClientCap, QosConfig};

pub use super::qos_client::{
    apply_client_rate_limit, hashlimit_spec, normalize_rate_limit, MAX_RATE_LIMIT_MBPS, QOS_CHAIN,
    QOS_CHAIN as CHAIN_QOS,
};

const QOS_OFFLOAD_OWNER: &str = "qos";
const MIN_RATE_MBPS: u32 = 1;
const MAX_RATE_MBPS: u32 = 2_000;
const CLIENT_CLASS_BASE: u16 = 100;
const MAX_CLIENT_CAPS: usize = 32;
const AUTORATE_MODERATE_DELAY_MS: f64 = 20.0;
const AUTORATE_HIGH_DELAY_MS: f64 = 40.0;
const AUTORATE_BASELINE_ALPHA_DOWN: f64 = 0.25;
const AUTORATE_BASELINE_ALPHA_UP: f64 = 0.02;
const AUTORATE_ELCE_HEADROOM: f64 = 0.90;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellularAutorate {
    pub baseline_rtt_ms: Option<f64>,
    pub current_ul_mbps: Option<u32>,
    pub current_dl_mbps: Option<u32>,
    pub last_applied_ul_mbps: Option<u32>,
    pub last_applied_dl_mbps: Option<u32>,
}

impl CellularAutorate {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn seed(&mut self, upload_mbps: u32, download_mbps: u32) {
        self.baseline_rtt_ms = None;
        self.current_ul_mbps = Some(upload_mbps);
        self.current_dl_mbps = Some(download_mbps);
        self.last_applied_ul_mbps = Some(upload_mbps);
        self.last_applied_dl_mbps = Some(download_mbps);
    }

    pub fn step(
        &mut self,
        configured_ul_max: u32,
        configured_dl_max: u32,
        rtt_ms: Option<u32>,
        elce_dl_mbps: Option<f64>,
        elce_ul_mbps: Option<f64>,
    ) -> (u32, u32) {
        let valid_rtt = rtt_ms.filter(|&r| r > 0);
        let base_for_step = match (self.baseline_rtt_ms, valid_rtt) {
            (Some(base), _) => Some(base),
            (None, Some(obs)) => Some(f64::from(obs)),
            (None, None) => None,
        };
        let cur_ul = self.current_ul_mbps.unwrap_or(configured_ul_max);
        let cur_dl = self.current_dl_mbps.unwrap_or(configured_dl_max);
        let (next_ul, next_dl) = compute_adapted_rates(
            cur_ul,
            cur_dl,
            configured_ul_max,
            configured_dl_max,
            base_for_step,
            valid_rtt,
            elce_dl_mbps,
            elce_ul_mbps,
        );
        if let Some(obs) = valid_rtt {
            let obs_f = f64::from(obs);
            self.baseline_rtt_ms = Some(match self.baseline_rtt_ms {
                None => obs_f,
                Some(base) => {
                    let alpha = if obs_f < base {
                        AUTORATE_BASELINE_ALPHA_DOWN
                    } else {
                        AUTORATE_BASELINE_ALPHA_UP
                    };
                    base + alpha * (obs_f - base)
                }
            });
        }
        self.current_ul_mbps = Some(next_ul);
        self.current_dl_mbps = Some(next_dl);
        (next_ul, next_dl)
    }

    pub fn should_apply_update(&self, next_ul: u32, next_dl: u32) -> bool {
        let changed = |last: Option<u32>, next: u32| -> bool {
            let Some(prev) = last else {
                return true;
            };
            if prev == next {
                return false;
            }
            let min_delta = (prev / 20).max(1);
            prev.abs_diff(next) >= min_delta
        };
        changed(self.last_applied_ul_mbps, next_ul) || changed(self.last_applied_dl_mbps, next_dl)
    }
}

pub fn autorate_min_floor(configured_max: u32) -> u32 {
    let clamped_max = configured_max.clamp(MIN_RATE_MBPS, MAX_RATE_MBPS);
    (clamped_max / 5).max(MIN_RATE_MBPS).min(clamped_max)
}

fn adapt_direction_rate(
    current: u32,
    configured_max: u32,
    rtt_delta_ms: f64,
    elce_mbps: Option<f64>,
) -> u32 {
    let max_rate = configured_max.clamp(MIN_RATE_MBPS, MAX_RATE_MBPS);
    let floor = autorate_min_floor(max_rate);
    let cur = current.clamp(floor, max_rate);
    let target_ceil = match elce_mbps.filter(|v| v.is_finite() && *v > 0.0) {
        Some(elce) => {
            let est = (elce * AUTORATE_ELCE_HEADROOM)
                .round()
                .clamp(f64::from(MIN_RATE_MBPS), f64::from(MAX_RATE_MBPS))
                as u32;
            est.clamp(floor, max_rate)
        }
        None => max_rate,
    };

    let next = if rtt_delta_ms >= AUTORATE_HIGH_DELAY_MS {
        let dec = ((f64::from(cur) * 0.80).floor() as u32).min(cur.saturating_sub(1));
        dec.min(target_ceil)
    } else if rtt_delta_ms >= AUTORATE_MODERATE_DELAY_MS {
        let dec = ((f64::from(cur) * 0.90).floor() as u32).min(cur.saturating_sub(1));
        dec.min(target_ceil)
    } else if cur < target_ceil {
        let step = ((f64::from(max_rate) * 0.05).ceil() as u32).max(1);
        cur.saturating_add(step).min(target_ceil)
    } else if cur > target_ceil {
        let drop_step = ((f64::from(cur - target_ceil) * 0.50).ceil() as u32).max(1);
        cur.saturating_sub(drop_step).max(target_ceil)
    } else {
        cur
    };
    next.clamp(floor, max_rate)
}

#[allow(clippy::too_many_arguments)]
pub fn compute_adapted_rates(
    current_ul_mbps: u32,
    current_dl_mbps: u32,
    configured_ul_max: u32,
    configured_dl_max: u32,
    baseline_rtt_ms: Option<f64>,
    observed_rtt_ms: Option<u32>,
    elce_dl_mbps: Option<f64>,
    elce_ul_mbps: Option<f64>,
) -> (u32, u32) {
    let rtt_delta = match (baseline_rtt_ms, observed_rtt_ms.filter(|&r| r > 0)) {
        (Some(base), Some(obs)) if base.is_finite() => f64::from(obs) - base,
        _ => 0.0,
    };
    let next_ul = adapt_direction_rate(current_ul_mbps, configured_ul_max, rtt_delta, elce_ul_mbps);
    let next_dl = adapt_direction_rate(current_dl_mbps, configured_dl_max, rtt_delta, elce_dl_mbps);
    (next_ul, next_dl)
}

// Lane 1:10 (High): DNS, DoT, WireGuard, Tailscale, STUN, SIP; Lane 1:20 (Interactive): SSH/HTTP/HTTPS.
const PORT_CLASS_RULES: &[(&str, &str, &str)] = &[
    ("udp", "53", "1:10"),
    ("tcp", "853", "1:10"),
    ("udp", "51820", "1:10"),
    ("udp", "41641", "1:10"),
    ("udp", "3478", "1:10"),
    ("udp", "5060", "1:10"),
    ("tcp", "22", "1:20"),
    ("tcp", "80", "1:20"),
    ("tcp", "443", "1:20"),
];

#[derive(Clone)]
pub struct QosManager {
    runner: BinRunner,
    config: Arc<RwLock<AgentConfig>>,
    config_path: PathBuf,
    routing: RoutingCoordinator,
    logs: LogRing,
    apply_lock: Arc<Mutex<()>>,
    autorate: Arc<Mutex<CellularAutorate>>,
}

impl QosManager {
    pub fn new(
        runner: BinRunner,
        config: Arc<RwLock<AgentConfig>>,
        data_dir: PathBuf,
        routing: RoutingCoordinator,
        logs: LogRing,
    ) -> Self {
        Self {
            runner,
            config,
            config_path: data_dir.join("config.toml"),
            routing,
            logs,
            apply_lock: Arc::new(Mutex::new(())),
            autorate: Arc::new(Mutex::new(CellularAutorate::default())),
        }
    }

    pub async fn autorate_state(&self) -> CellularAutorate {
        self.autorate.lock().await.clone()
    }

    pub async fn get_config(&self) -> QosConfig {
        self.config.read().await.qos.clone()
    }

    pub async fn apply_if_enabled(&self) {
        let cfg = self.get_config().await;
        if cfg.enabled {
            if let Err(e) = self.apply_config_inner(&cfg).await {
                self.logs.push(
                    "WARN",
                    "net::qos",
                    &format!("qos startup apply failed: {e}"),
                );
            }
        }
    }

    pub async fn update(&self, req: QosConfig) -> AppResult<QosConfig> {
        validate_qos_config(&req)?;
        let _g = self.apply_lock.lock().await;
        if req.enabled {
            self.apply_config_inner(&req).await?;
        } else {
            self.teardown_inner().await;
        }
        let next_qos = req.clone();
        save_agent_config(&self.config, &self.config_path, move |c| c.qos = next_qos).await?;
        self.logs.push(
            "INFO",
            "net::qos",
            &format!(
                "qos updated enabled={} ul={}Mbps dl={}Mbps caps={}",
                req.enabled,
                req.upload_mbps,
                req.download_mbps,
                req.client_caps.len()
            ),
        );
        Ok(req)
    }

    /// Periodically adapts effective HTB upload/download rates based on observed RTT and optional
    /// `AT+ELCE` cellular capacity estimates without touching iptables/ip6tables mangle chains.
    pub async fn reconcile_autorate(
        &self,
        rtt_ms: Option<u32>,
        elce_dl_mbps: Option<f64>,
        elce_ul_mbps: Option<f64>,
    ) -> AppResult<Option<(u32, u32)>> {
        let _g = self.apply_lock.lock().await;
        let cfg = self.get_config().await;
        if !cfg.enabled {
            return Ok(None);
        }
        let (next_ul, next_dl, should_apply) = {
            let mut ar = self.autorate.lock().await;
            let (ul, dl) = ar.step(
                cfg.upload_mbps,
                cfg.download_mbps,
                rtt_ms,
                elce_dl_mbps,
                elce_ul_mbps,
            );
            (ul, dl, ar.should_apply_update(ul, dl))
        };
        if !should_apply {
            return Ok(None);
        }
        self.apply_htb_rates(&cfg, next_ul, next_dl, true).await?;
        {
            let mut ar = self.autorate.lock().await;
            ar.last_applied_ul_mbps = Some(next_ul);
            ar.last_applied_dl_mbps = Some(next_dl);
        }
        self.logs.push(
            "INFO",
            "net::qos",
            &format!("qos autorate adjusted ul={next_ul}Mbps dl={next_dl}Mbps rtt={rtt_ms:?}"),
        );
        Ok(Some((next_ul, next_dl)))
    }

    async fn resolve_wan_iface(&self, cfg: &QosConfig) -> String {
        match cfg
            .wan_iface
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(w) => w.to_string(),
            None => self
                .routing
                .active_wan_table()
                .await
                .unwrap_or_else(|| "ccmni0".to_string()),
        }
    }

    async fn apply_htb_rates(
        &self,
        cfg: &QosConfig,
        upload_mbps: u32,
        download_mbps: u32,
        in_place: bool,
    ) -> AppResult<()> {
        let lan_ifaces = self.routing.lan_interfaces().await;
        let wan_iface = self.resolve_wan_iface(cfg).await;
        // Upload shaping on WAN; download shaping on LAN egress (no ifb0/act_mirred required).
        setup_htb_tree(
            &self.runner,
            &wan_iface,
            upload_mbps,
            &cfg.client_caps,
            false,
            in_place,
        )
        .await?;
        for lan in lan_ifaces.iter().filter(|l| l.as_str() != wan_iface) {
            let _ = setup_htb_tree(
                &self.runner,
                lan,
                download_mbps,
                &cfg.client_caps,
                true,
                in_place,
            )
            .await;
        }
        Ok(())
    }

    async fn apply_config_inner(&self, cfg: &QosConfig) -> AppResult<()> {
        let _ = self.routing.acquire_offload_bypass(QOS_OFFLOAD_OWNER).await;
        self.apply_htb_rates(cfg, cfg.upload_mbps, cfg.download_mbps, false)
            .await?;

        // Mangle POSTROUTING classification via HTB CLASSIFY + CONNMARK (IPv4 + IPv6, no DSCP).
        for tool in ["iptables", "ip6tables"] {
            apply_mangle_rules(&self.runner, tool, cfg).await?;
        }
        self.autorate
            .lock()
            .await
            .seed(cfg.upload_mbps, cfg.download_mbps);
        Ok(())
    }

    async fn teardown_inner(&self) {
        for tool in ["iptables", "ip6tables"] {
            flush_chain_if_exists(&self.runner, tool, Some("mangle"), CHAIN_QOS).await;
        }
        for iface in WAN_CANDIDATES
            .iter()
            .copied()
            .chain(["ap0", "rndis0", "wg0"])
        {
            let _ = self
                .runner
                .run("tc", ["qdisc", "del", "dev", iface, "root"])
                .await;
        }
        self.autorate.lock().await.reset();
        let _ = self.routing.release_offload_bypass(QOS_OFFLOAD_OWNER).await;
    }
}

async fn apply_mangle_rules(runner: &BinRunner, tool: &str, cfg: &QosConfig) -> AppResult<()> {
    let is_v6 = tool == "ip6tables";
    let icmp_proto = if is_v6 { "icmpv6" } else { "icmp" };

    ensure_chain_jump_for(runner, tool, Some("mangle"), "POSTROUTING", CHAIN_QOS).await?;
    flush_chain_if_exists(runner, tool, Some("mangle"), CHAIN_QOS).await;

    ensure_mangle_for(
        runner,
        tool,
        &[CHAIN_QOS, "-j", "CONNMARK", "--restore-mark"],
    )
    .await?;
    for &(proto, port, class_id) in PORT_CLASS_RULES {
        ensure_mangle_for(
            runner,
            tool,
            &[
                CHAIN_QOS,
                "-p",
                proto,
                "--dport",
                port,
                "-j",
                "CLASSIFY",
                "--set-class",
                class_id,
            ],
        )
        .await?;
    }
    for rule in [
        &[
            CHAIN_QOS,
            "-p",
            icmp_proto,
            "-j",
            "CLASSIFY",
            "--set-class",
            "1:10",
        ][..],
        &[
            CHAIN_QOS,
            "-p",
            "tcp",
            "--tcp-flags",
            "SYN,RST,ACK",
            "ACK",
            "-m",
            "length",
            "--length",
            "0:64",
            "-j",
            "CLASSIFY",
            "--set-class",
            "1:10",
        ][..],
        &[
            CHAIN_QOS,
            "-m",
            "mark",
            "--mark",
            "0x30/0xff",
            "-j",
            "CLASSIFY",
            "--set-class",
            "1:30",
        ][..],
        &[CHAIN_QOS, "-j", "CONNMARK", "--save-mark"][..],
    ] {
        ensure_mangle_for(runner, tool, rule).await?;
    }

    // Per-client Mbps cap classification rules (override lane class when matched).
    for (idx, cap) in cfg.client_caps.iter().enumerate() {
        let Some(ip) = cap
            .ip
            .as_deref()
            .map(str::trim)
            .filter(|s| s.parse::<IpAddr>().is_ok_and(|a| a.is_ipv6() == is_v6))
        else {
            continue;
        };
        let class_id = format!("1:{}", CLIENT_CLASS_BASE + idx as u16);
        for (flag, enabled) in [
            ("-d", cap.download_mbps.is_some()),
            ("-s", cap.upload_mbps.is_some()),
        ] {
            if enabled {
                ensure_mangle_for(
                    runner,
                    tool,
                    &[
                        CHAIN_QOS,
                        flag,
                        ip,
                        "-j",
                        "CLASSIFY",
                        "--set-class",
                        &class_id,
                    ],
                )
                .await?;
            }
        }
    }
    Ok(())
}

async fn ensure_mangle_for(runner: &BinRunner, tool: &str, rule: &[&str]) -> AppResult<()> {
    ensure_rule(runner, tool, Some("mangle"), rule, false).await
}

async fn setup_htb_tree(
    runner: &BinRunner,
    iface: &str,
    total_mbps: u32,
    caps: &[QosClientCap],
    is_download: bool,
    in_place: bool,
) -> AppResult<()> {
    let total_kbit = u64::from(total_mbps) * 1000;
    let total_str = format!("{total_kbit}kbit");
    let high_str = format!("{}kbit", (total_kbit * 30 / 100).max(256));
    let inter_str = format!("{}kbit", (total_kbit * 50 / 100).max(256));
    let bulk_str = format!("{}kbit", (total_kbit * 20 / 100).max(128));
    let qdisc_args = [
        "qdisc", "replace", "dev", iface, "root", "handle", "1:", "htb", "default", "20",
    ];
    let root_class_args = [
        "class", "replace", "dev", iface, "parent", "1:", "classid", "1:1", "htb", "rate",
        &total_str, "ceil", &total_str,
    ];

    if in_place {
        // Update HTB classes in-place to avoid dropping queued packets on Linux 4.14 sch_htb;
        // recreate the root qdisc only if the 1:1 class is missing (e.g. iface recreated).
        if runner.run_ok("tc", root_class_args).await.is_err() {
            runner.run_ok("tc", qdisc_args).await?;
            runner.run_ok("tc", root_class_args).await?;
        }
    } else {
        runner.run_ok("tc", qdisc_args).await?;
        runner.run_ok("tc", root_class_args).await?;
    }
    for (cid, rate, prio) in [
        ("1:10", high_str.as_str(), "1"),
        ("1:20", inter_str.as_str(), "2"),
        ("1:30", bulk_str.as_str(), "3"),
    ] {
        runner
            .run_ok(
                "tc",
                [
                    "class", "replace", "dev", iface, "parent", "1:1", "classid", cid, "htb",
                    "rate", rate, "ceil", &total_str, "prio", prio,
                ],
            )
            .await?;
    }
    for (idx, cap) in caps.iter().enumerate() {
        let Some(mbps) = (if is_download {
            cap.download_mbps
        } else {
            cap.upload_mbps
        }) else {
            continue;
        };
        let cid = format!("1:{}", CLIENT_CLASS_BASE + idx as u16);
        let cap_kbit = format!("{}kbit", u64::from(mbps.min(total_mbps)) * 1000);
        runner
            .run_ok(
                "tc",
                [
                    "class", "replace", "dev", iface, "parent", "1:1", "classid", &cid, "htb",
                    "rate", &cap_kbit, "ceil", &cap_kbit, "prio", "2",
                ],
            )
            .await?;
    }
    Ok(())
}

pub fn validate_qos_config(cfg: &QosConfig) -> AppResult<()> {
    for (val, msg) in [
        (cfg.upload_mbps, "upload_mbps must be in 1..=2000"),
        (cfg.download_mbps, "download_mbps must be in 1..=2000"),
    ] {
        if !(MIN_RATE_MBPS..=MAX_RATE_MBPS).contains(&val) {
            return Err(AppError::bad_request(msg));
        }
    }
    if let Some(wan) = cfg
        .wan_iface
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        crate::net_plane::validate_iface_name(wan)?;
    }
    if cfg.client_caps.len() > MAX_CLIENT_CAPS {
        return Err(AppError::bad_request(
            "at most 32 per-client QoS caps allowed",
        ));
    }
    for cap in &cfg.client_caps {
        if cap.client_id.trim().is_empty() {
            return Err(AppError::bad_request("qos client_cap client_id required"));
        }
        if let Some(ref ip) = cap.ip {
            ip.trim()
                .parse::<IpAddr>()
                .map_err(|_| AppError::bad_request("invalid qos client_cap ip"))?;
        }
        for (opt, msg) in [
            (cap.download_mbps, "client download_mbps must be 1..=2000"),
            (cap.upload_mbps, "client upload_mbps must be 1..=2000"),
        ] {
            if opt.is_some_and(|v| !(MIN_RATE_MBPS..=MAX_RATE_MBPS).contains(&v)) {
                return Err(AppError::bad_request(msg));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn bidirectional_htb_qos_uses_htb_classify_connmark_only_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let calls_log = dir.path().join("calls.log");
        let log_p = calls_log.display().to_string();
        let tc_fail_once = dir.path().join("tc_fail_class_once");
        let tc = format!(
            "#!/bin/sh\necho \"tc $*\" >> \"{log_p}\"\nif [ \"$1\" = \"class\" ] && [ \"$8\" = \"1:1\" ] && [ -f \"{fail}\" ]; then rm -f \"{fail}\"; exit 2; fi\nexit 0\n",
            fail = tc_fail_once.display()
        );
        let ipt = format!(
            "#!/bin/sh\necho \"iptables $*\" >> \"{log_p}\"\nfor a in \"$@\"; do [ \"$a\" = \"-C\" ] && exit 1; done\nexit 0\n"
        );
        let ip6t = format!(
            "#!/bin/sh\necho \"ip6tables $*\" >> \"{log_p}\"\nfor a in \"$@\"; do [ \"$a\" = \"-C\" ] && exit 1; done\nexit 0\n"
        );
        let stub = format!("#!/bin/sh\necho \"$0 $*\" >> \"{log_p}\"\nexit 0\n");
        crate::test_support::write_sh_stubs(
            &bin,
            &[
                ("tc", &tc),
                ("iptables", &ipt),
                ("ip6tables", &ip6t),
                ("ip", &stub),
                ("settings", &stub),
                ("dumpsys", &stub),
            ],
        );

        let runner = BinRunner::new(&bin);
        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        let routing = RoutingCoordinator::new(runner.clone(), dir.path().to_path_buf());
        let qos = QosManager::new(
            runner,
            cfg,
            dir.path().to_path_buf(),
            routing,
            LogRing::new(),
        );

        assert!(qos
            .update(QosConfig {
                enabled: true,
                upload_mbps: 0,
                download_mbps: 100,
                wan_iface: None,
                client_caps: vec![],
            })
            .await
            .is_err());

        qos.update(QosConfig {
            enabled: true,
            upload_mbps: 50,
            download_mbps: 200,
            wan_iface: Some("ccmni0".into()),
            client_caps: vec![
                QosClientCap {
                    client_id: "cli_1".into(),
                    mac: None,
                    ip: Some("192.168.43.10".into()),
                    download_mbps: Some(25),
                    upload_mbps: Some(10),
                },
                QosClientCap {
                    client_id: "cli_v6".into(),
                    mac: None,
                    ip: Some("2001:db8::10".into()),
                    download_mbps: Some(40),
                    upload_mbps: Some(15),
                },
            ],
        })
        .await
        .unwrap();

        let calls = std::fs::read_to_string(&calls_log).unwrap();
        assert!(calls.contains("tc qdisc replace dev ccmni0 root handle 1: htb default 20"));
        assert!(calls.contains("tc qdisc replace dev ap0 root handle 1: htb default 20"));
        assert!(calls.contains(
            "iptables -w 5 -t mangle -A LINKLAN_QOS -p icmp -j CLASSIFY --set-class 1:10"
        ));
        assert!(calls.contains(
            "ip6tables -w 5 -t mangle -A LINKLAN_QOS -p icmpv6 -j CLASSIFY --set-class 1:10"
        ));
        assert!(calls.contains("ip6tables -w 5 -t mangle -A LINKLAN_QOS -p udp --dport 41641 -j CLASSIFY --set-class 1:10"));
        assert!(
            calls.contains("ip6tables -w 5 -t mangle -A LINKLAN_QOS -j CONNMARK --restore-mark")
        );
        assert!(calls.contains(
            "iptables -w 5 -t mangle -A LINKLAN_QOS -d 192.168.43.10 -j CLASSIFY --set-class 1:100"
        ));
        assert!(calls.contains(
            "ip6tables -w 5 -t mangle -A LINKLAN_QOS -d 2001:db8::10 -j CLASSIFY --set-class 1:101"
        ));
        assert!(calls.contains(
            "ip6tables -w 5 -t mangle -A LINKLAN_QOS -s 2001:db8::10 -j CLASSIFY --set-class 1:101"
        ));
        assert!(!calls.contains("iptables -w 5 -t mangle -A LINKLAN_QOS -d 2001:db8::10"));
        assert!(!calls.contains("ip6tables -w 5 -t mangle -A LINKLAN_QOS -d 192.168.43.10"));
        assert!(!calls.contains("DSCP") && !calls.contains("ifb0"));

        // Reconcile autorate on RTT bloat adapts HTB classes in-place (no qdisc replace or xtables).
        std::fs::write(&calls_log, "").unwrap();
        assert_eq!(
            qos.reconcile_autorate(Some(25), None, None).await.unwrap(),
            None
        );
        let adapted = qos
            .reconcile_autorate(Some(85), Some(100.0), Some(30.0))
            .await
            .unwrap();
        assert_eq!(adapted, Some((27, 90)));
        let ar_calls = std::fs::read_to_string(&calls_log).unwrap();
        assert!(ar_calls.contains(
            "tc class replace dev ccmni0 parent 1: classid 1:1 htb rate 27000kbit ceil 27000kbit"
        ));
        assert!(ar_calls.contains(
            "tc class replace dev ap0 parent 1: classid 1:1 htb rate 90000kbit ceil 90000kbit"
        ));
        assert!(!ar_calls.contains("tc qdisc replace"));
        assert!(!ar_calls.contains("iptables") && !ar_calls.contains("ip6tables"));

        // If 1:1 class replace fails (e.g. iface recreated), fall back to recreating root qdisc.
        std::fs::write(&calls_log, "").unwrap();
        std::fs::write(&tc_fail_once, "1").unwrap();
        let recovered = qos
            .reconcile_autorate(Some(120), Some(80.0), Some(20.0))
            .await
            .unwrap();
        assert!(recovered.is_some());
        let fb_calls = std::fs::read_to_string(&calls_log).unwrap();
        assert!(fb_calls.contains("tc qdisc replace dev ccmni0 root handle 1: htb default 20"));

        std::fs::write(&calls_log, "").unwrap();
        qos.update(QosConfig {
            enabled: false,
            upload_mbps: 50,
            download_mbps: 200,
            wan_iface: None,
            client_caps: vec![],
        })
        .await
        .unwrap();
        let td = std::fs::read_to_string(&calls_log).unwrap();
        assert!(td.contains("iptables -w 5 -t mangle -F LINKLAN_QOS"));
        assert!(td.contains("ip6tables -w 5 -t mangle -F LINKLAN_QOS"));
        assert!(td.contains("tc qdisc del dev ccmni0 root"));
        assert!(td.contains("tc qdisc del dev ap0 root"));
    }

    #[test]
    fn cellular_autorate_adapts_smoothly_with_rtt_elce_and_safe_clamps() {
        assert_eq!(autorate_min_floor(200), 40);
        assert_eq!(autorate_min_floor(50), 10);
        assert_eq!(autorate_min_floor(3), 1);

        // Severe RTT bloat backs off by 20% and never drops below floor.
        let (ul, dl) = compute_adapted_rates(50, 200, 50, 200, Some(30.0), Some(90), None, None);
        assert_eq!((ul, dl), (40, 160));

        // Moderate RTT bloat backs off by 10%.
        let (ul_mod, dl_mod) =
            compute_adapted_rates(50, 200, 50, 200, Some(30.0), Some(55), None, None);
        assert_eq!((ul_mod, dl_mod), (45, 180));

        // Low RTT recovers smoothly (+5% of max) up to configured_max or ELCE*0.90 cap.
        let (ul_rec, dl_rec) = compute_adapted_rates(
            20,
            80,
            50,
            200,
            Some(30.0),
            Some(34),
            Some(100.0),
            Some(40.0),
        );
        assert_eq!((ul_rec, dl_rec), (23, 90));

        // Invalid/extreme ELCE estimates clamp safely into [floor, configured_max].
        let (ul_nan, dl_nan) = compute_adapted_rates(
            40,
            160,
            50,
            200,
            Some(30.0),
            Some(30),
            Some(f64::NAN),
            Some(-5.0),
        );
        assert_eq!((ul_nan, dl_nan), (43, 170));
        let (ul_low, dl_low) =
            compute_adapted_rates(10, 40, 50, 200, Some(30.0), Some(150), Some(1.0), Some(1.0));
        assert_eq!((ul_low, dl_low), (10, 40));

        // Stateful controller tracks baseline EWMA and recovers once latency clears.
        let mut ar = CellularAutorate::default();
        ar.seed(50, 200);
        assert_eq!(ar.step(50, 200, Some(30), None, None), (50, 200));
        let (ul1, dl1) = ar.step(50, 200, Some(85), None, None);
        assert!(ul1 < 50 && dl1 < 200);
        let (ul2, dl2) = ar.step(50, 200, Some(31), None, None);
        assert!(ul2 > ul1 && dl2 > dl1);
    }
}
