use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use crate::config::write_json_atomic;
use crate::error::{AppError, AppResult};
use crate::net::util::load_json_or_default;
use crate::types::{ClientVpnPolicyEntry, VpnPolicyTarget};

use super::routing::RoutingCoordinator;
pub use super::wireguard::{
    WireGuardBackend, WG_BYPASS_FWMARK, WG_BYPASS_PREF, WG_DEFAULT_ID, WG_DEFAULT_IFACE,
    WG_ROUTE_TABLE,
};
use super::{validate_bypass_pref, validate_iface_name, validate_owner_id};
pub use linklan_net::vpn_config::WireGuardConfig;
pub use linklan_types::net_plane::VpnStatus;

pub const TAILSCALE_ROUTE_TABLE: &str = "52";

pub type VpnFuture<'a, T> = Pin<Box<dyn Future<Output = AppResult<T>> + Send + 'a>>;

pub trait VpnBackend: Send + Sync {
    fn id(&self) -> &str;
    fn kind(&self) -> &str;
    fn tunnel_iface(&self) -> &str;
    fn bypass_pref(&self) -> u16;
    fn bypass_fwmark(&self) -> &str;
    fn start(&self) -> VpnFuture<'_, VpnStatus>;
    fn stop(&self) -> VpnFuture<'_, VpnStatus>;
    fn status(&self) -> VpnFuture<'_, VpnStatus>;
}

#[derive(Clone, Default)]
pub struct VpnRegistry {
    backends: Arc<RwLock<BTreeMap<String, Arc<dyn VpnBackend>>>>,
}

impl VpnRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, b: Arc<dyn VpnBackend>) -> AppResult<()> {
        let id = b.id().to_string();
        validate_owner_id(&id)?;
        validate_bypass_pref(b.bypass_pref())?;
        validate_iface_name(b.tunnel_iface())?;
        let mut m = self
            .backends
            .write()
            .map_err(|_| AppError::internal("vpn registry poisoned"))?;
        if m.contains_key(&id) {
            return Err(AppError::conflict(format!(
                "vpn backend {id} already registered"
            )));
        }
        if let Some(o) = m.values().find(|x| x.bypass_pref() == b.bypass_pref()) {
            return Err(AppError::conflict(format!(
                "bypass pref {} already claimed by {}",
                b.bypass_pref(),
                o.id()
            )));
        }
        m.insert(id, b);
        Ok(())
    }

    pub fn unregister(&self, id: &str) -> Option<Arc<dyn VpnBackend>> {
        self.backends.write().ok()?.remove(id)
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn VpnBackend>> {
        self.backends.read().ok()?.get(id).cloned()
    }

    pub fn list(&self) -> Vec<Arc<dyn VpnBackend>> {
        self.backends
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default()
    }

    pub async fn statuses(&self) -> Vec<VpnStatus> {
        let mut out = Vec::new();
        for b in self.list() {
            if let Ok(s) = b.status().await {
                out.push(s);
            }
        }
        out
    }

    pub async fn stop_all(&self) -> Vec<(String, AppResult<VpnStatus>)> {
        let mut out = Vec::new();
        for b in self.list() {
            out.push((b.id().to_string(), b.stop().await));
        }
        out
    }
}

#[derive(Clone)]
pub struct ClientVpnPolicyStore {
    path: PathBuf,
    entries: Arc<tokio::sync::Mutex<BTreeMap<String, ClientVpnPolicyEntry>>>,
}

impl ClientVpnPolicyStore {
    pub fn new(data_dir: PathBuf) -> Self {
        let path = data_dir.join("state/vpn_client_policies.json");
        let loaded: Vec<ClientVpnPolicyEntry> = load_json_or_default(&path);
        let map = loaded
            .into_iter()
            .map(|e| (policy_key(&e.client_id, e.mac.as_deref()), e))
            .collect();
        Self {
            path,
            entries: Arc::new(tokio::sync::Mutex::new(map)),
        }
    }

    pub async fn list(&self) -> Vec<ClientVpnPolicyEntry> {
        self.entries.lock().await.values().cloned().collect()
    }

    pub async fn set_policy(
        &self,
        routing: &RoutingCoordinator,
        client_id: String,
        mac: Option<String>,
        ip: Option<String>,
        policy: VpnPolicyTarget,
    ) -> AppResult<ClientVpnPolicyEntry> {
        let key = policy_key(&client_id, mac.as_deref());
        let resolved_table = resolve_policy_table(routing, policy).await;

        let mut pref = None;
        if let Some(ref ip_str) = ip {
            if let Some(ref tbl) = resolved_table {
                pref = Some(routing.set_client_route(ip_str, tbl).await?);
            } else {
                routing.clear_client_route(ip_str).await?;
            }
        }

        let entry = ClientVpnPolicyEntry {
            client_id,
            mac: mac.map(|m| m.to_ascii_lowercase()),
            ip,
            policy,
            table: resolved_table,
            pref,
        };

        let snapshot = {
            let mut guard = self.entries.lock().await;
            if policy == VpnPolicyTarget::Default {
                if let Some(old_ip) = guard.remove(&key).and_then(|old| old.ip) {
                    let _ = routing.clear_client_route(&old_ip).await;
                }
            } else {
                if let Some(old_ip) = guard
                    .get(&key)
                    .filter(|old| old.ip != entry.ip)
                    .and_then(|old| old.ip.as_deref())
                {
                    let _ = routing.clear_client_route(old_ip).await;
                }
                guard.insert(key, entry.clone());
            }
            guard.values().cloned().collect::<Vec<_>>()
        };
        write_json_atomic(self.path.clone(), &snapshot, 0o600).await?;
        Ok(entry)
    }

    pub async fn reconcile_for_clients(
        &self,
        routing: &RoutingCoordinator,
        mac_to_ip: &BTreeMap<String, String>,
    ) {
        let mut guard = self.entries.lock().await;
        let mut changed = false;
        for entry in guard.values_mut() {
            let Some(new_ip) = entry
                .mac
                .as_deref()
                .and_then(|m| mac_to_ip.get(&m.to_ascii_lowercase()))
            else {
                continue;
            };
            let Some(tbl) = resolve_policy_table(routing, entry.policy).await else {
                continue;
            };
            if entry.ip.as_deref() != Some(new_ip.as_str())
                || entry.table.as_deref() != Some(tbl.as_str())
            {
                if let Some(old_ip) = entry.ip.as_ref().filter(|o| *o != new_ip) {
                    let _ = routing.clear_client_route(old_ip).await;
                }
                if let Ok(pref) = routing.set_client_route(new_ip, &tbl).await {
                    entry.ip = Some(new_ip.clone());
                    entry.table = Some(tbl);
                    entry.pref = Some(pref);
                    changed = true;
                }
            }
        }
        if changed {
            let snap: Vec<ClientVpnPolicyEntry> = guard.values().cloned().collect();
            drop(guard);
            let _ = write_json_atomic(self.path.clone(), &snap, 0o600).await;
        }
    }
}

async fn resolve_policy_table(
    routing: &RoutingCoordinator,
    policy: VpnPolicyTarget,
) -> Option<String> {
    match policy {
        VpnPolicyTarget::Default => None,
        VpnPolicyTarget::Wireguard => Some(WG_ROUTE_TABLE.to_string()),
        VpnPolicyTarget::Tailscale => Some(TAILSCALE_ROUTE_TABLE.to_string()),
        VpnPolicyTarget::Direct => Some(
            routing
                .active_wan_table()
                .await
                .unwrap_or_else(|| "ccmni0".to_string()),
        ),
    }
}

fn policy_key(client_id: &str, mac: Option<&str>) -> String {
    if let Some(m) = mac.map(str::trim).filter(|s| !s.is_empty()) {
        format!("mac:{}", m.to_ascii_lowercase())
    } else {
        format!("id:{}", client_id.trim())
    }
}
