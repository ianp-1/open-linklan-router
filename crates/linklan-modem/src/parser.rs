#[path = "parser_helpers.rs"]
mod helpers;
#[cfg(test)]
#[path = "parser_tests.rs"]
mod tests;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use linklan_types::{
    CellLockRat, CellLockRequest, CellLockState, DomainError, DomainResult, LteAnchorMetrics,
    NrLegMetrics, NrMode, PlmnNetwork, UssdResponse,
};

pub use crate::denylist::is_at_denylisted;
pub use crate::rf_parsers::{
    earfcn_to_band, nrarfcn_to_band, parse_clmutt_thermal, parse_ecainfo, parse_ecasw,
    parse_ecell_full, parse_egmc_endc, parse_elce, CaInfo, EcellFull, ElceInfo,
};
pub use helpers::{
    decode_band_mask, encode_band_mask, extract_slot_prop, parse_cme_error, select_carrier_name,
    select_loaded_sim_slot, strip_prefix_ci, ActiveRat, EcellSummary, EcsqMetrics, EpbsehMasks,
    PdnAddressContext,
};

fn qdb(v: i64) -> f64 {
    if v == 32767 {
        0.0
    } else {
        v as f64 / 4.0
    }
}

fn apply_ecsq(out: &mut EcsqMetrics, m: EcsqRow) {
    (out.rsrp, out.rsrq, out.sinr, out.rssi) = (m.rsrp, m.rsrq, m.sinr, m.rssi);
}

#[derive(Clone, Copy)]
struct EcsqRow {
    rsrp: f64,
    rsrq: f64,
    sinr: f64,
    rssi: f64,
    band: u32,
    rsrp_dbm: Option<i32>,
    sinr_db: Option<i32>,
}

/// Zero-allocation quote-aware CSV field iterator returning borrowed `&str` slices.
struct CsvSlices<'a> {
    bytes: &'a [u8],
    raw: &'a str,
    pos: usize,
    done: bool,
}

impl<'a> CsvSlices<'a> {
    #[inline]
    fn new(raw: &'a str) -> Self {
        Self {
            bytes: raw.as_bytes(),
            raw,
            pos: 0,
            done: false,
        }
    }
}

impl<'a> Iterator for CsvSlices<'a> {
    type Item = &'a str;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let start = self.pos;
        let mut i = start;
        let mut in_q = false;
        let bytes = self.bytes;
        while i < bytes.len() {
            match bytes[i] {
                b'"' => in_q = !in_q,
                b',' if !in_q => {
                    self.pos = i + 1;
                    return Some(&self.raw[start..i]);
                }
                _ => {}
            }
            i += 1;
        }
        self.done = true;
        self.pos = bytes.len();
        Some(&self.raw[start..])
    }
}

#[inline]
fn format_band(prefix: char, band: u32) -> String {
    let mut s = String::with_capacity(6);
    s.push(prefix);
    push_u32(&mut s, band);
    s
}

#[inline]
fn push_u32(out: &mut String, mut v: u32) {
    let mut buf = [0u8; 10];
    let mut idx = buf.len();
    loop {
        idx -= 1;
        buf[idx] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    // SAFETY: All written bytes are ASCII digits '0'..='9'.
    out.push_str(unsafe { std::str::from_utf8_unchecked(&buf[idx..]) });
}

pub fn resolve_active_rat(egreg_raw: Option<&str>, c5greg_raw: Option<&str>) -> Option<ActiveRat> {
    if c5greg_raw
        .and_then(|raw| parse_reg_state(raw, "+C5GREG:"))
        .is_some_and(|(stat, _)| matches!(stat, 1 | 5))
    {
        return Some(ActiveRat::NrSa);
    }
    let (stat, eact) = egreg_raw.and_then(|raw| parse_reg_state(raw, "+EGREG:"))?;
    if !matches!(stat, 1 | 5) {
        return None;
    }
    match eact {
        Some(32768) => Some(ActiveRat::NrSa),
        Some(16384) => Some(ActiveRat::NrNsa),
        Some(4096 | 8192) => Some(ActiveRat::Lte),
        Some(a) if a > 0 && a < 4096 => Some(ActiveRat::Legacy),
        _ => None,
    }
}

pub fn parse_ecsq(raw: &str) -> EcsqMetrics {
    parse_ecsq_with_rat(raw, None)
}

pub fn parse_ecsq_with_rat(raw: &str, active_rat: Option<ActiveRat>) -> EcsqMetrics {
    let (mut lte, mut nr, mut umts) = (None, None, None);
    for line in raw.lines() {
        let Some(rest) = strip_prefix_ci(line.trim(), "+ECSQ:") else {
            continue;
        };
        let mut v = [0i64; 10];
        let mut count = 0usize;
        for part in rest.split(',') {
            if let Ok(num) = part.trim().parse::<i64>() {
                if count < 10 {
                    v[count] = num;
                }
                count += 1;
                if count == 10 {
                    break;
                }
            }
        }
        if count < 10 || v[7] == 0 || (v[9] == 0 && v[6] == 0) {
            continue;
        }
        let m = EcsqRow {
            rsrp: qdb(v[6]),
            rsrq: qdb(v[5]),
            sinr: qdb(v[8]),
            rssi: qdb(v[2]),
            band: u32::try_from(v[9]).unwrap_or(0),
            rsrp_dbm: (v[6] != 32767).then(|| qdb(v[6]).round() as i32),
            sinr_db: (v[8] != 32767).then(|| qdb(v[8]).round() as i32),
        };
        match v[7] {
            4096 | 8192 => lte = Some(m),
            32768 => nr = Some(m),
            256 if m.band > 0 => umts = Some(m.band),
            _ => {}
        }
    }
    let (lte, nr) = match active_rat {
        Some(ActiveRat::Lte) if lte.is_some() => (lte, None),
        Some(ActiveRat::NrSa) if nr.is_some() => (None, nr),
        Some(ActiveRat::Legacy) if umts.is_some() => (None, None),
        _ => (lte, nr),
    };
    let mut out = EcsqMetrics {
        network_mode: String::new(),
        lte_rsrp: lte.and_then(|l| l.rsrp_dbm),
        lte_sinr: lte.and_then(|l| l.sinr_db),
        nr_rsrp: nr.and_then(|n| n.rsrp_dbm),
        nr_sinr: nr.and_then(|n| n.sinr_db),
        ..Default::default()
    };
    match (lte, nr) {
        (Some(l), Some(n)) => {
            apply_ecsq(&mut out, n);
            let lte_band = format_band('B', l.band);
            let nr_band = format_band('n', n.band);
            let mut ca = String::with_capacity(lte_band.len() + 3 + nr_band.len());
            ca.push_str(&lte_band);
            ca.push_str(" + ");
            ca.push_str(&nr_band);
            out.primary_band = lte_band.clone();
            out.ca_summary = ca;
            out.network_mode = "5G NSA".into();
            out.lte_anchor = Some(LteAnchorMetrics {
                rsrp: l.rsrp,
                rsrq: l.rsrq,
                sinr: l.sinr,
                rssi: l.rssi,
                band: lte_band,
            });
            out.nr_leg = Some(NrLegMetrics {
                rsrp: n.rsrp,
                rsrq: n.rsrq,
                sinr: n.sinr,
                rssi: n.rssi,
                band: nr_band,
            });
        }
        (None, Some(n)) => {
            apply_ecsq(&mut out, n);
            let nr_band = format_band('n', n.band);
            out.primary_band = nr_band.clone();
            out.ca_summary = nr_band.clone();
            out.network_mode = "5G SA".into();
            out.nr_leg = Some(NrLegMetrics {
                rsrp: n.rsrp,
                rsrq: n.rsrq,
                sinr: n.sinr,
                rssi: n.rssi,
                band: nr_band,
            });
        }
        (Some(l), None) => {
            apply_ecsq(&mut out, l);
            let lte_band = format_band('B', l.band);
            out.primary_band = lte_band.clone();
            out.ca_summary = lte_band.clone();
            out.network_mode = "LTE".into();
            out.lte_anchor = Some(LteAnchorMetrics {
                rsrp: l.rsrp,
                rsrq: l.rsrq,
                sinr: l.sinr,
                rssi: l.rssi,
                band: lte_band,
            });
        }
        (None, None) => {
            if let Some(b) = umts {
                let band = format_band('B', b);
                out.primary_band = band.clone();
                out.ca_summary = band;
                out.network_mode = "3G".into();
            } else {
                out.network_mode = "No Service".into();
            }
        }
    }
    out
}

pub fn parse_ecell(raw: &str) -> EcellSummary {
    for line in raw.lines() {
        let Some(rest) = strip_prefix_ci(line.trim(), "+ECELL:") else {
            continue;
        };
        let mut iter = rest.split(',').map(str::trim);
        let cell_count = iter.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let Some(f1) = iter.next() else {
            return EcellSummary {
                cell_count,
                ..Default::default()
            };
        };
        if cell_count == 0 {
            return EcellSummary {
                cell_count: 0,
                ..Default::default()
            };
        }
        let serving_rat = f1.parse().ok();
        let pci = iter.nth(4).and_then(|s| s.parse().ok());
        let arfcn = iter.nth(8).and_then(|s| s.parse().ok());
        return EcellSummary {
            cell_count,
            serving_rat,
            pci,
            arfcn,
        };
    }
    EcellSummary::default()
}

pub fn parse_reg_state(raw: &str, prefix: &str) -> Option<(u8, Option<u32>)> {
    raw.lines().find_map(|line| {
        let rest = strip_prefix_ci(line.trim(), prefix)?;
        let mut iter = rest.split(',').map(str::trim);
        let f0 = iter.next()?;
        let Some(f1) = iter.next() else {
            return f0.parse().ok().map(|s| (s, None));
        };
        let stat = f1.parse().ok()?;
        let eact = iter.nth(2).and_then(|s| s.parse().ok());
        Some((stat, eact))
    })
}

pub fn parse_cops_current(raw: &str) -> Option<(String, Option<u32>)> {
    raw.lines().find_map(|line| {
        let rest = strip_prefix_ci(line.trim(), "+COPS:")?;
        let mut iter = CsvSlices::new(rest);
        let _ = iter.next();
        let _ = iter.next();
        let oper = iter
            .next()
            .map(|s| s.trim().trim_matches('"').trim().to_string())
            .unwrap_or_default();
        let act = iter.next().and_then(|s| s.trim().parse().ok());
        (!oper.is_empty() || act.is_some()).then_some((oper, act))
    })
}

pub fn parse_e5gopt(raw: &str) -> Option<(u8, NrMode)> {
    // LA7-5G MediaTek AT+E5GOPT bitmask verified from OEM Mifi_lianla.apk:
    // bit 0 (1) = NR option flag, bit 1 (2) = SA switch, bit 2 (4) = NSA switch.
    // 1 = LTE-only, 3 = SA-only, 5 = NSA-only, 7 = SA+NSA.
    raw.lines().find_map(|line| {
        let val = strip_prefix_ci(line.trim(), "+E5GOPT:")?
            .trim()
            .parse::<u8>()
            .ok()?;
        let mode = match val {
            6 | 7 => NrMode::SaNsa,
            2 | 3 => NrMode::SaOnly,
            4 | 5 => NrMode::NsaOnly,
            _ => NrMode::LteOnly,
        };
        Some((val, mode))
    })
}

pub fn encode_e5gopt(mode: NrMode) -> u8 {
    match mode {
        NrMode::SaNsa => 7,
        NrMode::SaOnly => 3,
        NrMode::NsaOnly => 5,
        NrMode::LteOnly | NrMode::LteUmts | NrMode::UmtsOnly => 1,
    }
}

pub fn encode_erat(mode: NrMode) -> u8 {
    match mode {
        NrMode::UmtsOnly => 1,
        NrMode::LteOnly => 3,
        NrMode::LteUmts => 5,
        NrMode::SaNsa | NrMode::SaOnly | NrMode::NsaOnly => 21,
    }
}

pub fn parse_epbseh_read(raw: &str) -> DomainResult<EpbsehMasks> {
    for line in raw.lines() {
        let Some(rest) = strip_prefix_ci(line.trim(), "+EPBSEH:") else {
            continue;
        };
        let mut iter = CsvSlices::new(rest).map(|s| s.trim().trim_matches('"'));
        let (Some(gsm), Some(umts), Some(lte), Some(nr)) =
            (iter.next(), iter.next(), iter.next(), iter.next())
        else {
            return Err(DomainError::internal(format!(
                "invalid +EPBSEH response: {rest}"
            )));
        };
        let nr_cap = iter.next().unwrap_or("");
        return Ok(EpbsehMasks {
            gsm_mask: gsm.into(),
            umts_mask: umts.into(),
            lte_mask: lte.into(),
            nr_mask: nr.into(),
            nr_cap_mask: nr_cap.into(),
        });
    }
    Err(DomainError::internal("missing +EPBSEH line"))
}

pub fn parse_ecbandcfg(raw: &str) -> Option<(String, String)> {
    raw.lines().find_map(|line| {
        let mut iter = strip_prefix_ci(line.trim(), "+ECBANDCFG:")?
            .split(',')
            .map(str::trim);
        Some((
            iter.next().unwrap_or("").into(),
            iter.next().unwrap_or("").into(),
        ))
    })
}

pub fn parse_emmchlck(raw: &str) -> DomainResult<CellLockState> {
    for line in raw.lines() {
        let Some(rest) = strip_prefix_ci(line.trim(), "+EMMCHLCK:") else {
            continue;
        };
        let mut iter = rest.split(',').map(str::trim);
        if iter.next().and_then(|s| s.parse::<u8>().ok()).unwrap_or(0) == 0 {
            return Ok(CellLockState {
                locked: false,
                rat: None,
                arfcn: None,
                pci: None,
                lock_mode: None,
                gsm1900: None,
            });
        }
        // LA7-5G MediaTek MT6877 AT+EMMCHLCK RAT codes verified from OEM EngineerMode.apk
        // (`ChannelLock`) and Mifi_lianla.apk: 0 = GSM, 2 = UMTS, 7 = LTE, 11 = NR.
        let rat = iter
            .next()
            .and_then(|s| s.parse::<u8>().ok())
            .and_then(|r| match r {
                0 => Some(CellLockRat::Gsm),
                2 => Some(CellLockRat::Umts),
                7 => Some(CellLockRat::Lte),
                11 => Some(CellLockRat::Nr),
                _ => None,
            });
        let gsm1900 = iter.next().map(|s| s == "1");
        let arfcn = iter.next().and_then(|s| s.parse().ok());
        let pci = iter.next().and_then(|s| s.parse().ok());
        let lock_mode = iter.next().and_then(|s| s.parse().ok());
        return Ok(CellLockState {
            locked: true,
            rat,
            arfcn,
            pci,
            lock_mode,
            gsm1900,
        });
    }
    Err(DomainError::internal("missing +EMMCHLCK line"))
}

pub fn format_emmchlck_set(req: &CellLockRequest) -> DomainResult<String> {
    if !matches!(req.lock_mode, 0 | 3) {
        return Err(DomainError::bad_request("cell lock_mode must be 0 or 3"));
    }
    let pci = match req.lock_mode {
        3 => match req.pci {
            Some(p) if p <= 1007 => p,
            _ => {
                return Err(DomainError::bad_request(
                    "cell lock_mode 3 requires pci in 0..=1007",
                ))
            }
        },
        _ => match req.pci {
            Some(p) if p > 1007 => return Err(DomainError::bad_request("pci must be in 0..=1007")),
            Some(p) => p,
            None => 0,
        },
    };
    let rat = match req.rat {
        CellLockRat::Gsm => 0,
        CellLockRat::Umts => 2,
        CellLockRat::Lte => 7,
        CellLockRat::Nr => 11,
    };
    Ok(format!(
        "AT+EMMCHLCK=1,{rat},{},{},{pci},{}",
        u8::from(req.gsm1900),
        req.arfcn,
        req.lock_mode
    ))
}

pub fn parse_cops_scan(raw: &str) -> Vec<PlmnNetwork> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let Some(mut cur) = strip_prefix_ci(line.trim(), "+COPS:") else {
            continue;
        };
        while let Some(open) = cur.find('(') {
            let after = &cur[open + 1..];
            let Some(close) = after.find(')') else { break };
            let mut iter = CsvSlices::new(&after[..close]);
            cur = &after[close + 1..];
            let (Some(f0), Some(f1), Some(f2), Some(f3)) =
                (iter.next(), iter.next(), iter.next(), iter.next())
            else {
                continue;
            };
            let Ok(stat) = f0.trim().parse::<u8>() else {
                continue;
            };
            let mcc_mnc = f3.trim().trim_matches('"');
            if mcc_mnc.is_empty() {
                continue;
            }
            let status = match stat {
                1 => "available",
                2 => "current",
                3 => "forbidden",
                _ => "unknown",
            };
            let rat = match iter.next().and_then(|s| s.trim().parse::<u8>().ok()) {
                Some(11 | 12) => "5G_NR",
                Some(13) => "5G_NSA",
                Some(7) => "LTE",
                Some(2 | 4 | 5 | 6) => "UMTS",
                Some(0 | 1 | 3) => "GSM",
                _ => "UNKNOWN",
            };
            out.push(PlmnNetwork {
                status: status.into(),
                operator_long: f1.trim().trim_matches('"').into(),
                operator_short: f2.trim().trim_matches('"').into(),
                mcc_mnc: mcc_mnc.into(),
                rat: rat.into(),
            });
        }
    }
    out
}

pub fn parse_cusd(raw: &str) -> DomainResult<UssdResponse> {
    let rest = raw
        .lines()
        .find_map(|l| strip_prefix_ci(l.trim(), "+CUSD:"))
        .ok_or_else(|| DomainError::internal("missing +CUSD response"))?;
    let mut iter = CsvSlices::new(rest);
    let status = iter.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let response = iter
        .next()
        .map(|s| s.trim().trim_matches('"').into())
        .unwrap_or_default();
    let dcs = iter
        .next()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(15);
    Ok(UssdResponse {
        status,
        response,
        dcs,
    })
}

pub fn parse_mtk_dotted_ip(raw: &str) -> Option<(IpAddr, Option<String>)> {
    let s = raw.trim().trim_matches('"').trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(ip) = s.parse::<IpAddr>() {
        return Some((ip, None));
    }
    let mut o = [0u8; 16];
    let mut count = 0usize;
    for part in s.split('.') {
        if count >= 16 {
            return None;
        }
        o[count] = part.parse::<u8>().ok()?;
        count += 1;
    }
    if count == 16 {
        return Some((IpAddr::V6(Ipv6Addr::from(o)), Some(s.into())));
    }
    if count == 4 {
        return Some((IpAddr::V4(Ipv4Addr::new(o[0], o[1], o[2], o[3])), None));
    }
    None
}

pub fn parse_cgcontrdp(raw: &str) -> Vec<PdnAddressContext> {
    raw.lines()
        .filter_map(|line| {
            let mut iter = CsvSlices::new(strip_prefix_ci(line.trim(), "+CGCONTRDP:")?);
            let cid = iter.next()?.trim().parse::<u8>().ok()?;
            let _bearer_id = iter.next();
            let apn = iter
                .next()
                .map(|s| s.trim().trim_matches('"').into())
                .unwrap_or_default();
            let (local_ip, ipv6_dotted_raw) = iter
                .next()
                .and_then(parse_mtk_dotted_ip)
                .map(|(ip, r)| (Some(ip), r))
                .unwrap_or((None, None));
            let _gw = iter.next();
            let dns1 = iter.next().and_then(parse_mtk_dotted_ip).map(|(ip, _)| ip);
            let dns2 = iter.next().and_then(parse_mtk_dotted_ip).map(|(ip, _)| ip);
            Some(PdnAddressContext {
                cid,
                apn,
                local_ip,
                ipv6_dotted_raw,
                dns1,
                dns2,
            })
        })
        .collect()
}

pub fn parse_android_bool_setting(raw: &str) -> Option<bool> {
    let t = raw.trim();
    if t == "1" || t.eq_ignore_ascii_case("true") {
        Some(true)
    } else if t == "0" || t.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

pub fn parse_ip_addr_show(raw: &str) -> Option<String> {
    for line in raw.lines() {
        let mut iter = line.split_whitespace();
        while let Some(tok) = iter.next() {
            if tok == "inet" || tok == "inet6" {
                if let Some(cidr) = iter.next() {
                    let ip_str = cidr.split('/').next().unwrap_or(cidr).trim();
                    if let Ok(ip) = ip_str.parse::<IpAddr>() {
                        let is_link_local =
                            matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local());
                        if !ip.is_loopback() && !is_link_local {
                            return Some(ip.to_string());
                        }
                    }
                }
                break;
            }
        }
    }
    None
}
