use std::net::IpAddr;

use linklan_types::{BandEntry, DomainError, DomainResult, LteAnchorMetrics, NrLegMetrics};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveRat {
    NrSa,
    NrNsa,
    Lte,
    Legacy,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EcsqMetrics {
    pub rsrp: f64,
    pub rsrq: f64,
    pub sinr: f64,
    pub rssi: f64,
    pub primary_band: String,
    pub ca_summary: String,
    pub network_mode: String,
    pub lte_anchor: Option<LteAnchorMetrics>,
    pub nr_leg: Option<NrLegMetrics>,
    pub lte_rsrp: Option<i32>,
    pub lte_sinr: Option<i32>,
    pub nr_rsrp: Option<i32>,
    pub nr_sinr: Option<i32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EcellSummary {
    pub cell_count: usize,
    pub serving_rat: Option<u8>,
    pub pci: Option<u32>,
    pub arfcn: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdnAddressContext {
    pub cid: u8,
    pub apn: String,
    pub local_ip: Option<IpAddr>,
    pub ipv6_dotted_raw: Option<String>,
    pub dns1: Option<IpAddr>,
    pub dns2: Option<IpAddr>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpbsehMasks {
    pub gsm_mask: String,
    pub umts_mask: String,
    pub lte_mask: String,
    pub nr_mask: String,
    pub nr_cap_mask: String,
}

pub fn parse_cme_error(raw: &str) -> Option<i32> {
    raw.lines().find_map(|line| {
        let t = line.trim();
        strip_prefix_ci(t, "+CME ERROR:")
            .or_else(|| strip_prefix_ci(t, "+CMS ERROR:"))
            .and_then(|rest| rest.trim().parse::<i32>().ok())
    })
}

pub fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|h| h.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

pub fn decode_band_mask(hex_mask: &str, prefix: &str, supported_mask: &str) -> Vec<BandEntry> {
    let active_w = parse_hex_words(hex_mask);
    let sup_w = parse_hex_words(supported_mask);
    let mut entries = Vec::new();
    for w in 0..active_w.len().max(sup_w.len()) {
        let aw = active_w.get(w).copied().unwrap_or(0);
        let sw = sup_w.get(w).copied().unwrap_or(aw);
        for bit in 0..32u32 {
            let m = 1u32 << bit;
            if (sw & m) != 0 || (aw & m) != 0 {
                let band = (w as u32) * 32 + bit + 1;
                entries.push(BandEntry {
                    band,
                    label: format!("{prefix}{band}"),
                    supported: (sw & m) != 0,
                    enabled: (aw & m) != 0,
                });
            }
        }
    }
    entries
}

pub fn encode_band_mask(bands: &[u32], min_words: usize) -> DomainResult<String> {
    let max_b = bands.iter().copied().max().unwrap_or(1);
    let words_len = (((max_b.saturating_sub(1)) / 32) as usize + 1).max(min_words);
    if words_len > 4 {
        return Err(DomainError::bad_request("band index out of 128-bit range"));
    }
    let mut words = vec![0u32; words_len];
    for &b in bands {
        if b == 0 || b > (words_len as u32) * 32 {
            return Err(DomainError::bad_request(format!("invalid band number {b}")));
        }
        words[((b - 1) / 32) as usize] |= 1u32 << ((b - 1) % 32);
    }
    Ok(words.into_iter().map(|w| format!("{w:08X}")).collect())
}

fn parse_hex_words(hex_str: &str) -> Vec<u32> {
    hex_str
        .trim()
        .trim_matches('"')
        .as_bytes()
        .chunks(8)
        .filter_map(|c| std::str::from_utf8(c).ok())
        .filter_map(|s| u32::from_str_radix(s, 16).ok())
        .collect()
}

pub fn select_loaded_sim_slot(sim_state_csv: &str, current_slot: u8) -> Option<u8> {
    let states: Vec<&str> = sim_state_csv.split(',').map(str::trim).collect();
    if states
        .get(usize::from(current_slot))
        .is_some_and(|s| s.eq_ignore_ascii_case("LOADED"))
    {
        return None;
    }
    states
        .iter()
        .take(2)
        .position(|s| s.eq_ignore_ascii_case("LOADED"))
        .and_then(|idx| u8::try_from(idx).ok())
        .filter(|&idx| idx != current_slot)
}

pub fn extract_slot_prop(csv: &str, slot: u8) -> Option<String> {
    csv.split(',')
        .nth(usize::from(slot))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

pub fn select_carrier_name(
    cops_oper: Option<String>,
    oper_alpha: &str,
    sim_alpha: &str,
    slot: u8,
) -> Option<String> {
    let alpha = extract_slot_prop(oper_alpha, slot).or_else(|| extract_slot_prop(sim_alpha, slot));
    match cops_oper.filter(|s| !s.is_empty()) {
        Some(c) if c.chars().all(|ch| ch.is_ascii_digit()) => alpha.or(Some(c)),
        Some(c) => Some(c),
        None => alpha,
    }
}
