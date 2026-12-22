use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::clock::now_rfc3339;
use crate::config::DEFAULT_STATE_DIR;
use crate::error::{AppError, AppResult};
use crate::net::firewall::{ensure_chain_jump_for, ensure_rule};
use crate::net::util::{block_io, write_atomic_async};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{BpfOffloadStatus, TunerStatus};

pub const CHAIN_TCPMSS: &str = "LINKLAN_TCPMSS";
pub const BPF_OFFLOAD_PROG_MARKER: &str = "prog_offload_schedcls_ingress_tether";
pub const BPF_CANDIDATE_IFACES: &[&str] = &["ap0", "rndis0", "eth0", "ccmni0", "ccmni1", "wlan0"];
pub const TAILSCALE_GOMEMLIMIT: &str = "20MiB";
pub const TAILSCALE_GOGC: u32 = 35;
pub const CELLULAR_TX_QUEUE_LEN: &str = "200";
pub const MTK_FD_SUPPORT_PROP: &str = "ro.vendor.mtk_fd_support";
pub const MTK_FD_OFF_COUNTER_PROP: &str = "persist.vendor.radio.fd.off.counter";
pub const MTK_FD_OFF_R8_COUNTER_PROP: &str = "persist.vendor.radio.fd.off.r8.counter";
pub const MTK_FD_OFF_COUNTER_AC: &str = "600";
pub const MTK_FD_OFF_COUNTER_BATTERY: &str = "300";
pub const FD_BASE_REL_PATH: &str = "state/fd_base.json";

const SYSCTL_TUNABLES: &[(&str, &str)] = &[
    ("net/ipv4/tcp_slow_start_after_idle", "0"),
    ("net/ipv4/tcp_mtu_probing", "1"),
    ("net/ipv4/tcp_fastopen", "3"),
    ("net/ipv4/tcp_tw_reuse", "1"),
    ("net/ipv4/tcp_notsent_lowat", "131072"),
    ("net/ipv4/tcp_rmem", "4096 131072 12582912"),
    ("net/ipv4/tcp_wmem", "4096 65536 12582912"),
    ("net/core/rmem_max", "12582912"),
    ("net/core/wmem_max", "12582912"),
    ("net/netfilter/nf_conntrack_tcp_timeout_established", "3600"),
    ("net/core/rps_sock_flow_entries", "4096"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastDormancyBase {
    pub fd_off_counter: String,
    pub fd_off_r8_counter: String,
}

pub const RPS_CPU_MASK_AC: &str = "fc";
pub const RPS_CPU_MASK_BATTERY: &str = "3c";
pub const TAILSCALE_CPU_MASK_AC: &str = "c0";
pub const TAILSCALE_CPU_MASK_BATTERY: &str = "3c";
const RPS_FLOW_CNT: &str = "1024";
const IRQ_AFFINITY_MASKS: &[&str] = &["04", "08", "10", "20"];
const EXTERNAL_POWER_SUPPLIES: &[&str] = &["ac", "usb", "charger"];

#[derive(Clone)]
pub struct DataPlaneTuner {
    runner: BinRunner,
    sysfs_root: PathBuf,
    proc_root: PathBuf,
    data_dir: PathBuf,
    logs: LogRing,
    status: Arc<Mutex<TunerStatus>>,
}

impl DataPlaneTuner {
    pub fn new(runner: BinRunner, sysfs_root: PathBuf, logs: LogRing) -> Self {
        Self {
            runner,
            sysfs_root,
            proc_root: PathBuf::from("/proc"),
            data_dir: PathBuf::from(DEFAULT_STATE_DIR),
            logs,
            status: Arc::new(Mutex::new(TunerStatus::default())),
        }
    }

    pub fn with_data_dir(mut self, data_dir: PathBuf) -> Self {
        self.data_dir = data_dir;
        self
    }

    #[cfg(test)]
    pub fn with_proc_root(mut self, proc_root: PathBuf) -> Self {
        self.proc_root = proc_root;
        self
    }

    pub async fn status(&self) -> TunerStatus {
        self.status.lock().await.clone()
    }

    pub async fn apply_boot_tuning(&self) -> TunerStatus {
        let proc_root = self.proc_root.clone();
        let sysfs_root = self.sysfs_root.clone();

        let (tcp_congestion, rps_ifaces, irq_distributed, on_external_power, mut warnings) =
            tokio::task::spawn_blocking(move || {
                let mut warns = Vec::new();
                let desired_cc = select_tcp_congestion_control(&proc_root);
                let cc_path = proc_root.join("sys/net/ipv4/tcp_congestion_control");
                write_if_exists(
                    &cc_path,
                    desired_cc,
                    "sysctl net/ipv4/tcp_congestion_control".to_string(),
                    &mut warns,
                );
                for (rel, val) in SYSCTL_TUNABLES {
                    write_if_exists(
                        &proc_root.join("sys").join(rel),
                        val,
                        format!("sysctl {rel}"),
                        &mut warns,
                    );
                }
                let cong = fs::read_to_string(&cc_path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| desired_cc.to_string());
                let on_external_power = is_external_power_online(&sysfs_root);
                let rps_mask = rps_cpu_mask_for_power(on_external_power);
                let rps = apply_rps_rfs_xps(&sysfs_root, rps_mask, &mut warns);
                let _ = apply_cellular_tx_queue_len(&sysfs_root, &mut warns);
                let irq = apply_gicv3_irq_affinity(&proc_root, &mut warns);
                (cong, rps, irq, on_external_power, warns)
            })
            .await
            .unwrap_or_else(|e| {
                (
                    "cubic".to_string(),
                    Vec::new(),
                    false,
                    true,
                    vec![format!("tuner blocking task failed: {e}")],
                )
            });

        if let Err(e) = self.apply_fast_dormancy(on_external_power).await {
            warnings.push(format!("mtk fast dormancy: {e}"));
        }

        let ipv6_tcpmss_clamped = match ensure_tcpmss_clamping(&self.runner).await {
            Ok(()) => true,
            Err(e) => {
                warnings.push(format!("tcpmss clamp: {e}"));
                false
            }
        };

        let next = TunerStatus {
            applied: true,
            tcp_congestion,
            ipv6_tcpmss_clamped,
            rps_ifaces,
            irq_distributed,
            tailscale_gomemlimit: TAILSCALE_GOMEMLIMIT.to_string(),
            tailscale_gogc: TAILSCALE_GOGC,
            last_applied_at: Some(now_rfc3339()),
            warnings,
        };
        let (lvl, msg) = if !next.warnings.is_empty() {
            (
                "WARN",
                format!(
                    "boot data-plane tuner applied with {} warnings",
                    next.warnings.len()
                ),
            )
        } else {
            (
                "INFO",
                format!(
                    "boot data-plane tuner applied (cc={}, ipv6_tcpmss={}, rps={})",
                    next.tcp_congestion,
                    next.ipv6_tcpmss_clamped,
                    next.rps_ifaces.len()
                ),
            )
        };
        self.logs.push(lvl, "net::tuner", &msg);
        *self.status.lock().await = next.clone();
        next
    }

    /// Reapplies power-aware RPS/XPS queue affinity (`3c` LITTLE cores on battery vs `fc` on AC)
    /// and optionally repins a running `tailscaled` PID (`3c` on battery vs `c0` on AC).
    pub async fn apply_power_aware_affinity(
        &self,
        on_external_power: bool,
        tailscaled_pid_path: Option<&Path>,
    ) -> (Vec<String>, Option<&'static str>) {
        let sysfs_root = self.sysfs_root.clone();
        let rps_mask = rps_cpu_mask_for_power(on_external_power);
        let (rps_ifaces, warnings) = tokio::task::spawn_blocking(move || {
            let mut warns = Vec::new();
            let tuned = apply_rps_rfs_xps(&sysfs_root, rps_mask, &mut warns);
            (tuned, warns)
        })
        .await
        .unwrap_or_else(|e| (Vec::new(), vec![format!("power affinity join: {e}")]));

        for w in &warnings {
            self.logs
                .push("WARN", "net::tuner", &format!("power affinity: {w}"));
        }

        let ts_mask = if let Some(pid_path) = tailscaled_pid_path {
            match repin_tailscaled_from_pidfile(&self.runner, pid_path, on_external_power).await {
                Ok(mask) => mask,
                Err(e) => {
                    self.logs.push(
                        "WARN",
                        "net::tuner",
                        &format!("tailscaled repin failed: {e}"),
                    );
                    None
                }
            }
        } else {
            None
        };
        if let Err(e) = self.apply_fast_dormancy(on_external_power).await {
            self.logs.push(
                "WARN",
                "net::tuner",
                &format!("mtk fast dormancy power update failed: {e}"),
            );
        }
        (rps_ifaces, ts_mask)
    }

    /// Applies power-aware RPS/RFS/XPS queue affinity to a single network interface
    /// (e.g. `tailscale0` once the tun device appears after boot tuning).
    pub async fn apply_iface_rps_xps(&self, iface: &str) -> bool {
        let sysfs_root = self.sysfs_root.clone();
        let iface_name = iface.to_string();
        let (tuned, warnings) = tokio::task::spawn_blocking(move || {
            let mut warns = Vec::new();
            let mask = rps_cpu_mask_for_power(is_external_power_online(&sysfs_root));
            let ok = apply_iface_rps_xps_at(&sysfs_root, &iface_name, mask, &mut warns);
            (ok, warns)
        })
        .await
        .unwrap_or_else(|e| (false, vec![format!("iface rps/xps join: {e}")]));

        for w in &warnings {
            self.logs
                .push("WARN", "net::tuner", &format!("iface rps/xps: {w}"));
        }
        if tuned {
            let mut status = self.status.lock().await;
            if !status.rps_ifaces.iter().any(|existing| existing == iface) {
                status.rps_ifaces.push(iface.to_string());
                status.rps_ifaces.sort();
            }
        }
        tuned
    }

    pub async fn apply_fast_dormancy(&self, on_external_power: bool) -> AppResult<bool> {
        apply_mtk_fast_dormancy(&self.runner, &self.data_dir, on_external_power).await
    }

    pub async fn restore_fast_dormancy(&self) -> AppResult<bool> {
        restore_mtk_fast_dormancy(&self.runner, &self.data_dir).await
    }
}

pub fn select_tcp_congestion_control(proc_root: &Path) -> &'static str {
    let avail = proc_root.join("sys/net/ipv4/tcp_available_congestion_control");
    if fs::read_to_string(avail).is_ok_and(|s| s.split_whitespace().any(|cc| cc == "bbr")) {
        "bbr"
    } else {
        "cubic"
    }
}

pub fn mtk_fd_counter_for_power(on_external_power: bool) -> &'static str {
    if on_external_power {
        MTK_FD_OFF_COUNTER_AC
    } else {
        MTK_FD_OFF_COUNTER_BATTERY
    }
}

async fn getprop_trimmed(runner: &BinRunner, prop: &str) -> String {
    runner
        .run_ok("getprop", [prop])
        .await
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Snapshots initial MTK screen-off Fast Dormancy counters once to `<data_dir>/state/fd_base.json`
/// and applies power-aware timers (`600` = 60s on AC, `300` = 30s on battery) when
/// `ro.vendor.mtk_fd_support == 1`.
pub async fn apply_mtk_fast_dormancy(
    runner: &BinRunner,
    data_dir: &Path,
    on_external_power: bool,
) -> AppResult<bool> {
    if getprop_trimmed(runner, MTK_FD_SUPPORT_PROP).await != "1" {
        return Ok(false);
    }

    let base_path = data_dir.join(FD_BASE_REL_PATH);
    let check_path = base_path.clone();
    let mut created = false;
    if !block_io(move || check_path.exists()).await? {
        let base = FastDormancyBase {
            fd_off_counter: getprop_trimmed(runner, MTK_FD_OFF_COUNTER_PROP).await,
            fd_off_r8_counter: getprop_trimmed(runner, MTK_FD_OFF_R8_COUNTER_PROP).await,
        };
        let mut payload = serde_json::to_vec_pretty(&base)
            .map_err(|e| AppError::internal(format!("serialize fd_base.json: {e}")))?;
        payload.push(b'\n');
        write_atomic_async(base_path.clone(), payload, 0o600).await?;
        created = true;
    }

    let target = mtk_fd_counter_for_power(on_external_power);
    if let Err(e) = runner
        .run_ok("setprop", [MTK_FD_OFF_COUNTER_PROP, target])
        .await
    {
        if created {
            let _ = block_io(move || fs::remove_file(base_path)).await;
        }
        return Err(e);
    }
    runner
        .run_ok("setprop", [MTK_FD_OFF_R8_COUNTER_PROP, target])
        .await?;
    Ok(true)
}

/// Restores MTK Fast Dormancy counters from `<data_dir>/state/fd_base.json` and removes the snapshot.
pub async fn restore_mtk_fast_dormancy(runner: &BinRunner, data_dir: &Path) -> AppResult<bool> {
    let base_path = data_dir.join(FD_BASE_REL_PATH);
    let read_path = base_path.clone();
    let raw = match block_io(move || fs::read_to_string(read_path)).await? {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let base: FastDormancyBase = serde_json::from_str(&raw)
        .map_err(|e| AppError::internal(format!("parse fd_base.json: {e}")))?;
    for (prop, val) in [
        (MTK_FD_OFF_COUNTER_PROP, base.fd_off_counter.as_str()),
        (MTK_FD_OFF_R8_COUNTER_PROP, base.fd_off_r8_counter.as_str()),
    ] {
        runner.run_ok("setprop", [prop, val]).await?;
    }
    let _ = block_io(move || fs::remove_file(base_path)).await;
    Ok(true)
}

/// Returns `true` when external AC/USB/charger power is online under
/// `<sysfs_root>/class/power_supply/{ac,usb,charger}/online`.
/// Falls back to `battery/status` if those nodes are absent, and defaults to `true`
/// when no battery/power-supply nodes exist (e.g. non-battery hosts or minimal test roots).
pub fn is_external_power_online(sysfs_root: &Path) -> bool {
    let ps_dir = sysfs_root.join("class/power_supply");
    let mut saw_supply = false;
    for supply in EXTERNAL_POWER_SUPPLIES {
        let online_path = ps_dir.join(supply).join("online");
        if let Ok(raw) = fs::read_to_string(&online_path) {
            saw_supply = true;
            if raw.trim() == "1" {
                return true;
            }
        }
    }
    if saw_supply {
        return false;
    }
    if let Ok(status) = fs::read_to_string(ps_dir.join("battery/status")) {
        if status.trim().eq_ignore_ascii_case("discharging") {
            return false;
        }
    }
    true
}

pub fn rps_cpu_mask_for_power(on_external_power: bool) -> &'static str {
    if on_external_power {
        RPS_CPU_MASK_AC
    } else {
        RPS_CPU_MASK_BATTERY
    }
}

pub fn tailscale_cpu_mask_for_power(on_external_power: bool) -> &'static str {
    if on_external_power {
        TAILSCALE_CPU_MASK_AC
    } else {
        TAILSCALE_CPU_MASK_BATTERY
    }
}

pub fn tailscale_cpu_mask(sysfs_root: &Path) -> &'static str {
    tailscale_cpu_mask_for_power(is_external_power_online(sysfs_root))
}

/// Repins a running `tailscaled` process to Cortex-A55 LITTLE cores (`3c`, cpu2-5) on battery
/// or Cortex-A78 big cores (`c0`, cpu6-7) on external power.
pub async fn repin_tailscaled_pid(
    runner: &BinRunner,
    pid: u32,
    on_external_power: bool,
) -> AppResult<&'static str> {
    let mask = tailscale_cpu_mask_for_power(on_external_power);
    let pid_str = pid.to_string();
    runner.run_ok("taskset", ["-p", mask, &pid_str]).await?;
    Ok(mask)
}

pub async fn repin_tailscaled_from_pidfile(
    runner: &BinRunner,
    pid_path: &Path,
    on_external_power: bool,
) -> AppResult<Option<&'static str>> {
    let Ok(raw) = fs::read_to_string(pid_path) else {
        return Ok(None);
    };
    let Ok(pid) = raw.trim().parse::<u32>() else {
        return Ok(None);
    };
    if pid <= 1 {
        return Ok(None);
    }
    repin_tailscaled_pid(runner, pid, on_external_power)
        .await
        .map(Some)
}

pub async fn ensure_tcpmss_clamping(runner: &BinRunner) -> AppResult<()> {
    for tool in ["ip6tables", "iptables"] {
        ensure_chain_jump_for(runner, tool, Some("mangle"), "FORWARD", CHAIN_TCPMSS).await?;
        ensure_rule(
            runner,
            tool,
            Some("mangle"),
            &[
                CHAIN_TCPMSS,
                "-p",
                "tcp",
                "--tcp-flags",
                "SYN,RST",
                "SYN",
                "-j",
                "TCPMSS",
                "--clamp-mss-to-pmtu",
            ],
            false,
        )
        .await?;
    }
    Ok(())
}

pub fn bpf_filter_output_has_tether_offload(stdout: &str) -> bool {
    stdout.contains(BPF_OFFLOAD_PROG_MARKER)
}

pub async fn active_bpf_offload_ifaces(runner: &BinRunner) -> Vec<String> {
    let mut active = Vec::new();
    for iface in BPF_CANDIDATE_IFACES {
        if let Ok(out) = runner
            .run_ok("tc", ["filter", "show", "dev", iface, "ingress"])
            .await
        {
            if bpf_filter_output_has_tether_offload(&out) {
                active.push((*iface).to_string());
            }
        }
    }
    active
}

pub async fn teardown_bpf_offload_filters(runner: &BinRunner) -> Vec<String> {
    let active = active_bpf_offload_ifaces(runner).await;
    let mut cleared = Vec::new();
    for iface in active {
        if runner
            .run("tc", ["filter", "del", "dev", &iface, "ingress"])
            .await
            .is_ok_and(|o| o.status.success())
        {
            cleared.push(iface);
        }
    }
    cleared
}

pub async fn inspect_bpf_offload(
    runner: &BinRunner,
    bypass_owners: Vec<String>,
) -> BpfOffloadStatus {
    let (active_filters, setting_raw, dumpsys_raw) = tokio::join!(
        active_bpf_offload_ifaces(runner),
        runner.run_ok("settings", ["get", "global", "tether_offload_disabled"]),
        runner.run_ok("dumpsys", ["tethering"]),
    );
    let setting_disabled = setting_raw.is_ok_and(|s| s.trim() == "1");
    let dumpsys_disabled = dumpsys_raw.is_ok_and(|d| d.contains("enableBpfOffload: false"));
    // Android 11 bug: tether_offload_disabled=1 does NOT detach ingress BPF filters.
    // Offload is only effectively bypassed when zero tether BPF filters remain attached.
    let effectively_bypassed = active_filters.is_empty()
        && (setting_disabled || dumpsys_disabled || !bypass_owners.is_empty());
    BpfOffloadStatus {
        active_filters,
        setting_disabled,
        effectively_bypassed,
        bypass_owners,
    }
}

fn is_rps_target_iface(name: &str) -> bool {
    matches!(name, "ap0" | "eth0" | "tailscale0") || name.starts_with("ccmni")
}

fn write_if_exists(path: &Path, val: &str, label: String, warnings: &mut Vec<String>) -> bool {
    if !path.exists() {
        return false;
    }
    match fs::write(path, format!("{val}\n")) {
        Ok(()) => true,
        Err(e) => {
            warnings.push(format!("{label}: {e}"));
            false
        }
    }
}

pub fn apply_iface_rps_xps_at(
    sysfs_root: &Path,
    iface: &str,
    rps_mask: &str,
    warnings: &mut Vec<String>,
) -> bool {
    let Ok(qrd) = fs::read_dir(sysfs_root.join("class/net").join(iface).join("queues")) else {
        return false;
    };
    let mut any_ok = false;
    for entry in qrd.filter_map(Result::ok) {
        let qname = entry.file_name().to_string_lossy().into_owned();
        let qpath = entry.path();
        let nodes: &[(&str, &str)] = if qname.starts_with("rx-") {
            &[("rps_cpus", rps_mask), ("rps_flow_cnt", RPS_FLOW_CNT)]
        } else if qname.starts_with("tx-") {
            &[("xps_cpus", rps_mask)]
        } else {
            &[]
        };
        for &(file, val) in nodes {
            any_ok |= write_if_exists(
                &qpath.join(file),
                val,
                format!("{iface}/{qname}/{file}"),
                warnings,
            );
        }
    }
    any_ok
}

pub fn apply_iface_rps_xps_for_sysfs(
    sysfs_root: &Path,
    iface: &str,
    warnings: &mut Vec<String>,
) -> bool {
    let mask = rps_cpu_mask_for_power(is_external_power_online(sysfs_root));
    apply_iface_rps_xps_at(sysfs_root, iface, mask, warnings)
}

fn list_net_ifaces(sysfs_root: &Path, pred: impl Fn(&str) -> bool) -> Vec<String> {
    let Ok(rd) = fs::read_dir(sysfs_root.join("class/net")) else {
        return Vec::new();
    };
    let mut ifaces: Vec<String> = rd
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| pred(name))
        .collect();
    ifaces.sort();
    ifaces
}

fn apply_cellular_tx_queue_len(sysfs_root: &Path, warnings: &mut Vec<String>) -> Vec<String> {
    let net_dir = sysfs_root.join("class/net");
    list_net_ifaces(sysfs_root, |n| n.starts_with("ccmni"))
        .into_iter()
        .filter(|iface| {
            write_if_exists(
                &net_dir.join(iface).join("tx_queue_len"),
                CELLULAR_TX_QUEUE_LEN,
                format!("{iface}/tx_queue_len"),
                warnings,
            )
        })
        .collect()
}

fn apply_rps_rfs_xps(sysfs_root: &Path, rps_mask: &str, warnings: &mut Vec<String>) -> Vec<String> {
    list_net_ifaces(sysfs_root, is_rps_target_iface)
        .into_iter()
        .filter(|iface| apply_iface_rps_xps_at(sysfs_root, iface, rps_mask, warnings))
        .collect()
}

pub fn parse_target_irqs(interrupts: &str) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    for line in interrupts.lines() {
        let trimmed = line.trim();
        let Some((num_part, rest)) = trimmed.split_once(':') else {
            continue;
        };
        let Ok(irq_num) = num_part.trim().parse::<u32>() else {
            continue;
        };
        let lower = rest.to_ascii_lowercase();
        let matched =
            if lower.contains("wlan") || lower.contains("mt_wifi") || lower.contains("wmt") {
                Some("wlan0")
            } else if lower.contains("xhci") {
                Some("xhci")
            } else if lower.contains("ccci") || lower.contains("dpmaif") {
                Some("ccci")
            } else {
                None
            };
        if let Some(tag) = matched {
            found.push((irq_num, tag.to_string()));
        }
    }
    found
}

fn apply_gicv3_irq_affinity(proc_root: &Path, warnings: &mut Vec<String>) -> bool {
    let Ok(interrupts) = fs::read_to_string(proc_root.join("interrupts")) else {
        return false;
    };
    let mut distributed = false;
    for (idx, (irq_num, tag)) in parse_target_irqs(&interrupts).into_iter().enumerate() {
        let mask = IRQ_AFFINITY_MASKS[idx % IRQ_AFFINITY_MASKS.len()];
        distributed |= write_if_exists(
            &proc_root.join(format!("irq/{irq_num}/smp_affinity")),
            mask,
            format!("irq {irq_num} ({tag}) smp_affinity"),
            warnings,
        );
    }
    distributed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_trim(path: PathBuf) -> String {
        fs::read_to_string(path).unwrap().trim().to_string()
    }

    fn setup_net_queues(sysfs: &Path, ifaces: &[&str]) {
        for iface in ifaces {
            let rx = sysfs.join(format!("class/net/{iface}/queues/rx-0"));
            let tx = sysfs.join(format!("class/net/{iface}/queues/tx-0"));
            fs::create_dir_all(&rx).unwrap();
            fs::create_dir_all(&tx).unwrap();
            fs::write(rx.join("rps_cpus"), "00\n").unwrap();
            fs::write(rx.join("rps_flow_cnt"), "0\n").unwrap();
            fs::write(tx.join("xps_cpus"), "00\n").unwrap();
        }
    }

    fn setup_power_nodes(sysfs: &Path, val: &str) {
        for name in ["ac", "usb", "charger"] {
            let p = sysfs.join(format!("class/power_supply/{name}/online"));
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, format!("{val}\n")).unwrap();
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn boot_tuner_applies_sysctls_rps_irq_and_ipv6_tcpmss() {
        let dir = tempfile::tempdir().unwrap();
        let (proc_root, sysfs_root, bin_dir) = (
            dir.path().join("proc"),
            dir.path().join("sys"),
            dir.path().join("bin"),
        );

        for (rel, _) in SYSCTL_TUNABLES {
            let p = proc_root.join("sys").join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, "0\n").unwrap();
        }
        let cc = proc_root.join("sys/net/ipv4/tcp_congestion_control");
        fs::write(&cc, "reno\n").unwrap();
        fs::write(
            proc_root.join("sys/net/ipv4/tcp_available_congestion_control"),
            "cubic bic reno\n",
        )
        .unwrap();
        fs::write(
            proc_root.join("interrupts"),
            "  45:  10 0 GICv3  112 Level  xhci-hcd:usb1\n  88:  20 0 GICv3  201 Level  wlan0\n 102:  30 0 GICv3  240 Level  ccci_dpmaif\n",
        )
        .unwrap();
        for irq in [45, 88, 102] {
            let p = proc_root.join(format!("irq/{irq}/smp_affinity"));
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, "ff\n").unwrap();
        }
        setup_net_queues(&sysfs_root, &["ap0", "ccmni0", "lo"]);
        for iface in ["ap0", "ccmni0", "wlan0"] {
            let p = sysfs_root.join(format!("class/net/{iface}/tx_queue_len"));
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, "1000\n").unwrap();
        }

        let xt_log = dir.path().join("xt.log");
        let xt = format!(
            "#!/bin/sh\necho \"$0 $*\" >> \"{}\"\nfor a in \"$@\"; do [ \"$a\" = \"-C\" ] && exit 1; [ \"$a\" = \"-S\" ] && exit 1; done\nexit 0\n",
            xt_log.display()
        );
        crate::test_support::write_sh_stubs(&bin_dir, &[("iptables", &xt), ("ip6tables", &xt)]);

        let tuner =
            DataPlaneTuner::new(BinRunner::new(&bin_dir), sysfs_root.clone(), LogRing::new())
                .with_proc_root(proc_root.clone());
        let st = tuner.apply_boot_tuning().await;

        assert!(
            st.applied && st.ipv6_tcpmss_clamped && st.irq_distributed && st.warnings.is_empty()
        );
        assert_eq!(st.tcp_congestion, "cubic");
        assert_eq!(st.rps_ifaces, vec!["ap0", "ccmni0"]);
        assert_eq!(
            (st.tailscale_gomemlimit.as_str(), st.tailscale_gogc),
            ("20MiB", 35)
        );

        for (rel, exp) in [
            ("sys/net/ipv4/tcp_rmem", "4096 131072 12582912"),
            ("sys/net/ipv4/tcp_wmem", "4096 65536 12582912"),
            ("sys/net/core/rmem_max", "12582912"),
            ("sys/net/core/wmem_max", "12582912"),
            ("sys/net/ipv4/tcp_notsent_lowat", "131072"),
            ("sys/net/ipv4/tcp_fastopen", "3"),
            ("irq/45/smp_affinity", "04"),
            ("irq/88/smp_affinity", "08"),
            ("irq/102/smp_affinity", "10"),
        ] {
            assert_eq!(read_trim(proc_root.join(rel)), exp);
        }
        for (rel, exp) in [
            ("class/net/ccmni0/tx_queue_len", "200"),
            ("class/net/ap0/tx_queue_len", "1000"),
            ("class/net/wlan0/tx_queue_len", "1000"),
            ("class/net/ap0/queues/rx-0/rps_cpus", "fc"),
        ] {
            assert_eq!(read_trim(sysfs_root.join(rel)), exp);
        }
        let calls = fs::read_to_string(&xt_log).unwrap();
        assert!(calls.contains("ip6tables") && calls.contains("TCPMSS --clamp-mss-to-pmtu"));
        assert!(calls.contains("iptables") && calls.contains("LINKLAN_TCPMSS"));

        // Late-appearing tailscale0 is tuned on demand and merged into tuner status.
        assert!(!tuner.apply_iface_rps_xps("tailscale0").await);
        setup_net_queues(&sysfs_root, &["tailscale0"]);
        assert!(tuner.apply_iface_rps_xps("tailscale0").await);
        for (rel, exp) in [
            ("class/net/tailscale0/queues/rx-0/rps_cpus", "fc"),
            ("class/net/tailscale0/queues/rx-0/rps_flow_cnt", "1024"),
            ("class/net/tailscale0/queues/tx-0/xps_cpus", "fc"),
        ] {
            assert_eq!(read_trim(sysfs_root.join(rel)), exp);
        }
        assert_eq!(
            tuner.status().await.rps_ifaces,
            vec!["ap0", "ccmni0", "tailscale0"]
        );

        // When bbr is present in tcp_available_congestion_control, select bbr gracefully.
        fs::write(
            proc_root.join("sys/net/ipv4/tcp_available_congestion_control"),
            "cubic bbr reno\n",
        )
        .unwrap();
        let st_bbr = tuner.apply_boot_tuning().await;
        assert_eq!(st_bbr.tcp_congestion, "bbr");
        assert!(st_bbr.warnings.is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bpf_offload_inspection_detects_android11_bug_and_tears_down_ingress_filters() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let tc_log = dir.path().join("tc.log");
        let active_flag = dir.path().join("bpf_active");
        fs::write(&active_flag, "1").unwrap();

        let tc_script = format!(
            "#!/bin/sh\necho \"$*\" >> \"{log}\"\nif [ \"$2\" = \"show\" ] && [ \"$4\" = \"ap0\" ] && [ -f \"{flag}\" ]; then\n  echo 'filter protocol ipv6 pref 1 bpf chain 0 handle 0x1 prog_offload_schedcls_ingress_tether_ether direct-action'\nfi\nif [ \"$2\" = \"del\" ] && [ \"$4\" = \"ap0\" ]; then\n  rm -f \"{flag}\"\nfi\nexit 0\n",
            log = tc_log.display(),
            flag = active_flag.display()
        );
        crate::test_support::write_sh_stubs(
            &bin,
            &[
                ("tc", &tc_script),
                ("settings", "#!/bin/sh\necho 1\n"),
                ("dumpsys", "#!/bin/sh\necho 'mIsBpfEnabled: true'\n"),
            ],
        );
        let runner = BinRunner::new(&bin);
        // Even though settings says tether_offload_disabled=1, tc still shows active BPF tether prog!
        let before = inspect_bpf_offload(&runner, vec!["tailscale".into()]).await;
        assert!(before.setting_disabled);
        assert_eq!(before.active_filters, vec!["ap0"]);
        assert!(!before.effectively_bypassed);

        let cleared = teardown_bpf_offload_filters(&runner).await;
        assert_eq!(cleared, vec!["ap0"]);

        let after = inspect_bpf_offload(&runner, vec!["tailscale".into()]).await;
        assert!(after.active_filters.is_empty());
        assert!(after.effectively_bypassed);
    }

    #[test]
    fn external_power_detection_reads_ac_usb_charger_online() {
        let dir = tempfile::tempdir().unwrap();
        let sysfs = dir.path();
        // No power_supply nodes -> defaults to external power (true).
        assert!(is_external_power_online(sysfs));
        assert_eq!(tailscale_cpu_mask(sysfs), TAILSCALE_CPU_MASK_AC);

        setup_power_nodes(sysfs, "0");
        assert!(!is_external_power_online(sysfs));
        assert_eq!(tailscale_cpu_mask(sysfs), TAILSCALE_CPU_MASK_BATTERY);
        assert_eq!(rps_cpu_mask_for_power(false), "3c");

        fs::write(sysfs.join("class/power_supply/usb/online"), "1\n").unwrap();
        assert!(is_external_power_online(sysfs));
        assert_eq!(tailscale_cpu_mask(sysfs), TAILSCALE_CPU_MASK_AC);
        assert_eq!(rps_cpu_mask_for_power(true), "fc");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn battery_mode_uses_little_core_rps_xps_and_repins_tailscaled() {
        let dir = tempfile::tempdir().unwrap();
        let (proc_root, sysfs_root, bin_dir) = (
            dir.path().join("proc"),
            dir.path().join("sys"),
            dir.path().join("bin"),
        );
        setup_power_nodes(&sysfs_root, "0");
        setup_net_queues(&sysfs_root, &["ap0", "ccmni0"]);

        let data_dir = dir.path().join("data");
        let taskset_log = dir.path().join("taskset.log");
        let setprop_log = dir.path().join("setprop.log");
        let props_file = dir.path().join("props.env");
        fs::write(
            &props_file,
            "ro.vendor.mtk_fd_support=1\npersist.vendor.radio.fd.off.counter=50\npersist.vendor.radio.fd.off.r8.counter=50\n",
        )
        .unwrap();
        let taskset_script = format!("#!/bin/sh\necho \"$*\" >> \"{}\"\n", taskset_log.display());
        let getprop = format!(
            "#!/bin/sh\ngrep -E \"^$1=\" \"{}\" | tail -n 1 | cut -d= -f2-\n",
            props_file.display()
        );
        let setprop = format!(
            "#!/bin/sh\necho \"$1=$2\" >> \"{}\"\necho \"$1=$2\" >> \"{}\"\n",
            props_file.display(),
            setprop_log.display()
        );
        let noop_xt = "#!/bin/sh\nexit 0\n";
        crate::test_support::write_sh_stubs(
            &bin_dir,
            &[
                ("taskset", &taskset_script),
                ("getprop", &getprop),
                ("setprop", &setprop),
                ("iptables", noop_xt),
                ("ip6tables", noop_xt),
            ],
        );

        let tuner =
            DataPlaneTuner::new(BinRunner::new(&bin_dir), sysfs_root.clone(), LogRing::new())
                .with_data_dir(data_dir.clone())
                .with_proc_root(proc_root);
        assert!(tuner.apply_boot_tuning().await.applied);
        assert_eq!(
            read_trim(sysfs_root.join("class/net/ap0/queues/rx-0/rps_cpus")),
            "3c"
        );
        assert_eq!(
            read_trim(sysfs_root.join("class/net/ap0/queues/tx-0/xps_cpus")),
            "3c"
        );

        let base_path = data_dir.join(FD_BASE_REL_PATH);
        let expected_base = FastDormancyBase {
            fd_off_counter: "50".into(),
            fd_off_r8_counter: "50".into(),
        };
        assert_eq!(
            serde_json::from_str::<FastDormancyBase>(&fs::read_to_string(&base_path).unwrap())
                .unwrap(),
            expected_base
        );

        let pid_file = dir.path().join("tailscaled.pid");
        fs::write(&pid_file, "4321\n").unwrap();

        let (bat_ifaces, bat_mask) = tuner
            .apply_power_aware_affinity(false, Some(&pid_file))
            .await;
        assert_eq!(
            (bat_ifaces, bat_mask),
            (vec!["ap0".into(), "ccmni0".into()], Some("3c"))
        );

        let (ac_ifaces, ac_mask) = tuner
            .apply_power_aware_affinity(true, Some(&pid_file))
            .await;
        assert_eq!(
            (ac_ifaces, ac_mask),
            (vec!["ap0".into(), "ccmni0".into()], Some("c0"))
        );
        assert_eq!(
            read_trim(sysfs_root.join("class/net/ccmni0/queues/rx-0/rps_cpus")),
            "fc"
        );
        assert_eq!(
            read_trim(sysfs_root.join("class/net/ccmni0/queues/tx-0/xps_cpus")),
            "fc"
        );

        // Snapshot still preserves original 50 values across battery/AC transitions and restores cleanly.
        assert_eq!(
            serde_json::from_str::<FastDormancyBase>(&fs::read_to_string(&base_path).unwrap())
                .unwrap(),
            expected_base
        );
        assert!(tuner.restore_fast_dormancy().await.unwrap());
        assert!(!base_path.exists() && !tuner.restore_fast_dormancy().await.unwrap());

        assert_eq!(
            fs::read_to_string(&taskset_log)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            vec!["-p 3c 4321", "-p c0 4321"]
        );
        assert_eq!(
            fs::read_to_string(&setprop_log)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            vec![
                "persist.vendor.radio.fd.off.counter=300",
                "persist.vendor.radio.fd.off.r8.counter=300",
                "persist.vendor.radio.fd.off.counter=300",
                "persist.vendor.radio.fd.off.r8.counter=300",
                "persist.vendor.radio.fd.off.counter=600",
                "persist.vendor.radio.fd.off.r8.counter=600",
                "persist.vendor.radio.fd.off.counter=50",
                "persist.vendor.radio.fd.off.r8.counter=50",
            ]
        );
    }
}
