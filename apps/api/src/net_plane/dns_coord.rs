use std::sync::Arc;

use tokio::sync::Mutex;

use crate::error::{AppError, AppResult};
use crate::net::firewall::ensure_rule;
use crate::shim_exec::BinRunner;
pub use linklan_types::net_plane::{DnsCoordSnapshot, DnsOwner};

use super::{active_lan_ifaces, ensure_chain_jump, flush_chain_if_exists, validate_owner_id};

pub const CHAIN_DNS: &str = "LINKLAN_DNS";

fn validate_dns_owner(owner: &DnsOwner) -> AppResult<()> {
    match owner {
        DnsOwner::Stock => Ok(()),
        DnsOwner::Doh { port } => validate_dns_port(*port),
        DnsOwner::VpnDns { backend: id, port } | DnsOwner::Plugin { id, port } => {
            validate_owner_id(id)?;
            validate_dns_port(*port)
        }
    }
}

#[derive(Clone)]
struct DnsCoordState {
    desired_owner: DnsOwner,
    captive_bypass: bool,
    lan_eth_enabled: bool,
}

#[derive(Clone)]
pub struct DnsCoordinator {
    runner: BinRunner,
    apply_lock: Arc<Mutex<()>>,
    state: Arc<Mutex<DnsCoordState>>,
}

impl DnsCoordinator {
    pub fn new(runner: BinRunner) -> Self {
        Self {
            runner,
            apply_lock: Arc::new(Mutex::new(())),
            state: Arc::new(Mutex::new(DnsCoordState {
                desired_owner: DnsOwner::Stock,
                captive_bypass: false,
                lan_eth_enabled: false,
            })),
        }
    }

    async fn apply_transition(
        &self,
        mutate: impl FnOnce(&mut DnsCoordState) -> bool + Send,
    ) -> AppResult<DnsCoordSnapshot> {
        let _guard = self.apply_lock.lock().await;
        let (prev, next, changed) = {
            let mut st = self.state.lock().await;
            let prev = st.clone();
            let changed = mutate(&mut st);
            (prev, st.clone(), changed)
        };
        let lan_ifaces = active_lan_ifaces(next.lan_eth_enabled);
        if changed {
            if let Err(e) = self
                .reconcile_locked(&next.desired_owner, next.captive_bypass, &lan_ifaces)
                .await
            {
                *self.state.lock().await = prev;
                return Err(e);
            }
        }
        Ok(snapshot_from(
            &next.desired_owner,
            next.captive_bypass,
            lan_ifaces,
        ))
    }

    pub async fn set_owner(&self, owner: DnsOwner) -> AppResult<DnsCoordSnapshot> {
        validate_dns_owner(&owner)?;
        self.apply_transition(move |st| {
            st.desired_owner = owner;
            true
        })
        .await
    }

    pub async fn set_captive_bypass(&self, enabled: bool) -> AppResult<DnsCoordSnapshot> {
        self.apply_transition(move |st| {
            st.captive_bypass = enabled;
            true
        })
        .await
    }

    pub async fn set_lan_eth_enabled(&self, enabled: bool) -> AppResult<DnsCoordSnapshot> {
        self.apply_transition(move |st| {
            std::mem::replace(&mut st.lan_eth_enabled, enabled) != enabled
        })
        .await
    }

    pub async fn desired_owner(&self) -> DnsOwner {
        self.state.lock().await.desired_owner.clone()
    }

    pub async fn captive_bypass(&self) -> bool {
        self.state.lock().await.captive_bypass
    }

    pub async fn snapshot(&self) -> DnsCoordSnapshot {
        let st = self.state.lock().await;
        snapshot_from(
            &st.desired_owner,
            st.captive_bypass,
            active_lan_ifaces(st.lan_eth_enabled),
        )
    }

    async fn reconcile_locked(
        &self,
        owner: &DnsOwner,
        captive_bypass: bool,
        lan_ifaces: &[String],
    ) -> AppResult<()> {
        let effective_port = (!captive_bypass).then(|| owner.redirect_port()).flatten();
        // Kernel 4.14.186 omits ip6table_nat; IPv6 DNS guard lives solely in the filter table.
        for (tool, table) in [
            ("iptables", Some("nat")),
            ("iptables", None),
            ("ip6tables", None),
        ] {
            flush_chain_if_exists(&self.runner, tool, table, CHAIN_DNS).await;
        }
        let Some(port) = effective_port else {
            return Ok(());
        };
        let port_str = port.to_string();
        for (tool, table, parent) in [
            ("iptables", Some("nat"), "PREROUTING"),
            ("iptables", None, "INPUT"),
            ("ip6tables", None, "FORWARD"),
        ] {
            ensure_chain_jump(&self.runner, tool, table, parent, CHAIN_DNS).await?;
        }
        for lan in lan_ifaces {
            for proto in ["udp", "tcp"] {
                ensure_rule(
                    &self.runner,
                    "iptables",
                    Some("nat"),
                    &[
                        CHAIN_DNS,
                        "-i",
                        lan,
                        "-p",
                        proto,
                        "--dport",
                        "53",
                        "-j",
                        "REDIRECT",
                        "--to-ports",
                        &port_str,
                    ],
                    false,
                )
                .await?;
                ensure_rule(
                    &self.runner,
                    "ip6tables",
                    None,
                    &[
                        CHAIN_DNS, "-i", lan, "-p", proto, "--dport", "53", "-j", "DROP",
                    ],
                    false,
                )
                .await?;
            }
        }
        for iface in lan_ifaces.iter().map(String::as_str).chain(["lo"]) {
            for proto in ["udp", "tcp"] {
                ensure_rule(
                    &self.runner,
                    "iptables",
                    None,
                    &[
                        CHAIN_DNS, "-i", iface, "-p", proto, "--dport", &port_str, "-j", "ACCEPT",
                    ],
                    false,
                )
                .await?;
            }
        }
        Ok(())
    }
}

fn snapshot_from(
    owner: &DnsOwner,
    captive_bypass: bool,
    lan_interfaces: Vec<String>,
) -> DnsCoordSnapshot {
    DnsCoordSnapshot {
        desired_owner: owner.clone(),
        effective_owner: if captive_bypass {
            DnsOwner::Stock
        } else {
            owner.clone()
        },
        captive_bypass,
        lan_interfaces,
    }
}

fn validate_dns_port(port: u16) -> AppResult<()> {
    if port < 1024 {
        Err(AppError::bad_request(format!(
            "dns redirect port {port} must be in 1024..=65535"
        )))
    } else {
        Ok(())
    }
}
