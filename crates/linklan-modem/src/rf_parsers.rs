use linklan_types::{ModemThermalThrottle, NeighborCell};

use crate::parser::{strip_prefix_ci, EcellSummary};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EcellFull {
    pub summary: EcellSummary,
    pub cells: Vec<NeighborCell>,
    /// Internal-only serving TAC (never serialized or logged raw; hashed via SHA-256 for RF map).
    pub serving_tac: Option<String>,
    /// Internal-only serving Cell ID (never serialized or logged raw; hashed via SHA-256 for RF map).
    pub serving_cid: Option<String>,
    /// Internal-only serving PLMN (never serialized or logged raw; hashed via SHA-256 for RF map).
    pub serving_plmn: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CaInfo {
    pub status: u8,
    pub carriers_mhz: Vec<f64>,
    pub total_bandwidth_mhz: f64,
    pub ca_active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ElceInfo {
    pub mode: u8,
    pub dl_kbps: Option<u32>,
    pub ul_kbps: Option<u32>,
}

#[inline]
fn qdb_opt(raw: &str) -> Option<f64> {
    let v = raw.trim().parse::<i64>().ok()?;
    if v == 32767 || v == -1 || v == 255 || v == 65535 {
        return None;
    }
    Some(v as f64 / 4.0)
}

#[inline]
fn clean_id_str(raw: &str) -> Option<&str> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() || trimmed == "-1" || trimmed.eq_ignore_ascii_case("FFFF") {
        None
    } else {
        Some(trimmed)
    }
}

#[inline]
fn map_ecell_rat(act: u8) -> &'static str {
    match act {
        4 | 7 | 8 | 9 => "LTE",
        11..=16 => "NR",
        2 | 3 | 5 | 6 => "UMTS",
        0 | 1 => "GSM",
        _ => "Unknown",
    }
}

#[inline]
fn earfcn_to_band_static(earfcn: u32) -> Option<&'static str> {
    match earfcn {
        0..=599 => Some("B1"),
        600..=1199 => Some("B2"),
        1200..=1949 => Some("B3"),
        1950..=2399 => Some("B4"),
        2400..=2649 => Some("B5"),
        2750..=3449 => Some("B7"),
        3450..=3799 => Some("B8"),
        5010..=5179 => Some("B12"),
        5180..=5279 => Some("B13"),
        5280..=5379 => Some("B14"),
        5730..=5849 => Some("B17"),
        5850..=5999 => Some("B18"),
        6000..=6149 => Some("B19"),
        6150..=6449 => Some("B20"),
        8040..=8689 => Some("B25"),
        8690..=9039 => Some("B26"),
        9210..=9659 => Some("B28"),
        9770..=9869 => Some("B30"),
        37750..=38249 => Some("B38"),
        38250..=38649 => Some("B39"),
        38650..=39649 => Some("B40"),
        39650..=41589 => Some("B41"),
        41590..=43589 => Some("B42"),
        55240..=56739 => Some("B48"),
        66436..=67335 => Some("B66"),
        68586..=68935 => Some("B71"),
        _ => None,
    }
}

pub fn earfcn_to_band(earfcn: u32) -> Option<String> {
    earfcn_to_band_static(earfcn).map(str::to_string)
}

#[inline]
fn nrarfcn_to_band_static(arfcn: u32) -> Option<&'static str> {
    match arfcn {
        123400..=130400 => Some("n71"),
        151600..=158199 => Some("n28"),
        158200..=164200 => Some("n20"),
        173800..=178800 => Some("n5"),
        185000..=192000 => Some("n8"),
        361000..=376000 => Some("n3"),
        386000..=398000 => Some("n2"),
        398001..=399000 => Some("n25"),
        422000..=434000 => Some("n1"),
        434001..=440000 => Some("n66"),
        460000..=480000 => Some("n40"),
        499200..=523999 => Some("n41"),
        524000..=538000 => Some("n7"),
        620000..=653333 => Some("n78"),
        653334..=680000 => Some("n77"),
        693334..=733333 => Some("n79"),
        _ => None,
    }
}

pub fn nrarfcn_to_band(arfcn: u32) -> Option<String> {
    nrarfcn_to_band_static(arfcn).map(str::to_string)
}

pub fn parse_ecell_full(raw: &str) -> EcellFull {
    let mut out = EcellFull::default();
    for line in raw.lines() {
        let Some(rest) = strip_prefix_ci(line.trim(), "+ECELL:") else {
            continue;
        };
        let mut iter = rest.split(',').map(str::trim);
        let reported_count = iter
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        if reported_count == 0 {
            continue;
        }
        let mut first_block = [""; 15];
        let mut first_len = 0usize;
        for slot in &mut first_block {
            if let Some(tok) = iter.next() {
                *slot = tok;
                first_len += 1;
            } else {
                break;
            }
        }
        if first_len == 0 {
            continue;
        }
        if out.summary.cell_count == 0 {
            out.summary = EcellSummary {
                cell_count: reported_count,
                serving_rat: first_block[0].parse().ok(),
                pci: (first_len > 5)
                    .then(|| first_block[5].parse().ok())
                    .flatten(),
                arfcn: (first_len > 14)
                    .then(|| first_block[14].parse().ok())
                    .flatten(),
            };
        } else {
            out.summary.cell_count = out.summary.cell_count.saturating_add(reported_count);
        }
        if first_len < 15 {
            continue;
        }
        out.cells.reserve(reported_count.min(64));

        let mut idx = 0usize;
        let mut blk = first_block;
        loop {
            let act = blk[0].parse::<u8>().unwrap_or(0);
            let rat = map_ecell_rat(act);
            let cid = clean_id_str(blk[1]);
            if let Ok(pci) = blk[5].parse::<u32>() {
                let arfcn = blk[14].parse::<u32>().unwrap_or(0);
                let rsrp = qdb_opt(blk[8]).unwrap_or(-120.0);
                let rsrq = qdb_opt(blk[9]).unwrap_or(-15.0);
                let sinr = qdb_opt(blk[11]).unwrap_or(0.0);
                let serving = idx == 0 || cid.is_some();

                if serving && out.serving_cid.is_none() {
                    out.serving_cid = cid.map(str::to_string);
                    out.serving_tac = clean_id_str(blk[2]).map(str::to_string);
                    if let (Some(cc), Some(nc)) = (clean_id_str(blk[3]), clean_id_str(blk[4])) {
                        let mut plmn = String::with_capacity(cc.len() + nc.len());
                        plmn.push_str(cc);
                        plmn.push_str(nc);
                        out.serving_plmn = Some(plmn);
                    }
                }

                let band = match rat {
                    "LTE" => earfcn_to_band_static(arfcn).map(str::to_string),
                    "NR" => nrarfcn_to_band_static(arfcn).map(str::to_string),
                    _ => None,
                };

                out.cells.push(NeighborCell {
                    rat: rat.to_string(),
                    band,
                    pci,
                    arfcn,
                    rsrp,
                    rsrq,
                    sinr,
                    serving,
                });
            }

            idx += 1;
            if idx >= reported_count {
                break;
            }
            let mut filled = 0usize;
            for slot in &mut blk {
                if let Some(tok) = iter.next() {
                    *slot = tok;
                    filled += 1;
                } else {
                    break;
                }
            }
            if filled < 15 {
                break;
            }
        }
    }
    if out.summary.cell_count == 0 && !out.cells.is_empty() {
        out.summary.cell_count = out.cells.len();
    }
    out
}

pub fn parse_ecainfo(raw: &str) -> Option<CaInfo> {
    let mut carriers = Vec::new();
    let mut status = 0u8;
    let mut found = false;

    for line in raw.lines() {
        let Some(rest) = strip_prefix_ci(line.trim(), "+ECAINFO:") else {
            continue;
        };
        let mut iter = rest.split(',').filter_map(|p| p.trim().parse::<i64>().ok());
        let Some(first) = iter.next() else {
            continue;
        };
        found = true;
        if let Ok(st) = u8::try_from(first) {
            status = status.max(st);
        }
        for raw_bw in iter {
            if (14..=2000).contains(&raw_bw) {
                carriers.push(raw_bw as f64 / 10.0);
            }
        }
    }

    if !found {
        return None;
    }
    let total_bandwidth_mhz: f64 = carriers.iter().sum();
    let ca_active = carriers.len() >= 2 || (status > 0 && total_bandwidth_mhz >= 15.0);
    Some(CaInfo {
        status,
        carriers_mhz: carriers,
        total_bandwidth_mhz,
        ca_active,
    })
}

pub fn parse_ecasw(raw: &str) -> Option<bool> {
    raw.lines().find_map(|line| {
        let rest = strip_prefix_ci(line.trim(), "+ECASW:")?;
        let val = rest.split(',').next()?.trim().parse::<u8>().ok()?;
        Some(val != 0)
    })
}

pub fn parse_elce(raw: &str) -> Option<ElceInfo> {
    raw.lines().find_map(|line| {
        let rest = strip_prefix_ci(line.trim(), "+ELCE:")?;
        let mut iter = rest.split(',').filter_map(|p| p.trim().parse::<u32>().ok());
        let mode = u8::try_from(iter.next()?).ok()?;
        let dl_kbps = iter.next().filter(|&v| v > 0);
        let ul_kbps = iter.next().filter(|&v| v > 0);
        Some(ElceInfo {
            mode,
            dl_kbps,
            ul_kbps,
        })
    })
}

pub fn parse_egmc_endc(raw: &str) -> Option<bool> {
    raw.lines().find_map(|line| {
        let rest = strip_prefix_ci(line.trim(), "+EGMC:")?;
        let mut iter = rest.split(',').map(str::trim);
        let key = iter.next()?.trim_matches('"');
        if !key.eq_ignore_ascii_case("endc_deactivation") {
            return None;
        }
        let val = iter.next()?.parse::<u8>().ok()?;
        Some(val != 0)
    })
}

#[inline]
fn contains_ascii_ci(haystack: &str, needle_lower: &[u8]) -> bool {
    let hb = haystack.as_bytes();
    let nlen = needle_lower.len();
    if nlen == 0 {
        return true;
    }
    if nlen > hb.len() {
        return false;
    }
    let first = needle_lower[0];
    let first_upper = first.to_ascii_uppercase();
    let end = hb.len() - nlen + 1;
    let mut i = 0usize;
    while i < end {
        let b = hb[i];
        if (b == first || b == first_upper)
            && hb[i + 1..i + nlen].eq_ignore_ascii_case(&needle_lower[1..])
        {
            return true;
        }
        i += 1;
    }
    false
}

struct SignedInts<'a> {
    s: &'a str,
    bytes: &'a [u8],
    i: usize,
}

impl<'a> SignedInts<'a> {
    #[inline]
    fn new(s: &'a str) -> Self {
        Self {
            s,
            bytes: s.as_bytes(),
            i: 0,
        }
    }
}

impl Iterator for SignedInts<'_> {
    type Item = i32;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.bytes;
        while self.i < bytes.len() {
            let neg = bytes[self.i] == b'-'
                && self.i + 1 < bytes.len()
                && bytes[self.i + 1].is_ascii_digit();
            let start = self.i;
            if neg {
                self.i += 1;
            }
            if self.i < bytes.len() && bytes[self.i].is_ascii_digit() {
                let prev_alnum = start > 0 && bytes[start - 1].is_ascii_alphanumeric();
                while self.i < bytes.len() && bytes[self.i].is_ascii_digit() {
                    self.i += 1;
                }
                let next_alpha = self.i < bytes.len() && bytes[self.i].is_ascii_alphabetic();
                if !prev_alnum && !next_alpha {
                    if let Ok(v) = self.s[start..self.i].parse::<i32>() {
                        return Some(v);
                    }
                }
            } else {
                self.i += 1;
            }
        }
        None
    }
}

fn parse_u8_pair(raw: Option<&str>) -> (u8, u8) {
    let Some(text) = raw else {
        return (0, 0);
    };
    let mut lte = None;
    let mut nr = None;
    for token in text.split([',', ';', '\n']) {
        let t = token.trim();
        if contains_ascii_ci(t, b"lte") {
            lte = extract_first_nonneg_u8(t);
        } else if contains_ascii_ci(t, b"nr") || contains_ascii_ci(t, b"5g") {
            nr = extract_first_nonneg_u8(t);
        }
    }
    if lte.is_some() || nr.is_some() {
        return (lte.unwrap_or(0), nr.unwrap_or(0));
    }
    let mut ints = SignedInts::new(text).map(clamp_signed_u8);
    match (ints.next(), ints.next()) {
        (None, _) => (0, 0),
        (Some(a), None) => (a, a),
        (Some(a), Some(b)) => (a, b),
    }
}

#[inline]
fn clamp_signed_u8(v: i32) -> u8 {
    if v <= 0 {
        0
    } else {
        u8::try_from(v).unwrap_or(u8::MAX)
    }
}

#[inline]
fn extract_first_nonneg_u8(s: &str) -> Option<u8> {
    SignedInts::new(s).next().map(clamp_signed_u8)
}

fn parse_flag(raw: Option<&str>) -> bool {
    let Some(text) = raw else {
        return false;
    };
    let t = text.trim();
    if t.is_empty()
        || t == "0"
        || t.eq_ignore_ascii_case("off")
        || t.eq_ignore_ascii_case("false")
        || t.eq_ignore_ascii_case("none")
    {
        return false;
    }
    if t == "1" || t.eq_ignore_ascii_case("on") || t.eq_ignore_ascii_case("true") {
        return true;
    }
    SignedInts::new(t).any(|v| v > 0)
}

pub fn parse_clmutt_thermal(
    cooler_lv: Option<&str>,
    scg_off: Option<&str>,
    ca_ctrl: Option<&str>,
    tx_pwr: Option<&str>,
    pa_ctrl: Option<&str>,
) -> ModemThermalThrottle {
    let (cooler_level_lte, cooler_level_nr) = parse_u8_pair(cooler_lv);
    let (tx_backoff_lte_db, tx_backoff_nr_db) = parse_u8_pair(tx_pwr);
    ModemThermalThrottle {
        tx_backoff_lte_db,
        tx_backoff_nr_db,
        ca_throttled: parse_flag(ca_ctrl),
        scg_off: parse_flag(scg_off),
        cooler_level_lte,
        cooler_level_nr,
        pa_throttled: parse_flag(pa_ctrl),
    }
}
