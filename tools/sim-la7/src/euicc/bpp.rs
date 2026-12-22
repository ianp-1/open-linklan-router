use super::ber::{
    decode_ppr_bitstring, encode_der_uint, encode_tlv, find_child_bytes, parse_tlv,
    parse_tlv_header, parse_tlv_sequence,
};
use super::{
    decode_iccid_bcd, encode_iccid_bcd, EuiccProfile, EuiccState, NotificationOp, ProfileClass,
    ProfileState,
};

pub(crate) const SIM_SMDP_OID: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xFC, 0x6B, 0x01];
const SIM_ISDP_AID: &[u8] = &[
    0xA0, 0x00, 0x00, 0x05, 0x59, 0x10, 0x10, 0xFF, 0xFF, 0xFF, 0xFF, 0x89, 0x00, 0x00, 0x01, 0x01,
];
const FALLBACK_ICCID_BCD: [u8; 10] = [0x98, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF0];
pub(crate) const DEFAULT_NOTIF_ADDR: &str = "smdp.sim-la7.local";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BppStage {
    ExpectA0,
    ExpectA1,
    InA1 { remaining: usize },
    ExpectA2OrA3,
    ExpectA3,
    InA3 { remaining: usize },
    Done,
}

#[derive(Debug)]
pub(crate) struct BppAssembly {
    pub expected_body_len: usize,
    pub body: Vec<u8>,
    pub stage: BppStage,
}

pub(crate) fn iccid_matches(a: &str, b: &str) -> bool {
    let na = a.trim_end_matches(['F', 'f']);
    let nb = b.trim_end_matches(['F', 'f']);
    !na.is_empty() && na.eq_ignore_ascii_case(nb)
}

pub(crate) fn build_bf2f(
    seq: u64,
    op: NotificationOp,
    addr: &str,
    iccid_bcd: &[u8; 10],
) -> Vec<u8> {
    let mut item = encode_tlv(0x80, &encode_der_uint(seq));
    item.extend_from_slice(&encode_tlv(0x81, &[0x00, op as u8]));
    item.extend_from_slice(&encode_tlv(0x0C, addr.as_bytes()));
    item.extend_from_slice(&encode_tlv(0x5A, iccid_bcd));
    encode_tlv(0xBF2F, &item)
}

pub(crate) fn build_other_signed_notification(
    seq: u64,
    op: NotificationOp,
    addr: &str,
    iccid: &str,
) -> Vec<u8> {
    let iccid_bcd = encode_iccid_bcd(iccid).unwrap_or(FALLBACK_ICCID_BCD);
    let mut body = build_bf2f(seq, op, addr, &iccid_bcd);
    body.extend_from_slice(&encode_tlv(0x5F37, b"SIM_EUICC_NOTIF_SIG"));
    body.extend_from_slice(&encode_tlv(0x30, b"SIM_EUICC_CERT"));
    body.extend_from_slice(&encode_tlv(0x30, b"SIM_EUM_CERT"));
    encode_tlv(0x30, &body)
}

pub(crate) fn build_pir_bf37_ok(
    tx_bytes: &[u8],
    seq: u64,
    addr: &str,
    iccid_bcd: &[u8; 10],
    refresh: bool,
) -> Vec<u8> {
    let mut ok = encode_tlv(0x80, SIM_ISDP_AID);
    ok.extend_from_slice(&encode_tlv(0x81, &[if refresh { 0xFF } else { 0x00 }]));
    build_pir_bf37(tx_bytes, seq, addr, iccid_bcd, encode_tlv(0xA0, &ok))
}

pub(crate) fn build_pir_bf37_err(state: &EuiccState, bpp_cmd_id: u8, err_reason: u8) -> Vec<u8> {
    let tx_bytes = state
        .session
        .as_ref()
        .and_then(|s| s.transaction_id.as_deref())
        .unwrap_or(&[0x00]);
    let iccid_bcd = state
        .session
        .as_ref()
        .and_then(|s| s.iccid.as_deref())
        .and_then(|i| encode_iccid_bcd(i).ok())
        .unwrap_or(FALLBACK_ICCID_BCD);
    let mut err = encode_tlv(0x80, &[bpp_cmd_id]);
    err.extend_from_slice(&encode_tlv(0x81, &[err_reason]));
    build_pir_bf37(
        tx_bytes,
        0,
        DEFAULT_NOTIF_ADDR,
        &iccid_bcd,
        encode_tlv(0xA1, &err),
    )
}

fn build_pir_bf37(
    tx_bytes: &[u8],
    seq: u64,
    addr: &str,
    iccid_bcd: &[u8; 10],
    final_result_choice: Vec<u8>,
) -> Vec<u8> {
    let mut bf27_body = encode_tlv(0x80, tx_bytes);
    bf27_body.extend_from_slice(&build_bf2f(seq, NotificationOp::Install, addr, iccid_bcd));
    bf27_body.extend_from_slice(&encode_tlv(0x06, SIM_SMDP_OID));
    bf27_body.extend_from_slice(&encode_tlv(0xA2, &final_result_choice));
    let mut bf37_body = encode_tlv(0xBF27, &bf27_body);
    bf37_body.extend_from_slice(&encode_tlv(0x5F37, b"SIM_EUICC_PIR_SIG"));
    encode_tlv(0xBF37, &bf37_body)
}

pub(crate) fn start_bpp_assembly(state: &mut EuiccState, ch: u8, block: &[u8]) -> Option<Vec<u8>> {
    let (tag, declared_len, tail) = parse_tlv_header(block).ok()?;
    if tag != 0xBF36 {
        return None;
    }
    if tail.len() == declared_len {
        return Some(handle_load_bpp(state, tail));
    }
    if tail.len() > declared_len {
        return Some(build_pir_bf37_err(state, 0x00, 0x01));
    }
    let Ok((first_tag, first_val, rest)) = parse_tlv(tail) else {
        return Some(build_pir_bf37_err(state, 0x00, 0x01));
    };
    if first_tag != 0xBF23 || !rest.is_empty() {
        return Some(build_pir_bf37_err(state, 0x00, 0x01));
    }
    let Some(tx) = find_child_bytes(first_val, 0x80).filter(|b| !b.is_empty()) else {
        return Some(build_pir_bf37_err(state, 0x00, 0x01));
    };
    if let Some(expected) = state
        .session
        .as_ref()
        .and_then(|s| s.transaction_id.as_deref())
    {
        if tx != expected {
            return Some(build_pir_bf37_err(state, 0x00, 0x01));
        }
    }
    if let Some(buf) = state.channels.get_mut(&ch) {
        buf.bpp_assembly = Some(BppAssembly {
            expected_body_len: declared_len,
            body: tail.to_vec(),
            stage: BppStage::ExpectA0,
        });
    }
    Some(Vec::new())
}

pub(crate) fn continue_bpp_assembly(
    state: &mut EuiccState,
    ch: u8,
    mut asm: BppAssembly,
    block: &[u8],
) -> Vec<u8> {
    if block.is_empty() || asm.body.len().saturating_add(block.len()) > asm.expected_body_len {
        return build_pir_bf37_err(state, 0x01, 0x01);
    }
    let next_stage = match advance_bpp_stage(asm.stage, block) {
        Ok(s) => s,
        Err((cmd_id, reason)) => return build_pir_bf37_err(state, cmd_id, reason),
    };
    asm.body.extend_from_slice(block);
    asm.stage = next_stage;

    if asm.body.len() < asm.expected_body_len {
        if asm.stage == BppStage::Done {
            return build_pir_bf37_err(state, 0x05, 0x01);
        }
        if let Some(buf) = state.channels.get_mut(&ch) {
            buf.bpp_assembly = Some(asm);
        }
        return Vec::new();
    }
    if asm.stage != BppStage::Done {
        return build_pir_bf37_err(state, 0x05, 0x01);
    }
    handle_load_bpp(state, &asm.body)
}

fn advance_bpp_stage(stage: BppStage, block: &[u8]) -> std::result::Result<BppStage, (u8, u8)> {
    match stage {
        BppStage::ExpectA0 => match parse_tlv(block) {
            Ok((0xA0, _, &[])) => Ok(BppStage::ExpectA1),
            _ => Err((0x02, 0x01)),
        },
        BppStage::ExpectA1 => match parse_tlv_header(block) {
            Ok((0xA1, len, &[])) => Ok(if len == 0 {
                BppStage::ExpectA2OrA3
            } else {
                BppStage::InA1 { remaining: len }
            }),
            Ok((0xA1, len, tail)) if tail.len() == len => Ok(BppStage::ExpectA2OrA3),
            _ => Err((0x03, 0x01)),
        },
        BppStage::InA1 { remaining } => match parse_tlv(block) {
            Ok((0x88, _, &[])) if block.len() <= remaining => {
                let rem = remaining - block.len();
                Ok(if rem == 0 {
                    BppStage::ExpectA2OrA3
                } else {
                    BppStage::InA1 { remaining: rem }
                })
            }
            _ => Err((0x03, 0x01)),
        },
        BppStage::ExpectA2OrA3 => match parse_tlv_header(block) {
            Ok((0xA2, len, tail)) if tail.len() == len => Ok(BppStage::ExpectA3),
            Ok((0xA3, len, &[])) => Ok(if len == 0 {
                BppStage::Done
            } else {
                BppStage::InA3 { remaining: len }
            }),
            Ok((0xA3, len, tail)) if tail.len() == len => Ok(BppStage::Done),
            _ => Err((0x04, 0x01)),
        },
        BppStage::ExpectA3 => match parse_tlv_header(block) {
            Ok((0xA3, len, &[])) => Ok(if len == 0 {
                BppStage::Done
            } else {
                BppStage::InA3 { remaining: len }
            }),
            Ok((0xA3, len, tail)) if tail.len() == len => Ok(BppStage::Done),
            _ => Err((0x05, 0x01)),
        },
        BppStage::InA3 { remaining } => match parse_tlv(block) {
            Ok((0x86, _, &[])) if block.len() <= remaining => {
                let rem = remaining - block.len();
                Ok(if rem == 0 {
                    BppStage::Done
                } else {
                    BppStage::InA3 { remaining: rem }
                })
            }
            _ => Err((0x05, 0x01)),
        },
        BppStage::Done => Err((0x05, 0x01)),
    }
}

fn collect_metadata_items(a1: &[u8]) -> std::result::Result<Vec<(u16, &[u8])>, u8> {
    let children = parse_tlv_sequence(a1).map_err(|_| 0x03u8)?;
    let has_88 = children.iter().any(|(t, _)| *t == 0x88);
    if !has_88 {
        return Ok(children);
    }
    let mut flat = Vec::new();
    for (tag, val) in children {
        if tag == 0x88 {
            if let Ok(nested) = parse_tlv_sequence(val) {
                flat.extend(nested);
            } else {
                return Err(0x03);
            }
        } else {
            flat.push((tag, val));
        }
    }
    Ok(flat)
}

pub(crate) fn handle_load_bpp(state: &mut EuiccState, val: &[u8]) -> Vec<u8> {
    if val.is_empty() {
        return build_pir_bf37_err(state, 0x00, 0x01);
    }
    let Ok(top_items) = parse_tlv_sequence(val) else {
        return build_pir_bf37_err(state, 0x00, 0x01);
    };
    let bpp_tx = top_items
        .iter()
        .find(|(t, _)| *t == 0xBF23)
        .and_then(|(_, bf23)| find_child_bytes(bf23, 0x80));
    let sess_tx = state
        .session
        .as_ref()
        .and_then(|s| s.transaction_id.as_deref());
    if let (Some(tx), Some(expected)) = (bpp_tx, sess_tx) {
        if tx != expected {
            return build_pir_bf37_err(state, 0x00, 0x01);
        }
    }
    let meta_items = if let Some((_, a1)) = top_items.iter().find(|(t, _)| *t == 0xA1) {
        match collect_metadata_items(a1) {
            Ok(items) => items,
            Err(cmd) => return build_pir_bf37_err(state, cmd, 0x01),
        }
    } else {
        top_items
    };
    let Some((_, iccid_bytes)) = meta_items.iter().find(|(t, _)| *t == 0x5A) else {
        return build_pir_bf37_err(state, 0x03, 0x01);
    };
    let Ok(iccid) = decode_iccid_bcd(iccid_bytes) else {
        return build_pir_bf37_err(state, 0x03, 0x01);
    };
    let Ok(iccid_bcd) = encode_iccid_bcd(&iccid) else {
        return build_pir_bf37_err(state, 0x03, 0x01);
    };
    let spn = meta_items
        .iter()
        .find(|(t, _)| *t == 0x91)
        .and_then(|(_, b)| std::str::from_utf8(b).ok())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            meta_items
                .iter()
                .find(|(t, _)| *t == 0x92)
                .and_then(|(_, b)| std::str::from_utf8(b).ok())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("SimCarrier")
        .to_string();
    let profile_class = match meta_items.iter().find(|(t, _)| *t == 0x95) {
        Some((_, b)) => {
            let Ok(c) = ProfileClass::from_bytes(b) else {
                return build_pir_bf37_err(state, 0x03, 0x01);
            };
            c
        }
        None => ProfileClass::Operational,
    };
    let ppr_flags = if let Some((_, ppr_bytes)) = meta_items.iter().find(|(t, _)| *t == 0x99) {
        decode_ppr_bitstring(ppr_bytes)
    } else {
        meta_items
            .iter()
            .find(|(t, _)| *t == 0x82)
            .and_then(|(_, b)| std::str::from_utf8(b).ok())
            .map(|csv| {
                csv.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };

    if let Some(existing) = state
        .profiles
        .iter_mut()
        .find(|p| iccid_matches(&p.iccid, &iccid))
    {
        existing.service_provider_name = spn;
        existing.profile_class = profile_class;
        existing.ppr_flags = ppr_flags;
    } else {
        state.profiles.push(EuiccProfile {
            iccid: iccid.clone(),
            state: ProfileState::Disabled,
            service_provider_name: spn,
            nickname: None,
            profile_class,
            ppr_flags,
        });
    }
    let tx_bytes = bpp_tx.or(sess_tx).unwrap_or(&[0x00]).to_vec();
    state.session = None;
    let seq = state.next_seq;
    let refresh = state.config.trigger_refresh_flag;
    if refresh {
        state.refresh_flag_pending = true;
    }
    let pir = build_pir_bf37_ok(&tx_bytes, seq, DEFAULT_NOTIF_ADDR, &iccid_bcd, refresh);
    state.push_notification_with_payload(NotificationOp::Install, &iccid, pir.clone());
    pir
}
