use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, Notify};
use tokio::task::JoinHandle;

use crate::error::{AppError, AppResult};
#[cfg(target_os = "linux")]
use crate::net::tailscale_netlink::open_netlink_route_socket;
use crate::net::util::{snapshot_tether_offload_and_disable, wait_wake_or_netlink, WakeOutcome};
use crate::shim_exec::BinRunner;

use super::{
    active_lan_ifaces, block_io, chain_counters, flush_chain_if_exists, ip_fam, parse_ip,
    read_offload, resolve_wan, validate_bypass_pref, validate_fwmark, validate_iface_name,
    validate_owner_id, validate_table_name,
};
pub use super::{BypassOwnerInfo, ClientRouteEntry, NetPlaneSnapshot};

pub use linklan_net::vpn_config::{TAILSCALE_PREF, VPN_PREF_RANGE};
pub const TAILSCALE_FWMARK: &str = "0x80000/0xff0000";
pub const CLIENT_POLICY_PREF_RANGE: RangeInclusive<u16> = 5300..=5399;
pub const CHAIN_FWD: &str = "LINKLAN_FWD";
pub const CHAIN_NAT: &str = "LINKLAN_NAT";
pub const CHAIN_V6_LEAK: &str = "LINKLAN_V6_LEAK";
pub const CHAIN_KILLSWITCH: &str = "LINKLAN_KILLSWITCH";
pub const WAN_CANDIDATES: &[&str] = &["ccmni0", "ccmni1", "wlan0", "eth0"];
pub const WAN_CANDIDATES_V6: &[&str] = &["ccmni1", "ccmni0", "wlan0", "eth0"];
pub const DEFAULT_RECONCILE_INTERVAL: Duration = Duration::from_secs(15);
pub const DEFAULT_IDLE_RECONCILE_INTERVAL: Duration = Duration::from_secs(300);
const OFFLOAD_BASE_REL: &str = "state/tether_offload_base";

#[derive(Default)]
pub(super) struct RoutingState {
    pub(super) lan_eth_enabled: bool,
    pub(super) offload_owners: BTreeSet<String>,
    pub(super) v6_leak_owners: BTreeSet<String>,
    pub(super) bypass_owners: BTreeMap<String, BypassOwnerInfo>,
    pub(super) client_routes: BTreeMap<String, ClientRouteEntry>,
    pub(super) kill_switch_enabled: bool,
    pub(super) active_vpns: BTreeSet<String>,
}

impl RoutingState {
    pub(super) fn has_active_vpn(&self) -> bool {
        !self.active_vpns.is_empty()
    }
}

#[derive(Clone)]
pub struct RoutingCoordinator {
    pub(super) runner: BinRunner,
    data_dir: PathBuf,
    apply_lock: Arc<Mutex<()>>,
    pub(super) state: Arc<Mutex<RoutingState>>,
    reconcile_active: Arc<AtomicBool>,
    reapply_pending: Arc<AtomicBool>,
    reconcile_wake: Arc<Notify>,
    reconcile_interval: Duration,
    idle_reconcile_interval: Duration,
}

impl RoutingCoordinator {
    pub fn new(runner: BinRunner, data_dir: PathBuf) -> Self {
        Self {
            runner,
            data_dir,
            apply_lock: Arc::new(Mutex::new(())),
            state: Arc::new(Mutex::new(RoutingState::default())),
            reconcile_active: Arc::new(AtomicBool::new(false)),
            reapply_pending: Arc::new(AtomicBool::new(false)),
            reconcile_wake: Arc::new(Notify::new()),
            reconcile_interval: DEFAULT_RECONCILE_INTERVAL,
            idle_reconcile_interval: DEFAULT_IDLE_RECONCILE_INTERVAL,
        }
    }

    pub fn with_reconcile_interval(mut self, interval: Duration) -> Self {
        let clamped = interval.max(Duration::from_millis(20));
        self.reconcile_interval = clamped;
        self.idle_reconcile_interval = clamped;
        self
    }

    pub fn with_idle_reconcile_interval(mut self, interval: Duration) -> Self {
        self.idle_reconcile_interval = interval.max(Duration::from_millis(20));
        self
    }

    pub async fn effective_reconcile_interval(&self) -> Duration {
        if self.state.lock().await.has_active_vpn() {
            self.reconcile_interval
        } else {
            self.idle_reconcile_interval
        }
    }

    pub async fn lan_interfaces(&self) -> Vec<String> {
        active_lan_ifaces(self.state.lock().await.lan_eth_enabled)
    }

    pub async fn apply_rules(&self) -> AppResult<()> {
        let _g = self.apply_lock.lock().await;
        self.apply_locked().await
    }

    pub fn set_reconcile_active(&self, active: bool) {
        self.reconcile_active.store(active, Ordering::Release);
        self.reconcile_wake.notify_one();
    }

    pub fn wake_reapply(&self) {
        self.reapply_pending.store(true, Ordering::Release);
        self.reconcile_wake.notify_one();
    }

    pub fn spawn_reconciler(&self) -> JoinHandle<()> {
        let this = self.clone();
        tokio::spawn(async move { this.reconciler_loop().await })
    }

    pub async fn set_lan_eth_enabled(&self, enabled: bool) -> AppResult<()> {
        let _g = self.apply_lock.lock().await;
        let prev = std::mem::replace(&mut self.state.lock().await.lan_eth_enabled, enabled);
        if prev != enabled {
            if let Err(e) = self.apply_locked().await {
                self.state.lock().await.lan_eth_enabled = prev;
                return Err(e);
            }
            self.reconcile_wake.notify_one();
        }
        Ok(())
    }

    pub async fn acquire_offload_bypass(&self, owner: &str) -> AppResult<()> {
        validate_owner_id(owner)?;
        let _g = self.apply_lock.lock().await;
        snapshot_tether_offload_and_disable(&self.runner, &self.data_dir).await?;
        self.state.lock().await.offload_owners.insert(owner.into());
        Ok(())
    }

    pub async fn release_offload_bypass(&self, owner: &str) -> AppResult<()> {
        validate_owner_id(owner)?;
        let _g = self.apply_lock.lock().await;
        let (had, empty) = {
            let mut st = self.state.lock().await;
            (
                st.offload_owners.remove(owner),
                st.offload_owners.is_empty(),
            )
        };
        if !empty {
            return Ok(());
        }
        if let Err(e) = self.restore_tether_offload_locked().await {
            if had {
                self.state.lock().await.offload_owners.insert(owner.into());
            }
            return Err(e);
        }
        Ok(())
    }

    async fn restore_tether_offload_locked(&self) -> AppResult<()> {
        let base = self.data_dir.join(OFFLOAD_BASE_REL);
        let pr = base.clone();
        if let Some(raw) = block_io(move || std::fs::read_to_string(pr).ok()).await? {
            let v = raw.trim();
            if v.is_empty() || v == "null" {
                self.runner
                    .run("settings", ["delete", "global", "tether_offload_disabled"])
                    .await
                    .map(|_| ())?;
            } else {
                self.runner
                    .run_ok("settings", ["put", "global", "tether_offload_disabled", v])
                    .await
                    .map(|_| ())?;
            }
            let _ = block_io(move || std::fs::remove_file(base)).await;
        }
        Ok(())
    }

    pub async fn set_v6_leak_guard(&self, owner: &str, enabled: bool) -> AppResult<()> {
        validate_owner_id(owner)?;
        let _g = self.apply_lock.lock().await;
        let (had, lan, active) = {
            let mut st = self.state.lock().await;
            let had = st.v6_leak_owners.contains(owner);
            if enabled {
                st.v6_leak_owners.insert(owner.into());
            } else {
                st.v6_leak_owners.remove(owner);
            }
            (
                had,
                active_lan_ifaces(st.lan_eth_enabled),
                !st.v6_leak_owners.is_empty(),
            )
        };
        if let Err(e) = self.sync_v6_leak(&lan, active).await {
            let mut st = self.state.lock().await;
            if had {
                st.v6_leak_owners.insert(owner.into());
            } else {
                st.v6_leak_owners.remove(owner);
            }
            return Err(e);
        }
        self.reconcile_wake.notify_one();
        Ok(())
    }

    pub async fn register_bypass_owner(&self, owner: &str, pref: u16, fw: &str) -> AppResult<()> {
        validate_owner_id(owner)?;
        validate_bypass_pref(pref)?;
        validate_fwmark(fw)?;
        let _g = self.apply_lock.lock().await;
        let mut st = self.state.lock().await;
        if let Some(c) = st
            .bypass_owners
            .values()
            .find(|v| v.pref == pref && v.owner != owner)
        {
            return Err(AppError::conflict(format!(
                "pref {pref} owned by {}",
                c.owner
            )));
        }
        let tunnel_iface = st
            .bypass_owners
            .get(owner)
            .and_then(|v| v.tunnel_iface.clone());
        let info = BypassOwnerInfo {
            owner: owner.into(),
            pref,
            fwmark: fw.into(),
            tunnel_iface,
        };
        st.bypass_owners.insert(owner.into(), info);
        self.reconcile_wake.notify_one();
        Ok(())
    }

    pub async fn set_owner_tunnel_iface(&self, owner: &str, iface: Option<&str>) -> AppResult<()> {
        validate_owner_id(owner)?;
        if let Some(n) = iface {
            validate_iface_name(n)?;
        }
        let _g = self.apply_lock.lock().await;
        let mut st = self.state.lock().await;
        let e = st
            .bypass_owners
            .get_mut(owner)
            .ok_or_else(|| AppError::not_found(format!("owner {owner} not registered")))?;
        e.tunnel_iface = iface.map(str::to_string);
        self.reconcile_wake.notify_one();
        Ok(())
    }

    pub async fn unregister_bypass_owner(&self, owner: &str) -> AppResult<()> {
        validate_owner_id(owner)?;
        let _g = self.apply_lock.lock().await;
        let Some(info) = self.state.lock().await.bypass_owners.remove(owner) else {
            return Ok(());
        };
        self.cleanup_pref_rules(info.pref, &info.fwmark).await;
        let (lan, owners) = {
            let st = self.state.lock().await;
            (
                active_lan_ifaces(st.lan_eth_enabled),
                st.bypass_owners.values().cloned().collect::<Vec<_>>(),
            )
        };
        let res = self.sync_tunnel_chains(&lan, &owners).await;
        self.reconcile_wake.notify_one();
        res
    }

    pub async fn set_client_route(&self, ip: &str, table: &str) -> AppResult<u16> {
        let addr = parse_ip(ip, true)?;
        validate_table_name(table)?;
        let (canon, fam) = (addr.to_string(), if addr.is_ipv4() { "-4" } else { "-6" });
        let _g = self.apply_lock.lock().await;
        let (pref, prev) = {
            let st = self.state.lock().await;
            if let Some(ex) = st.client_routes.get(&canon) {
                (ex.pref, Some(ex.clone()))
            } else {
                let used: BTreeSet<u16> = st.client_routes.values().map(|e| e.pref).collect();
                let slot = CLIENT_POLICY_PREF_RANGE
                    .clone()
                    .find(|p| !used.contains(p))
                    .ok_or_else(|| AppError::conflict("client policy pref range exhausted"))?;
                (slot, None)
            }
        };
        if let Some(old) = prev.as_ref().filter(|o| o.table != table) {
            self.del_client_rule(fam, old.pref, &canon, &old.table)
                .await;
        }
        if let Err(e) = self.ensure_client_rule(fam, pref, &canon, table).await {
            if let Some(old) = prev.filter(|o| o.table != table) {
                let _ = self
                    .ensure_client_rule(fam, old.pref, &canon, &old.table)
                    .await;
            }
            return Err(e);
        }
        let ent = ClientRouteEntry {
            ip: canon.clone(),
            table: table.into(),
            pref,
        };
        self.state.lock().await.client_routes.insert(canon, ent);
        self.reconcile_wake.notify_one();
        Ok(pref)
    }

    pub async fn clear_client_route(&self, ip: &str) -> AppResult<()> {
        let addr = parse_ip(ip, false)?;
        let (canon, fam) = (addr.to_string(), if addr.is_ipv4() { "-4" } else { "-6" });
        let _g = self.apply_lock.lock().await;
        if let Some(e) = self.state.lock().await.client_routes.remove(&canon) {
            self.del_client_rule(fam, e.pref, &canon, &e.table).await;
            self.reconcile_wake.notify_one();
        }
        Ok(())
    }

    pub async fn offload_owners(&self) -> Vec<String> {
        self.state
            .lock()
            .await
            .offload_owners
            .iter()
            .cloned()
            .collect()
    }

    pub async fn active_wan_table(&self) -> Option<String> {
        let eth = self.state.lock().await.lan_eth_enabled;
        resolve_wan(&self.runner, "-4", eth).await
    }

    pub async fn kill_switch_enabled(&self) -> bool {
        self.state.lock().await.kill_switch_enabled
    }

    pub async fn set_kill_switch(&self, enabled: bool) -> AppResult<bool> {
        let _g = self.apply_lock.lock().await;
        let (prev, lan, block_direct) = {
            let mut st = self.state.lock().await;
            let prev = st.kill_switch_enabled;
            st.kill_switch_enabled = enabled;
            (
                prev,
                active_lan_ifaces(st.lan_eth_enabled),
                st.kill_switch_enabled && st.active_vpns.is_empty(),
            )
        };
        if let Err(e) = self.sync_kill_switch(&lan, block_direct).await {
            self.state.lock().await.kill_switch_enabled = prev;
            return Err(e);
        }
        if enabled {
            self.set_reconcile_active(true);
        } else {
            self.reconcile_wake.notify_one();
        }
        Ok(enabled)
    }

    pub async fn set_vpn_active(&self, owner: &str, active: bool) -> AppResult<()> {
        validate_owner_id(owner)?;
        let _g = self.apply_lock.lock().await;
        let (lan, block_direct) = {
            let mut st = self.state.lock().await;
            if active {
                st.active_vpns.insert(owner.to_string());
            } else {
                st.active_vpns.remove(owner);
            }
            (
                active_lan_ifaces(st.lan_eth_enabled),
                st.kill_switch_enabled && st.active_vpns.is_empty(),
            )
        };
        let res = self.sync_kill_switch(&lan, block_direct).await;
        self.reconcile_wake.notify_one();
        res
    }

    pub async fn teardown_all(&self) -> AppResult<()> {
        let _g = self.apply_lock.lock().await;
        let (owners, clients, had_offload) = {
            let mut st = self.state.lock().await;
            let had_offload = !st.offload_owners.is_empty();
            st.offload_owners.clear();
            st.v6_leak_owners.clear();
            st.kill_switch_enabled = false;
            st.active_vpns.clear();
            (
                std::mem::take(&mut st.bypass_owners)
                    .into_values()
                    .collect::<Vec<_>>(),
                std::mem::take(&mut st.client_routes)
                    .into_values()
                    .collect::<Vec<_>>(),
                had_offload,
            )
        };
        if had_offload {
            let _ = self.restore_tether_offload_locked().await;
        }
        for o in &owners {
            self.cleanup_pref_rules(o.pref, &o.fwmark).await;
        }
        for c in &clients {
            self.del_client_rule(ip_fam(&c.ip), c.pref, &c.ip, &c.table)
                .await;
        }
        for (t, tbl, ch) in [
            ("iptables", None, CHAIN_FWD),
            ("iptables", Some("nat"), CHAIN_NAT),
            ("iptables", None, CHAIN_KILLSWITCH),
            ("ip6tables", None, CHAIN_V6_LEAK),
            ("ip6tables", None, CHAIN_KILLSWITCH),
        ] {
            flush_chain_if_exists(&self.runner, t, tbl, ch).await;
        }
        self.reconcile_wake.notify_one();
        Ok(())
    }

    pub async fn inspect_net_plane(&self) -> NetPlaneSnapshot {
        let eth = self.state.lock().await.lan_eth_enabled;
        let (v4, v6, off, cnt) = tokio::join!(
            resolve_wan(&self.runner, "-4", eth),
            resolve_wan(&self.runner, "-6", eth),
            read_offload(&self.runner),
            chain_counters(&self.runner),
        );
        let st = self.state.lock().await;
        NetPlaneSnapshot {
            ipv4_wan_table: v4,
            ipv6_wan_table: v6,
            offload_disabled: off,
            offload_owners: st.offload_owners.iter().cloned().collect(),
            v6_leak_owners: st.v6_leak_owners.iter().cloned().collect(),
            lan_interfaces: active_lan_ifaces(st.lan_eth_enabled),
            registered_vpns: st.bypass_owners.values().cloned().collect(),
            client_routes: st.client_routes.values().cloned().collect(),
            chain_counters: cnt,
        }
    }

    async fn reconciler_loop(&self) {
        #[cfg(target_os = "linux")]
        let netlink_fd = open_netlink_route_socket();
        loop {
            if !self.reconcile_active.load(Ordering::Acquire)
                && !self.reapply_pending.load(Ordering::Acquire)
            {
                self.reconcile_wake.notified().await;
                continue;
            }
            let mut forced = self.reapply_pending.swap(false, Ordering::AcqRel);
            if !forced {
                let interval = self.effective_reconcile_interval().await;
                let outcome = wait_wake_or_netlink(
                    &self.reconcile_wake,
                    #[cfg(target_os = "linux")]
                    netlink_fd.as_ref(),
                    interval,
                )
                .await;
                if outcome == WakeOutcome::Notified {
                    if self.reapply_pending.swap(false, Ordering::AcqRel) {
                        forced = true;
                    } else {
                        continue;
                    }
                }
                if !forced && !self.reconcile_active.load(Ordering::Acquire) {
                    continue;
                }
            }
            let _ = self.apply_rules().await;
        }
    }
}
