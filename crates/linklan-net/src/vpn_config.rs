use std::fmt;
use std::net::{IpAddr, Ipv6Addr};
use std::ops::RangeInclusive;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};

use linklan_types::{DomainError, DomainResult};

pub const TAILSCALE_PREF: u16 = 5240;
pub const VPN_PREF_RANGE: RangeInclusive<u16> = 5241..=5249;

pub fn is_safe_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn is_allowed_wan_table(t: &str) -> bool {
    is_safe_token(t)
        && !matches!(
            t,
            "local" | "main" | "default" | "dummy0" | "52" | "tailscale0" | "local_network"
        )
        && !t.starts_with("legacy_")
}

pub fn validate_owner_id(o: &str) -> DomainResult<()> {
    let b = o.as_bytes();
    let ok = !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_".contains(c));
    ok.then_some(())
        .ok_or_else(|| DomainError::bad_request(format!("invalid owner id: {o}")))
}

pub fn validate_bypass_pref(p: u16) -> DomainResult<()> {
    (p == TAILSCALE_PREF || VPN_PREF_RANGE.contains(&p))
        .then_some(())
        .ok_or_else(|| DomainError::bad_request(format!("bypass pref {p} outside 5240..=5249")))
}

pub fn validate_fwmark(fw: &str) -> DomainResult<()> {
    let hx = |s: &str| {
        s.strip_prefix("0x").is_some_and(|h| {
            !h.is_empty() && h.len() <= 8 && h.bytes().all(|b| b.is_ascii_hexdigit())
        })
    };
    fw.split_once('/')
        .map_or_else(|| hx(fw), |(v, m)| hx(v) && hx(m))
        .then_some(())
        .ok_or_else(|| DomainError::bad_request(format!("invalid fwmark: {fw}")))
}

pub fn validate_table_name(t: &str) -> DomainResult<()> {
    (is_allowed_wan_table(t) || t == "52")
        .then_some(())
        .ok_or_else(|| DomainError::bad_request(format!("invalid route table: {t}")))
}

pub fn validate_iface_name(n: &str) -> DomainResult<()> {
    let ok = !n.is_empty()
        && n.len() <= 15
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    ok.then_some(())
        .ok_or_else(|| DomainError::bad_request(format!("invalid interface name: {n}")))
}

#[derive(Clone, Serialize, Deserialize)]
pub struct WireGuardConfig {
    pub interface_name: String,
    pub private_key: String,
    pub addresses: Vec<String>,
    pub dns: Vec<String>,
    pub mtu: u16,
    pub peer_public_key: String,
    pub preshared_key: Option<String>,
    pub endpoint: String,
    pub allowed_ips: Vec<String>,
    pub persistent_keepalive: Option<u16>,
}

impl fmt::Debug for WireGuardConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireGuardConfig")
            .field("interface_name", &self.interface_name)
            .field("private_key", &"[REDACTED]")
            .field("addresses", &self.addresses)
            .field("dns", &self.dns)
            .field("mtu", &self.mtu)
            .field("peer_public_key", &self.peer_public_key)
            .field(
                "preshared_key",
                &self.preshared_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("endpoint", &self.endpoint)
            .field("allowed_ips", &self.allowed_ips)
            .field("persistent_keepalive", &self.persistent_keepalive)
            .finish()
    }
}

impl WireGuardConfig {
    pub fn validate(&self) -> DomainResult<()> {
        validate_iface_name(&self.interface_name)?;
        validate_wg_key("private_key", &self.private_key)?;
        validate_wg_key("peer_public_key", &self.peer_public_key)?;
        if let Some(ref psk) = self.preshared_key {
            validate_wg_key("preshared_key", psk)?;
        }
        if self.addresses.is_empty() || self.allowed_ips.is_empty() {
            return Err(DomainError::bad_request(
                "addresses and allowed_ips required",
            ));
        }
        for c in self.addresses.iter().chain(&self.allowed_ips) {
            validate_cidr(c)?;
        }
        for ip in &self.dns {
            reject_unsafe("dns", ip)?;
            ip.parse::<IpAddr>()
                .map_err(|_| DomainError::bad_request("invalid dns IP"))?;
        }
        if !(1280..=9000).contains(&self.mtu) {
            return Err(DomainError::bad_request("mtu must be in 1280..=9000"));
        }
        validate_endpoint(&self.endpoint)
    }

    pub fn render_wg_conf(&self) -> String {
        self.render_wg_conf_with_fwmark(None)
    }

    pub fn render_wg_conf_with_fwmark(&self, fwmark: Option<u32>) -> String {
        let fm = fwmark
            .map(|m| format!("FwMark = 0x{m:x}\n"))
            .unwrap_or_default();
        let psk = self
            .preshared_key
            .as_deref()
            .map(|k| format!("PresharedKey = {k}\n"))
            .unwrap_or_default();
        let ka = self
            .persistent_keepalive
            .map(|v| format!("PersistentKeepalive = {v}\n"))
            .unwrap_or_default();
        format!(
            "[Interface]\nPrivateKey = {}\n{fm}\n[Peer]\nPublicKey = {}\n{psk}Endpoint = {}\nAllowedIPs = {}\n{ka}",
            self.private_key,
            self.peer_public_key,
            self.endpoint,
            self.allowed_ips.join(", ")
        )
    }

    pub fn parse_wg_conf(raw: &str, interface_name: &str) -> DomainResult<Self> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Section {
            None,
            Interface,
            Peer,
        }
        let mut section = Section::None;
        let mut private_key = String::new();
        let mut addresses = Vec::new();
        let mut dns = Vec::new();
        let mut mtu: u16 = 1420;
        let mut peer_public_key = String::new();
        let mut preshared_key: Option<String> = None;
        let mut endpoint = String::new();
        let mut allowed_ips = Vec::new();
        let mut persistent_keepalive: Option<u16> = None;
        let mut peer_count = 0usize;

        for raw_line in raw.lines() {
            let line = raw_line
                .split('#')
                .next()
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap_or("")
                .trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let name = line[1..line.len() - 1].trim().to_ascii_lowercase();
                section = match name.as_str() {
                    "interface" => Section::Interface,
                    "peer" => {
                        peer_count += 1;
                        if peer_count > 1 {
                            return Err(DomainError::bad_request(
                                "only single-peer wireguard .conf is supported",
                            ));
                        }
                        Section::Peer
                    }
                    _ => Section::None,
                };
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if val.is_empty() {
                continue;
            }
            match section {
                Section::Interface => match key.as_str() {
                    "privatekey" => private_key = val.to_string(),
                    "address" => {
                        for item in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                            addresses.push(item.to_string());
                        }
                    }
                    "dns" => {
                        for item in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                            dns.push(item.to_string());
                        }
                    }
                    "mtu" => {
                        mtu = val
                            .parse::<u16>()
                            .map_err(|_| DomainError::bad_request("invalid wireguard MTU"))?;
                    }
                    _ => {}
                },
                Section::Peer => match key.as_str() {
                    "publickey" => peer_public_key = val.to_string(),
                    "presharedkey" => preshared_key = Some(val.to_string()),
                    "endpoint" => endpoint = val.to_string(),
                    "allowedips" => {
                        for item in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                            allowed_ips.push(item.to_string());
                        }
                    }
                    "persistentkeepalive" => {
                        let ka = val.parse::<u16>().map_err(|_| {
                            DomainError::bad_request("invalid wireguard PersistentKeepalive")
                        })?;
                        persistent_keepalive = (ka > 0).then_some(ka);
                    }
                    _ => {}
                },
                Section::None => {}
            }
        }
        if allowed_ips.is_empty() {
            allowed_ips.push("0.0.0.0/0".to_string());
        }
        let cfg = Self {
            interface_name: interface_name.to_string(),
            private_key,
            addresses,
            dns,
            mtu,
            peer_public_key,
            preshared_key,
            endpoint,
            allowed_ips,
            persistent_keepalive,
        };
        cfg.validate()?;
        Ok(cfg)
    }
}

fn reject_unsafe(field: &str, v: &str) -> DomainResult<()> {
    let bad = v.is_empty()
        || v.chars()
            .any(|c| c.is_whitespace() || c.is_control() || ";|&$`'\"\\<>()".contains(c));
    (!bad)
        .then_some(())
        .ok_or_else(|| DomainError::bad_request(format!("wireguard {field} invalid characters")))
}

fn validate_wg_key(field: &str, k: &str) -> DomainResult<()> {
    reject_unsafe(field, k)?;
    let d = STANDARD
        .decode(k)
        .map_err(|_| DomainError::bad_request(format!("wireguard {field} bad base64")))?;
    (d.len() == 32).then_some(()).ok_or_else(|| {
        DomainError::bad_request(format!("wireguard {field} must decode to 32 bytes"))
    })
}

fn validate_cidr(c: &str) -> DomainResult<()> {
    reject_unsafe("cidr", c)?;
    let (ip, m) = c
        .split_once('/')
        .ok_or_else(|| DomainError::bad_request("invalid CIDR"))?;
    let a: IpAddr = ip
        .parse()
        .map_err(|_| DomainError::bad_request("invalid CIDR IP"))?;
    let p: u8 = m
        .parse()
        .map_err(|_| DomainError::bad_request("invalid CIDR prefix"))?;
    (p <= if a.is_ipv4() { 32 } else { 128 })
        .then_some(())
        .ok_or_else(|| DomainError::bad_request("CIDR prefix out of range"))
}

fn validate_endpoint(ep: &str) -> DomainResult<()> {
    reject_unsafe("endpoint", ep)?;
    let bracket = ep.starts_with('[');
    let (h, ps) = if bracket {
        ep[1..].split_once("]:")
    } else {
        ep.rsplit_once(':')
    }
    .ok_or_else(|| DomainError::bad_request("invalid wireguard endpoint"))?;
    if h.is_empty() || ((bracket || h.contains(':')) && h.parse::<Ipv6Addr>().is_err()) {
        return Err(DomainError::bad_request("invalid wireguard endpoint host"));
    }
    let port: u16 = ps
        .parse()
        .map_err(|_| DomainError::bad_request("invalid wireguard endpoint port"))?;
    (port != 0)
        .then_some(())
        .ok_or_else(|| DomainError::bad_request("wireguard endpoint port cannot be 0"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_wireguard_conf_and_rejects_multi_peer() {
        let priv_k = STANDARD.encode([0x10u8; 32]);
        let pub_k = STANDARD.encode([0x20u8; 32]);
        let psk = STANDARD.encode([0x30u8; 32]);
        let raw = format!(
            "# comment\n[Interface]\nPrivateKey = {priv_k}\nAddress = 10.9.0.2/32, fd00::2/128\nDNS = 1.1.1.1, 9.9.9.9\nMTU = 1380\n\n[Peer]\nPublicKey = {pub_k}\nPresharedKey = {psk}\nEndpoint = 198.51.100.2:51820\nAllowedIPs = 0.0.0.0/0, ::/0\nPersistentKeepalive = 25\n"
        );
        let parsed = WireGuardConfig::parse_wg_conf(&raw, "wg0").unwrap();
        assert_eq!(parsed.mtu, 1380);
        assert_eq!(parsed.addresses, vec!["10.9.0.2/32", "fd00::2/128"]);
        assert_eq!(parsed.dns, vec!["1.1.1.1", "9.9.9.9"]);
        assert_eq!(parsed.persistent_keepalive, Some(25));
        assert_eq!(parsed.preshared_key.as_deref(), Some(psk.as_str()));

        let multi = format!("{raw}\n[Peer]\nPublicKey = {pub_k}\nEndpoint = 198.51.100.3:51820\n");
        assert!(WireGuardConfig::parse_wg_conf(&multi, "wg0").is_err());
    }
}
