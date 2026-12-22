use linklan_types::redact::LogRedactor;
use linklan_types::{
    DomainError, DomainResult, EsimNotificationOp, EsimProfile, EsimProfileClass, EsimProfileState,
};

const MAX_TLV_LEN: usize = 1_048_576;

#[derive(Debug, Clone)]
pub struct RawNotification {
    pub seq_number: u64,
    pub op: EsimNotificationOp,
    pub address: String,
    pub iccid: String,
    pub event_tag: String,
}

pub fn encode_tlv(tag: u16, val: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + val.len());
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
        out.extend_from_slice(&[0x81, len as u8]);
    } else if len <= 0xFFFF {
        out.extend_from_slice(&[0x82, (len >> 8) as u8, (len & 0xFF) as u8]);
    } else {
        out.extend_from_slice(&[
            0x83,
            (len >> 16) as u8,
            ((len >> 8) & 0xFF) as u8,
            (len & 0xFF) as u8,
        ]);
    }
    out.extend_from_slice(val);
    out
}

pub fn parse_tlv_header(input: &[u8]) -> DomainResult<(u16, usize, &[u8])> {
    if input.is_empty() {
        return Err(DomainError::bad_request("empty BER-TLV"));
    }
    let (tag, idx) = if input[0] & 0x1F == 0x1F {
        if input.len() < 2 {
            return Err(DomainError::bad_request("truncated 2-byte BER-TLV tag"));
        }
        if input[1] & 0x80 != 0 {
            let mut pos = 2;
            while pos < input.len() && (input[pos] & 0x80) != 0 {
                pos += 1;
            }
            if pos >= input.len() {
                return Err(DomainError::bad_request("truncated multi-byte BER-TLV tag"));
            }
            (0xFFFF, pos + 1)
        } else {
            (u16::from_be_bytes([input[0], input[1]]), 2)
        }
    } else {
        (input[0] as u16, 1)
    };
    if idx >= input.len() {
        return Err(DomainError::bad_request("missing BER-TLV length"));
    }
    let first = input[idx];
    let (len, start) = if first < 0x80 {
        (first as usize, idx + 1)
    } else if first == 0x81 && idx + 1 < input.len() {
        (input[idx + 1] as usize, idx + 2)
    } else if first == 0x82 && idx + 2 < input.len() {
        (
            u16::from_be_bytes([input[idx + 1], input[idx + 2]]) as usize,
            idx + 3,
        )
    } else if first == 0x83 && idx + 3 < input.len() {
        (
            ((input[idx + 1] as usize) << 16)
                | ((input[idx + 2] as usize) << 8)
                | (input[idx + 3] as usize),
            idx + 4,
        )
    } else {
        return Err(DomainError::bad_request("invalid BER-TLV length"));
    };
    if len > MAX_TLV_LEN {
        return Err(DomainError::bad_request(format!(
            "BER-TLV length {len} exceeds max"
        )));
    }
    Ok((tag, len, &input[start..]))
}

pub fn parse_tlv(input: &[u8]) -> DomainResult<(u16, &[u8], &[u8])> {
    let (tag, len, tail) = parse_tlv_header(input)?;
    if len > tail.len() {
        return Err(DomainError::bad_request("truncated BER-TLV value"));
    }
    Ok((tag, &tail[..len], &tail[len..]))
}

pub fn parse_tlv_sequence(mut slice: &[u8]) -> DomainResult<Vec<(u16, &[u8])>> {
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
        let (tag, val, rest) = parse_tlv(slice).ok()?;
        if tag == target {
            return Some(val);
        }
        slice = rest;
    }
    None
}

pub fn find_child_utf8(slice: &[u8], target: u16) -> Option<String> {
    find_child_bytes(slice, target).map(|b| String::from_utf8_lossy(b).to_string())
}

pub fn decode_be_u64(bytes: &[u8]) -> DomainResult<u64> {
    let trimmed = if bytes.len() == 9 && bytes[0] == 0 {
        &bytes[1..]
    } else {
        bytes
    };
    if trimmed.is_empty() || trimmed.len() > 8 {
        return Err(DomainError::bad_request(
            "integer byte length must be 1..=8",
        ));
    }
    let mut buf = [0u8; 8];
    buf[8 - trimmed.len()..].copy_from_slice(trimmed);
    Ok(u64::from_be_bytes(buf))
}

pub fn encode_iccid_bcd(iccid: &str) -> DomainResult<[u8; 10]> {
    let s = iccid.trim();
    if !(18..=20).contains(&s.len()) {
        return Err(DomainError::bad_request(format!(
            "ICCID length {} must be 18..=20",
            s.len()
        )));
    }
    let mut nibbles = [0xFu8; 20];
    let mut seen_pad = false;
    let mut digits = 0usize;
    for (idx, ch) in s.chars().enumerate() {
        match ch {
            '0'..='9' => {
                if seen_pad {
                    return Err(DomainError::bad_request("ICCID digits cannot follow 'F'"));
                }
                nibbles[idx] = (ch as u8) - b'0';
                digits += 1;
            }
            'F' | 'f' => {
                seen_pad = true;
                nibbles[idx] = 0xF;
            }
            _ => {
                return Err(DomainError::bad_request(format!(
                    "invalid ICCID char '{ch}'"
                )))
            }
        }
    }
    if digits < 18 {
        return Err(DomainError::bad_request("ICCID must contain >= 18 digits"));
    }
    let mut out = [0u8; 10];
    for i in 0..10 {
        out[i] = (nibbles[2 * i + 1] << 4) | nibbles[2 * i];
    }
    Ok(out)
}

pub fn decode_iccid_bcd(bytes: &[u8]) -> DomainResult<String> {
    if bytes.len() != 10 {
        return Err(DomainError::bad_request(format!(
            "expected 10-byte BCD ICCID, got {}",
            bytes.len()
        )));
    }
    let mut out = String::with_capacity(20);
    let mut seen_pad = false;
    let mut digits = 0usize;
    for &b in bytes {
        for nib in [b & 0x0F, (b >> 4) & 0x0F] {
            match nib {
                0..=9 => {
                    if seen_pad {
                        return Err(DomainError::bad_request("BCD ICCID digits follow 0xF pad"));
                    }
                    out.push((b'0' + nib) as char);
                    digits += 1;
                }
                0xF => {
                    seen_pad = true;
                    out.push('F');
                }
                _ => {
                    return Err(DomainError::bad_request(format!(
                        "invalid BCD nibble 0x{nib:X}"
                    )))
                }
            }
        }
    }
    if digits < 18 {
        return Err(DomainError::bad_request("BCD ICCID has < 18 digits"));
    }
    Ok(out)
}

pub fn extract_profiles(raw: &[u8], slot: u8) -> DomainResult<Vec<EsimProfile>> {
    let (tag, val, _) = parse_tlv(raw)?;
    if tag != 0xBF2D {
        return Err(DomainError::bad_request(format!(
            "expected 0xBF2D, got 0x{tag:X}"
        )));
    }
    let mut a0_slice: Option<&[u8]> = None;
    let mut outer = val;
    while !outer.is_empty() {
        let (child_tag, child_val, rest) = parse_tlv(outer)?;
        if child_tag == 0x81 {
            return Err(DomainError::bad_request(
                "eUICC profileInfoListError (0x81)",
            ));
        }
        if child_tag == 0xA0 && a0_slice.is_none() {
            a0_slice = Some(child_val);
        }
        outer = rest;
    }
    let Some(mut a0) = a0_slice else {
        return Err(DomainError::bad_request("0xBF2D missing 0xA0 profile list"));
    };
    let mut profiles = Vec::new();
    while !a0.is_empty() {
        let (item_tag, mut item_val, rest_a0) = parse_tlv(a0)?;
        a0 = rest_a0;
        if item_tag != 0xE3 {
            continue;
        }
        let mut iccid_bytes: Option<&[u8]> = None;
        let mut state_byte: Option<u8> = None;
        let mut spn_91: Option<&[u8]> = None;
        let mut spn_92: Option<&[u8]> = None;
        let mut nick_90: Option<&[u8]> = None;
        let mut class_byte: Option<u8> = None;

        while !item_val.is_empty() {
            let Ok((ctag, cval, crest)) = parse_tlv(item_val) else {
                break;
            };
            match ctag {
                0x5A if iccid_bytes.is_none() => iccid_bytes = Some(cval),
                0x9F70 if state_byte.is_none() => state_byte = cval.first().copied(),
                0x91 if spn_91.is_none() => spn_91 = Some(cval),
                0x92 if spn_92.is_none() => spn_92 = Some(cval),
                0x90 if nick_90.is_none() => nick_90 = Some(cval),
                0x95 if class_byte.is_none() => class_byte = cval.first().copied(),
                _ => {}
            }
            item_val = crest;
        }

        let Some(iccid_raw) = iccid_bytes else {
            continue;
        };
        let Ok(iccid) = decode_iccid_bcd(iccid_raw) else {
            continue;
        };
        let state = match state_byte {
            Some(1) => EsimProfileState::Enabled,
            Some(0) => EsimProfileState::Disabled,
            _ => EsimProfileState::Unknown,
        };
        let spn = spn_91
            .filter(|b| !b.is_empty())
            .or_else(|| spn_92.filter(|b| !b.is_empty()))
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_else(|| "Carrier".to_string());
        let nickname = nick_90
            .filter(|b| !b.is_empty())
            .map(|b| String::from_utf8_lossy(b).into_owned());
        let profile_class = match class_byte {
            Some(0x00) => EsimProfileClass::Testing,
            Some(0x01) => EsimProfileClass::Provisioning,
            _ => EsimProfileClass::Operational,
        };
        profiles.push(EsimProfile {
            iccid_masked: LogRedactor::mask_iccid(&iccid),
            iccid,
            slot,
            state,
            service_provider_name: spn,
            profile_class,
            nickname,
        });
    }
    Ok(profiles)
}

pub fn extract_notifications(raw: &[u8]) -> DomainResult<Vec<RawNotification>> {
    let (tag, val, _) = parse_tlv(raw)?;
    let mut out = Vec::new();
    match tag {
        0xBF2F => out.push(parse_bf2f(val)?),
        0xBF28 | 0xBF2B => {
            let Some(mut a0) = find_child_bytes(val, 0xA0) else {
                return Ok(Vec::new());
            };
            while !a0.is_empty() {
                let (item_tag, item_val, rest) = parse_tlv(a0)?;
                a0 = rest;
                if item_tag == 0xBF2F {
                    out.push(parse_bf2f(item_val)?);
                }
            }
        }
        _ => {
            return Err(DomainError::bad_request(format!(
                "unexpected notification tag 0x{tag:X}"
            )))
        }
    }
    Ok(out)
}

fn parse_bf2f(mut val: &[u8]) -> DomainResult<RawNotification> {
    let mut seq_bytes: Option<&[u8]> = None;
    let mut op_bytes: Option<&[u8]> = None;
    let mut addr_bytes: Option<&[u8]> = None;
    let mut iccid_bytes: Option<&[u8]> = None;

    while !val.is_empty() {
        let Ok((ctag, cval, crest)) = parse_tlv(val) else {
            break;
        };
        match ctag {
            0x80 if seq_bytes.is_none() => seq_bytes = Some(cval),
            0x81 if op_bytes.is_none() => op_bytes = Some(cval),
            0x0C if addr_bytes.is_none() => addr_bytes = Some(cval),
            0x5A if iccid_bytes.is_none() => iccid_bytes = Some(cval),
            _ => {}
        }
        val = crest;
    }

    let seq_bytes =
        seq_bytes.ok_or_else(|| DomainError::bad_request("BF2F missing seqNumber 0x80"))?;
    let seq_number = decode_be_u64(seq_bytes)?;
    let op_byte = op_bytes
        .and_then(|b| if b.len() >= 2 { b.get(1) } else { b.first() })
        .copied()
        .unwrap_or(0x80);
    let op = if op_byte & 0x40 != 0 {
        EsimNotificationOp::Enable
    } else if op_byte & 0x20 != 0 {
        EsimNotificationOp::Disable
    } else if op_byte & 0x10 != 0 {
        EsimNotificationOp::Delete
    } else {
        EsimNotificationOp::Install
    };
    let address = addr_bytes
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let iccid = iccid_bytes
        .and_then(|b| decode_iccid_bcd(b).ok())
        .unwrap_or_default();
    Ok(RawNotification {
        seq_number,
        op,
        address,
        iccid,
        event_tag: "BF2B".into(),
    })
}

type TlvSpan<'a> = (u16, &'a [u8], &'a [u8]);

fn split_tlv_spans(mut slice: &[u8]) -> DomainResult<Vec<TlvSpan<'_>>> {
    let mut out = Vec::new();
    while !slice.is_empty() {
        let (tag, val, rest) = parse_tlv(slice)?;
        let item_len = slice.len() - rest.len();
        out.push((tag, val, &slice[..item_len]));
        slice = rest;
    }
    Ok(out)
}

pub fn segment_bound_profile_package(bpp: &[u8]) -> DomainResult<Vec<Vec<u8>>> {
    let (tag, len, tail) = parse_tlv_header(bpp)?;
    if tag != 0xBF36 || tail.len() != len {
        return Err(DomainError::bad_request(
            "invalid BoundProfilePackage 0xBF36 envelope",
        ));
    }
    let hdr_len = bpp.len() - tail.len();
    let top = split_tlv_spans(tail)?;
    if top.is_empty() {
        return Ok(vec![bpp.to_vec()]);
    }
    let mut segments = Vec::with_capacity(top.len() * 2);
    let mut first = Vec::with_capacity(hdr_len + top[0].2.len());
    first.extend_from_slice(&bpp[..hdr_len]);
    first.extend_from_slice(top[0].2);
    segments.push(first);
    for (child_tag, child_val, child_span) in &top[1..] {
        let split_tag = match *child_tag {
            0xA1 => Some(0x88u16),
            0xA3 => Some(0x86u16),
            _ => None,
        };
        if let Some(sub_tag) = split_tag {
            let children = split_tlv_spans(child_val)?;
            if children.iter().any(|(t, _, _)| *t == sub_tag) {
                let inner_hdr_len = child_span.len() - child_val.len();
                segments.push(child_span[..inner_hdr_len].to_vec());
                for (_, _, sub_span) in children {
                    segments.push(sub_span.to_vec());
                }
                continue;
            }
        }
        segments.push(child_span.to_vec());
    }
    Ok(segments)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn tlv_bcd_and_segment_bpp_work() {
        let bcd = encode_iccid_bcd("8901000000000000000F").unwrap();
        assert_eq!(
            bcd,
            [0x98, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF0]
        );
        assert_eq!(decode_iccid_bcd(&bcd).unwrap(), "8901000000000000000F");

        let mut bpp_body = encode_tlv(0xBF23, &encode_tlv(0x80, b"TX"));
        bpp_body.extend_from_slice(&encode_tlv(0xA0, &encode_tlv(0x87, b"K")));
        let mut a1_body = encode_tlv(0x88, b"M1");
        a1_body.extend_from_slice(&encode_tlv(0x88, b"M2"));
        bpp_body.extend_from_slice(&encode_tlv(0xA1, &a1_body));
        bpp_body.extend_from_slice(&encode_tlv(0xA2, &encode_tlv(0x87, b"K2")));
        let mut a3_body = encode_tlv(0x86, b"DATA1");
        a3_body.extend_from_slice(&encode_tlv(0x86, b"DATA2"));
        bpp_body.extend_from_slice(&encode_tlv(0xA3, &a3_body));
        let bpp = encode_tlv(0xBF36, &bpp_body);
        let segs = segment_bound_profile_package(&bpp).unwrap();
        assert_eq!(segs.len(), 9);
        assert_eq!(segs[2], vec![0xA1, a1_body.len() as u8]);
        assert_eq!(segs[6], vec![0xA3, a3_body.len() as u8]);
        assert_eq!(segs.concat(), bpp);
    }

    #[test]
    fn extracts_notifications_from_bf2b() {
        let mut item = encode_tlv(0x80, &42u64.to_be_bytes());
        item.extend_from_slice(&encode_tlv(0x81, &[0x00, 0x40]));
        item.extend_from_slice(&encode_tlv(0x0C, b"smdp.example"));
        item.extend_from_slice(&encode_tlv(
            0x5A,
            &encode_iccid_bcd("8901000000000000000F").unwrap(),
        ));
        let bf2b = encode_tlv(0xBF28, &encode_tlv(0xA0, &encode_tlv(0xBF2F, &item)));
        let list = extract_notifications(&bf2b).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            (
                list[0].seq_number,
                list[0].op,
                list[0].address.as_str(),
                list[0].event_tag.as_str()
            ),
            (42, EsimNotificationOp::Enable, "smdp.example", "BF2B")
        );
    }

    #[test]
    fn notification_without_iccid_leaves_iccid_empty() {
        let mut item = encode_tlv(0x80, &7u64.to_be_bytes());
        item.extend_from_slice(&encode_tlv(0x81, &[0x00, 0x80]));
        item.extend_from_slice(&encode_tlv(0x0C, b"smdp.example"));
        let bf2b = encode_tlv(0xBF28, &encode_tlv(0xA0, &encode_tlv(0xBF2F, &item)));
        let list = extract_notifications(&bf2b).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].iccid, "");
    }

    #[test]
    fn extracts_profiles_with_three_byte_tags_and_92_fallback() {
        let iccid = "8985200010000000001F";
        let bcd = encode_iccid_bcd(iccid).unwrap();
        let mut e3_body = encode_tlv(0x5A, &bcd);
        // 3-byte BER-TLV tag (e.g. 9F 81 10) before 0x92 profileName
        e3_body.extend_from_slice(&[0x9F, 0x81, 0x10, 0x02, 0xAA, 0xBB]);
        e3_body.extend_from_slice(&encode_tlv(0x92, b"Travel eSIM"));
        e3_body.extend_from_slice(&encode_tlv(0x9F70, &[0x01]));
        let bf2d = encode_tlv(0xBF2D, &encode_tlv(0xA0, &encode_tlv(0xE3, &e3_body)));
        let profiles = extract_profiles(&bf2d, 1).unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].iccid, iccid);
        assert_eq!(profiles[0].service_provider_name, "Travel eSIM");
        assert_eq!(profiles[0].state, EsimProfileState::Enabled);
    }

    proptest! {
        #[test]
        fn prop_tlv_roundtrips(tag in prop_oneof![Just(0x5Au16), Just(0x80u16), Just(0xBF2Du16), Just(0x9F70u16)], payload in prop::collection::vec(any::<u8>(), 0..512)) {
            let encoded = encode_tlv(tag, &payload);
            let (dec_tag, dec_val, rest) = parse_tlv(&encoded).unwrap();
            prop_assert_eq!(dec_tag, tag);
            prop_assert_eq!(dec_val, payload.as_slice());
            prop_assert!(rest.is_empty());
        }

        #[test]
        fn prop_iccid_bcd_roundtrips(digits in prop::collection::vec(0u8..=9u8, 18..=20)) {
            let mut s: String = digits.iter().map(|d| (b'0' + d) as char).collect();
            while s.len() < 20 {
                s.push('F');
            }
            let bcd = encode_iccid_bcd(&s).unwrap();
            prop_assert_eq!(decode_iccid_bcd(&bcd).unwrap(), s);
        }

        #[test]
        fn prop_malformed_tlv_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..256)) {
            let _ = (parse_tlv(&bytes), extract_notifications(&bytes), segment_bound_profile_package(&bytes));
        }
    }
}
