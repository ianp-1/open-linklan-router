use super::ber::{
    decode_be_u64, encode_ppr_bitstring, encode_tlv, find_child_bytes, find_child_utf8,
    is_delete_disallowed_ppr, parse_tlv, parse_tlv_sequence,
};
use super::bpp::{
    build_bf2f, continue_bpp_assembly, handle_load_bpp, iccid_matches, start_bpp_assembly,
    SIM_SMDP_OID,
};
use super::{
    decode_iccid_bcd, encode_iccid_bcd, EuiccProfile, EuiccState, NotificationOp,
    PendingNotification, ProfileState,
};
use crate::Result;

pub fn process_es10x_block(state: &mut EuiccState, ch: u8, block: &[u8]) -> Vec<u8> {
    let asm = state
        .channels
        .get_mut(&ch)
        .and_then(|buf| buf.bpp_assembly.take());
    if let Some(asm) = asm {
        if let Ok((0xBF41, val, &[])) = parse_tlv(block) {
            return handle_cancel_session(state, val);
        }
        return continue_bpp_assembly(state, ch, asm, block);
    }

    if let Some(resp) = start_bpp_assembly(state, ch, block) {
        return resp;
    }

    dispatch_es10x(state, block)
}

pub fn dispatch_es10x(state: &mut EuiccState, tlv: &[u8]) -> Vec<u8> {
    let Ok((tag, val, rest)) = parse_tlv(tlv) else {
        return encode_tlv(0xBF7F, &[0x80, 0x01, 0x01]);
    };
    if rest.iter().any(|&b| b != 0) {
        return encode_tlv(0xBF7F, &[0x80, 0x01, 0x01]);
    }
    match tag {
        0xBF20 => match hex::decode(&state.config.info1_hex) {
            Ok(bytes) if !bytes.is_empty() && parse_tlv(&bytes).is_ok() => bytes,
            _ => encode_tlv(0xBF7F, &[0x80, 0x01, 0x01]),
        },
        0xBF22 => encode_tlv(0xBF22, &[0x82, 0x02, 0x02, 0x02, 0x83, 0x01, 0x01]),
        0xBF3E => {
            if find_child_bytes(val, 0x5C).is_none() {
                return encode_tlv(0xBF7F, &[0x80, 0x01, 0x01]);
            }
            match hex::decode(&state.config.eid_hex) {
                Ok(eid) if eid.len() == 16 => encode_tlv(0xBF3E, &encode_tlv(0x5A, &eid)),
                _ => encode_tlv(0xBF7F, &[0x80, 0x01, 0x01]),
            }
        }
        0xBF2E => {
            let challenge = [0xA1u8; 16];
            state.start_session(challenge);
            encode_tlv(0xBF2E, &encode_tlv(0x80, &challenge))
        }
        0xBF38 => handle_authenticate_server(state, val),
        0xBF21 => handle_prepare_download(state, val),
        0xBF36 => handle_load_bpp(state, val),
        0xBF41 => handle_cancel_session(state, val),
        0xBF2D => encode_profiles_info(&state.profiles, val)
            .unwrap_or_else(|_| encode_tlv(0xBF2D, &[0x80, 0x01, 0x01])),
        0xBF31 => handle_profile_op(state, val, ProfileOp::Enable),
        0xBF32 => handle_profile_op(state, val, ProfileOp::Disable),
        0xBF33 => handle_profile_op(state, val, ProfileOp::Delete),
        0xBF29 => handle_set_nickname(state, val),
        0xBF28 => encode_notification_list_bf28(&state.notifications)
            .unwrap_or_else(|_| encode_tlv(0xBF28, &encode_tlv(0xA1, &[0x01]))),
        0xBF2B => encode_retrieve_notifications_bf2b(val, &state.notifications),
        0xBF30 => handle_remove_notification(state, val),
        _ => encode_tlv(0xBF7F, &[0x80, 0x01, 0x02]),
    }
}

fn handle_authenticate_server(state: &mut EuiccState, val: &[u8]) -> Vec<u8> {
    let auth_err = || encode_tlv(0xBF38, &encode_tlv(0xA1, &[0x80, 0x01, 0x01]));
    if state.session.is_none() {
        return auth_err();
    }
    let Ok(items) = parse_tlv_sequence(val) else {
        return auth_err();
    };
    if items.len() != 5 {
        return auth_err();
    }
    let (0x30, server_signed1) = items[0] else {
        return auth_err();
    };
    let (0x5F37, server_sig1) = items[1] else {
        return auth_err();
    };
    let (0x04, ci_pk_id) = items[2] else {
        return auth_err();
    };
    let (0x30, server_cert) = items[3] else {
        return auth_err();
    };
    let (0xA0, ctx_params1) = items[4] else {
        return auth_err();
    };
    if server_sig1.is_empty() || ci_pk_id.is_empty() || server_cert.is_empty() {
        return auth_err();
    }
    let Some(tx_bytes) = find_child_bytes(server_signed1, 0x80).filter(|b| !b.is_empty()) else {
        return auth_err();
    };
    let Some(device_info) = find_child_bytes(ctx_params1, 0xA1) else {
        return auth_err();
    };
    if find_child_bytes(device_info, 0x80).is_none_or(<[u8]>::is_empty) {
        return auth_err();
    }
    state.mark_authenticated(tx_bytes.to_vec());
    let mut euicc_signed1 = encode_tlv(0x80, tx_bytes);
    euicc_signed1.extend_from_slice(&encode_tlv(0xA0, ctx_params1));
    let mut ok_body = encode_tlv(0x30, &euicc_signed1);
    ok_body.extend_from_slice(&encode_tlv(0x5F37, b"SIM_EUICC_SIG1"));
    ok_body.extend_from_slice(&encode_tlv(0x30, b"SIM_EUICC_CERT"));
    ok_body.extend_from_slice(&encode_tlv(0x30, b"SIM_EUM_CERT"));
    encode_tlv(0xBF38, &encode_tlv(0xA0, &ok_body))
}

fn handle_prepare_download(state: &mut EuiccState, val: &[u8]) -> Vec<u8> {
    let prep_err = || encode_tlv(0xBF21, &encode_tlv(0xA1, &[0x80, 0x01, 0x01]));
    let Some(expected_tx) = state
        .session
        .as_ref()
        .filter(|s| s.authenticated)
        .and_then(|s| s.transaction_id.as_deref())
        .map(<[u8]>::to_vec)
    else {
        return prep_err();
    };
    let Ok(items) = parse_tlv_sequence(val) else {
        return prep_err();
    };
    if items.len() != 3 && items.len() != 4 {
        return prep_err();
    }
    let (0x30, smdp_signed2) = items[0] else {
        return prep_err();
    };
    let (0x5F37, smdp_sig2) = items[1] else {
        return prep_err();
    };
    if smdp_sig2.is_empty() {
        return prep_err();
    }
    let (hash_cc, cert_item) = if items.len() == 4 {
        let (0x04, h) = items[2] else {
            return prep_err();
        };
        if h.len() != 32 {
            return prep_err();
        }
        (Some(h), items[3])
    } else {
        (None, items[2])
    };
    let (0x30, smdp_cert) = cert_item else {
        return prep_err();
    };
    if smdp_cert.is_empty() {
        return prep_err();
    }
    let Some(tx) = find_child_bytes(smdp_signed2, 0x80) else {
        return prep_err();
    };
    if tx != expected_tx.as_slice() {
        return prep_err();
    }
    let cc_required = find_child_bytes(smdp_signed2, 0x01)
        .and_then(|b| b.first().copied())
        .is_some_and(|v| v != 0);
    if cc_required && hash_cc.is_none() {
        return prep_err();
    }
    state.mark_prepared(hash_cc.map(hex::encode), None);

    let mut euicc_signed2 = encode_tlv(0x80, &expected_tx);
    euicc_signed2.extend_from_slice(&encode_tlv(0x49, b"SIM_EUICC_OTPK"));
    if let Some(h) = hash_cc {
        euicc_signed2.extend_from_slice(&encode_tlv(0x04, h));
    }
    let mut ok_body = encode_tlv(0x30, &euicc_signed2);
    ok_body.extend_from_slice(&encode_tlv(0x5F37, b"SIM_EUICC_SIG2"));
    encode_tlv(0xBF21, &encode_tlv(0xA0, &ok_body))
}

fn handle_cancel_session(state: &mut EuiccState, val: &[u8]) -> Vec<u8> {
    let cancel_err = || encode_tlv(0xBF41, &encode_tlv(0xA1, &[0x80, 0x01, 0x01]));
    let Some(tx_bytes) = find_child_bytes(val, 0x80).filter(|b| !b.is_empty()) else {
        return cancel_err();
    };
    let Some(reason_bytes) = find_child_bytes(val, 0x81) else {
        return cancel_err();
    };
    if reason_bytes.len() != 1 || reason_bytes[0] > 3 {
        return cancel_err();
    }
    let reason = reason_bytes[0];
    if let Some(expected_tx) = state
        .session
        .as_ref()
        .and_then(|s| s.transaction_id.as_deref())
    {
        if tx_bytes != expected_tx {
            return cancel_err();
        }
    }
    if let Some(sess) = state.session.take() {
        if sess.authenticated || sess.prepared {
            let iccid = sess
                .iccid
                .unwrap_or_else(|| "89010000000000000000".to_string());
            state.push_notification(NotificationOp::Delete, &iccid);
        }
    }
    let mut a0_body = encode_tlv(0x80, tx_bytes);
    a0_body.extend_from_slice(&encode_tlv(0x06, SIM_SMDP_OID));
    a0_body.extend_from_slice(&encode_tlv(0x81, &[reason]));
    let mut resp_body = encode_tlv(0xA0, &a0_body);
    resp_body.extend_from_slice(&encode_tlv(0x5F37, b"SIM_EUICC_CANCEL_SIG"));
    encode_tlv(0xBF41, &resp_body)
}

#[derive(Clone, Copy)]
enum ProfileOp {
    Enable,
    Disable,
    Delete,
}

fn handle_profile_op(state: &mut EuiccState, val: &[u8], op: ProfileOp) -> Vec<u8> {
    let resp_tag = match op {
        ProfileOp::Enable => 0xBF31,
        ProfileOp::Disable => 0xBF32,
        ProfileOp::Delete => 0xBF33,
    };
    let iccid_bytes = match op {
        ProfileOp::Enable | ProfileOp::Disable => {
            find_child_bytes(val, 0xA0).and_then(|a0| find_child_bytes(a0, 0x5A))
        }
        ProfileOp::Delete => find_child_bytes(val, 0x5A),
    };
    let Some(raw_iccid) = iccid_bytes else {
        return encode_tlv(resp_tag, &[0x80, 0x01, 0x01]);
    };
    let Ok(iccid) = decode_iccid_bcd(raw_iccid) else {
        return encode_tlv(resp_tag, &[0x80, 0x01, 0x01]);
    };
    let refresh = find_child_bytes(val, 0x81)
        .and_then(|b| b.first().copied())
        .unwrap_or(0)
        != 0;
    let Some(idx) = state
        .profiles
        .iter()
        .position(|p| iccid_matches(&p.iccid, &iccid))
    else {
        return encode_tlv(resp_tag, &[0x80, 0x01, 0x01]);
    };
    let stored_iccid = state.profiles[idx].iccid.clone();
    match op {
        ProfileOp::Enable | ProfileOp::Disable => {
            if matches!(op, ProfileOp::Enable) {
                for (i, p) in state.profiles.iter_mut().enumerate() {
                    p.state = if i == idx {
                        ProfileState::Enabled
                    } else {
                        ProfileState::Disabled
                    };
                }
                state.push_notification(NotificationOp::Enable, &stored_iccid);
            } else {
                state.profiles[idx].state = ProfileState::Disabled;
                state.push_notification(NotificationOp::Disable, &stored_iccid);
            }
            if refresh || state.config.trigger_refresh_flag {
                state.refresh_flag_pending = true;
            }
        }
        ProfileOp::Delete => {
            if state.profiles[idx].state == ProfileState::Enabled {
                return encode_tlv(resp_tag, &[0x80, 0x01, 0x02]);
            }
            if is_delete_disallowed_ppr(&state.profiles[idx].ppr_flags) {
                return encode_tlv(resp_tag, &[0x80, 0x01, 0x03]);
            }
            state.profiles.remove(idx);
            state.push_notification(NotificationOp::Delete, &stored_iccid);
        }
    }
    encode_tlv(resp_tag, &[0x80, 0x01, 0x00])
}

fn handle_set_nickname(state: &mut EuiccState, val: &[u8]) -> Vec<u8> {
    let Some(bytes) = find_child_bytes(val, 0x5A) else {
        return encode_tlv(0xBF29, &[0x80, 0x01, 0x01]);
    };
    let Ok(iccid) = decode_iccid_bcd(bytes) else {
        return encode_tlv(0xBF29, &[0x80, 0x01, 0x01]);
    };
    let nickname = find_child_utf8(val, 0x90).unwrap_or_default();
    let Some(profile) = state
        .profiles
        .iter_mut()
        .find(|p| iccid_matches(&p.iccid, &iccid))
    else {
        return encode_tlv(0xBF29, &[0x80, 0x01, 0x01]);
    };
    profile.nickname = if nickname.is_empty() {
        None
    } else {
        Some(nickname)
    };
    encode_tlv(0xBF29, &[0x80, 0x01, 0x00])
}

fn handle_remove_notification(state: &mut EuiccState, val: &[u8]) -> Vec<u8> {
    let Some(seq_bytes) = find_child_bytes(val, 0x80) else {
        return encode_tlv(0xBF30, &[0x80, 0x01, 0x01]);
    };
    let Ok(seq) = decode_be_u64(seq_bytes) else {
        return encode_tlv(0xBF30, &[0x80, 0x01, 0x01]);
    };
    let Some(pos) = state.notifications.iter().position(|n| n.seq_number == seq) else {
        return encode_tlv(0xBF30, &[0x80, 0x01, 0x01]);
    };
    if state.config.require_smdp_ack_before_remove && !state.notifications[pos].acked_by_smdp {
        return encode_tlv(0xBF30, &[0x80, 0x01, 0x02]);
    }
    state.notifications.remove(pos);
    encode_tlv(0xBF30, &[0x80, 0x01, 0x00])
}

fn parse_tag_list(bytes: &[u8]) -> Vec<u16> {
    let mut tags = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] & 0x1F == 0x1F && i + 1 < bytes.len() {
            tags.push(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
            i += 2;
        } else {
            tags.push(bytes[i] as u16);
            i += 1;
        }
    }
    tags
}

fn encode_profiles_info(profiles: &[EuiccProfile], req_val: &[u8]) -> Result<Vec<u8>> {
    let requested = find_child_bytes(req_val, 0x5C)
        .map(parse_tag_list)
        .filter(|t| !t.is_empty());
    let want = |tag: u16| requested.as_ref().is_none_or(|t| t.contains(&tag));
    let mut list_body = Vec::new();
    for p in profiles {
        let mut item = Vec::new();
        if want(0x5A) {
            let bcd = encode_iccid_bcd(&p.iccid)?;
            item.extend_from_slice(&encode_tlv(0x5A, &bcd));
        }
        if want(0x9F70) {
            item.extend_from_slice(&encode_tlv(0x9F70, &[p.state as u8]));
        }
        if want(0x91) {
            item.extend_from_slice(&encode_tlv(0x91, p.service_provider_name.as_bytes()));
        }
        if want(0x90) {
            if let Some(nick) = &p.nickname {
                item.extend_from_slice(&encode_tlv(0x90, nick.as_bytes()));
            }
        }
        if want(0x95) {
            item.extend_from_slice(&encode_tlv(0x95, &[p.profile_class as u8]));
        }
        if want(0x99) {
            if let Some(ppr) = encode_ppr_bitstring(&p.ppr_flags) {
                item.extend_from_slice(&encode_tlv(0x99, &ppr));
            }
        }
        list_body.extend_from_slice(&encode_tlv(0xE3, &item));
    }
    Ok(encode_tlv(0xBF2D, &encode_tlv(0xA0, &list_body)))
}

fn encode_notification_list_bf28(notifs: &[PendingNotification]) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    for n in notifs {
        let bcd = encode_iccid_bcd(&n.iccid)?;
        body.extend_from_slice(&build_bf2f(
            n.seq_number,
            n.operation,
            &n.notification_address,
            &bcd,
        ));
    }
    Ok(encode_tlv(0xBF28, &encode_tlv(0xA0, &body)))
}

fn encode_retrieve_notifications_bf2b(req_val: &[u8], notifs: &[PendingNotification]) -> Vec<u8> {
    let filter_seq = if let Some(a0) = find_child_bytes(req_val, 0xA0) {
        let Some(seq_bytes) = find_child_bytes(a0, 0x80) else {
            return encode_tlv(0xBF2B, &encode_tlv(0xA1, &[0x01]));
        };
        let Ok(seq) = decode_be_u64(seq_bytes) else {
            return encode_tlv(0xBF2B, &encode_tlv(0xA1, &[0x01]));
        };
        Some(seq)
    } else if !req_val.is_empty() {
        return encode_tlv(0xBF2B, &encode_tlv(0xA1, &[0x01]));
    } else {
        None
    };
    let mut list_body = Vec::new();
    for n in notifs {
        if filter_seq.is_some_and(|s| s != n.seq_number) {
            continue;
        }
        if !n.signed_payload.is_empty() {
            list_body.extend_from_slice(&n.signed_payload);
        } else if let Ok(bcd) = encode_iccid_bcd(&n.iccid) {
            list_body.extend_from_slice(&build_bf2f(
                n.seq_number,
                n.operation,
                &n.notification_address,
                &bcd,
            ));
        }
    }
    encode_tlv(0xBF2B, &encode_tlv(0xA0, &list_body))
}
