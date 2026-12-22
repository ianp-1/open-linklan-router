use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use hickory_proto::op::Message;
use hickory_proto::rr::RData;
use tokio::net::UdpSocket;

use super::DiscoveredDevice;

const KNOWN_SERVICES: &[&str] = &[
    "_companion-link",
    "_device-info",
    "_airplay",
    "_raop",
    "_googlecast",
    "_hap",
    "_smb",
    "_ipp",
    "_printer",
    "_spotify-connect",
    "_androidtvremote2",
    "_workstation",
];

pub fn build_mdns_ptr_query(qnames: &[&str]) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(12 + qnames.len() * 28);
    let qd = (qnames.len() as u16).to_be_bytes();
    pkt.extend_from_slice(&[0, 0, 0, 0, qd[0], qd[1], 0, 0, 0, 0, 0, 0]);
    for raw in qnames {
        let trimmed = raw.trim_end_matches('.');
        for label in trimmed.split('.').filter(|s| !s.is_empty()) {
            let b = label.as_bytes();
            let len = b.len().min(63);
            pkt.push(len as u8);
            pkt.extend_from_slice(&b[..len]);
        }
        pkt.extend_from_slice(&[0, 0, 12, 0x80, 0x01]);
    }
    pkt
}

pub fn build_netbios_nbstat_query(tx_id: u16) -> [u8; 50] {
    let mut pkt = [0u8; 50];
    pkt[0..2].copy_from_slice(&tx_id.to_be_bytes());
    pkt[5] = 1;
    pkt[12] = 32;
    pkt[13] = b'C';
    pkt[14] = b'K';
    pkt[15..45].fill(b'A');
    pkt[45] = 0;
    pkt[46..48].copy_from_slice(&0x0021u16.to_be_bytes());
    pkt[48..50].copy_from_slice(&0x0001u16.to_be_bytes());
    pkt
}

pub fn parse_netbios_nbstat_response(buf: &[u8]) -> Option<String> {
    if buf.len() < 57 {
        return None;
    }
    let qdcount = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    let ancount = u16::from_be_bytes([buf[6], buf[7]]) as usize;
    let mut pos = 12usize;
    for _ in 0..qdcount {
        pos = skip_dns_name(buf, pos)?;
        pos = pos.checked_add(4)?;
    }
    for _ in 0..ancount {
        pos = skip_dns_name(buf, pos)?;
        if pos + 10 > buf.len() {
            return None;
        }
        let rtype = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
        let rdlen = u16::from_be_bytes([buf[pos + 8], buf[pos + 9]]) as usize;
        pos += 10;
        if pos + rdlen > buf.len() {
            return None;
        }
        if rtype == 0x0021 && rdlen >= 1 {
            let count = buf[pos] as usize;
            let mut off = pos + 1;
            for _ in 0..count {
                if off + 18 > pos + rdlen {
                    break;
                }
                let raw_name = &buf[off..off + 15];
                let suffix = buf[off + 15];
                let flags = u16::from_be_bytes([buf[off + 16], buf[off + 17]]);
                off += 18;
                let is_unique = (flags & 0x8000) == 0;
                if is_unique && (suffix == 0x00 || suffix == 0x20) {
                    let s = String::from_utf8_lossy(raw_name).trim().to_string();
                    if !s.is_empty() && s.is_ascii() {
                        return Some(s);
                    }
                }
            }
        }
        pos += rdlen;
    }
    None
}

fn skip_dns_name(buf: &[u8], mut pos: usize) -> Option<usize> {
    let mut steps = 0;
    loop {
        if pos >= buf.len() || steps > 64 {
            return None;
        }
        let len = buf[pos];
        if (len & 0xc0) == 0xc0 {
            return pos.checked_add(2);
        }
        if len == 0 {
            return pos.checked_add(1);
        }
        pos = pos.checked_add(1 + len as usize)?;
        steps += 1;
    }
}

pub fn parse_mdns_packet(
    buf: &[u8],
    sender_ip: Option<Ipv4Addr>,
) -> Vec<(Option<Ipv4Addr>, DiscoveredDevice)> {
    let Ok(msg) = Message::from_vec(buf) else {
        return Vec::new();
    };
    let mut dev = DiscoveredDevice::default();
    let mut resolved_ip: Option<Ipv4Addr> = None;

    for rec in msg.answers.iter().chain(msg.additionals.iter()) {
        let owner = rec.name.to_utf8();
        let owner_lower = owner.to_ascii_lowercase();
        match &rec.data {
            RData::A(a) => {
                resolved_ip = Some(a.0);
                if dev.mdns_host.is_none() && owner_lower.contains(".local") {
                    dev.mdns_host = Some(clean_local_host(&owner));
                }
            }
            RData::PTR(ptr) => {
                if owner_lower.ends_with(".in-addr.arpa.") {
                    let target = ptr.0.to_utf8();
                    dev.mdns_host = Some(clean_local_host(&target));
                } else {
                    for svc in KNOWN_SERVICES {
                        if owner_lower.starts_with(svc) {
                            if !dev.services.iter().any(|s| s == svc) {
                                dev.services.push((*svc).to_string());
                            }
                            if let Some(inst) = extract_instance_name(&ptr.0, svc) {
                                if dev.friendly_name.is_none() {
                                    dev.friendly_name = Some(inst);
                                }
                            }
                            break;
                        }
                    }
                }
            }
            RData::SRV(srv) => {
                let host = srv.target.to_utf8();
                if host.to_ascii_lowercase().contains(".local") && dev.mdns_host.is_none() {
                    dev.mdns_host = Some(clean_local_host(&host));
                }
            }
            RData::TXT(txt) => {
                for chunk in txt.txt_data.iter() {
                    let s = String::from_utf8_lossy(chunk);
                    let Some((k, v)) = s.split_once('=') else {
                        continue;
                    };
                    let val = v.trim();
                    if val.is_empty() {
                        continue;
                    }
                    match k.trim() {
                        "rpMd" => {
                            dev.model_code = Some(val.to_string());
                            dev.vendor_hint = Some("Apple".to_string());
                        }
                        "model" => {
                            if dev.model_code.is_none() {
                                dev.model_code = Some(val.to_string());
                            }
                            if is_apple_model_code(val) {
                                dev.vendor_hint = Some("Apple".to_string());
                            }
                        }
                        "fn" => {
                            dev.friendly_name = Some(val.to_string());
                        }
                        "md" => {
                            dev.model_display = Some(val.to_string());
                        }
                        "ty" => {
                            if dev.model_display.is_none() {
                                dev.model_display = Some(val.to_string());
                            }
                        }
                        "manufacturer" | "mf" if dev.vendor_hint.is_none() => {
                            dev.vendor_hint = Some(val.to_string());
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    if !dev.has_identity() && dev.services.is_empty() && dev.vendor_hint.is_none() {
        return Vec::new();
    }
    vec![(resolved_ip.or(sender_ip), dev)]
}

fn is_apple_model_code(code: &str) -> bool {
    [
        "iPhone",
        "iPad",
        "Mac",
        "iMac",
        "Watch",
        "AppleTV",
        "AudioAccessory",
        "RealityDevice",
    ]
    .iter()
    .any(|p| code.starts_with(p))
}

fn clean_local_host(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('.');
    trimmed
        .strip_suffix(".local")
        .or_else(|| trimmed.strip_suffix(".LOCAL"))
        .unwrap_or(trimmed)
        .to_string()
}

fn extract_instance_name(target: &hickory_proto::rr::Name, svc: &str) -> Option<String> {
    let svc_bytes = svc.as_bytes();
    let idx = target
        .iter()
        .position(|label| label.eq_ignore_ascii_case(svc_bytes))?;
    if idx == 0 {
        return None;
    }
    let raw = target
        .iter()
        .take(idx)
        .map(|label| String::from_utf8_lossy(label).into_owned())
        .collect::<Vec<_>>()
        .join(".");
    let cleaned = if svc == "_raop" {
        raw.split_once('@').map(|(_, rest)| rest).unwrap_or(&raw)
    } else {
        &raw
    }
    .trim();
    (!cleaned.is_empty()).then(|| cleaned.to_string())
}

pub async fn probe_mdns_unicast(ip: Ipv4Addr, port: u16) -> Option<DiscoveredDevice> {
    let sock = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))
        .await
        .ok()?;
    let target = SocketAddr::V4(SocketAddrV4::new(ip, port));
    let mut merged = DiscoveredDevice::default();
    let ptr_rev = format!(
        "{}.{}.{}.{}.in-addr.arpa.",
        ip.octets()[3],
        ip.octets()[2],
        ip.octets()[1],
        ip.octets()[0]
    );
    let q_rev = build_mdns_ptr_query(&[&ptr_rev]);
    let _ = sock.send_to(&q_rev, target).await;
    for chunk in KNOWN_SERVICES.chunks(6) {
        let names: Vec<String> = chunk.iter().map(|s| format!("{s}._tcp.local.")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let _ = sock.send_to(&build_mdns_ptr_query(&refs), target).await;
    }

    let mut buf = [0u8; 2048];
    let deadline = tokio::time::Instant::now() + Duration::from_millis(350);
    loop {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            break;
        }
        match tokio::time::timeout(rem, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, _))) => {
                for (_, dev) in parse_mdns_packet(&buf[..n], Some(ip)) {
                    merged.merge_from(&dev);
                }
            }
            _ => break,
        }
    }
    (merged.has_identity() || !merged.services.is_empty()).then_some(merged)
}

pub async fn probe_netbios_nbstat(ip: Ipv4Addr, port: u16) -> Option<String> {
    use rand::rngs::SysRng;
    use rand::TryRng;
    let sock = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))
        .await
        .ok()?;
    let target = SocketAddr::V4(SocketAddrV4::new(ip, port));
    let mut id_bytes = [0u8; 2];
    SysRng.try_fill_bytes(&mut id_bytes).ok()?;
    let q = build_netbios_nbstat_query(u16::from_be_bytes(id_bytes));
    sock.send_to(&q, target).await.ok()?;
    let mut buf = [0u8; 1024];
    let (n, _) = tokio::time::timeout(Duration::from_millis(300), sock.recv_from(&mut buf))
        .await
        .ok()?
        .ok()?;
    parse_netbios_nbstat_response(&buf[..n])
}
