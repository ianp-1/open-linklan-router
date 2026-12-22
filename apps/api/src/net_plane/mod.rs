pub mod dns_coord;
pub mod routing;
mod routing_ops;
pub mod vpn;
mod wireguard;

pub use dns_coord::{DnsCoordSnapshot, DnsCoordinator, DnsOwner, CHAIN_DNS};
pub use linklan_net::vpn_config::{
    is_allowed_wan_table, is_safe_token, validate_bypass_pref, validate_fwmark,
    validate_iface_name, validate_owner_id, validate_table_name, TAILSCALE_PREF, VPN_PREF_RANGE,
};
pub use linklan_types::net_plane::{BypassOwnerInfo, ClientRouteEntry, NetPlaneSnapshot};
pub use routing::{
    RoutingCoordinator, CHAIN_FWD, CHAIN_KILLSWITCH, CHAIN_NAT, CHAIN_V6_LEAK,
    CLIENT_POLICY_PREF_RANGE, TAILSCALE_FWMARK, WAN_CANDIDATES, WAN_CANDIDATES_V6,
};
pub use vpn::{
    ClientVpnPolicyStore, VpnBackend, VpnFuture, VpnRegistry, VpnStatus, WireGuardConfig,
    TAILSCALE_ROUTE_TABLE,
};
pub use wireguard::{
    WireGuardBackend, WG_BYPASS_FWMARK, WG_BYPASS_PREF, WG_DEFAULT_ID, WG_DEFAULT_IFACE,
    WG_ROUTE_TABLE,
};

use std::collections::BTreeSet;
use std::net::IpAddr;

use crate::error::{AppError, AppResult};
pub(crate) use crate::net::firewall::{
    ensure_chain_jump_for as ensure_chain_jump, flush_chain_if_exists, pair_rule,
};
pub(crate) use crate::net::tailscale_rules::read_offload_disabled as read_offload;
pub(crate) use crate::net::util::{
    block_io, cleanup_fwmark_bypass, normalize_ws, reconcile_fwmark_bypass,
    resolve_wan_table as resolve_wan,
};
use crate::redact::LogRedactor;
use crate::shim_exec::BinRunner;

pub(crate) fn active_lan_ifaces(eth_enabled: bool) -> Vec<String> {
    crate::net::util::lan_ifaces(eth_enabled)
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

pub(crate) async fn chain_counters(r: &BinRunner) -> Vec<String> {
    let mut out = Vec::new();
    for (t, a) in [
        ("iptables", vec!["-w", "5", "-v", "-L"]),
        (
            "iptables",
            vec!["-w", "5", "-t", "nat", "-v", "-L", CHAIN_NAT],
        ),
        ("ip6tables", vec!["-w", "5", "-v", "-L", CHAIN_V6_LEAK]),
    ] {
        if let Ok(s) = r.run_ok(t, a).await {
            out.extend(
                s.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(LogRedactor::redact),
            );
        }
    }
    out
}

pub(crate) fn collect_tables(rules: &str, prefix: &str, out: &mut BTreeSet<String>) {
    for l in rules.lines() {
        if let Some(t) = normalize_ws(l)
            .strip_prefix(prefix)
            .filter(|t| is_safe_token(t))
        {
            out.insert(t.into());
        }
    }
}

pub(crate) fn parse_ip(ip: &str, no_unspec: bool) -> AppResult<IpAddr> {
    let a: IpAddr = ip
        .trim()
        .parse()
        .map_err(|_| AppError::bad_request("invalid client IP"))?;
    if no_unspec && a.is_unspecified() {
        return Err(AppError::bad_request("client IP cannot be unspecified"));
    }
    Ok(a)
}

pub(crate) fn ip_fam(ip: &str) -> &'static str {
    if ip.parse::<IpAddr>().is_ok_and(|a| a.is_ipv4()) {
        "-4"
    } else {
        "-6"
    }
}

#[cfg(test)]
mod tests;
