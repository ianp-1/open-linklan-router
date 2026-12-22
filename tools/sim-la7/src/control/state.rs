use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::Value;

use crate::euicc::{EuiccConfig, EuiccState, NotificationOp, ProfileState};
use crate::fixtures::Fixtures;
use crate::ota::OtaAppState;
use crate::rild::RildState;
use crate::rild_signal::SignalState;
use crate::shims::{
    acquire_lock, parse_softap_xml_into, sync_softap_status_map, write_dnsmasq_leases_atomic,
    write_softap_xml_atomic, ShimLedger, SimWanState, SimWifiConnected, SimWifiNetworkView,
    SoftApClient, SoftApLedger, TableState, TailscaleLedger,
};
use crate::sysfs::{FakeSysfs, SysfsSnapshot};
use crate::{Result, SimError};

#[derive(Clone)]
pub struct ControlState {
    pub rild: Arc<Mutex<RildState>>,
    pub shims: Arc<Mutex<ShimLedger>>,
    pub sysfs_lock: Arc<Mutex<()>>,
    pub ota: OtaAppState,
    pub http: reqwest::Client,
    pub fixtures: Fixtures,
    pub sysfs_root: PathBuf,
    pub state_file: PathBuf,
    pub dnsmasq_leases: PathBuf,
    pub softap_xml: PathBuf,
    pub default_agent_url: Option<String>,
    pub default_data_dir: Option<PathBuf>,
    pub initial_sim_slot: u8,
}

#[derive(Debug, Serialize)]
pub struct SimStateResponse {
    pub rild: RildSnapshot,
    pub sysfs: SysfsSnapshot,
    pub shims: ShimsSnapshot,
}

#[derive(Debug, Serialize)]
pub struct RildSnapshot {
    pub sim_slot: u8,
    pub cfun: u8,
    pub e5gopt: u8,
    pub epbseh: [String; 5],
    pub emmchlck: String,
    pub signal: SignalState,
    pub denylist_hits: Vec<String>,
    pub euicc_profiles: Vec<EuiccProfileSnapshot>,
    pub pending_notifications: Vec<NotificationSnapshot>,
    pub fault_mode: &'static str,
}

#[derive(Debug, Serialize)]
pub struct EuiccProfileSnapshot {
    pub iccid: String,
    pub state: &'static str,
    pub service_provider_name: String,
    pub nickname: Option<String>,
    pub profile_class: &'static str,
    pub ppr_flags: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct NotificationSnapshot {
    pub seq_number: u64,
    pub operation: &'static str,
    pub notification_address: String,
    pub iccid: String,
    pub acked_by_smdp: bool,
}

#[derive(Debug, Serialize)]
pub struct ShimsSnapshot {
    pub props: BTreeMap<String, String>,
    pub settings: BTreeMap<String, String>,
    pub settings_system: BTreeMap<String, String>,
    pub iptables: BTreeMap<String, TableState>,
    pub ip6tables: BTreeMap<String, TableState>,
    pub disabled_packages: Vec<String>,
    pub tailscale: TailscaleLedger,
    pub softap: SoftApSnapshot,
    pub wan: WanControlResponse,
    pub clients: Vec<SoftApClient>,
    pub invocation_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct WanControlResponse {
    pub cellular_inet_ok: bool,
    pub wifi_enabled: bool,
    pub wifi_score: u8,
    pub wifi_inet_ok: bool,
    pub wifi_captive: bool,
    pub wifi_connected: Option<SimWifiConnected>,
    pub wifi_saved_networks: Vec<SimWifiNetworkView>,
    pub wifi_scan_count: usize,
    pub eth_plugged: bool,
    pub eth_role: String,
    pub eth_carrier: bool,
    pub eth_speed_mbps: u32,
    pub eth_duplex: String,
    pub eth_inet_ok: bool,
    pub eth_captive: bool,
    pub usb_role: String,
    pub rndis_up: bool,
    pub ap_channel: u16,
    pub ap_enabled: bool,
    pub tether_eth_enabled: bool,
    pub eth_ip_mode: String,
    pub eth_ipv4_cidr: Option<String>,
    pub eth_gateway: Option<String>,
    pub eth_dns_servers: Vec<String>,
    pub eth_domains: Option<String>,
    pub eth_mac: String,
    pub wifi_mac: String,
    pub wifi_disable_mac_rand: bool,
    pub active_default_iface: String,
}

impl WanControlResponse {
    pub fn from_ledger(ledger: &ShimLedger) -> Self {
        let wan = &ledger.current.wan;
        Self {
            cellular_inet_ok: wan.cellular_inet_ok,
            wifi_enabled: wan.wifi_enabled,
            wifi_score: wan.wifi_score,
            wifi_inet_ok: wan.wifi_inet_ok,
            wifi_captive: wan.wifi_captive,
            wifi_connected: wan.wifi_connected.clone(),
            wifi_saved_networks: wan.saved_network_views(),
            wifi_scan_count: wan.wifi_scan_cache.len(),
            eth_plugged: wan.eth_plugged,
            eth_role: wan.eth_role.clone(),
            eth_carrier: wan.eth_carrier,
            eth_speed_mbps: wan.eth_speed_mbps,
            eth_duplex: wan.eth_duplex.clone(),
            eth_inet_ok: wan.eth_inet_ok,
            eth_captive: wan.eth_captive,
            usb_role: wan.usb_role.clone(),
            rndis_up: wan.rndis_up,
            ap_channel: wan.ap_channel,
            ap_enabled: ledger.current.softap.enabled,
            tether_eth_enabled: wan.tether_eth_enabled,
            eth_ip_mode: wan.eth_ip_mode.clone(),
            eth_ipv4_cidr: wan.eth_ipv4_cidr.clone(),
            eth_gateway: wan.eth_gateway.clone(),
            eth_dns_servers: wan.eth_dns_servers.clone(),
            eth_domains: wan.eth_domains.clone(),
            eth_mac: wan.eth_mac.clone(),
            wifi_mac: wan.wifi_mac.clone(),
            wifi_disable_mac_rand: wan.wifi_disable_mac_rand,
            active_default_iface: wan.active_default_iface().to_string(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SoftApSnapshot {
    pub enabled: bool,
    pub ssid: String,
    pub passphrase: String,
    pub band: String,
    pub channel: u16,
    pub hidden: bool,
    pub max_clients: u8,
    pub status: BTreeMap<String, Value>,
}

impl ControlState {
    pub fn sync_shims_from_disk(&self) -> Result<ShimLedger> {
        let _guard = acquire_lock(&self.state_file)?;
        let mut ledger = ShimLedger::load(&self.state_file)?;
        if let Ok(xml) = std::fs::read_to_string(&self.softap_xml) {
            let mut parsed = ledger.current.softap.clone();
            parse_softap_xml_into(&xml, &mut parsed);
            if parsed != ledger.current.softap {
                ledger.current.softap = parsed;
                ledger.current.wan.ap_channel = ledger.current.softap.channel;
                sync_softap_status_map(
                    &ledger.current.softap,
                    &mut ledger.softap_status,
                    ledger.current.softap_clients.len(),
                );
                ledger.save_atomic(&self.state_file)?;
            }
        }
        *self
            .shims
            .lock()
            .map_err(|e| SimError::Internal(format!("shims lock poisoned: {e}")))? = ledger.clone();
        Ok(ledger)
    }

    pub fn mutate_shims<F>(&self, f: F) -> Result<ShimLedger>
    where
        F: FnOnce(&mut ShimLedger) -> Result<()>,
    {
        let _guard = acquire_lock(&self.state_file)?;
        let mut ledger = ShimLedger::load(&self.state_file)?;
        f(&mut ledger)?;
        ledger.save_atomic(&self.state_file)?;
        *self
            .shims
            .lock()
            .map_err(|e| SimError::Internal(format!("shims lock poisoned: {e}")))? = ledger.clone();
        Ok(ledger)
    }

    pub fn snapshot(&self) -> Result<SimStateResponse> {
        let ledger = self.sync_shims_from_disk()?;
        let rild_snap = {
            let mut r = self
                .rild
                .lock()
                .map_err(|e| SimError::Internal(format!("rild lock poisoned: {e}")))?;
            r.sync_slot_from_shims();
            let (euicc_profiles, pending_notifications) = {
                let eg = r
                    .euicc
                    .state
                    .lock()
                    .map_err(|e| SimError::Internal(format!("euicc lock poisoned: {e}")))?;
                let profiles = eg
                    .profiles
                    .iter()
                    .map(|p| EuiccProfileSnapshot {
                        iccid: p.iccid.clone(),
                        state: match p.state {
                            ProfileState::Enabled => "enabled",
                            ProfileState::Disabled => "disabled",
                        },
                        service_provider_name: p.service_provider_name.clone(),
                        nickname: p.nickname.clone(),
                        profile_class: p.profile_class.as_str(),
                        ppr_flags: p.ppr_flags.clone(),
                    })
                    .collect();
                let notes = eg
                    .notifications
                    .iter()
                    .map(|n| NotificationSnapshot {
                        seq_number: n.seq_number,
                        operation: match n.operation {
                            NotificationOp::Install => "install",
                            NotificationOp::Enable => "enable",
                            NotificationOp::Disable => "disable",
                            NotificationOp::Delete => "delete",
                        },
                        notification_address: n.notification_address.clone(),
                        iccid: n.iccid.clone(),
                        acked_by_smdp: n.acked_by_smdp,
                    })
                    .collect();
                (profiles, notes)
            };
            RildSnapshot {
                sim_slot: r.sim_slot,
                cfun: r.cfun,
                e5gopt: r.e5gopt,
                epbseh: r.epbseh.clone(),
                emmchlck: r.emmchlck.clone(),
                signal: r.signal.clone(),
                denylist_hits: r.denylist_hits.clone(),
                euicc_profiles,
                pending_notifications,
                fault_mode: r.fault_mode_label(),
            }
        };

        let sysfs_snap = {
            let _g = self
                .sysfs_lock
                .lock()
                .map_err(|e| SimError::Internal(format!("sysfs lock poisoned: {e}")))?;
            FakeSysfs::read_snapshot(&self.sysfs_root, &self.fixtures)
        };

        let wan_snap = WanControlResponse::from_ledger(&ledger);
        let shims_snap = ShimsSnapshot {
            props: ledger.current.props,
            settings: ledger.current.settings_global,
            settings_system: ledger.current.settings_system,
            iptables: ledger.current.iptables,
            ip6tables: ledger.current.ip6tables,
            disabled_packages: ledger.current.disabled_packages.into_iter().collect(),
            tailscale: ledger.current.tailscale,
            softap: SoftApSnapshot {
                enabled: ledger.current.softap.enabled,
                ssid: ledger.current.softap.ssid,
                passphrase: ledger.current.softap.passphrase,
                band: ledger.current.softap.band,
                channel: ledger.current.softap.channel,
                hidden: ledger.current.softap.hidden,
                max_clients: ledger.current.softap.max_clients,
                status: ledger.softap_status,
            },
            wan: wan_snap,
            clients: ledger.current.softap_clients,
            invocation_count: ledger.invocations.len(),
        };

        Ok(SimStateResponse {
            rild: rild_snap,
            sysfs: sysfs_snap,
            shims: shims_snap,
        })
    }

    pub fn reset_all(&self) -> Result<()> {
        {
            let _g = self
                .sysfs_lock
                .lock()
                .map_err(|e| SimError::Internal(format!("sysfs lock poisoned: {e}")))?;
            FakeSysfs::populate(&self.sysfs_root, &self.fixtures)?;
        }

        let fresh_ledger = {
            let _guard = acquire_lock(&self.state_file)?;
            let mut ledger = ShimLedger::from_fixtures(&self.fixtures);
            seed_serve_defaults(&mut ledger, self.initial_sim_slot);
            ledger.save_atomic(&self.state_file)?;
            write_softap_xml_atomic(&self.softap_xml, &ledger.current.softap)?;
            write_dnsmasq_leases_atomic(&self.dnsmasq_leases, &ledger.current.softap_clients)?;
            *self
                .shims
                .lock()
                .map_err(|e| SimError::Internal(format!("shims lock poisoned: {e}")))? =
                ledger.clone();
            ledger
        };

        let mut rild = self
            .rild
            .lock()
            .map_err(|e| SimError::Internal(format!("rild lock poisoned: {e}")))?;
        let shared_euicc = rild.euicc.clone();
        {
            let mut eg = shared_euicc
                .state
                .lock()
                .map_err(|e| SimError::Internal(format!("euicc lock poisoned: {e}")))?;
            *eg = EuiccState::new(EuiccConfig::default());
        }
        let mut next_rild = RildState::new(self.fixtures.clone(), shared_euicc);
        next_rild.attach_shim_state(self.state_file.clone());
        next_rild.sim_slot = fresh_ledger
            .current
            .props
            .get("persist.vendor.service.atci.sim")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(self.initial_sim_slot);
        *rild = next_rild;
        Ok(())
    }
}

pub fn seed_serve_defaults(ledger: &mut ShimLedger, sim_slot: u8) {
    // Factory baseline keeps atci.sim="0" (matching uninstall.sh reset); live state uses --sim-slot.
    ledger.baseline.props.insert(
        "persist.vendor.service.atci.sim".to_string(),
        "0".to_string(),
    );
    ledger.current.props.insert(
        "persist.vendor.service.atci.sim".to_string(),
        sim_slot.to_string(),
    );
    let sim_state = if sim_slot == 1 {
        "ABSENT,LOADED"
    } else {
        "LOADED,ABSENT"
    };
    ledger
        .baseline
        .props
        .insert("gsm.sim.state".to_string(), sim_state.to_string());
    ledger
        .current
        .props
        .insert("gsm.sim.state".to_string(), sim_state.to_string());
    let alpha = if sim_slot == 1 {
        ",TestCarrier"
    } else {
        "TestCarrier,"
    };
    ledger
        .baseline
        .props
        .insert("gsm.operator.alpha".to_string(), alpha.to_string());
    ledger
        .current
        .props
        .insert("gsm.operator.alpha".to_string(), alpha.to_string());
    ledger.baseline.softap = SoftApLedger::default();
    ledger.current.softap = SoftApLedger::default();
    ledger.baseline.wan = SimWanState::default();
    ledger.current.wan = SimWanState::default();
    ledger
        .baseline
        .settings_global
        .insert("wifi_on".to_string(), "1".to_string());
    ledger
        .current
        .settings_global
        .insert("wifi_on".to_string(), "1".to_string());
    sync_softap_status_map(
        &ledger.current.softap,
        &mut ledger.softap_status,
        ledger.current.softap_clients.len(),
    );
}
