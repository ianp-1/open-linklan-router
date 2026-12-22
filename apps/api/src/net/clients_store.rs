use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::config::write_json_atomic;
use crate::error::{AppError, AppResult};
use crate::net::client_acct::{AcctState, BLOCK_CHAIN};
use crate::net::client_identity::is_allowed_icon;
use crate::net::clients_parse::{parse_network_stack_dhcp, ParsedLeases, PrevSample};
use crate::net::firewall::{ensure_chain_jump, ensure_rule, remove_chain_if_empty, remove_rule};
use crate::net::util::load_json_or_default;
use crate::shim_exec::BinRunner;
use crate::types::{ClientCategory, ConnectedClient, UpdateClientRequest};

const NETSTACK_MIN_SYNC_SECS: u64 = 3;
const NETSTACK_REFRESH_SECS: u64 = 30;
pub(super) const MAX_TRACKED_CLIENTS: usize = 256;
pub(super) const CLIENT_STALE_TTL_SECS: u64 = 86_400;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct BlockedClientRecord {
    pub(super) ip: String,
    pub(super) mac: String,
    pub(super) interface: String,
    pub(super) snapshot: ConnectedClient,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct ClientOverride {
    pub(super) name: Option<String>,
    pub(super) category: Option<ClientCategory>,
    pub(super) icon: Option<String>,
    #[serde(default)]
    pub(super) rate_limit_mbps: Option<u32>,
}

#[derive(Debug, Clone)]
pub(super) struct KnownClient {
    pub(super) ip: String,
    pub(super) mac: String,
    pub(super) interface: String,
    pub(super) last_seen_s: u64,
    pub(super) snapshot: ConnectedClient,
}

#[derive(Debug, Clone)]
pub(super) struct CandidateClient {
    pub(super) id: String,
    pub(super) interface: String,
    pub(super) mac: String,
    pub(super) ip: String,
    pub(super) dhcp_hostname: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct ClientsInner {
    pub(super) known: HashMap<String, KnownClient>,
    pub(super) blocked: HashMap<String, BlockedClientRecord>,
    pub(super) overrides: HashMap<String, ClientOverride>,
    pub(super) prev_bytes: HashMap<String, PrevSample>,
    pub(super) first_seen: HashMap<String, u64>,
    pub(super) acct: AcctState,
    pub(super) cached_netstack_leases: ParsedLeases,
    pub(super) last_netstack_sync: Option<u64>,
}

impl ClientsInner {
    pub(super) fn find_client_meta(
        &self,
        id: &str,
    ) -> Option<(String, String, String, ConnectedClient)> {
        self.known
            .get(id)
            .map(|k| {
                (
                    k.ip.clone(),
                    k.mac.clone(),
                    k.interface.clone(),
                    k.snapshot.clone(),
                )
            })
            .or_else(|| {
                self.blocked.get(id).map(|r| {
                    (
                        r.ip.clone(),
                        r.mac.clone(),
                        r.interface.clone(),
                        r.snapshot.clone(),
                    )
                })
            })
    }

    pub(super) fn prune_stale_clients(&mut self, now_s: u64, active_ids: &HashSet<String>) {
        self.known.retain(|id, k| {
            active_ids.contains(id)
                || self.blocked.contains_key(id)
                || now_s.saturating_sub(k.last_seen_s) < CLIENT_STALE_TTL_SECS
        });
        if self.known.len() > MAX_TRACKED_CLIENTS {
            let mut evictable: Vec<(String, u64)> = self
                .known
                .iter()
                .filter(|(id, _)| !active_ids.contains(*id) && !self.blocked.contains_key(*id))
                .map(|(id, k)| (id.clone(), k.last_seen_s))
                .collect();
            evictable.sort_by_key(|(_, seen)| *seen);
            let to_remove = self.known.len() - MAX_TRACKED_CLIENTS;
            for (id, _) in evictable.into_iter().take(to_remove) {
                self.known.remove(&id);
            }
        }
        self.prev_bytes
            .retain(|id, _| self.known.contains_key(id) || active_ids.contains(id));
        self.first_seen
            .retain(|id, _| self.known.contains_key(id) || active_ids.contains(id));
    }
}

pub(super) fn lookup_dhcp_hostname(leases: &ParsedLeases, mac: &str, ip: &str) -> Option<String> {
    leases
        .by_mac
        .get(mac)
        .and_then(|l| l.hostname.clone())
        .or_else(|| leases.name_by_ip.get(ip).cloned())
}

pub(super) fn load_inner(data_dir: &Path) -> ClientsInner {
    ClientsInner {
        blocked: load_json_or_default(&data_dir.join("state/blocked_clients.json")),
        overrides: load_json_or_default(&data_dir.join("state/client_overrides.json")),
        ..Default::default()
    }
}

pub(super) async fn sync_netstack_leases(
    runner: &BinRunner,
    inner: &Mutex<ClientsInner>,
    candidates: &mut [CandidateClient],
    leases: &mut ParsedLeases,
    now_s: u64,
) {
    let need_sync = {
        let guard = inner.lock().await;
        let missing_name = candidates.iter().any(|c| {
            guard
                .cached_netstack_leases
                .by_mac
                .get(&c.mac)
                .and_then(|l| l.hostname.as_ref())
                .is_none()
                && !guard.cached_netstack_leases.name_by_ip.contains_key(&c.ip)
        });
        match guard.last_netstack_sync {
            None => true,
            Some(last) => {
                let age = now_s.saturating_sub(last);
                age >= NETSTACK_REFRESH_SECS || (missing_name && age >= NETSTACK_MIN_SYNC_SECS)
            }
        }
    };
    if need_sync {
        let ns_raw = runner
            .run_ok("dumpsys", ["network_stack"])
            .await
            .unwrap_or_default();
        let parsed = parse_network_stack_dhcp(&ns_raw);
        let mut guard = inner.lock().await;
        guard.cached_netstack_leases = parsed;
        guard.last_netstack_sync = Some(now_s);
    }
    let guard = inner.lock().await;
    leases.by_mac = guard.cached_netstack_leases.by_mac.clone();
    leases.name_by_ip = guard.cached_netstack_leases.name_by_ip.clone();
    for c in candidates {
        if c.ip == "0.0.0.0" {
            if let Some(l) = leases.by_mac.get(&c.mac) {
                c.ip = l.ip.clone();
            }
        }
        if c.dhcp_hostname.is_none() {
            c.dhcp_hostname = lookup_dhcp_hostname(leases, &c.mac, &c.ip);
        }
    }
}

pub(super) struct OverrideUpdateOutcome {
    pub(super) reset: bool,
    pub(super) ip: Option<String>,
    pub(super) rate_limit_change: Option<Option<u32>>,
}

pub(super) async fn update_override(
    inner: &Mutex<ClientsInner>,
    data_dir: &Path,
    id: &str,
    req: UpdateClientRequest,
) -> AppResult<OverrideUpdateOutcome> {
    let Some((client_ip, _, _, _)) = inner.lock().await.find_client_meta(id) else {
        return Err(AppError::not_found(format!("client {id} not found")));
    };
    let client_ip = Some(client_ip);

    let next_name = match req.name {
        Some(raw) => {
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() || trimmed.chars().count() > 64 {
                return Err(AppError::bad_request(
                    "client name must be 1..=64 characters",
                ));
            }
            if trimmed.chars().any(char::is_control) {
                return Err(AppError::bad_request(
                    "client name must not contain control characters",
                ));
            }
            Some(trimmed)
        }
        None => None,
    };
    let next_icon = match req.icon {
        Some(raw) => {
            let trimmed = raw.trim().to_string();
            if !is_allowed_icon(&trimmed) {
                return Err(AppError::bad_request(format!(
                    "unsupported icon: {trimmed}"
                )));
            }
            Some(trimmed)
        }
        None => None,
    };
    let rate_limit_change = match req.rate_limit_mbps {
        Some(raw) => Some(crate::net::qos::normalize_rate_limit(Some(raw))?),
        None => None,
    };

    let reset = req.reset;
    let overrides_snapshot = {
        let mut guard = inner.lock().await;
        if reset {
            guard.overrides.remove(id);
        } else {
            let entry = guard.overrides.entry(id.to_string()).or_default();
            if next_name.is_some() {
                entry.name = next_name;
            }
            if req.category.is_some() {
                entry.category = req.category;
            }
            if next_icon.is_some() {
                entry.icon = next_icon;
            }
            if let Some(rl) = rate_limit_change {
                entry.rate_limit_mbps = rl;
            }
        }
        guard.overrides.clone()
    };

    write_json_atomic(
        data_dir.join("state/client_overrides.json"),
        &overrides_snapshot,
        0o600,
    )
    .await?;
    Ok(OverrideUpdateOutcome {
        reset,
        ip: client_ip,
        rate_limit_change: if reset { Some(None) } else { rate_limit_change },
    })
}

pub(super) async fn set_blocked(
    runner: &BinRunner,
    hostapd_ctrl_dir: &str,
    inner: &Mutex<ClientsInner>,
    data_dir: &Path,
    id: &str,
    blocked: bool,
) -> AppResult<ConnectedClient> {
    let Some((ip, mac, interface, mut snapshot)) = inner.lock().await.find_client_meta(id) else {
        return Err(AppError::not_found(format!("client {id} not found")));
    };
    let has_valid_ip = ip != "0.0.0.0" && ip.parse::<std::net::IpAddr>().is_ok();
    if blocked {
        if has_valid_ip {
            ensure_chain_jump(runner, "FORWARD", BLOCK_CHAIN).await?;
            ensure_rule(
                runner,
                "iptables",
                None,
                &[BLOCK_CHAIN, "-s", &ip, "-j", "DROP"],
                false,
            )
            .await?;
        }
        if interface == "ap0" {
            let _ = runner
                .run(
                    "hostapd_cli",
                    ["-p", hostapd_ctrl_dir, "disassociate", &mac],
                )
                .await;
        }
    } else if has_valid_ip {
        remove_rule(
            runner,
            "iptables",
            None,
            &[BLOCK_CHAIN, "-s", &ip, "-j", "DROP"],
        )
        .await;
        remove_chain_if_empty(runner, "FORWARD", BLOCK_CHAIN).await;
    }
    snapshot.blocked = blocked;
    let blocked_snapshot = {
        let mut guard = inner.lock().await;
        if blocked {
            guard.blocked.insert(
                id.to_string(),
                BlockedClientRecord {
                    ip,
                    mac,
                    interface,
                    snapshot: snapshot.clone(),
                },
            );
        } else {
            guard.blocked.remove(id);
        }
        if let Some(k) = guard.known.get_mut(id) {
            k.snapshot.blocked = blocked;
        }
        guard.blocked.clone()
    };
    write_json_atomic(
        data_dir.join("state/blocked_clients.json"),
        &blocked_snapshot,
        0o600,
    )
    .await?;
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ClientConnection;

    fn dummy_client(id: &str) -> ConnectedClient {
        ConnectedClient {
            id: id.to_string(),
            name: id.to_string(),
            category: ClientCategory::Unknown,
            connection: ClientConnection::Wifi5g,
            interface: "ap0".to_string(),
            ip: "192.168.43.2".to_string(),
            mac_masked: "02:00:**:**:00:01".to_string(),
            channel: None,
            signal_dbm: None,
            rx_mbps: None,
            tx_mbps: None,
            rx_bytes: 0,
            tx_bytes: 0,
            connected_s: 0,
            blocked: false,
            hostname: None,
            vendor: None,
            model: None,
            icon: None,
            mac_randomized: None,
            custom_name: None,
            rate_limit_mbps: None,
        }
    }

    #[test]
    fn prune_stale_clients_drops_expired_and_caps_departed_preserving_active() {
        let mut inner = ClientsInner::default();
        let active_id = "ap0:active".to_string();
        let blocked_id = "ap0:blocked".to_string();
        let old_id = "ap0:old".to_string();

        let mut push_known = |id: &str, ip: &str, mac: &str, seen: u64| {
            inner.known.insert(
                id.to_string(),
                KnownClient {
                    ip: ip.into(),
                    mac: mac.into(),
                    interface: "ap0".into(),
                    last_seen_s: seen,
                    snapshot: dummy_client(id),
                },
            );
            inner.first_seen.insert(id.to_string(), seen);
            inner.prev_bytes.insert(
                id.to_string(),
                PrevSample {
                    at: std::time::Duration::from_secs(seen),
                    rx_bytes: 1,
                    tx_bytes: 1,
                },
            );
        };
        for id in [&active_id, &blocked_id, &old_id] {
            push_known(id, "192.168.43.2", "02:00:00:00:00:01", 10);
        }
        inner.blocked.insert(
            blocked_id.clone(),
            BlockedClientRecord {
                ip: "192.168.43.3".into(),
                mac: "02:00:00:00:00:02".into(),
                interface: "ap0".into(),
                snapshot: dummy_client(&blocked_id),
            },
        );
        for i in 0..300u64 {
            push_known(
                &format!("ap0:dyn-{i}"),
                "192.168.43.4",
                "02:00:00:00:00:03",
                CLIENT_STALE_TTL_SECS + 100 + i,
            );
        }

        let mut active = HashSet::new();
        active.insert(active_id.clone());
        let now_s = CLIENT_STALE_TTL_SECS + 500;
        inner.prune_stale_clients(now_s, &active);

        assert_eq!(inner.known.len(), MAX_TRACKED_CLIENTS);
        assert_eq!(inner.first_seen.len(), MAX_TRACKED_CLIENTS);
        assert_eq!(inner.prev_bytes.len(), MAX_TRACKED_CLIENTS);
        assert!(inner.known.contains_key(&active_id));
        assert!(inner.known.contains_key(&blocked_id));
        assert!(!inner.known.contains_key(&old_id));
        assert!(!inner.known.contains_key("ap0:dyn-0"));
        assert!(inner.known.contains_key("ap0:dyn-299"));
    }
}
