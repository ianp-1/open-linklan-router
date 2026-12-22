use crate::{Result, SimError};

const MAX_TLV_LEN: usize = 1_048_576;

pub fn strip_ascii_ws(s: &str) -> String {
    s.chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

pub fn encode_tlv(tag: u16, val: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + val.len());
    if tag > 0xFF {
        out.push((tag >> 8) as u8);
        out.push((tag & 0xFF) as u8);
    } else {
        out.push(tag as u8);
    }
    let len = val.len();
    if len < 0x80 {
        out.push(len as u8);
    } else if len <= 0xFF {
        out.push(0x81);
        out.push(len as u8);
    } else if len <= 0xFFFF {
        out.push(0x82);
        out.push((len >> 8) as u8);
        out.push((len & 0xFF) as u8);
    } else {
        out.push(0x83);
        out.push((len >> 16) as u8);
        out.push(((len >> 8) & 0xFF) as u8);
        out.push((len & 0xFF) as u8);
    }
    out.extend_from_slice(val);
    out
}

pub fn encode_der_uint(val: u64) -> Vec<u8> {
    let be = val.to_be_bytes();
    let first_nz = be.iter().position(|&b| b != 0).unwrap_or(be.len() - 1);
    let slice = &be[first_nz..];
    if slice.len() < 8 && (slice[0] & 0x80) != 0 {
        let mut out = Vec::with_capacity(slice.len() + 1);
        out.push(0x00);
        out.extend_from_slice(slice);
        out
    } else {
        slice.to_vec()
    }
}

pub fn encode_ppr_bitstring(flags: &[String]) -> Option<[u8; 2]> {
    let mut mask = 0u8;
    for f in flags {
        match f.trim().to_ascii_lowercase().as_str() {
            "pprupdatecontrol" | "ppr0" => mask |= 0x80,
            "ppr1" | "disable-not-allowed" | "disable_disallowed" => mask |= 0x40,
            "ppr2" | "delete-not-allowed" | "delete_disallowed" | "pprdelete" => mask |= 0x20,
            "ppr3" => mask |= 0x10,
            _ => {}
        }
    }
    if mask == 0 {
        None
    } else {
        let unused = if mask & 0x10 != 0 { 0x04 } else { 0x05 };
        Some([unused, mask])
    }
}

pub fn decode_ppr_bitstring(bytes: &[u8]) -> Vec<String> {
    let flags_byte = match bytes {
        [_, b, ..] => *b,
        [b] => *b,
        [] => return Vec::new(),
    };
    let mut out = Vec::new();
    if flags_byte & 0x80 != 0 {
        out.push("pprUpdateControl".to_string());
    }
    if flags_byte & 0x40 != 0 {
        out.push("ppr1".to_string());
    }
    if flags_byte & 0x20 != 0 {
        out.push("ppr2".to_string());
    }
    if flags_byte & 0x10 != 0 {
        out.push("ppr3".to_string());
    }
    out
}

pub fn is_delete_disallowed_ppr(flags: &[String]) -> bool {
    flags.iter().any(|f| {
        matches!(
            f.trim().to_ascii_lowercase().as_str(),
            "ppr2" | "delete-not-allowed" | "delete_disallowed" | "pprdelete"
        )
    })
}

pub fn encode_profile_metadata_bf25(
    iccid_bcd: &[u8; 10],
    spn: &str,
    profile_name: Option<&str>,
    profile_class: u8,
    ppr_flags: &[String],
) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&encode_tlv(0x5A, iccid_bcd));
    body.extend_from_slice(&encode_tlv(0x91, spn.as_bytes()));
    if let Some(name) = profile_name.filter(|s| !s.is_empty()) {
        body.extend_from_slice(&encode_tlv(0x92, name.as_bytes()));
    }
    body.extend_from_slice(&encode_tlv(0x95, &[profile_class]));
    if let Some(ppr) = encode_ppr_bitstring(ppr_flags) {
        body.extend_from_slice(&encode_tlv(0x99, &ppr));
    }
    encode_tlv(0xBF25, &body)
}

pub fn parse_tlv_header(input: &[u8]) -> Result<(u16, usize, &[u8])> {
    if input.is_empty() {
        return Err(SimError::Protocol("empty TLV".to_string()));
    }
    let (tag, idx) = if input[0] & 0x1F == 0x1F {
        if input.len() < 2 {
            return Err(SimError::Protocol("truncated 2-byte tag".to_string()));
        }
        if input[1] & 0x80 != 0 {
            let mut pos = 2;
            while pos < input.len() && (input[pos] & 0x80) != 0 {
                pos += 1;
            }
            if pos >= input.len() {
                return Err(SimError::Protocol("truncated multi-byte tag".to_string()));
            }
            (0xFFFF, pos + 1)
        } else {
            (u16::from_be_bytes([input[0], input[1]]), 2)
        }
    } else {
        (input[0] as u16, 1)
    };
    if idx >= input.len() {
        return Err(SimError::Protocol("missing TLV length".to_string()));
    }
    let first_len = input[idx];
    let (len, val_start) = if first_len < 0x80 {
        (first_len as usize, idx + 1)
    } else if first_len == 0x81 && idx + 1 < input.len() {
        (input[idx + 1] as usize, idx + 2)
    } else if first_len == 0x82 && idx + 2 < input.len() {
        (
            u16::from_be_bytes([input[idx + 1], input[idx + 2]]) as usize,
            idx + 3,
        )
    } else if first_len == 0x83 && idx + 3 < input.len() {
        let len = ((input[idx + 1] as usize) << 16)
            | ((input[idx + 2] as usize) << 8)
            | (input[idx + 3] as usize);
        (len, idx + 4)
    } else {
        return Err(SimError::Protocol("invalid TLV length".to_string()));
    };
    if len > MAX_TLV_LEN {
        return Err(SimError::Protocol(format!(
            "TLV length {len} exceeds limit"
        )));
    }
    Ok((tag, len, &input[val_start..]))
}

pub fn parse_tlv(input: &[u8]) -> Result<(u16, &[u8], &[u8])> {
    let (tag, len, tail) = parse_tlv_header(input)?;
    if len > tail.len() {
        return Err(SimError::Protocol("truncated TLV value".to_string()));
    }
    Ok((tag, &tail[..len], &tail[len..]))
}

pub fn parse_tlv_sequence(mut slice: &[u8]) -> Result<Vec<(u16, &[u8])>> {
    let mut out = Vec::new();
    while !slice.is_empty() {
        let (tag, val, rest) = parse_tlv(slice)?;
        out.push((tag, val));
        slice = rest;
    }
    Ok(out)
}

pub fn find_child_bytes(mut slice: &[u8], target: u16) -> Option<&[u8]> {
    while !slice.is_empty() {
        let Ok((tag, val, rest)) = parse_tlv(slice) else {
            return None;
        };
        if tag == target {
            return Some(val);
        }
        slice = rest;
    }
    None
}

pub(crate) fn find_child_utf8(slice: &[u8], target: u16) -> Option<String> {
    find_child_bytes(slice, target).map(|b| String::from_utf8_lossy(b).to_string())
}

pub fn decode_be_u64(bytes: &[u8]) -> Result<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return Err(SimError::Protocol(format!(
            "integer length {} out of bounds (expected 1..=8)",
            bytes.len()
        )));
    }
    let mut buf = [0u8; 8];
    buf[8 - bytes.len()..].copy_from_slice(bytes);
    Ok(u64::from_be_bytes(buf))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedNotification {
    pub seq_number: u64,
    pub tx_bytes: Option<Vec<u8>>,
    pub install_success: Option<bool>,
    pub is_other_signed: bool,
}

fn parse_single_notification(tag: u16, val: &[u8]) -> Result<ParsedNotification> {
    match tag {
        0xBF37 => {
            let bf27 = find_child_bytes(val, 0xBF27).ok_or_else(|| {
                SimError::Protocol("BF37 missing profileInstallationResultData 0xBF27".into())
            })?;
            let bf2f = find_child_bytes(bf27, 0xBF2F).ok_or_else(|| {
                SimError::Protocol("BF27 missing notificationMetadata 0xBF2F".into())
            })?;
            let seq_bytes = find_child_bytes(bf2f, 0x80)
                .ok_or_else(|| SimError::Protocol("BF2F missing seqNumber tag 0x80".into()))?;
            let tx_bytes = find_child_bytes(bf27, 0x80).map(<[u8]>::to_vec);
            let install_success = find_child_bytes(bf27, 0xA2).and_then(|a2| {
                if find_child_bytes(a2, 0xA0).is_some() {
                    Some(true)
                } else if find_child_bytes(a2, 0xA1).is_some() {
                    Some(false)
                } else {
                    None
                }
            });
            Ok(ParsedNotification {
                seq_number: decode_be_u64(seq_bytes)?,
                tx_bytes,
                install_success,
                is_other_signed: false,
            })
        }
        0x30 => {
            let bf2f = find_child_bytes(val, 0xBF2F).ok_or_else(|| {
                SimError::Protocol("0x30 missing notificationMetadata 0xBF2F".into())
            })?;
            let seq_bytes = find_child_bytes(bf2f, 0x80)
                .ok_or_else(|| SimError::Protocol("BF2F missing seqNumber tag 0x80".into()))?;
            if find_child_bytes(val, 0x5F37).is_none_or(<[u8]>::is_empty) {
                return Err(SimError::Protocol(
                    "0x30 otherSignedNotification missing 0x5F37 signature".into(),
                ));
            }
            Ok(ParsedNotification {
                seq_number: decode_be_u64(seq_bytes)?,
                tx_bytes: None,
                install_success: None,
                is_other_signed: true,
            })
        }
        0xBF2F => {
            let seq_bytes = find_child_bytes(val, 0x80)
                .ok_or_else(|| SimError::Protocol("BF2F missing seqNumber tag 0x80".into()))?;
            Ok(ParsedNotification {
                seq_number: decode_be_u64(seq_bytes)?,
                tx_bytes: None,
                install_success: None,
                is_other_signed: false,
            })
        }
        _ => Err(SimError::Protocol(format!(
            "unexpected notification TLV tag 0x{tag:X}"
        ))),
    }
}

pub fn parse_notification_payload(raw: &[u8]) -> Result<Vec<ParsedNotification>> {
    let (tag, val, _) = parse_tlv(raw)?;
    match tag {
        0xBF37 | 0x30 | 0xBF2F => Ok(vec![parse_single_notification(tag, val)?]),
        0xBF28 | 0xBF2B => {
            let (list_tag, mut seq_list, _) = parse_tlv(val)?;
            if list_tag != 0xA0 {
                return Err(SimError::Protocol(format!(
                    "expected 0xA0 notification list, got 0x{list_tag:X}"
                )));
            }
            let mut out = Vec::new();
            while !seq_list.is_empty() {
                let (item_tag, item_val, rest) = parse_tlv(seq_list)?;
                if matches!(item_tag, 0xBF2F | 0xBF37 | 0x30) {
                    out.push(parse_single_notification(item_tag, item_val)?);
                }
                seq_list = rest;
            }
            Ok(out)
        }
        _ => Err(SimError::Protocol(format!(
            "unexpected notification TLV tag 0x{tag:X}"
        ))),
    }
}

pub fn extract_notification_seqs(raw: &[u8]) -> Result<Vec<u64>> {
    Ok(parse_notification_payload(raw)?
        .into_iter()
        .map(|n| n.seq_number)
        .collect())
}
