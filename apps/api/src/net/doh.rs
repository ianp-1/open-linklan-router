use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hickory_proto::op::{Message, ResponseCode};
use hickory_proto::rr::RData;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{broadcast, Mutex, Notify, RwLock};
use tokio::task::JoinHandle;

use crate::clock::boottime_secs;
use crate::config::AgentConfig;
use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{DohProvider, DohStatus, DohUpdateRequest};

use super::adblock::{blocked_dns_response, dns_reply_base, local_lan_dns_response, AdblockEngine};
use super::clients::ClientsManager;
use super::doh_cache::{patch_tx_id, CacheKey, LruDnsCache};
use super::firewall::{remove_rule_cached, sync_rule_cached, ChainSnapshot};
use super::util::{block_io, lan_ifaces, save_agent_config, write_atomic_async};

pub const CACHE_CAPACITY: usize = 4096;
const MAX_INFLIGHT_DNS: usize = 64;
const NEXTDNS_BOOTSTRAP_IPV4: std::net::Ipv4Addr = std::net::Ipv4Addr::new(45, 90, 28, 0);

type InflightMap = HashMap<CacheKey, Arc<broadcast::Sender<Option<Vec<u8>>>>>;
type DohToggledHook = Arc<
    dyn Fn(bool) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync,
>;

#[derive(Default)]
struct DohCounters {
    queries_total: AtomicU64,
    cache_hits: AtomicU64,
    cache_misses: AtomicU64,
    upstream_errors: AtomicU64,
}

struct ListenerHandle {
    shutdown: Arc<Notify>,
    tasks: Vec<JoinHandle<()>>,
    bound_addr: SocketAddr,
}

#[derive(Clone)]
pub struct DohProxy {
    runner: BinRunner,
    config: Arc<RwLock<AgentConfig>>,
    config_path: PathBuf,
    listen_addr: SocketAddr,
    logs: LogRing,
    http: reqwest::Client,
    cache: Arc<Mutex<LruDnsCache>>,
    inflight_queries: Arc<Mutex<InflightMap>>,
    counters: Arc<DohCounters>,
    inflight: Arc<tokio::sync::Semaphore>,
    listener: Arc<Mutex<Option<ListenerHandle>>>,
    iptables_lock: Arc<Mutex<()>>,
    eth_lan_enabled: Arc<AtomicBool>,
    captive_bypass: Arc<AtomicBool>,
    adblock: AdblockEngine,
    clients: Option<ClientsManager>,
    on_toggled: Arc<std::sync::Mutex<Option<DohToggledHook>>>,
}

impl DohProxy {
    pub fn new(
        runner: BinRunner,
        config: Arc<RwLock<AgentConfig>>,
        data_dir: PathBuf,
        listen_addr: SocketAddr,
        logs: LogRing,
    ) -> Self {
        let http = build_doh_http_client(&runner);
        let adblock = AdblockEngine::new(data_dir.clone(), logs.clone());
        Self {
            runner,
            config,
            config_path: data_dir.join("config.toml"),
            listen_addr,
            logs,
            http,
            cache: Arc::new(Mutex::new(LruDnsCache::new(CACHE_CAPACITY))),
            inflight_queries: Arc::new(Mutex::new(HashMap::new())),
            counters: Arc::new(DohCounters::default()),
            inflight: Arc::new(tokio::sync::Semaphore::new(MAX_INFLIGHT_DNS)),
            listener: Arc::new(Mutex::new(None)),
            iptables_lock: Arc::new(Mutex::new(())),
            eth_lan_enabled: Arc::new(AtomicBool::new(false)),
            captive_bypass: Arc::new(AtomicBool::new(false)),
            adblock,
            clients: None,
            on_toggled: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub fn with_clients(mut self, clients: ClientsManager) -> Self {
        self.clients = Some(clients);
        self
    }

    pub fn adblock(&self) -> &AdblockEngine {
        &self.adblock
    }

    pub fn set_on_toggled(&self, hook: DohToggledHook) {
        *self.on_toggled.lock().unwrap_or_else(|e| e.into_inner()) = Some(hook);
    }

    pub async fn set_eth_lan_enabled(&self, enabled: bool) -> AppResult<()> {
        let _ipt = self.iptables_lock.lock().await;
        self.eth_lan_enabled.store(enabled, Ordering::Release);
        let Some(port) = self.active_listener_port().await else {
            return Ok(());
        };
        let bypass = self.captive_bypass.load(Ordering::Acquire);
        let sync_redir = !enabled || !bypass;
        let (nat_pre, v6_fwd, flt_in) = if sync_redir {
            tokio::join!(
                ChainSnapshot::fetch(&self.runner, "iptables", Some("nat"), "PREROUTING"),
                ChainSnapshot::fetch(&self.runner, "ip6tables", None, "FORWARD"),
                ChainSnapshot::fetch(&self.runner, "iptables", None, "INPUT"),
            )
        } else {
            (
                None,
                None,
                ChainSnapshot::fetch(&self.runner, "iptables", None, "INPUT").await,
            )
        };
        if sync_redir {
            let res = self
                .sync_redirect_rules_with(port, "eth0", enabled, nat_pre.as_ref(), v6_fwd.as_ref())
                .await;
            if enabled {
                res?;
            }
        }
        let res = self
            .sync_input_rules_with(port, "eth0", enabled, flt_in.as_ref())
            .await;
        if enabled {
            res?;
        }
        Ok(())
    }

    pub async fn set_captive_bypass(&self, bypass: bool) -> AppResult<()> {
        let _ipt = self.iptables_lock.lock().await;
        self.captive_bypass.store(bypass, Ordering::Release);
        let Some(port) = self.active_listener_port().await else {
            return Ok(());
        };
        let (nat_pre, v6_fwd) = tokio::join!(
            ChainSnapshot::fetch(&self.runner, "iptables", Some("nat"), "PREROUTING"),
            ChainSnapshot::fetch(&self.runner, "ip6tables", None, "FORWARD"),
        );
        for &iface in lan_ifaces(self.eth_lan_enabled.load(Ordering::Acquire)) {
            let res = self
                .sync_redirect_rules_with(port, iface, !bypass, nat_pre.as_ref(), v6_fwd.as_ref())
                .await;
            if !bypass {
                res?;
            }
        }
        Ok(())
    }

    async fn active_listener_port(&self) -> Option<u16> {
        self.listener
            .lock()
            .await
            .as_ref()
            .map(|h| h.bound_addr.port())
    }

    pub async fn start_if_enabled(&self) {
        if !self.config.read().await.doh_enabled {
            return;
        }
        match self.start_listeners().await {
            Ok(port) => {
                if let Err(e) = self.sync_iptables(port, true).await {
                    let _ = self.sync_iptables(port, false).await;
                    let _ = self.stop_listeners().await;
                    self.logs.push(
                        "WARN",
                        "net::doh",
                        &format!("failed to sync doh iptables on startup: {e}"),
                    );
                }
            }
            Err(e) => self.logs.push(
                "WARN",
                "net::doh",
                &format!("failed to start doh proxy: {e}"),
            ),
        }
    }

    pub async fn get_status(&self) -> AppResult<DohStatus> {
        let cfg = self.config.read().await.clone();
        let cache_size = self.cache.lock().await.len();
        let bound = self
            .listener
            .lock()
            .await
            .as_ref()
            .map(|h| h.bound_addr)
            .unwrap_or(self.listen_addr);
        let bootstrap_ips = bootstrap_ips_for(&cfg);

        Ok(DohStatus {
            enabled: cfg.doh_enabled,
            listen_addr: bound.to_string(),
            provider: cfg.doh_provider,
            custom_url: cfg.doh_custom_url,
            nextdns_profile_id: cfg.doh_nextdns_id,
            bootstrap_ips,
            queries_total: self.counters.queries_total.load(Ordering::Relaxed),
            cache_hits: self.counters.cache_hits.load(Ordering::Relaxed),
            cache_misses: self.counters.cache_misses.load(Ordering::Relaxed),
            cache_size,
            cache_capacity: CACHE_CAPACITY,
            upstream_errors: self.counters.upstream_errors.load(Ordering::Relaxed),
        })
    }

    pub async fn update(&self, req: DohUpdateRequest) -> AppResult<DohStatus> {
        if req.provider == DohProvider::Custom {
            let u = req
                .custom_url
                .as_deref()
                .ok_or_else(|| AppError::bad_request("custom_url is required"))?;
            if !u.starts_with("https://") {
                return Err(AppError::bad_request("custom_url must start with https://"));
            }
        }
        if req.provider == DohProvider::Nextdns
            && req
                .nextdns_profile_id
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err(AppError::bad_request("nextdns_profile_id is required"));
        }

        if req.enabled {
            let was_running = self.listener.lock().await.is_some();
            let port = self.start_listeners().await?;
            let res = async {
                self.sync_iptables(port, true).await?;
                self.save_doh_config(true, req.provider, req.custom_url, req.nextdns_profile_id)
                    .await
            }
            .await;
            if let Err(e) = res {
                let _ = self.sync_iptables(port, false).await;
                if !was_running {
                    let _ = self.stop_listeners().await;
                }
                return Err(e);
            }
        } else {
            let port = self
                .stop_listeners()
                .await
                .unwrap_or(self.listen_addr.port());
            let _ = self.sync_iptables(port, false).await;
            self.save_doh_config(false, req.provider, req.custom_url, req.nextdns_profile_id)
                .await?;
        }

        let hook = self
            .on_toggled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(h) = hook {
            h(req.enabled).await;
        }
        self.logs
            .push("INFO", "net::doh", &format!("doh enabled={}", req.enabled));
        self.get_status().await
    }

    async fn save_doh_config(
        &self,
        enabled: bool,
        provider: DohProvider,
        custom_url: Option<String>,
        nextdns_profile_id: Option<String>,
    ) -> AppResult<()> {
        save_agent_config(&self.config, &self.config_path, move |next| {
            next.doh_enabled = enabled;
            next.doh_provider = provider;
            next.doh_custom_url = custom_url;
            next.doh_nextdns_id = nextdns_profile_id;
        })
        .await
    }

    async fn start_listeners(&self) -> AppResult<u16> {
        let mut guard = self.listener.lock().await;
        if let Some(ref existing) = *guard {
            return Ok(existing.bound_addr.port());
        }
        let udp = UdpSocket::bind(self.listen_addr)
            .await
            .map_err(|e| AppError::internal(format!("doh udp bind {}: {e}", self.listen_addr)))?;
        let actual_addr = udp.local_addr()?;
        let tcp = TcpListener::bind(actual_addr)
            .await
            .map_err(|e| AppError::internal(format!("doh tcp bind {actual_addr}: {e}")))?;

        let shutdown = Arc::new(Notify::new());
        let udp_task = tokio::spawn(self.clone().serve_udp(udp, Arc::clone(&shutdown)));
        let tcp_task = tokio::spawn(self.clone().serve_tcp(tcp, Arc::clone(&shutdown)));
        *guard = Some(ListenerHandle {
            shutdown,
            tasks: vec![udp_task, tcp_task],
            bound_addr: actual_addr,
        });
        Ok(actual_addr.port())
    }

    async fn stop_listeners(&self) -> Option<u16> {
        let handle = self.listener.lock().await.take()?;
        let port = handle.bound_addr.port();
        handle.shutdown.notify_waiters();
        for task in handle.tasks {
            task.abort();
        }
        self.cache.lock().await.clear_and_shrink();
        self.inflight_queries.lock().await.shrink_to_fit();
        Some(port)
    }

    async fn serve_udp(self, sock: UdpSocket, shutdown: Arc<Notify>) {
        let sock = Arc::new(sock);
        let mut buf = [0u8; 4096];
        loop {
            tokio::select! {
                _ = shutdown.notified() => break,
                res = sock.recv_from(&mut buf) => {
                    let Ok((len, peer)) = res else { break };
                    let (packet, proxy, sock_clone) = (buf[..len].to_vec(), self.clone(), Arc::clone(&sock));
                    tokio::spawn(async move {
                        if let Some(reply) = proxy.handle_dns_wire(&packet).await {
                            let _ = sock_clone.send_to(&reply, peer).await;
                        }
                    });
                }
            }
        }
    }

    async fn serve_tcp(self, listener: TcpListener, shutdown: Arc<Notify>) {
        loop {
            tokio::select! {
                _ = shutdown.notified() => break,
                res = listener.accept() => {
                    let Ok((stream, _)) = res else { break };
                    let proxy = self.clone();
                    tokio::spawn(async move { let _ = proxy.handle_tcp_conn(stream).await; });
                }
            }
        }
    }

    async fn handle_tcp_conn(&self, mut stream: TcpStream) -> AppResult<()> {
        const TCP_READ_TIMEOUT: Duration = Duration::from_secs(5);
        let mut len_buf = [0u8; 2];
        tokio::time::timeout(TCP_READ_TIMEOUT, stream.read_exact(&mut len_buf))
            .await
            .map_err(|_| AppError::internal("doh tcp read timeout"))??;
        let msg_len = u16::from_be_bytes(len_buf) as usize;
        if msg_len == 0 || msg_len > 8192 {
            return Ok(());
        }
        let mut query = vec![0u8; msg_len];
        tokio::time::timeout(TCP_READ_TIMEOUT, stream.read_exact(&mut query))
            .await
            .map_err(|_| AppError::internal("doh tcp body read timeout"))??;
        if let Some(reply) = self.handle_dns_wire(&query).await {
            stream
                .write_all(&(reply.len() as u16).to_be_bytes())
                .await?;
            stream.write_all(&reply).await?;
        }
        Ok(())
    }

    pub async fn handle_dns_wire(&self, packet: &[u8]) -> Option<Vec<u8>> {
        let req_msg = Message::from_vec(packet).ok()?;
        self.counters.queries_total.fetch_add(1, Ordering::Relaxed);
        let req_id = req_msg.metadata.id;
        let cache_key = req_msg.queries.first().map(|q| CacheKey {
            qname: q.name.to_ascii().to_ascii_lowercase(),
            qtype: u16::from(q.query_type),
            qclass: u16::from(q.query_class),
        });

        if let Some(ref key) = cache_key {
            if self.adblock.local_lan_dns_enabled() {
                if let Some(label) = extract_local_lan_label(&key.qname) {
                    if let Some(ip) = self.resolve_local_lan(label).await {
                        return Some(local_lan_dns_response(&req_msg, ip));
                    }
                }
            }
            if !self.captive_bypass.load(Ordering::Acquire) && self.adblock.should_block(&key.qname)
            {
                return Some(blocked_dns_response(&req_msg));
            }
            if let Some(mut hit) = self.cache.lock().await.lookup(key, boottime_secs()) {
                self.counters.cache_hits.fetch_add(1, Ordering::Relaxed);
                if hit.prefetch {
                    let (proxy, pkt, k) = (self.clone(), packet.to_vec(), key.clone());
                    tokio::spawn(async move {
                        let _ = proxy.fetch_upstream_coalesced(&pkt, Some(k)).await;
                    });
                }
                patch_tx_id(&mut hit.wire, req_id);
                return Some(hit.wire);
            }
        }

        self.counters.cache_misses.fetch_add(1, Ordering::Relaxed);
        match self.fetch_upstream_coalesced(packet, cache_key).await {
            Some(mut wire) => {
                patch_tx_id(&mut wire, req_id);
                Some(wire)
            }
            None => Some(servfail_response(&req_msg)),
        }
    }

    async fn resolve_local_lan(&self, label: &str) -> Option<std::net::Ipv4Addr> {
        if let Some(ref clients) = self.clients {
            return clients.resolve_lan_hostname(label).await;
        }
        if super::clients::is_router_lan_alias(label) {
            return Some(super::clients::probe_router_lan_ipv4(&self.runner).await);
        }
        None
    }

    async fn fetch_upstream_coalesced(
        &self,
        packet: &[u8],
        cache_key: Option<CacheKey>,
    ) -> Option<Vec<u8>> {
        let Some(key) = cache_key else {
            return self.fetch_upstream_once(packet, None).await;
        };
        let (tx, maybe_rx) = {
            let mut map = self.inflight_queries.lock().await;
            if let Some(existing) = map.get(&key) {
                (Arc::clone(existing), Some(existing.subscribe()))
            } else {
                let (tx, _) = broadcast::channel(4);
                let tx = Arc::new(tx);
                map.insert(key.clone(), Arc::clone(&tx));
                (tx, None)
            }
        };
        if let Some(mut rx) = maybe_rx {
            return tokio::time::timeout(Duration::from_secs(7), rx.recv())
                .await
                .ok()
                .and_then(Result::ok)
                .flatten();
        }
        let result = self.fetch_upstream_once(packet, Some(key.clone())).await;
        self.inflight_queries.lock().await.remove(&key);
        let _ = tx.send(result.clone());
        result
    }

    async fn fetch_upstream_once(
        &self,
        packet: &[u8],
        cache_key: Option<CacheKey>,
    ) -> Option<Vec<u8>> {
        let _permit = self.inflight.acquire().await.ok()?;
        let wire = async {
            let endpoint = self.upstream_url().await?;
            let r = self
                .http
                .post(&endpoint)
                .timeout(Duration::from_secs(6))
                .header(CONTENT_TYPE, "application/dns-message")
                .header(ACCEPT, "application/dns-message")
                .body(packet.to_vec())
                .send()
                .await
                .ok()
                .filter(|r| r.status().is_success())?;
            r.bytes().await.ok().map(|b| b.to_vec())
        }
        .await;
        let Some(wire) = wire else {
            self.counters
                .upstream_errors
                .fetch_add(1, Ordering::Relaxed);
            return None;
        };

        let now = boottime_secs();
        if let (Some(key), Ok(parsed)) = (cache_key, Message::from_vec(&wire)) {
            match parsed.metadata.response_code {
                ResponseCode::NoError => {
                    let min_ttl = parsed
                        .answers
                        .iter()
                        .map(|rec| u64::from(rec.ttl))
                        .min()
                        .unwrap_or(60);
                    self.cache
                        .lock()
                        .await
                        .insert(key, wire.clone(), min_ttl, now);
                }
                ResponseCode::NXDomain => {
                    let neg_ttl = extract_soa_min_ttl(&parsed).unwrap_or(60);
                    self.cache
                        .lock()
                        .await
                        .insert_negative(key, wire.clone(), neg_ttl, now);
                }
                _ => {}
            }
        }
        Some(wire)
    }

    async fn upstream_url(&self) -> Option<String> {
        let cfg = self.config.read().await;
        match cfg.doh_provider {
            DohProvider::Cloudflare => Some("https://1.1.1.1/dns-query".to_string()),
            DohProvider::Quad9 => Some("https://9.9.9.9/dns-query".to_string()),
            DohProvider::Nextdns => cfg
                .doh_nextdns_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(|id| format!("https://dns.nextdns.io/{id}")),
            DohProvider::Custom => cfg
                .doh_custom_url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .map(str::to_string),
        }
    }

    async fn sync_redirect_rules_with(
        &self,
        port: u16,
        iface: &str,
        add: bool,
        nat_pre: Option<&ChainSnapshot>,
        v6_fwd: Option<&ChainSnapshot>,
    ) -> AppResult<()> {
        let port_str = port.to_string();
        for proto in ["udp", "tcp"] {
            let redir = [
                "PREROUTING",
                "-i",
                iface,
                "-p",
                proto,
                "--dport",
                "53",
                "-j",
                "REDIRECT",
                "--to-ports",
                &port_str,
            ];
            let v6_drop = [
                "FORWARD", "-i", iface, "-p", proto, "--dport", "53", "-j", "DROP",
            ];
            sync_rule_cached(
                &self.runner,
                "iptables",
                Some("nat"),
                nat_pre,
                &redir,
                false,
                add,
            )
            .await?;
            sync_rule_cached(&self.runner, "ip6tables", None, v6_fwd, &v6_drop, true, add).await?;
        }
        Ok(())
    }

    async fn sync_input_rules_with(
        &self,
        port: u16,
        iface: &str,
        add: bool,
        flt_in: Option<&ChainSnapshot>,
    ) -> AppResult<()> {
        let port_str = port.to_string();
        for proto in ["udp", "tcp"] {
            let input = [
                "INPUT", "-i", iface, "-p", proto, "--dport", &port_str, "-j", "ACCEPT",
            ];
            sync_rule_cached(&self.runner, "iptables", None, flt_in, &input, true, add).await?;
        }
        Ok(())
    }

    async fn sync_iptables(&self, port: u16, add: bool) -> AppResult<()> {
        let _ipt = self.iptables_lock.lock().await;
        let port_str = port.to_string();
        let eth_lan = self.eth_lan_enabled.load(Ordering::Acquire);
        let bypass = self.captive_bypass.load(Ordering::Acquire);
        let (nat_pre, flt_in, v6_fwd) = tokio::join!(
            ChainSnapshot::fetch(&self.runner, "iptables", Some("nat"), "PREROUTING"),
            ChainSnapshot::fetch(&self.runner, "iptables", None, "INPUT"),
            ChainSnapshot::fetch(&self.runner, "ip6tables", None, "FORWARD"),
        );
        if add {
            for &iface in lan_ifaces(eth_lan) {
                let res = self
                    .sync_redirect_rules_with(
                        port,
                        iface,
                        !bypass,
                        nat_pre.as_ref(),
                        v6_fwd.as_ref(),
                    )
                    .await;
                if !bypass {
                    res?;
                }
                self.sync_input_rules_with(port, iface, true, flt_in.as_ref())
                    .await?;
            }
            self.sync_input_rules_with(port, "lo", true, flt_in.as_ref())
                .await?;
        } else {
            for &iface in lan_ifaces(true) {
                let _ = self
                    .sync_redirect_rules_with(port, iface, false, nat_pre.as_ref(), v6_fwd.as_ref())
                    .await;
                let _ = self
                    .sync_input_rules_with(port, iface, false, flt_in.as_ref())
                    .await;
            }
            let _ = self
                .sync_input_rules_with(port, "lo", false, flt_in.as_ref())
                .await;
            for proto in ["udp", "tcp"] {
                let legacy = ["INPUT", "-p", proto, "--dport", &port_str, "-j", "ACCEPT"];
                remove_rule_cached(&self.runner, "iptables", None, flt_in.as_ref(), &legacy).await;
            }
        }
        if let Some(dir) = self.config_path.parent() {
            let p = dir.join("state/doh_port");
            if add {
                let _ = write_atomic_async(p, port_str.into_bytes(), 0o600).await;
            } else {
                let _ = block_io(move || std::fs::remove_file(&p)).await;
            }
        }
        Ok(())
    }
}

fn build_doh_http_client(runner: &BinRunner) -> reqwest::Client {
    let mut tls = crate::config::shared_tls_config();
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let resolver = crate::dns::AndroidDnsResolver::lazy(runner.clone());
    reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .timeout(Duration::from_secs(10))
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_keepalive(Duration::from_secs(30))
        .http2_keep_alive_interval(Duration::from_secs(30))
        .http2_keep_alive_timeout(Duration::from_secs(10))
        .http2_keep_alive_while_idle(true)
        .dns_resolver(resolver.into_arc())
        .resolve(
            "dns.nextdns.io",
            SocketAddr::new(std::net::IpAddr::V4(NEXTDNS_BOOTSTRAP_IPV4), 443),
        )
        .build()
        .unwrap_or_else(|_| crate::config::shared_http_client(runner))
}

fn bootstrap_ips_for(cfg: &AgentConfig) -> Vec<String> {
    match cfg.doh_provider {
        DohProvider::Cloudflare => vec!["1.1.1.1".into(), "1.0.0.1".into()],
        DohProvider::Quad9 => vec!["9.9.9.9".into(), "149.112.112.112".into()],
        DohProvider::Nextdns => vec![NEXTDNS_BOOTSTRAP_IPV4.to_string(), "45.90.30.0".into()],
        DohProvider::Custom => cfg
            .doh_custom_url
            .as_deref()
            .and_then(|u| reqwest::Url::parse(u.trim()).ok())
            .and_then(|u| u.host_str().map(str::to_string))
            .filter(|h| {
                h.trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok()
            })
            .map(|h| vec![h.trim_matches(['[', ']']).to_string()])
            .unwrap_or_default(),
    }
}

fn extract_local_lan_label(qname: &str) -> Option<&str> {
    let label = qname.trim_end_matches('.').strip_suffix(".lan")?;
    (!label.is_empty() && !label.contains('.')).then_some(label)
}

fn extract_soa_min_ttl(msg: &Message) -> Option<u64> {
    msg.authorities.iter().find_map(|rec| match &rec.data {
        RData::SOA(soa) => Some(u64::from(soa.minimum.min(rec.ttl))),
        _ => None,
    })
}

fn servfail_response(req: &Message) -> Vec<u8> {
    dns_reply_base(req, ResponseCode::ServFail)
        .to_vec()
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "doh_tests.rs"]
mod doh_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::op::Query;
    use hickory_proto::rr::{Name, RecordType};

    #[test]
    fn builds_servfail_response_matching_query() {
        let mut msg = Message::query();
        msg.queries.push(Query::query(
            Name::from_ascii("example.com.").unwrap(),
            RecordType::A,
        ));
        assert_eq!(
            Message::from_vec(&servfail_response(&msg))
                .unwrap()
                .metadata
                .response_code,
            ResponseCode::ServFail
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn eth_lan_and_captive_bypass_preserve_config_and_listeners() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let (ipt_log, ip6_log) = (dir.path().join("ipt.log"), dir.path().join("ip6.log"));
        let stub = |p: &std::path::Path| {
            format!(
                "#!/bin/sh\necho \"$@\" >> \"{}\"\nfor a in \"$@\"; do [ \"$a\" = \"-C\" ] && exit 1; done\nexit 0\n",
                p.display()
            )
        };
        crate::test_support::write_sh_stubs(
            &bin,
            &[
                ("iptables", &stub(&ipt_log)),
                ("ip6tables", &stub(&ip6_log)),
            ],
        );

        let cfg = Arc::new(RwLock::new(AgentConfig::default()));
        cfg.write().await.doh_enabled = true;
        let proxy = DohProxy::new(
            BinRunner::new(&bin),
            Arc::clone(&cfg),
            dir.path().to_path_buf(),
            "127.0.0.1:0".parse().unwrap(),
            LogRing::new(),
        );
        let port = proxy.start_listeners().await.unwrap();
        proxy.sync_iptables(port, true).await.unwrap();

        std::fs::write(&ipt_log, "").unwrap();
        std::fs::write(&ip6_log, "").unwrap();
        proxy.set_eth_lan_enabled(true).await.unwrap();
        let ipt_calls = std::fs::read_to_string(&ipt_log).unwrap();
        assert!(ipt_calls.contains(&format!(
            "-t nat -A PREROUTING -i eth0 -p udp --dport 53 -j REDIRECT --to-ports {port}"
        )));
        assert!(ipt_calls.contains(&format!("-I INPUT -i eth0 -p tcp --dport {port} -j ACCEPT")));
        assert!(std::fs::read_to_string(&ip6_log)
            .unwrap()
            .contains("-I FORWARD -i eth0 -p udp --dport 53 -j DROP"));

        std::fs::write(&ipt_log, "").unwrap();
        std::fs::write(&ip6_log, "").unwrap();
        proxy.set_captive_bypass(true).await.unwrap();
        assert!(cfg.read().await.doh_enabled && proxy.active_listener_port().await == Some(port));
        let bypass_ipt = std::fs::read_to_string(&ipt_log).unwrap();
        assert!(bypass_ipt.contains("-t nat -D PREROUTING -i ap0 -p udp --dport 53 -j REDIRECT"));
        assert!(bypass_ipt.contains("-t nat -D PREROUTING -i eth0 -p tcp --dport 53 -j REDIRECT"));
        assert!(std::fs::read_to_string(&ip6_log)
            .unwrap()
            .contains("-D FORWARD -i eth0 -p udp --dport 53 -j DROP"));

        std::fs::write(&ipt_log, "").unwrap();
        std::fs::write(&ip6_log, "").unwrap();
        proxy.set_captive_bypass(false).await.unwrap();
        assert!(std::fs::read_to_string(&ipt_log)
            .unwrap()
            .contains("-t nat -A PREROUTING -i eth0 -p udp --dport 53 -j REDIRECT"));
        assert!(std::fs::read_to_string(&ip6_log)
            .unwrap()
            .contains("-I FORWARD -i ap0 -p tcp --dport 53 -j DROP"));
        proxy.stop_listeners().await;
    }
}
