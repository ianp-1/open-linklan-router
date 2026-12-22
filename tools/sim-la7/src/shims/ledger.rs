use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::softap::SoftApLedger;
use super::wan::SimWanState;
use crate::fixtures::Fixtures;
use crate::{Result, SimError};

pub const MAX_SHIM_INVOCATIONS: usize = 512;

pub const SHIM_TOOLS: &[&str] = &[
    "ip",
    "iptables",
    "ip6tables",
    "pm",
    "getprop",
    "setprop",
    "am",
    "settings",
    "hostapd_cli",
    "dumpsys",
    "ndc",
    "tc",
    "iw",
    "ping",
    "ping6",
    "traceroute6",
    "tailscaled",
    "cmd",
    "input",
    "wg",
    "boringtun",
];

#[derive(Debug, Clone)]
pub struct ShimOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl ShimOutput {
    pub(crate) fn ok(stdout: impl Into<String>) -> Self {
        Self {
            exit_code: 0,
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    pub(crate) fn err(code: i32, stderr: impl Into<String>) -> Self {
        Self {
            exit_code: code,
            stdout: String::new(),
            stderr: stderr.into(),
        }
    }
}

pub(crate) struct LockGuard(File);

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub(crate) fn acquire_lock(state_file: &Path) -> Result<LockGuard> {
    if let Some(parent) = state_file.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let lock_path = PathBuf::from(format!("{}.lock", state_file.display()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)?;
    file.lock()?;
    Ok(LockGuard(file))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableState {
    pub policies: BTreeMap<String, String>,
    pub custom_chains: BTreeSet<String>,
    pub rules: Vec<String>,
}

impl Default for TableState {
    fn default() -> Self {
        let mut policies = BTreeMap::new();
        policies.insert("INPUT".to_string(), "ACCEPT".to_string());
        policies.insert("FORWARD".to_string(), "ACCEPT".to_string());
        policies.insert("OUTPUT".to_string(), "ACCEPT".to_string());
        Self {
            policies,
            custom_chains: BTreeSet::new(),
            rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoftApClient {
    pub mac: String,
    pub ip: String,
    #[serde(default)]
    pub hostname: Option<String>,
    pub signal_dbm: i32,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TailscaleLedger {
    pub running: bool,
    pub logged_in: bool,
    pub up: bool,
    pub exit_node: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimApnRecord {
    pub id: i64,
    pub name: String,
    pub apn: String,
    pub numeric: String,
    pub mcc: String,
    pub mnc: String,
    pub protocol: String,
    pub roaming_protocol: String,
    #[serde(rename = "type")]
    pub apn_type: String,
    pub mtu: Option<u32>,
    pub carrier_enabled: bool,
    pub active: bool,
    pub ipv6_dotted_raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_password: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_type: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

fn default_data_sub_id_value() -> i32 {
    -1
}

fn default_sim_apns() -> Vec<SimApnRecord> {
    vec![SimApnRecord {
        id: 1,
        name: "TestNet".to_string(),
        apn: "internet".to_string(),
        numeric: "00101".to_string(),
        mcc: "001".to_string(),
        mnc: "01".to_string(),
        protocol: "IPV4V6".to_string(),
        roaming_protocol: "IPV4V6".to_string(),
        apn_type: "default,supl".to_string(),
        mtu: Some(1500),
        carrier_enabled: true,
        active: true,
        ipv6_dotted_raw: None,
        user: None,
        has_password: Some(false),
        auth_type: None,
        proxy: None,
        port: None,
    }]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerSnapshot {
    pub props: BTreeMap<String, String>,
    #[serde(default = "default_data_sub_id_value")]
    pub default_data_sub_id: i32,
    #[serde(default = "default_sim_apns")]
    pub sim_apns: Vec<SimApnRecord>,
    pub settings_global: BTreeMap<String, String>,
    #[serde(default)]
    pub settings_system: BTreeMap<String, String>,
    pub ip_rules_v4: Vec<String>,
    pub ip_rules_v6: Vec<String>,
    pub routes_v4: Vec<String>,
    pub routes_v6: Vec<String>,
    #[serde(default)]
    pub tc_rules: Vec<String>,
    pub iptables: BTreeMap<String, TableState>,
    pub ip6tables: BTreeMap<String, TableState>,
    pub installed_packages: BTreeSet<String>,
    pub disabled_packages: BTreeSet<String>,
    pub home_activity: String,
    pub softap_clients: Vec<SoftApClient>,
    #[serde(default)]
    pub softap: SoftApLedger,
    #[serde(default)]
    pub wan: SimWanState,
    pub tailscale: TailscaleLedger,
    pub services_stopped: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShimInvocation {
    pub tool: String,
    pub args: Vec<String>,
    pub exit_code: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShimLedger {
    pub baseline: LedgerSnapshot,
    pub current: LedgerSnapshot,
    pub ip6tables_nat_error: String,
    pub softap_status: BTreeMap<String, serde_json::Value>,
    pub invocations: Vec<ShimInvocation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaselineDiff {
    pub props_changed: BTreeMap<String, (Option<String>, Option<String>)>,
    pub settings_changed: BTreeMap<String, (Option<String>, Option<String>)>,
    pub settings_system_changed: BTreeMap<String, (Option<String>, Option<String>)>,
    pub ip_rules_v4_changed: bool,
    pub ip_rules_v6_changed: bool,
    #[serde(default)]
    pub tc_rules_changed: bool,
    pub iptables_changed: bool,
    pub ip6tables_changed: bool,
    pub installed_packages_changed: bool,
    pub disabled_packages_changed: bool,
    pub home_activity_changed: Option<(String, String)>,
    pub tailscale_changed: bool,
    pub services_stopped_changed: bool,
    pub default_data_sub_id_changed: bool,
    pub sysfs_enable_sc_non_zero: Option<String>,
}

impl BaselineDiff {
    pub fn is_clean(&self) -> bool {
        self.props_changed.is_empty()
            && self.settings_changed.is_empty()
            && self.settings_system_changed.is_empty()
            && !self.ip_rules_v4_changed
            && !self.ip_rules_v6_changed
            && !self.tc_rules_changed
            && !self.iptables_changed
            && !self.ip6tables_changed
            && !self.installed_packages_changed
            && !self.disabled_packages_changed
            && self.home_activity_changed.is_none()
            && !self.tailscale_changed
            && !self.services_stopped_changed
            && !self.default_data_sub_id_changed
            && self.sysfs_enable_sc_non_zero.is_none()
    }
}

impl ShimLedger {
    pub fn from_fixtures(fixtures: &Fixtures) -> Self {
        let mut props = BTreeMap::new();
        props.insert(
            "persist.vendor.service.atci.sim".to_string(),
            "0".to_string(),
        );
        props.insert("ro.crypto.state".to_string(), "unencrypted".to_string());
        props.insert(
            "net.dns1".to_string(),
            super::wan::CELLULAR_DNS[0].to_string(),
        );
        props.insert(
            "net.dns2".to_string(),
            super::wan::CELLULAR_DNS[1].to_string(),
        );
        props.insert("persist.sys.usb.config".to_string(), "adb".to_string());
        props.insert("sys.kte.exec.su".to_string(), String::new());
        props.insert("sys.kte.exec.su1".to_string(), String::new());

        let mut iptables = BTreeMap::new();
        let mut v4_filter = TableState::default();
        for c in &fixtures.network.iptables_chains.filter_custom {
            v4_filter.custom_chains.insert(c.clone());
        }
        v4_filter
            .rules
            .push("-A tetherctrl_FORWARD -i ap0 -o ccmni1 -j ACCEPT".to_string());
        v4_filter
            .rules
            .push("-A tetherctrl_FORWARD -i rndis0 -o ccmni1 -j ACCEPT".to_string());
        iptables.insert("filter".to_string(), v4_filter);

        let mut v4_nat = TableState {
            policies: BTreeMap::from([
                ("PREROUTING".to_string(), "ACCEPT".to_string()),
                ("POSTROUTING".to_string(), "ACCEPT".to_string()),
                ("OUTPUT".to_string(), "ACCEPT".to_string()),
            ]),
            custom_chains: BTreeSet::from(["tetherctrl_nat_POSTROUTING".to_string()]),
            rules: fixtures.network.iptables_chains.nat_highlights.clone(),
        };
        v4_nat.custom_chains.insert("POSTROUTING_NAT".to_string());
        iptables.insert("nat".to_string(), v4_nat);

        let v4_mangle = TableState {
            policies: BTreeMap::from([
                ("PREROUTING".to_string(), "ACCEPT".to_string()),
                ("INPUT".to_string(), "ACCEPT".to_string()),
                ("FORWARD".to_string(), "ACCEPT".to_string()),
                ("OUTPUT".to_string(), "ACCEPT".to_string()),
                ("POSTROUTING".to_string(), "ACCEPT".to_string()),
            ]),
            custom_chains: BTreeSet::from([
                "routectrl_mangle_INPUT".to_string(),
                "tetherctrl_mangle_FORWARD".to_string(),
            ]),
            rules: fixtures.network.iptables_chains.mangle_highlights.clone(),
        };
        iptables.insert("mangle".to_string(), v4_mangle.clone());
        iptables.insert("raw".to_string(), TableState::default());

        let mut ip6tables = BTreeMap::new();
        let mut v6_filter = TableState::default();
        for c in &fixtures.network.iptables_chains.filter_custom {
            v6_filter.custom_chains.insert(c.clone());
        }
        ip6tables.insert("filter".to_string(), v6_filter);
        ip6tables.insert("mangle".to_string(), v4_mangle);
        ip6tables.insert(
            "raw".to_string(),
            TableState {
                custom_chains: BTreeSet::from(["tetherctrl_raw_PREROUTING".to_string()]),
                ..TableState::default()
            },
        );

        let mut installed_packages: BTreeSet<String> =
            fixtures.android.key_packages.iter().cloned().collect();
        installed_packages.insert("com.android.launcher3".to_string());
        installed_packages.insert("com.android.wifi".to_string());
        installed_packages.insert("com.android.bluetooth".to_string());

        let mut settings_global = BTreeMap::new();
        settings_global.insert("wifi_on".to_string(), "1".to_string());
        let settings_system = BTreeMap::from([
            ("screen_brightness".to_string(), "102".to_string()),
            ("screen_brightness_mode".to_string(), "0".to_string()),
            ("screen_off_timeout".to_string(), "60000".to_string()),
        ]);

        let baseline = LedgerSnapshot {
            props,
            default_data_sub_id: default_data_sub_id_value(),
            sim_apns: default_sim_apns(),
            settings_global,
            settings_system,
            ip_rules_v4: fixtures
                .network
                .ip_rules_v4_and_v6_identical_priorities
                .clone(),
            ip_rules_v6: fixtures
                .network
                .ip_rules_v4_and_v6_identical_priorities
                .clone(),
            routes_v4: fixtures.network.sanitized_routes.ipv4.clone(),
            routes_v6: fixtures.network.sanitized_routes.ipv6.clone(),
            tc_rules: Vec::new(),
            iptables,
            ip6tables,
            installed_packages,
            disabled_packages: BTreeSet::new(),
            home_activity: "com.android.launcher3/.uioverrides.QuickstepLauncher".to_string(),
            softap_clients: vec![SoftApClient {
                mac: "02:00:00:00:00:10".to_string(),
                ip: "192.168.43.10".to_string(),
                hostname: Some("SimClient-10".to_string()),
                signal_dbm: -45,
                rx_bytes: 102_400,
                tx_bytes: 204_800,
            }],
            softap: SoftApLedger::default(),
            wan: SimWanState::default(),
            tailscale: TailscaleLedger::default(),
            services_stopped: BTreeSet::new(),
        };

        Self {
            current: baseline.clone(),
            baseline,
            ip6tables_nat_error: fixtures.network.kernel.ip6tables_nat_error.clone(),
            softap_status: fixtures
                .network
                .softap_sanitized
                .hostapd_cli_status_sample
                .clone(),
            invocations: Vec::new(),
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let raw = fs::read(path)?;
        Ok(serde_json::from_slice(&raw)?)
    }

    pub fn save_atomic(&self, path: &Path) -> Result<()> {
        let data = if durable_sync_enabled() {
            serde_json::to_string_pretty(self)?.into_bytes()
        } else {
            serde_json::to_vec(self)?
        };
        write_atomic_bytes(path, &data)?;
        if let Some(slot) = self.current.props.get("persist.vendor.service.atci.sim") {
            let sidecar = sim_slot_sidecar_path(path);
            let existing = fs::read(&sidecar).ok();
            if existing.as_deref() != Some(slot.as_bytes()) {
                write_atomic_bytes(&sidecar, slot.as_bytes())?;
            }
        }
        let sub_sidecar = default_data_sub_id_sidecar_path(path);
        let sub_bytes = self.current.default_data_sub_id.to_string();
        let existing_sub = fs::read(&sub_sidecar).ok();
        if existing_sub.as_deref() != Some(sub_bytes.as_bytes()) {
            write_atomic_bytes(&sub_sidecar, sub_bytes.as_bytes())?;
        }
        Ok(())
    }

    pub fn diff_baseline(&self, sysfs_root: Option<&Path>) -> BaselineDiff {
        let props_changed = diff_maps(&self.baseline.props, &self.current.props);
        let settings_changed = diff_maps(
            &self.baseline.settings_global,
            &self.current.settings_global,
        );
        let settings_system_changed = diff_maps(
            &self.baseline.settings_system,
            &self.current.settings_system,
        );
        let home_activity_changed = if self.baseline.home_activity != self.current.home_activity {
            Some((
                self.baseline.home_activity.clone(),
                self.current.home_activity.clone(),
            ))
        } else {
            None
        };

        let sysfs_enable_sc_non_zero = sysfs_root.and_then(|root| {
            let p = root.join("devices/platform/charger/enable_sc");
            fs::read_to_string(p).ok().and_then(|v| {
                let t = v.trim().to_string();
                if t != "0" {
                    Some(t)
                } else {
                    None
                }
            })
        });

        BaselineDiff {
            props_changed,
            settings_changed,
            settings_system_changed,
            ip_rules_v4_changed: self.baseline.ip_rules_v4 != self.current.ip_rules_v4,
            ip_rules_v6_changed: self.baseline.ip_rules_v6 != self.current.ip_rules_v6,
            tc_rules_changed: self.baseline.tc_rules != self.current.tc_rules,
            iptables_changed: self.baseline.iptables != self.current.iptables,
            ip6tables_changed: self.baseline.ip6tables != self.current.ip6tables,
            installed_packages_changed: self.baseline.installed_packages
                != self.current.installed_packages,
            disabled_packages_changed: self.baseline.disabled_packages
                != self.current.disabled_packages,
            home_activity_changed,
            tailscale_changed: self.baseline.tailscale != self.current.tailscale,
            services_stopped_changed: self.baseline.services_stopped
                != self.current.services_stopped,
            default_data_sub_id_changed: self.baseline.default_data_sub_id
                != self.current.default_data_sub_id,
            sysfs_enable_sc_non_zero,
        }
    }
}

fn diff_maps(
    base: &BTreeMap<String, String>,
    curr: &BTreeMap<String, String>,
) -> BTreeMap<String, (Option<String>, Option<String>)> {
    let mut out = BTreeMap::new();
    let keys: BTreeSet<&String> = base.keys().chain(curr.keys()).collect();
    for k in keys {
        let b = base.get(k).cloned();
        let c = curr.get(k).cloned();
        if b != c {
            out.insert(k.clone(), (b, c));
        }
    }
    out
}

pub fn sim_slot_sidecar_path(state_file: &Path) -> PathBuf {
    PathBuf::from(format!("{}.sim_slot", state_file.display()))
}

pub fn default_data_sub_id_sidecar_path(state_file: &Path) -> PathBuf {
    PathBuf::from(format!("{}.default_data_sub_id", state_file.display()))
}

fn durable_sync_enabled() -> bool {
    std::env::var_os("SIM_LA7_DURABLE_SYNC").is_some_and(|v| v == "1")
}

pub fn write_atomic_bytes(path: &Path, data: &[u8]) -> Result<()> {
    let durable = durable_sync_enabled();
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    if durable {
        tmp.as_file().sync_all()?;
    }
    tmp.persist(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    if durable {
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}

pub fn install_shims(
    bin_dir: &Path,
    state_file: &Path,
    sim_la7_exe: &Path,
    fixtures: &Fixtures,
    reset: bool,
) -> Result<()> {
    install_shims_with_softap_xml(bin_dir, state_file, sim_la7_exe, fixtures, reset, None)
}

pub fn install_shims_with_softap_xml(
    bin_dir: &Path,
    state_file: &Path,
    sim_la7_exe: &Path,
    fixtures: &Fixtures,
    reset: bool,
    softap_xml: Option<&Path>,
) -> Result<()> {
    install_shims_with_paths(
        bin_dir,
        state_file,
        sim_la7_exe,
        fixtures,
        reset,
        softap_xml,
        None,
    )
}

pub fn install_shims_with_paths(
    bin_dir: &Path,
    state_file: &Path,
    sim_la7_exe: &Path,
    fixtures: &Fixtures,
    reset: bool,
    softap_xml: Option<&Path>,
    sysfs_root: Option<&Path>,
) -> Result<()> {
    fs::create_dir_all(bin_dir)?;
    {
        let _guard = acquire_lock(state_file)?;
        if reset || !state_file.exists() {
            let ledger = ShimLedger::from_fixtures(fixtures);
            ledger.save_atomic(state_file)?;
        } else if !sim_slot_sidecar_path(state_file).exists() {
            let ledger = ShimLedger::load(state_file)?;
            if let Some(slot) = ledger.current.props.get("persist.vendor.service.atci.sim") {
                write_atomic_bytes(&sim_slot_sidecar_path(state_file), slot.as_bytes())?;
            }
        }
    }

    let state_abs = fs::canonicalize(state_file).unwrap_or_else(|_| state_file.to_path_buf());
    let softap_line = softap_xml
        .map(|p| {
            let abs = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            format!(
                "export SIM_LA7_SOFTAP_XML=\"${{SIM_LA7_SOFTAP_XML:-{}}}\"\n",
                abs.display()
            )
        })
        .unwrap_or_default();
    let sysfs_line = sysfs_root
        .map(|p| {
            let abs = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            format!(
                "export SIM_LA7_SYSFS_ROOT=\"${{SIM_LA7_SYSFS_ROOT:-{}}}\"\n",
                abs.display()
            )
        })
        .unwrap_or_default();
    let exe_abs = fs::canonicalize(sim_la7_exe).map_err(|e| {
        SimError::InvalidArg(format!(
            "cannot resolve sim-la7 executable {}: {e}",
            sim_la7_exe.display()
        ))
    })?;

    for tool in SHIM_TOOLS {
        let shim_path = bin_dir.join(tool);
        let script = format!(
            "#!/bin/sh\nexport SIM_LA7_STATE_FILE=\"${{SIM_LA7_STATE_FILE:-{}}}\"\n{}{}exec \"{}\" shim {} \"$@\"\n",
            state_abs.display(),
            softap_line,
            sysfs_line,
            exe_abs.display(),
            tool
        );
        write_atomic_bytes(&shim_path, script.as_bytes())?;
        #[cfg(unix)]
        fs::set_permissions(&shim_path, fs::Permissions::from_mode(0o755))?;
    }

    Ok(())
}
