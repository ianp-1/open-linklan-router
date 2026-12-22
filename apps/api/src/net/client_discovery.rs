#[path = "client_discovery_probes.rs"]
mod probes;

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::sync::{Mutex, Semaphore};

use crate::clock::boottime_secs;
pub use probes::{
    build_mdns_ptr_query, build_netbios_nbstat_query, parse_mdns_packet,
    parse_netbios_nbstat_response, probe_mdns_unicast, probe_netbios_nbstat,
};

const MDNS_PORT: u16 = 5353;
const MDNS_MCAST_ADDR: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const MDNS_REJOIN_INTERVAL: Duration = Duration::from_secs(30);
const NETBIOS_PORT: u16 = 137;
const MAX_CACHE_ENTRIES: usize = 128;
pub const DISCOVERY_TTL_SECS: u64 = 180;
const PROBE_COOLDOWN_SECS: u64 = 20;
const MAX_CONCURRENT_PROBES: usize = 4;

pub use linklan_net::client_identity::DiscoveredDevice;

#[derive(Clone)]
pub struct DiscoveryCache {
    inner: Arc<Mutex<HashMap<Ipv4Addr, DiscoveredDevice>>>,
    semaphore: Arc<Semaphore>,
}

impl Default for DiscoveryCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DiscoveryCache {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_PROBES)),
        }
    }

    pub async fn get(&self, ip: Ipv4Addr) -> Option<DiscoveredDevice> {
        self.inner.lock().await.get(&ip).cloned()
    }

    pub async fn snapshot(&self) -> HashMap<Ipv4Addr, DiscoveredDevice> {
        self.inner.lock().await.clone()
    }

    pub async fn should_probe(&self, ip: Ipv4Addr, now_s: u64) -> bool {
        let guard = self.inner.lock().await;
        match guard.get(&ip) {
            None => true,
            Some(entry) => {
                let age = now_s.saturating_sub(entry.last_probed_s);
                if entry.has_identity() {
                    age >= DISCOVERY_TTL_SECS
                } else {
                    age >= PROBE_COOLDOWN_SECS
                }
            }
        }
    }

    fn evict_if_full(guard: &mut HashMap<Ipv4Addr, DiscoveredDevice>, ip: Ipv4Addr) {
        if guard.len() >= MAX_CACHE_ENTRIES && !guard.contains_key(&ip) {
            if let Some(oldest) = guard
                .iter()
                .min_by_key(|(_, v)| v.last_probed_s)
                .map(|(k, _)| *k)
            {
                guard.remove(&oldest);
            }
        }
    }

    pub async fn mark_probed(&self, ip: Ipv4Addr, now_s: u64) {
        let mut guard = self.inner.lock().await;
        Self::evict_if_full(&mut guard, ip);
        guard.entry(ip).or_default().last_probed_s = now_s;
    }

    pub async fn ingest(&self, ip: Ipv4Addr, info: &DiscoveredDevice) -> bool {
        let mut guard = self.inner.lock().await;
        Self::evict_if_full(&mut guard, ip);
        let entry = guard.entry(ip).or_default();
        let changed = entry.merge_from(info);
        if changed && entry.last_probed_s == 0 {
            entry.last_probed_s = boottime_secs();
        }
        changed
    }

    pub fn spawn_passive_mdns_listener(
        &self,
        eth_lan_enabled: Arc<AtomicBool>,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) {
        let cache = self.clone();
        tokio::spawn(async move {
            let Some(sock) = bind_mdns_multicast_socket() else {
                return;
            };
            let mut joined = Vec::new();
            join_missing_mdns_ifaces(&sock, eth_lan_enabled.load(Ordering::Acquire), &mut joined);
            let mut last_rejoin = tokio::time::Instant::now();
            let mut buf = [0u8; 2048];
            loop {
                if last_rejoin.elapsed() >= MDNS_REJOIN_INTERVAL {
                    join_missing_mdns_ifaces(
                        &sock,
                        eth_lan_enabled.load(Ordering::Acquire),
                        &mut joined,
                    );
                    last_rejoin = tokio::time::Instant::now();
                }
                let recv = match tokio::time::timeout(
                    MDNS_REJOIN_INTERVAL,
                    sock.recv_from(&mut buf),
                )
                .await
                {
                    Ok(res) => res,
                    Err(_) => continue,
                };
                let Ok((n, src)) = recv else {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                };
                let SocketAddr::V4(v4) = src else {
                    continue;
                };
                let sender = *v4.ip();
                if !is_private_lan_v4(sender) {
                    continue;
                }
                let records = parse_mdns_packet(&buf[..n], Some(sender));
                let mut changed = false;
                for (opt_ip, dev) in records {
                    let target = opt_ip.unwrap_or(sender);
                    if is_private_lan_v4(target) && cache.ingest(target, &dev).await {
                        changed = true;
                    }
                }
                if changed {
                    on_change();
                }
            }
        });
    }

    pub fn spawn_probe(&self, ip: Ipv4Addr, on_change: Arc<dyn Fn() + Send + Sync>) {
        let cache = self.clone();
        tokio::spawn(async move {
            let now = boottime_secs();
            if !cache.should_probe(ip, now).await {
                return;
            }
            let Ok(_permit) = cache.semaphore.clone().try_acquire_owned() else {
                return;
            };
            cache.mark_probed(ip, now).await;
            let mut changed = false;
            if let Some(dev) = probe_mdns_unicast(ip, MDNS_PORT).await {
                if cache.ingest(ip, &dev).await {
                    changed = true;
                }
            }
            if let Some(nb) = probe_netbios_nbstat(ip, NETBIOS_PORT).await {
                let dev = DiscoveredDevice {
                    netbios_name: Some(nb),
                    ..Default::default()
                };
                if cache.ingest(ip, &dev).await {
                    changed = true;
                }
            }
            if changed {
                on_change();
            }
        });
    }
}

fn is_private_lan_v4(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_loopback()
}

fn discover_mdns_mcast_ifaces(eth_lan_enabled: bool) -> Vec<Ipv4Addr> {
    let mut ifaces = vec![Ipv4Addr::UNSPECIFIED];
    #[cfg(unix)]
    {
        use std::ffi::CStr;
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        // SAFETY: standard POSIX getifaddrs/freeifaddrs pair; null-checks every pointer before deref.
        unsafe {
            if libc::getifaddrs(&mut head) == 0 {
                let mut cur = head;
                while !cur.is_null() {
                    let ifa = &*cur;
                    if !ifa.ifa_name.is_null() && !ifa.ifa_addr.is_null() {
                        let name = CStr::from_ptr(ifa.ifa_name).to_string_lossy();
                        let is_lan = matches!(name.as_ref(), "ap0" | "rndis0")
                            || (eth_lan_enabled && name.as_ref() == "eth0");
                        if is_lan && i32::from((*ifa.ifa_addr).sa_family) == libc::AF_INET {
                            let sa = &*(ifa.ifa_addr.cast::<libc::sockaddr_in>());
                            let ip = Ipv4Addr::from(u32::from_be(sa.sin_addr.s_addr));
                            if !ip.is_unspecified() && !ifaces.contains(&ip) {
                                ifaces.push(ip);
                            }
                        }
                    }
                    cur = ifa.ifa_next;
                }
                libc::freeifaddrs(head);
            }
        }
    }
    #[cfg(not(unix))]
    let _ = eth_lan_enabled;
    ifaces
}

fn join_missing_mdns_ifaces(sock: &UdpSocket, eth_lan_enabled: bool, joined: &mut Vec<Ipv4Addr>) {
    for iface in discover_mdns_mcast_ifaces(eth_lan_enabled) {
        if joined.contains(&iface) {
            continue;
        }
        if sock.join_multicast_v4(MDNS_MCAST_ADDR, iface).is_ok() {
            joined.push(iface);
        }
    }
}

fn bind_mdns_multicast_socket() -> Option<UdpSocket> {
    #[cfg(unix)]
    let std_sock = {
        use std::os::unix::io::FromRawFd;
        // SAFETY: creates a fresh UDP socket fd with SO_REUSEADDR/SO_REUSEPORT before wrapping in UdpSocket.
        unsafe {
            let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
            if fd < 0 {
                return None;
            }
            let one: libc::c_int = 1;
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_REUSEADDR,
                (&one as *const libc::c_int).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_REUSEPORT,
                (&one as *const libc::c_int).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
            let mut addr: libc::sockaddr_in = std::mem::zeroed();
            addr.sin_family = libc::AF_INET as libc::sa_family_t;
            addr.sin_port = MDNS_PORT.to_be();
            addr.sin_addr = libc::in_addr { s_addr: 0 };
            if libc::bind(
                fd,
                (&addr as *const libc::sockaddr_in).cast(),
                std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
            ) != 0
            {
                libc::close(fd);
                return None;
            }
            std::net::UdpSocket::from_raw_fd(fd)
        }
    };
    #[cfg(not(unix))]
    let std_sock = std::net::UdpSocket::bind(std::net::SocketAddrV4::new(
        Ipv4Addr::UNSPECIFIED,
        MDNS_PORT,
    ))
    .ok()?;
    let _ = std_sock.set_nonblocking(true);
    UdpSocket::from_std(std_sock).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::op::{Message, MessageType};
    use hickory_proto::rr::rdata::{A, PTR, SRV, TXT};
    use hickory_proto::rr::{Name, RData, Record};
    use std::net::SocketAddrV4;
    use std::str::FromStr;

    fn sample_apple_mdns_reply() -> Vec<u8> {
        let mut msg = Message::query();
        msg.metadata.message_type = MessageType::Response;
        let ptr_name = Name::from_str("_companion-link._tcp.local.").unwrap();
        let inst = Name::from_labels([
            b"Alex iPhone".as_slice(),
            b"_companion-link".as_slice(),
            b"_tcp".as_slice(),
            b"local".as_slice(),
        ])
        .unwrap();
        msg.answers.push(Record::from_rdata(
            ptr_name,
            120,
            RData::PTR(PTR(inst.clone())),
        ));
        msg.additionals.push(Record::from_rdata(
            inst.clone(),
            120,
            RData::TXT(TXT::try_new([b"rpMd=iPhone17,1".to_vec()].into_iter()).unwrap()),
        ));
        let host = Name::from_str("Alex-iPhone.local.").unwrap();
        msg.additionals.push(Record::from_rdata(
            inst,
            120,
            RData::SRV(SRV::new(0, 0, 49152, host.clone())),
        ));
        msg.additionals.push(Record::from_rdata(
            host,
            120,
            RData::A(A(Ipv4Addr::new(192, 168, 43, 24))),
        ));
        msg.to_vec().unwrap()
    }

    #[test]
    fn parses_mdns_apple_cast_and_netbios_responses() {
        let pkt = sample_apple_mdns_reply();
        let parsed = parse_mdns_packet(&pkt, None);
        assert_eq!(parsed.len(), 1);
        let (ip, dev) = &parsed[0];
        assert_eq!(*ip, Some(Ipv4Addr::new(192, 168, 43, 24)));
        assert_eq!(dev.friendly_name.as_deref(), Some("Alex iPhone"));
        assert_eq!(dev.mdns_host.as_deref(), Some("alex-iphone"));
        assert_eq!(dev.model_code.as_deref(), Some("iPhone17,1"));
        assert_eq!(dev.vendor_hint.as_deref(), Some("Apple"));
        assert!(dev.services.contains(&"_companion-link".to_string()));

        let mut cast = Message::query();
        cast.metadata.message_type = MessageType::Response;
        cast.answers.push(Record::from_rdata(
            Name::from_str("TV._googlecast._tcp.local.").unwrap(),
            120,
            RData::TXT(
                TXT::try_new(
                    [
                        b"fn=Living Room TV".to_vec(),
                        b"md=Chromecast Ultra".to_vec(),
                    ]
                    .into_iter(),
                )
                .unwrap(),
            ),
        ));
        let cp = parse_mdns_packet(
            &cast.to_vec().unwrap(),
            Some(Ipv4Addr::new(192, 168, 43, 50)),
        );
        assert_eq!(cp[0].1.friendly_name.as_deref(), Some("Living Room TV"));
        assert_eq!(cp[0].1.model_display.as_deref(), Some("Chromecast Ultra"));

        let mut nb = build_netbios_nbstat_query(0x1337).to_vec();
        nb[2] = 0x84;
        nb[5] = 0;
        nb[7] = 1;
        nb.truncate(12);
        nb.extend_from_slice(&[32]);
        nb.extend_from_slice(b"CKAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        nb.push(0);
        nb.extend_from_slice(&0x0021u16.to_be_bytes());
        nb.extend_from_slice(&0x0001u16.to_be_bytes());
        nb.extend_from_slice(&0u32.to_be_bytes());
        nb.extend_from_slice(&19u16.to_be_bytes());
        nb.push(1);
        nb.extend_from_slice(b"WORKSTATION-01 ");
        nb.push(0x00);
        nb.extend_from_slice(&0x0400u16.to_be_bytes());
        assert_eq!(
            parse_netbios_nbstat_response(&nb).as_deref(),
            Some("WORKSTATION-01")
        );
    }

    #[tokio::test]
    async fn loopback_mdns_unicast_probe_roundtrips() {
        let srv = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let port = srv.local_addr().unwrap().port();
        let reply = sample_apple_mdns_reply();
        let task = tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            if let Ok((_, peer)) = srv.recv_from(&mut buf).await {
                let _ = srv.send_to(&reply, peer).await;
            }
        });
        let found = probe_mdns_unicast(Ipv4Addr::LOCALHOST, port).await.unwrap();
        assert_eq!(found.friendly_name.as_deref(), Some("Alex iPhone"));
        assert_eq!(found.model_code.as_deref(), Some("iPhone17,1"));
        task.abort();
    }

    #[test]
    fn discover_mdns_mcast_ifaces_starts_with_unspecified() {
        let ifaces = discover_mdns_mcast_ifaces(false);
        assert_eq!(ifaces.first(), Some(&Ipv4Addr::UNSPECIFIED));
    }
}
