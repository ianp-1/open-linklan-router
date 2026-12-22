pub mod diag;
pub mod exec;
pub mod ledger;
pub mod net;
pub mod softap;
pub mod wan;
pub mod wan_bridge;

pub use exec::execute_shim;
pub(crate) use ledger::acquire_lock;
pub use ledger::{
    install_shims, install_shims_with_paths, install_shims_with_softap_xml, sim_slot_sidecar_path,
    write_atomic_bytes, BaselineDiff, LedgerSnapshot, ShimInvocation, ShimLedger, ShimOutput,
    SoftApClient, TableState, TailscaleLedger, MAX_SHIM_INVOCATIONS, SHIM_TOOLS,
};
pub use softap::{
    parse_softap_xml_into, sync_softap_status_map, write_dnsmasq_leases_atomic,
    write_softap_xml_atomic, SoftApLedger,
};
pub use wan::{
    apply_ap_channel, connect_wifi, default_scan_results, sync_wan_network_state, SimWanState,
    SimWifiAp, SimWifiConnected, SimWifiNetwork, SimWifiNetworkView, CELLULAR_DEFAULT_IFACE,
    ETH_IFACE, SCORE_WIFI_DEFAULT, WIFI_IFACE,
};
