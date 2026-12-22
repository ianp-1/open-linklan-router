use std::sync::OnceLock;

const OUI_TSV: &str = include_str!("../data/oui.tsv");

const HEX_INVALID: u8 = 0xFF;

const HEX_LUT: [u8; 256] = {
    let mut t = [HEX_INVALID; 256];
    let mut i = 0usize;
    while i < 10 {
        t[(b'0' as usize) + i] = i as u8;
        i += 1;
    }
    let mut j = 0usize;
    while j < 6 {
        t[(b'a' as usize) + j] = (10 + j) as u8;
        t[(b'A' as usize) + j] = (10 + j) as u8;
        j += 1;
    }
    t
};

struct OuiIndex {
    keys: Vec<u32>,
    vendors: Vec<&'static str>,
    /// Start/end range in `keys`/`vendors` for each first-octet value `0..=255`.
    buckets: [(u16, u16); 256],
}

static OUI_INDEX: OnceLock<OuiIndex> = OnceLock::new();

#[inline]
fn decode_hex_pair(hi: u8, lo: u8) -> Option<u8> {
    let h = HEX_LUT[hi as usize];
    let l = HEX_LUT[lo as usize];
    if (h | l) & 0xF0 != 0 {
        None
    } else {
        Some((h << 4) | l)
    }
}

#[inline]
fn parse_first_mac_byte(mac: &str) -> Option<u8> {
    let b = mac.as_bytes();
    if b.len() >= 2 && (b.len() == 2 || b[2] == b':') {
        if let Some(v) = decode_hex_pair(b[0], b[1]) {
            return Some(v);
        }
    }
    let part = mac.split(':').next()?;
    u8::from_str_radix(part.trim(), 16).ok()
}

#[inline]
fn parse_oui_u32(mac: &str) -> Option<u32> {
    let b = mac.as_bytes();
    if b.len() >= 8 && b[2] == b':' && b[5] == b':' && (b.len() == 8 || b[8] == b':') {
        if let (Some(b0), Some(b1), Some(b2)) = (
            decode_hex_pair(b[0], b[1]),
            decode_hex_pair(b[3], b[4]),
            decode_hex_pair(b[6], b[7]),
        ) {
            return Some((u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2));
        }
    }
    let mut parts = mac.split(':');
    let b0 = u8::from_str_radix(parts.next()?.trim(), 16).ok()?;
    let b1 = u8::from_str_radix(parts.next()?.trim(), 16).ok()?;
    let b2 = u8::from_str_radix(parts.next()?.trim(), 16).ok()?;
    Some((u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2))
}

#[inline]
pub fn is_randomized_mac(mac: &str) -> bool {
    let Some(first) = parse_first_mac_byte(mac) else {
        return false;
    };
    (first & 0x02) != 0
}

#[inline]
pub fn lookup_oui_vendor(mac: &str) -> Option<&'static str> {
    let oui = parse_oui_u32(mac)?;
    if (oui & 0x0002_0000) != 0 {
        return None;
    }
    let idx = oui_index();
    let (start, end) = idx.buckets[(oui >> 16) as usize];
    let slice = &idx.keys[usize::from(start)..usize::from(end)];
    if slice.len() <= 8 {
        for (off, &k) in slice.iter().enumerate() {
            if k == oui {
                return Some(idx.vendors[usize::from(start) + off]);
            }
            if k > oui {
                return None;
            }
        }
        None
    } else {
        slice
            .binary_search(&oui)
            .ok()
            .map(|off| idx.vendors[usize::from(start) + off])
    }
}

fn oui_index() -> &'static OuiIndex {
    OUI_INDEX.get_or_init(parse_oui_index)
}

fn parse_oui_index() -> OuiIndex {
    let est = OUI_TSV.lines().count();
    let mut keys = Vec::with_capacity(est);
    let mut vendors = Vec::with_capacity(est);
    let mut buckets = [(0u16, 0u16); 256];

    for line in OUI_TSV.lines() {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (prefix_raw, vendor) = trimmed
            .split_once('\t')
            .expect("oui.tsv row must be tab-separated");
        let prefix = parse_oui_u32(prefix_raw).expect("oui.tsv prefix must be XX:XX:XX hex");
        keys.push(prefix);
        vendors.push(vendor);
    }

    let mut i = 0usize;
    while i < keys.len() {
        let b0 = (keys[i] >> 16) as usize;
        let start = i as u16;
        while i < keys.len() && ((keys[i] >> 16) as usize) == b0 {
            i += 1;
        }
        buckets[b0] = (start, i as u16);
    }

    OuiIndex {
        keys,
        vendors,
        buckets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oui_table_is_strictly_sorted_and_handles_randomized_macs() {
        let idx = oui_index();
        assert!(!idx.keys.is_empty(), "OUI table must not be empty");
        for win in idx.keys.windows(2) {
            assert!(
                win[0] < win[1],
                "OUI table out of order: {:06x} >= {:06x}",
                win[0],
                win[1]
            );
        }
        assert!(is_randomized_mac("02:00:00:00:00:01"));
        assert!(is_randomized_mac("b6:00:00:00:00:01"));
        assert_eq!(lookup_oui_vendor("02:00:00:00:00:01"), None);
        assert!(!is_randomized_mac("00:03:93:00:00:01"));
        assert_eq!(lookup_oui_vendor("00:03:93:00:00:01"), Some("Apple"));
        assert_eq!(lookup_oui_vendor("7c:bb:8a:00:00:01"), Some("Nintendo"));
        assert_eq!(lookup_oui_vendor("dc:a6:32:00:00:01"), Some("Raspberry Pi"));
        assert_eq!(lookup_oui_vendor("f0:9f:c2:00:00:01"), Some("Ubiquiti"));
        assert_eq!(lookup_oui_vendor("94:fc:03:00:00:01"), Some("GL.iNet"));
        assert_eq!(lookup_oui_vendor("24:0a:c4:00:00:01"), Some("Espressif"));
    }
}
