use base64::Engine;
use linklan_modem::ber::{
    decode_be_u64, decode_iccid_bcd, encode_tlv, find_child_bytes, find_child_utf8, parse_tlv,
};

use super::smdp::SmdpProfileMetadata;
use super::B64;
use crate::error::{AppError, AppResult};
use crate::redact::LogRedactor;
use crate::shim_exec::BinRunner;
use crate::types::EsimProfileClass;

pub use crate::modem::ATCI_SIM_PROP;
pub const DEFAULT_TAC: [u8; 4] = [0x35, 0x29, 0x06, 0x11];

pub const CANCEL_END_USER_REJECTION: u64 = 0;
pub const CANCEL_POSTPONED: u64 = 1;
pub const CANCEL_TIMEOUT: u64 = 2;
pub const CANCEL_PPR_NOT_ALLOWED: u64 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PirOutcome {
    pub iccid: Option<String>,
    pub seq_number: Option<u64>,
    pub refresh_required: bool,
}

pub fn normalize_iccid(iccid: &str) -> &str {
    iccid.trim().trim_end_matches(['F', 'f'])
}

pub fn iccid_eq(a: &str, b: &str) -> bool {
    let na = normalize_iccid(a);
    let nb = normalize_iccid(b);
    !na.is_empty() && na.eq_ignore_ascii_case(nb)
}

pub fn strip_ascii_ws(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

pub fn decode_b64_clean(raw: &str, label: &str) -> AppResult<Vec<u8>> {
    let cleaned = strip_ascii_ws(raw);
    B64.decode(cleaned.as_bytes())
        .map_err(|e| AppError::bad_request(format!("{label} b64: {e}")))
}

pub fn decode_tx_hex(raw: &str) -> AppResult<Vec<u8>> {
    let mut cleaned = strip_ascii_ws(raw);
    if cleaned.is_empty() {
        return Err(AppError::bad_request("empty transactionId"));
    }
    if cleaned.len() % 2 == 1 {
        cleaned.insert(0, '0');
    }
    hex::decode(&cleaned).map_err(|e| AppError::bad_request(format!("transactionId hex: {e}")))
}

pub fn encode_min_der_uint(val: u64) -> Vec<u8> {
    if val == 0 {
        return vec![0x00];
    }
    let be = val.to_be_bytes();
    let first = be.iter().position(|&b| b != 0).unwrap_or(7);
    let slice = &be[first..];
    if slice[0] & 0x80 != 0 {
        let mut out = Vec::with_capacity(slice.len() + 1);
        out.push(0x00);
        out.extend_from_slice(slice);
        out
    } else {
        slice.to_vec()
    }
}

pub fn ensure_tlv(bytes: &[u8], expected_tag: u16) -> Vec<u8> {
    if let Ok((tag, _, rest)) = parse_tlv(bytes) {
        if tag == expected_tag && rest.is_empty() {
            return bytes.to_vec();
        }
    }
    encode_tlv(expected_tag, bytes)
}

pub fn decode_cipk_id_tlv(raw: &str) -> AppResult<Vec<u8>> {
    let cleaned = strip_ascii_ws(raw);
    if cleaned.is_empty() {
        return Err(AppError::bad_request("missing euiccCiPKIdToBeUsed"));
    }
    let bytes = if cleaned.len() >= 2
        && cleaned.len().is_multiple_of(2)
        && cleaned.bytes().all(|b| b.is_ascii_hexdigit())
    {
        hex::decode(&cleaned)
            .map_err(|e| AppError::bad_request(format!("euiccCiPKIdToBeUsed hex: {e}")))?
    } else {
        decode_b64_clean(&cleaned, "euiccCiPKIdToBeUsed")?
    };
    if let Ok((0x04, inner, rest)) = parse_tlv(&bytes) {
        if rest.is_empty() {
            return Ok(encode_tlv(0x04, inner));
        }
    }
    Ok(encode_tlv(0x04, &bytes))
}

pub fn extract_tx_bytes(server_signed1_tlv: &[u8], fallback_tx_hex: &str) -> AppResult<Vec<u8>> {
    if let Ok((0x30, inner, _)) = parse_tlv(server_signed1_tlv) {
        if let Some(tx) = find_child_bytes(inner, 0x80).filter(|b| !b.is_empty()) {
            return Ok(tx.to_vec());
        }
    }
    decode_tx_hex(fallback_tx_hex)
}

pub fn build_authenticate_server_tlv(
    server_signed1: &[u8],
    server_signature1: &[u8],
    euicc_ci_pk_id_raw: &str,
    server_certificate: &[u8],
    matching_id: &str,
    tac: Option<[u8; 4]>,
) -> AppResult<Vec<u8>> {
    let mut ctx_params1 = Vec::new();
    let trimmed_mid = matching_id.trim();
    if !trimmed_mid.is_empty() {
        ctx_params1.extend_from_slice(&encode_tlv(0x80, trimmed_mid.as_bytes()));
    }
    let mut device_info = encode_tlv(0x80, &tac.unwrap_or(DEFAULT_TAC));
    device_info.extend_from_slice(&encode_tlv(0xA1, &[]));
    ctx_params1.extend_from_slice(&encode_tlv(0xA1, &device_info));

    let mut body = ensure_tlv(server_signed1, 0x30);
    body.extend_from_slice(&ensure_tlv(server_signature1, 0x5F37));
    body.extend_from_slice(&decode_cipk_id_tlv(euicc_ci_pk_id_raw)?);
    body.extend_from_slice(&ensure_tlv(server_certificate, 0x30));
    body.extend_from_slice(&encode_tlv(0xA0, &ctx_params1));
    Ok(encode_tlv(0xBF38, &body))
}

pub fn check_authenticate_server_resp(resp: &[u8]) -> AppResult<()> {
    check_es10b_resp(resp, 0xBF38, "AuthenticateServer", AUTH_ERR_NAMES)
}

pub fn is_cc_required(smdp_signed2_tlv: &[u8], legacy_flag: bool) -> bool {
    if legacy_flag {
        return true;
    }
    parse_tlv(smdp_signed2_tlv)
        .ok()
        .filter(|(t, _, _)| *t == 0x30)
        .and_then(|(_, inner, _)| find_child_bytes(inner, 0x01))
        .is_some_and(|b| b.first().copied().unwrap_or(0) != 0)
}

pub fn build_prepare_download_tlv(
    smdp_signed2: &[u8],
    smdp_signature2: &[u8],
    hash_cc: Option<&[u8]>,
    smdp_certificate: &[u8],
) -> Vec<u8> {
    let mut body = ensure_tlv(smdp_signed2, 0x30);
    body.extend_from_slice(&ensure_tlv(smdp_signature2, 0x5F37));
    if let Some(hash) = hash_cc {
        body.extend_from_slice(&encode_tlv(0x04, hash));
    }
    body.extend_from_slice(&ensure_tlv(smdp_certificate, 0x30));
    encode_tlv(0xBF21, &body)
}

pub fn check_prepare_download_resp(resp: &[u8]) -> AppResult<()> {
    check_es10b_resp(resp, 0xBF21, "PrepareDownload", DOWNLOAD_ERR_NAMES)
}

fn check_es10b_resp(
    resp: &[u8],
    expected_tag: u16,
    op: &str,
    names: &[(u8, &'static str)],
) -> AppResult<()> {
    let (tag, val, _) = parse_tlv(resp)?;
    if tag != expected_tag {
        return Err(AppError::bad_request(format!(
            "expected {op} 0x{expected_tag:X}, got 0x{tag:X}"
        )));
    }
    if let Some(a1) = find_child_bytes(val, 0xA1) {
        let code_bytes = find_child_bytes(a1, 0x81)
            .or_else(|| find_child_bytes(a1, 0x80))
            .unwrap_or(a1);
        let desc = decode_be_u64(code_bytes)
            .ok()
            .and_then(|c| lookup_code(names, c))
            .map(str::to_string)
            .unwrap_or_else(|| format!("0x{}", hex::encode_upper(code_bytes)));
        return Err(AppError::bad_request(format!("eUICC {op} failed: {desc}")));
    }
    Ok(())
}

pub fn cancel_reason_code(reason: &str) -> u64 {
    match reason.trim() {
        "end_user_rejection" => CANCEL_END_USER_REJECTION,
        "timeout" => CANCEL_TIMEOUT,
        "ppr_not_allowed" => CANCEL_PPR_NOT_ALLOWED,
        _ => CANCEL_POSTPONED,
    }
}

pub fn encode_cancel_session_tlv(tx_bytes: &[u8], reason_code: u64) -> Vec<u8> {
    let mut body = encode_tlv(0x80, tx_bytes);
    body.extend_from_slice(&encode_tlv(0x81, &encode_min_der_uint(reason_code)));
    encode_tlv(0xBF41, &body)
}

pub fn parse_profile_metadata_bf25(bytes: &[u8]) -> AppResult<SmdpProfileMetadata> {
    let (tag, val, _) = parse_tlv(bytes)?;
    if tag != 0xBF25 {
        return Err(AppError::bad_request(format!(
            "expected BF25 profileMetadata, got 0x{tag:X}"
        )));
    }
    let iccid = find_child_bytes(val, 0x5A)
        .map(decode_iccid_bcd)
        .transpose()?
        .unwrap_or_default();
    let spn = find_child_utf8(val, 0x91)
        .filter(|s| !s.is_empty())
        .or_else(|| find_child_utf8(val, 0x92).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "Carrier".to_string());
    let profile_class = find_child_bytes(val, 0x95)
        .and_then(|b| b.first().copied())
        .map(|b| match b {
            0x00 => EsimProfileClass::Testing,
            0x01 => EsimProfileClass::Provisioning,
            _ => EsimProfileClass::Operational,
        });
    let profile_policy_rules = find_child_bytes(val, 0x99)
        .map(decode_ppr_bitstring)
        .unwrap_or_default();
    Ok(SmdpProfileMetadata {
        iccid,
        service_provider_name: spn,
        profile_class,
        profile_policy_rules,
    })
}

fn decode_ppr_bitstring(bytes: &[u8]) -> Vec<String> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let (unused, flag_byte) = if bytes.len() >= 2 {
        (bytes[0].min(7), bytes[1])
    } else if bytes[0] <= 7 {
        return Vec::new();
    } else {
        (0, bytes[0])
    };
    let mask = 0xFFu8 << unused;
    let flags = flag_byte & mask;
    let mut rules = Vec::new();
    if flags & 0x80 != 0 {
        rules.push("pprUpdateControl".to_string());
    }
    if flags & 0x40 != 0 {
        rules.push("ppr1".to_string());
    }
    if flags & 0x20 != 0 {
        rules.push("ppr2".to_string());
    }
    let extra = flags & 0x1F;
    if extra != 0 {
        rules.push(format!("ppr_0x{extra:02X}"));
    }
    rules
}

fn is_refresh_flag_set(bytes: &[u8]) -> bool {
    bytes == [0x01] || bytes == [0xFF]
}

pub fn parse_profile_installation_result(raw: &[u8]) -> AppResult<PirOutcome> {
    let (tag, val, _) = parse_tlv(raw)?;
    if tag != 0xBF37 {
        return Err(AppError::internal(format!(
            "expected ProfileInstallationResult 0xBF37, got 0x{tag:X}"
        )));
    }
    if let Some(bf27) = find_child_bytes(val, 0xBF27) {
        let (iccid, seq_number) = parse_bf2f_meta(find_child_bytes(bf27, 0xBF2F));
        let Some(a2) = find_child_bytes(bf27, 0xA2) else {
            return Err(AppError::internal("BF37 BF27 missing A2 finalResult"));
        };
        if let Some(a0) = find_child_bytes(a2, 0xA0) {
            let refresh_required = find_child_bytes(a0, 0x81).is_some_and(is_refresh_flag_set);
            return Ok(PirOutcome {
                iccid,
                seq_number,
                refresh_required,
            });
        }
        if let Some(a1) = find_child_bytes(a2, 0xA1) {
            let cmd_name = find_child_bytes(a1, 0x80)
                .and_then(|b| decode_be_u64(b).ok())
                .and_then(|c| lookup_code(BPP_CMD_NAMES, c))
                .unwrap_or("unknownCommand");
            let reason_code = find_child_bytes(a1, 0x81).and_then(|b| decode_be_u64(b).ok());
            let reason_name = reason_code
                .and_then(|c| lookup_code(PIR_ERR_NAMES, c))
                .unwrap_or("unknownError");
            return Err(match reason_code {
                Some(9) => AppError::conflict(format!(
                    "eSIM profile already exists on eUICC ({cmd_name}: {reason_name})"
                )),
                Some(10) => AppError::conflict(format!(
                    "not enough eUICC memory to install profile ({cmd_name}: {reason_name})"
                )),
                Some(15) => AppError::conflict(format!(
                    "eUICC profile installation rejected by policy ({cmd_name}: {reason_name})"
                )),
                Some(1..=6 | 13 | 14) => AppError::bad_request(format!(
                    "eUICC profile installation rejected at {cmd_name}: {reason_name}"
                )),
                _ => AppError::internal(format!(
                    "eUICC profile installation failed at {cmd_name}: {reason_name}"
                )),
            });
        }
        return Err(AppError::internal(
            "BF37 BF27 A2 missing successResult (A0) or errorResult (A1)",
        ));
    }
    if find_child_bytes(val, 0x80) == Some(&[0x00]) {
        let refresh_required = find_child_bytes(val, 0x81).is_some_and(is_refresh_flag_set);
        return Ok(PirOutcome {
            iccid: None,
            seq_number: None,
            refresh_required,
        });
    }
    Err(AppError::internal(
        "eUICC profile installation returned error",
    ))
}

pub fn extract_pir_notif_address(raw: &[u8]) -> Option<String> {
    let (0xBF37, val, _) = parse_tlv(raw).ok()? else {
        return None;
    };
    let bf27 = find_child_bytes(val, 0xBF27)?;
    let bf2f = find_child_bytes(bf27, 0xBF2F)?;
    find_child_utf8(bf2f, 0x0C).filter(|s| !s.is_empty())
}

pub fn inspect_pir_metadata(raw: &[u8]) -> (Option<String>, bool) {
    let Ok((0xBF37, val, _)) = parse_tlv(raw) else {
        return (None, false);
    };
    if let Some(bf27) = find_child_bytes(val, 0xBF27) {
        let (iccid, _) = parse_bf2f_meta(find_child_bytes(bf27, 0xBF2F));
        let refresh = find_child_bytes(bf27, 0xA2)
            .and_then(|a2| find_child_bytes(a2, 0xA0))
            .and_then(|a0| find_child_bytes(a0, 0x81))
            .is_some_and(is_refresh_flag_set);
        return (iccid.as_deref().map(LogRedactor::mask_iccid), refresh);
    }
    (
        None,
        find_child_bytes(val, 0x81).is_some_and(is_refresh_flag_set),
    )
}

fn parse_bf2f_meta(bf2f: Option<&[u8]>) -> (Option<String>, Option<u64>) {
    let Some(meta) = bf2f else {
        return (None, None);
    };
    let iccid = find_child_bytes(meta, 0x5A).and_then(|b| decode_iccid_bcd(b).ok());
    let seq = find_child_bytes(meta, 0x80).and_then(|b| decode_be_u64(b).ok());
    (iccid, seq)
}

pub fn check_es10c_result(tlv: &[u8], expected_tag: u16, op_name: &str) -> AppResult<()> {
    let (tag, val, _) = parse_tlv(tlv)?;
    if tag != expected_tag {
        return Err(AppError::bad_request(format!(
            "{op_name}: expected tag 0x{expected_tag:X}, got 0x{tag:X}"
        )));
    }
    let code = find_child_bytes(val, 0x80)
        .and_then(|b| decode_be_u64(b).ok())
        .unwrap_or(127);
    let msg = match (expected_tag, code) {
        (_, 0) => return Ok(()),
        (_, 1) => return Err(AppError::not_found(format!("{op_name}: profile not found"))),
        (0xBF31, 2) => "profile not in disabled state",
        (0xBF32, 2) => "profile not in enabled state",
        (0xBF33, 2) => "profileNotInDisabledState",
        (_, 3) => "disallowedByPolicy",
        (0xBF31, 4) => "wrongProfileReenabling",
        (_, 5) => "catBusy",
        _ => {
            return Err(AppError::bad_request(format!(
                "{op_name} rejected by eUICC (code {code})"
            )));
        }
    };
    Err(AppError::conflict(format!("{op_name}: {msg}")))
}

const AUTH_ERR_NAMES: &[(u8, &str)] = &[
    (1, "invalidCertificate"),
    (2, "invalidSignature"),
    (3, "unsupportedCurve"),
    (4, "noSessionContext"),
    (5, "invalidEuiccChallenge"),
    (6, "ciPKUnknown"),
    (7, "undefinedError"),
];

const DOWNLOAD_ERR_NAMES: &[(u8, &str)] = &[
    (1, "invalidCertificate"),
    (2, "invalidSignature"),
    (3, "unsupportedCurve"),
    (4, "noSessionContext"),
    (5, "invalidTransactionId"),
    (6, "undefinedError"),
];

const BPP_CMD_NAMES: &[(u8, &str)] = &[
    (0, "initialiseSecureChannel"),
    (1, "configureISDP"),
    (2, "storeMetadata"),
    (3, "storeMetadata2"),
    (4, "replaceSessionKeys"),
    (5, "loadProfileElements"),
];

const PIR_ERR_NAMES: &[(u8, &str)] = &[
    (1, "incorrectInputValues"),
    (2, "invalidSignature"),
    (3, "invalidTransactionId"),
    (4, "unsupportedCrtValues"),
    (5, "unsupportedRemoteOperationType"),
    (6, "unsupportedProfileClass"),
    (7, "scp03tStructureError"),
    (8, "scp03tSecurityError"),
    (9, "iccidAlreadyExists"),
    (10, "insufficientMemory"),
    (11, "interruption"),
    (12, "peProcessingError"),
    (13, "dataMismatch"),
    (14, "testProfileInstallFailedDueToInvalidNaaKey"),
    (15, "pprNotAllowed"),
    (127, "unknownError"),
];

fn lookup_code(table: &[(u8, &'static str)], code: u64) -> Option<&'static str> {
    let key = u8::try_from(code).ok()?;
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

pub(crate) struct Slot1RoutingGuard {
    runner: BinRunner,
    restore_to: Option<String>,
}

impl Slot1RoutingGuard {
    pub async fn acquire(runner: &BinRunner) -> Self {
        let prior = runner.getprop(ATCI_SIM_PROP).await;
        let trimmed = prior.trim();
        let restore_to = if !trimmed.is_empty() && trimmed != "1" {
            let _ = runner.setprop(ATCI_SIM_PROP, "1").await;
            Some(trimmed.to_string())
        } else {
            None
        };
        Self {
            runner: runner.clone(),
            restore_to,
        }
    }

    pub fn take_restore_slot(mut self) -> Option<String> {
        self.restore_to.take()
    }

    pub async fn restore(mut self) {
        if let Some(prev) = self.restore_to.take() {
            let _ = self.runner.setprop(ATCI_SIM_PROP, &prev).await;
        }
    }
}

impl Drop for Slot1RoutingGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.restore_to.take() {
            let runner = self.runner.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = runner.setprop(ATCI_SIM_PROP, &prev).await;
                });
            }
        }
    }
}
