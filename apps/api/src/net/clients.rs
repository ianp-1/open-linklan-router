#[path = "clients_store.rs"]
mod store;

use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use crate::cache::TtlCache;
use crate::clock::{boottime_duration, boottime_secs};
use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{ClientConnection, ClientsResponse, ConnectedClient, UpdateClientRequest};

use super::client_acct::{read_acct_counters, sync_acct_rules};
use super::client_discovery::DiscoveryCache;
use super::client_identity::{resolve_client_identity, ClientIdentityInput, ClientOverrideInput};
use super::clients_parse::{
    build_connected_client, client_id, compute_rate_mbps, is_valid_mac, parse_dnsmasq_leases,
    parse_hostapd_all_sta, parse_hostapd_status, parse_ip_neigh, parse_ipv4,
    parse_wlan_sta_stats_rssi, resolve_leases_path, ConnectedClientInput, PrevSample,
};
use super::util::{read_u64_file, HostapdCliProbe};
use store::{
    load_inner, lookup_dhcp_hostname, set_blocked, sync_netstack_leases, update_override,
    CandidateClient, ClientsInner, KnownClient,
};

#[cfg(test)]
pub(crate) type WlanQueryFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

#[derive(Clone)]
enum WlanDriverSource {
    Proc(PathBuf),
    #[cfg(test)]
    Mock(WlanQueryFn),
}

impl WlanDriverSource {
    fn is_available(&self) -> bool {
        match self {
            Self::Proc(p) => p.exists(),
            #[cfg(test)]
            Self::Mock(_) => true,
        }
    }
}

pub(crate) const ROUTER_LAN_ALIASES: &[&str] = &["router", "linklan", "la7", "la7-5g", "gateway"];
pub(crate) const LAN_IFACE: &str = "ap0";
pub(crate) const USB_IFACE: &str = "rndis0";
pub(crate) const DEFAULT_ROUTER_LAN_IP: Ipv4Addr = Ipv4Addr::new(192, 168, 43, 1);
pub(crate) const DEFAULT_ROUTER_USB_IP: Ipv4Addr = Ipv4Addr::new(192, 168, 42, 1);
pub(crate) const ROUTER_IP_CACHE_TTL: Duration = Duration::from_secs(5);

pub(crate) fn is_router_lan_alias(label: &str) -> bool {
    ROUTER_LAN_ALIASES.contains(&label)
}

pub(crate) async fn probe_iface_valid_ipv4(
    runner: &BinRunner,
    iface: &str,
    fallback: Ipv4Addr,
) -> Ipv4Addr {
    super::wan::ethernet::probe_iface_ipv4(runner, iface)
        .await
        .and_then(|s| s.parse::<Ipv4Addr>().ok())
        .filter(|ip| !ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast())
        .unwrap_or(fallback)
}

pub(crate) async fn probe_router_lan_ipv4(runner: &BinRunner) -> Ipv4Addr {
    probe_iface_valid_ipv4(runner, LAN_IFACE, DEFAULT_ROUTER_LAN_IP).await
}

pub(crate) async fn probe_router_usb_ipv4(runner: &BinRunner) -> Ipv4Addr {
    probe_iface_valid_ipv4(runner, USB_IFACE, DEFAULT_ROUTER_USB_IP).await
}

#[derive(Clone)]
pub struct ClientsManager {
    runner: BinRunner,
    data_dir: PathBuf,
    sysfs_root: PathBuf,
    hostapd_ctrl_dir: String,
    dnsmasq_leases: PathBuf,
    wlan_driver: WlanDriverSource,
    wlan_driver_lock: Arc<std::sync::Mutex<()>>,
    logs: LogRing,
    enable_lan_discovery: bool,
    discovery: DiscoveryCache,
    inner: Arc<Mutex<ClientsInner>>,
    cache: Arc<TtlCache<ClientsResponse>>,
    local_ips_cache: Arc<TtlCache<(Ipv4Addr, Ipv4Addr)>>,
    hostapd_probe: HostapdCliProbe,
    eth_lan_enabled: Arc<AtomicBool>,
}

impl ClientsManager {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        runner: BinRunner,
        data_dir: PathBuf,
        sysfs_root: PathBuf,
        hostapd_ctrl_dir: PathBuf,
        dnsmasq_leases: PathBuf,
        wlan_driver_proc: PathBuf,
        logs: LogRing,
        enable_lan_discovery: bool,
    ) -> Self {
        let inner = load_inner(&data_dir);
        Self {
            runner,
            data_dir,
            sysfs_root,
            hostapd_ctrl_dir: hostapd_ctrl_dir.to_string_lossy().into_owned(),
            dnsmasq_leases,
            wlan_driver: WlanDriverSource::Proc(wlan_driver_proc),
            wlan_driver_lock: Arc::new(std::sync::Mutex::new(())),
            logs,
            enable_lan_discovery,
            discovery: DiscoveryCache::new(),
            inner: Arc::new(Mutex::new(inner)),
            cache: Arc::new(TtlCache::new()),
            local_ips_cache: Arc::new(TtlCache::new()),
            hostapd_probe: HostapdCliProbe::new(),
            eth_lan_enabled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn wlan_driver_lock(&self) -> Arc<std::sync::Mutex<()>> {
        Arc::clone(&self.wlan_driver_lock)
    }

    pub fn set_eth_lan_enabled(&self, enabled: bool) {
        self.eth_lan_enabled.store(enabled, Ordering::Release);
    }

    pub async fn local_iface_ips(&self) -> (Ipv4Addr, Ipv4Addr) {
        let runner = self.runner.clone();
        self.local_ips_cache
            .get_or_load(ROUTER_IP_CACHE_TTL, || async move {
                tokio::join!(
                    probe_router_lan_ipv4(&runner),
                    probe_router_usb_ipv4(&runner),
                )
            })
            .await
    }

    pub async fn resolve_lan_hostname(&self, label: &str) -> Option<Ipv4Addr> {
        let target = label.trim().trim_end_matches('.').to_ascii_lowercase();
        if target.is_empty() {
            return None;
        }
        if is_router_lan_alias(&target) {
            return Some(self.local_iface_ips().await.0);
        }
        let guard = self.inner.lock().await;
        for known in guard.known.values() {
            let ip4 = match known.ip.parse::<Ipv4Addr>() {
                Ok(ip) if !ip.is_unspecified() => ip,
                _ => continue,
            };
            if known
                .snapshot
                .hostname
                .as_deref()
                .is_some_and(|h| sanitize_lan_label(h) == target)
                || sanitize_lan_label(&known.snapshot.name) == target
            {
                return Some(ip4);
            }
        }
        None
    }

    pub async fn resolve_client_target(
        &self,
        client_id: Option<&str>,
        mac: Option<&str>,
    ) -> Option<(String, String, Option<String>)> {
        let guard = self.inner.lock().await;
        if let Some(id) = client_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(k) = guard.known.get(id) {
                let ip = (k.ip != "0.0.0.0").then(|| k.ip.clone());
                return Some((id.to_string(), k.mac.clone(), ip));
            }
        }
        if let Some(m) = mac
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
        {
            for (id, k) in &guard.known {
                if k.mac.eq_ignore_ascii_case(&m) {
                    let ip = (k.ip != "0.0.0.0").then(|| k.ip.clone());
                    return Some((id.clone(), k.mac.clone(), ip));
                }
            }
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn with_wlan_driver_mock(mut self, f: WlanQueryFn) -> Self {
        self.wlan_driver = WlanDriverSource::Mock(f);
        self
    }

    pub async fn start_background_tasks(&self) {
        if self.enable_lan_discovery {
            let cache = Arc::clone(&self.cache);
            let eth_lan = Arc::clone(&self.eth_lan_enabled);
            self.discovery
                .spawn_passive_mdns_listener(eth_lan, Arc::new(move || cache.invalidate()));
        }
        let mgr = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                let _ = mgr.sync_acct_only().await;
            }
        });
    }

    async fn sync_acct_only(&self) -> AppResult<()> {
        let neigh_out = self
            .runner
            .run_ok("ip", ["neigh", "show"])
            .await
            .unwrap_or_default();
        let neigh = parse_ip_neigh(&neigh_out);
        if neigh.active_v4.is_empty() && neigh.stale_v4_by_mac.is_empty() {
            return Ok(());
        }
        let mut v4_targets: Vec<(String, String)> = Vec::new();
        for n in &neigh.active_v4 {
            v4_targets.push((n.interface.clone(), n.ip.clone()));
        }
        let snap4 = read_acct_counters(&self.runner, "iptables").await;
        let eth_lan = self.eth_lan_enabled.load(Ordering::Acquire);
        let mut guard = self.inner.lock().await;
        sync_acct_rules(
            &self.runner,
            "iptables",
            &snap4,
            &v4_targets,
            &mut guard.acct,
            eth_lan,
        )
        .await;
        Ok(())
    }

    pub fn invalidate_cache(&self) {
        self.cache.invalidate();
        self.hostapd_probe.invalidate();
    }

    async fn should_run_hostapd_cli_async(&self) -> bool {
        self.hostapd_probe
            .check_async(&self.runner, &self.hostapd_ctrl_dir)
            .await
    }

    pub async fn list_clients(&self) -> AppResult<ClientsResponse> {
        let this = self.clone();
        self.cache
            .get_or_try_load(Duration::from_millis(1800), || async move {
                this.list_clients_uncached().await
            })
            .await
    }

    async fn list_clients_uncached(&self) -> AppResult<ClientsResponse> {
        let run_hostapd = self.should_run_hostapd_cli_async().await;
        let leases_path = resolve_leases_path(&self.dnsmasq_leases, &self.data_dir);
        let (neigh_res, sta_res, status_res, leases_res, (rndis_rx, rndis_tx), acct4) = tokio::join!(
            self.runner.run_ok("ip", ["neigh", "show"]),
            async {
                if run_hostapd {
                    self.runner
                        .run_ok("hostapd_cli", ["-p", &self.hostapd_ctrl_dir, "ALL_STA"])
                        .await
                        .unwrap_or_default()
                } else {
                    String::new()
                }
            },
            async {
                if run_hostapd {
                    self.runner
                        .run_ok("hostapd_cli", ["-p", &self.hostapd_ctrl_dir, "status"])
                        .await
                        .unwrap_or_default()
                } else {
                    String::new()
                }
            },
            tokio::task::spawn_blocking(move || std::fs::read_to_string(leases_path)),
            read_iface_bytes(&self.sysfs_root, "rndis0"),
            read_acct_counters(&self.runner, "iptables"),
        );

        let neigh = parse_ip_neigh(&neigh_res.unwrap_or_default());
        let sta_map = parse_hostapd_all_sta(&sta_res);
        let ap_meta = parse_hostapd_status(&status_res);
        let mut leases =
            parse_dnsmasq_leases(&leases_res.ok().and_then(|r| r.ok()).unwrap_or_default());
        let using_file_leases = !leases.by_mac.is_empty();

        let now_s = boottime_secs();
        let now_dur = boottime_duration();

        let mut candidates: Vec<CandidateClient> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        for n in &neigh.active_v4 {
            let id = client_id(&n.interface, &n.mac);
            if seen_ids.insert(id.clone()) {
                candidates.push(CandidateClient {
                    id,
                    interface: n.interface.clone(),
                    mac: n.mac.clone(),
                    ip: n.ip.clone(),
                    dhcp_hostname: lookup_dhcp_hostname(&leases, &n.mac, &n.ip),
                });
            }
        }
        for mac_lower in sta_map.keys() {
            let id = client_id("ap0", mac_lower);
            if !seen_ids.insert(id.clone()) {
                continue;
            }
            let ip = neigh
                .stale_v4_by_mac
                .get(mac_lower)
                .cloned()
                .or_else(|| leases.by_mac.get(mac_lower).map(|l| l.ip.clone()))
                .unwrap_or_else(|| "0.0.0.0".to_string());
            let dhcp_hostname = lookup_dhcp_hostname(&leases, mac_lower, &ip);
            candidates.push(CandidateClient {
                id,
                interface: "ap0".to_string(),
                mac: mac_lower.clone(),
                ip,
                dhcp_hostname,
            });
        }

        if !using_file_leases && !candidates.is_empty() {
            sync_netstack_leases(
                &self.runner,
                &self.inner,
                &mut candidates,
                &mut leases,
                now_s,
            )
            .await;
        }

        let missing_rssi_macs: Vec<String> = candidates
            .iter()
            .filter(|c| {
                c.interface == "ap0" && sta_map.get(&c.mac).and_then(|s| s.signal_dbm).is_none()
            })
            .map(|c| c.mac.clone())
            .collect();
        let sta_rssi = resolve_sta_rssi_batch(
            self.wlan_driver.clone(),
            Arc::clone(&self.wlan_driver_lock),
            missing_rssi_macs,
        )
        .await;

        let v4_targets: Vec<(String, String)> = candidates
            .iter()
            .filter(|c| c.ip != "0.0.0.0")
            .map(|c| (c.interface.clone(), c.ip.clone()))
            .collect();
        let v6_targets: Vec<(String, String)> = candidates
            .iter()
            .flat_map(|c| {
                neigh
                    .ipv6_by_mac
                    .get(&c.mac)
                    .into_iter()
                    .flatten()
                    .map(|ip6| (c.interface.clone(), ip6.clone()))
            })
            .collect();
        let acct6 = if !v6_targets.is_empty() {
            read_acct_counters(&self.runner, "ip6tables").await
        } else {
            Default::default()
        };

        let discovery_snap = if self.enable_lan_discovery {
            for c in &candidates {
                if let Some(ip4) = parse_ipv4(&c.ip) {
                    let cache = Arc::clone(&self.cache);
                    self.discovery
                        .spawn_probe(ip4, Arc::new(move || cache.invalidate()));
                }
            }
            self.discovery.snapshot().await
        } else {
            HashMap::new()
        };

        let eth_lan = self.eth_lan_enabled.load(Ordering::Acquire);
        let mut guard = self.inner.lock().await;
        sync_acct_rules(
            &self.runner,
            "iptables",
            &acct4,
            &v4_targets,
            &mut guard.acct,
            eth_lan,
        )
        .await;
        if !v6_targets.is_empty() {
            sync_acct_rules(
                &self.runner,
                "ip6tables",
                &acct6,
                &v6_targets,
                &mut guard.acct,
                eth_lan,
            )
            .await;
        }

        let mut active_by_id: HashMap<String, ConnectedClient> = HashMap::new();
        for c in candidates {
            let first = *guard.first_seen.entry(c.id.clone()).or_insert(now_s);
            let blocked = guard.blocked.contains_key(&c.id);
            let sta = (c.interface == "ap0")
                .then(|| sta_map.get(&c.mac))
                .flatten();

            let (mut acct_rx, mut acct_tx) = (0u64, 0u64);
            if let Some(&(r4, t4)) = acct4.by_ip.get(&c.ip) {
                let (dr, dt) = guard.acct.apply_counters(&c.ip, &c.mac, r4, t4);
                acct_rx = acct_rx.saturating_add(dr);
                acct_tx = acct_tx.saturating_add(dt);
            }
            if let Some(v6_list) = neigh.ipv6_by_mac.get(&c.mac) {
                for ip6 in v6_list {
                    if let Some(&(r6, t6)) = acct6.by_ip.get(ip6) {
                        let (dr, dt) = guard.acct.apply_counters(ip6, &c.mac, r6, t6);
                        acct_rx = acct_rx.saturating_add(dr);
                        acct_tx = acct_tx.saturating_add(dt);
                    }
                }
            }

            let (rx_bytes, tx_bytes) = if acct_rx > 0 || acct_tx > 0 {
                (acct_rx, acct_tx)
            } else if c.interface == "rndis0" {
                // Router TX on rndis0 is host download; router RX is host upload.
                (rndis_tx, rndis_rx)
            } else {
                (
                    sta.map(|s| s.rx_bytes).unwrap_or(0),
                    sta.map(|s| s.tx_bytes).unwrap_or(0),
                )
            };

            let prev = guard.prev_bytes.get(&c.id);
            let (rx_m, tx_m) = compute_rate_mbps(prev, now_dur, rx_bytes, tx_bytes);
            guard.prev_bytes.insert(
                c.id.clone(),
                PrevSample {
                    at: now_dur,
                    rx_bytes,
                    tx_bytes,
                },
            );

            let disc = parse_ipv4(&c.ip).and_then(|ip4| discovery_snap.get(&ip4));
            let ov = guard.overrides.get(&c.id).map(|o| ClientOverrideInput {
                name: o.name.as_deref(),
                category: o.category,
                icon: o.icon.as_deref(),
            });
            let identity = resolve_client_identity(ClientIdentityInput {
                interface: &c.interface,
                mac: &c.mac,
                dhcp_hostname: c.dhcp_hostname.as_deref(),
                discovery: disc,
                override_cfg: ov,
            });

            let is_usb = c.interface == "rndis0";
            let mut client = build_connected_client(ConnectedClientInput {
                id: &c.id,
                interface: &c.interface,
                connection: if is_usb {
                    ClientConnection::UsbRndis
                } else {
                    ap_meta.connection
                },
                ip: &c.ip,
                mac: &c.mac,
                identity,
                channel: (!is_usb && !ap_meta.channel_label.is_empty())
                    .then(|| ap_meta.channel_label.clone()),
                signal_dbm: sta
                    .and_then(|s| s.signal_dbm)
                    .or_else(|| sta_rssi.get(&c.mac).copied()),
                rx_mbps: Some(rx_m),
                tx_mbps: Some(tx_m),
                rx_bytes,
                tx_bytes,
                connected_s: sta
                    .and_then(|s| s.connected_time)
                    .unwrap_or_else(|| now_s.saturating_sub(first)),
                blocked,
            });
            client.rate_limit_mbps = guard
                .overrides
                .get(&c.id)
                .and_then(|o| o.rate_limit_mbps)
                .filter(|v| *v > 0);

            guard.known.insert(
                c.id.clone(),
                KnownClient {
                    ip: c.ip,
                    mac: c.mac,
                    interface: c.interface,
                    last_seen_s: now_s,
                    snapshot: client.clone(),
                },
            );
            active_by_id.insert(c.id, client);
        }
        guard.prune_stale_clients(now_s, &seen_ids);

        for (id, rec) in &guard.blocked {
            active_by_id.entry(id.clone()).or_insert_with(|| {
                let mut snap = rec.snapshot.clone();
                snap.blocked = true;
                snap
            });
        }

        let mut clients: Vec<ConnectedClient> = active_by_id.into_values().collect();
        clients.sort_by(|a, b| a.id.cmp(&b.id));
        let blocked_count = clients.iter().filter(|c| c.blocked).count();
        Ok(ClientsResponse {
            total_count: clients.len(),
            blocked_count,
            clients,
        })
    }

    pub async fn update_client(
        &self,
        id: &str,
        req: UpdateClientRequest,
    ) -> AppResult<ConnectedClient> {
        let _ = self.list_clients().await?;
        let outcome = update_override(&self.inner, &self.data_dir, id, req).await?;
        if let Some(new_limit) = outcome.rate_limit_change {
            if let Some(ip) = outcome.ip.as_deref() {
                if let Err(e) =
                    super::qos::apply_client_rate_limit(&self.runner, &self.logs, ip, new_limit)
                        .await
                {
                    self.logs.push(
                        "WARN",
                        "net::qos",
                        &format!("failed to apply QoS for client {id} ({ip}): {e}"),
                    );
                }
            }
        }
        self.cache.invalidate();
        let refreshed = self.list_clients().await?;
        self.logs.push(
            "INFO",
            "net::clients",
            &format!("client {id} identity updated reset={}", outcome.reset),
        );
        refreshed
            .clients
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| AppError::not_found(format!("client {id} not found")))
    }

    pub async fn block_client(&self, id: &str, blocked: bool) -> AppResult<ConnectedClient> {
        let _ = self.list_clients().await?;
        let snapshot = set_blocked(
            &self.runner,
            &self.hostapd_ctrl_dir,
            &self.inner,
            &self.data_dir,
            id,
            blocked,
        )
        .await?;
        self.cache.invalidate();
        self.logs.push(
            "INFO",
            "net::clients",
            &format!("client {id} blocked={blocked}"),
        );
        Ok(snapshot)
    }
}

async fn read_iface_bytes(sysfs_root: &std::path::Path, iface: &str) -> (u64, u64) {
    let stats = sysfs_root.join(format!("class/net/{iface}/statistics"));
    tokio::task::spawn_blocking(move || {
        (
            read_u64_file(&stats.join("rx_bytes")),
            read_u64_file(&stats.join("tx_bytes")),
        )
    })
    .await
    .unwrap_or((0, 0))
}

fn sanitize_lan_label(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn query_wlan_driver_proc(path: &std::path::Path, cmd: &str) -> std::io::Result<String> {
    use std::io::{Read, Write};
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.write_all(format!("{cmd}\n").as_bytes())?;
    f.flush()?;
    drop(f);
    // MediaTek wlan_drv_gen4m.ko returns EFAULT when read() count < output_len
    // (std::fs::read_to_string starts at 32 B on st_size == 0 procfs files).
    let mut r = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 32 * 1024];
    let n = loop {
        match r.read(&mut buf) {
            Ok(n) => break n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    };
    Ok(String::from_utf8_lossy(&buf[..n])
        .trim_end_matches('\0')
        .to_string())
}

// Never call GET_WTBL: it writes MT6635 indirect MCR 0x820d4000 and triggers RXD De-amsdu fail.
// GET_STA_STATISTICS queries firmware OID 0x85; KEEPCOUNTER keeps driver TX counters intact.
async fn resolve_sta_rssi_batch(
    source: WlanDriverSource,
    lock: Arc<std::sync::Mutex<()>>,
    macs: Vec<String>,
) -> HashMap<String, f64> {
    if macs.is_empty() || !source.is_available() {
        return HashMap::new();
    }
    tokio::task::spawn_blocking(move || {
        let mut out = HashMap::new();
        let Ok(_guard) = lock.try_lock() else {
            return out;
        };
        let mut seen = HashSet::new();
        for mac in macs {
            let mac_lower = mac.to_ascii_lowercase();
            if !seen.insert(mac_lower.clone()) || !is_valid_mac(&mac_lower) {
                continue;
            }
            let cmd = format!("GET_STA_STATISTICS {mac_lower} KEEPCOUNTER");
            let raw = match &source {
                WlanDriverSource::Proc(p) => match query_wlan_driver_proc(p, &cmd) {
                    Ok(s) => s,
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
                        ) =>
                    {
                        break;
                    }
                    Err(_) => continue,
                },
                #[cfg(test)]
                WlanDriverSource::Mock(f) => match f(&cmd) {
                    Some(s) => s,
                    None => continue,
                },
            };
            if let Some(rssi) = parse_wlan_sta_stats_rssi(&raw) {
                out.insert(mac_lower, rssi);
            }
        }
        out
    })
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_wlan_driver_proc_reads_sta_statistics_with_large_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("driver");
        let mut payload = b"STa Stat:\nTx total cnt           = 8849\n".to_vec();
        payload.extend_from_slice(&vec![b'x'; 1450]);
        payload.extend_from_slice(b"\nRSSI\t\t       = -41\nLinkSpeed\t       = 458\n\xff\0");
        std::fs::write(&path, &payload).unwrap();

        let cmd = "GET_STA_STATISTICS 02:00:00:00:00:10 KEEPCOUNTER";
        let out = query_wlan_driver_proc(&path, cmd).unwrap();
        assert!(out.starts_with(cmd));
        assert!(!out.ends_with('\0'));
        assert!(out.contains('\u{FFFD}'));
        assert!(out.len() > 1400);
        assert_eq!(parse_wlan_sta_stats_rssi(&out), Some(-41.0));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn resolve_lan_hostname_reads_live_ap0_ipv4_with_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let live_flag = dir.path().join("ap0_live");
        let ip_sh = format!(
            "#!/bin/sh\nif [ -f \"{}\" ]; then echo '7: ap0 inet 10.123.45.1/24 scope global ap0'; fi\nexit 0\n",
            live_flag.display()
        );
        crate::test_support::write_sh_stubs(&bin, &[("ip", &ip_sh)]);
        let mk = || {
            ClientsManager::new(
                BinRunner::new(&bin),
                dir.path().to_path_buf(),
                dir.path().join("sys"),
                dir.path().join("ctrl"),
                dir.path().join("dnsmasq.leases"),
                dir.path().join("wlan_driver"),
                LogRing::new(),
                false,
            )
        };
        assert_eq!(
            mk().resolve_lan_hostname("router").await,
            Some(DEFAULT_ROUTER_LAN_IP)
        );
        std::fs::write(&live_flag, "1").unwrap();
        assert_eq!(
            mk().resolve_lan_hostname("gateway").await,
            Some(Ipv4Addr::new(10, 123, 45, 1))
        );
    }
}
