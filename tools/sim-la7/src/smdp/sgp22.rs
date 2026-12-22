use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine;
use serde::Serialize;

use super::SmdpConfig;
use crate::euicc::{
    encode_iccid_bcd, encode_ppr_bitstring, encode_tlv, find_child_bytes,
    parse_notification_payload, parse_tlv, strip_ascii_ws, ParsedNotification, ProfileClass,
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResponseHeader {
    pub(crate) function_execution_status: ExecutionStatus,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExecutionStatus {
    pub(crate) status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) status_code_data: Option<StatusCodeData>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StatusCodeData {
    pub(crate) subject_code: String,
    pub(crate) reason_code: String,
    pub(crate) message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SmdpErrorBody {
    header: ResponseHeader,
}

pub(crate) struct SmdpError {
    status: StatusCode,
    subject: &'static str,
    reason: &'static str,
    message: String,
}

impl SmdpError {
    pub(crate) fn failed(
        subject: &'static str,
        reason: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status: StatusCode::OK,
            subject,
            reason,
            message: message.into(),
        }
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            subject: "8.8",
            reason: "5.1",
            message: message.into(),
        }
    }
}

impl IntoResponse for SmdpError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(SmdpErrorBody {
                header: err_header(self.subject, self.reason, &self.message),
            }),
        )
            .into_response()
    }
}

fn err_status(status: &str, code: Option<StatusCodeData>) -> ResponseHeader {
    ResponseHeader {
        function_execution_status: ExecutionStatus {
            status: status.to_string(),
            status_code_data: code,
        },
    }
}

pub(crate) fn ok_header() -> ResponseHeader {
    err_status("Executed-Success", None)
}

fn err_header(subject: &str, reason: &str, msg: &str) -> ResponseHeader {
    err_status(
        "Failed",
        Some(StatusCodeData {
            subject_code: subject.to_string(),
            reason_code: reason.to_string(),
            message: msg.to_string(),
        }),
    )
}

pub(crate) fn decode_tx_hex(tx_id: &str) -> Result<Vec<u8>, SmdpError> {
    let trimmed = strip_ascii_ws(tx_id);
    if trimmed.is_empty() {
        return Err(SmdpError::failed("8.1", "4.8", "Missing transactionId"));
    }
    let bytes = hex::decode(&trimmed)
        .map_err(|_| SmdpError::failed("8.1", "4.8", "Invalid hex transactionId"))?;
    if bytes.is_empty() {
        return Err(SmdpError::failed("8.1", "4.8", "Empty transactionId"));
    }
    Ok(bytes)
}

pub(crate) fn decode_b64(input: &str, field: &str) -> Result<Vec<u8>, SmdpError> {
    let cleaned = strip_ascii_ws(input);
    base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .map_err(|e| SmdpError::failed("8.1", "4.8", format!("Invalid base64 in {field}: {e}")))
}

pub(crate) fn validate_admin_protocol(headers: &HeaderMap) -> Result<(), SmdpError> {
    let Some(raw) = headers.get("x-admin-protocol") else {
        tracing::debug!("mock-smdp request missing X-Admin-Protocol header (allowed for compat)");
        return Ok(());
    };
    let val = raw
        .to_str()
        .map_err(|_| SmdpError::failed("8.8.1", "3.1", "Invalid X-Admin-Protocol header"))?;
    let trimmed = val.trim();
    tracing::debug!(x_admin_protocol = %trimmed, "mock-smdp validated X-Admin-Protocol");
    if !trimmed.starts_with("gsma/rsp/v2.") {
        return Err(SmdpError::failed(
            "8.8.1",
            "3.1",
            format!("Unsupported X-Admin-Protocol: {trimmed}"),
        ));
    }
    Ok(())
}

pub(crate) fn extract_auth_server_fields(raw: &[u8]) -> Result<(&[u8], String), SmdpError> {
    let bad = |msg: &str| SmdpError::failed("8.1", "4.8", msg);
    let (tag, val, rest) = parse_tlv(raw).map_err(|e| bad(&format!("Invalid TLV: {e}")))?;
    if tag != 0xBF38 || !rest.is_empty() {
        return Err(bad("Expected 0xBF38 authenticateServerResponse"));
    }
    if find_child_bytes(val, 0xA1).is_some() {
        return Err(SmdpError::failed(
            "8.2",
            "1.2",
            "authenticateServerResponse indicates eUICC error",
        ));
    }
    let a0 = find_child_bytes(val, 0xA0)
        .ok_or_else(|| bad("authenticateServerResponse missing 0xA0 ok body"))?;
    let euicc_signed1 = find_child_bytes(a0, 0x30)
        .ok_or_else(|| bad("authenticateServerResponse missing 0x30 euiccSigned1"))?;
    if find_child_bytes(a0, 0x5F37).is_none_or(<[u8]>::is_empty) {
        return Err(bad("authenticateServerResponse missing 0x5F37 signature"));
    }
    let tx = find_child_bytes(euicc_signed1, 0x80)
        .filter(|b| !b.is_empty())
        .ok_or_else(|| bad("euiccSigned1 missing 0x80 transactionId"))?;
    let ctx = find_child_bytes(euicc_signed1, 0xA0)
        .ok_or_else(|| bad("euiccSigned1 missing 0xA0 ctxParams1"))?;
    let matching_id = match find_child_bytes(ctx, 0x80) {
        Some(b) => std::str::from_utf8(b)
            .map_err(|_| bad("ctxParams1 matchingId is not valid UTF-8"))?
            .to_string(),
        None => String::new(),
    };
    Ok((tx, matching_id))
}

pub(crate) fn extract_prepare_download_fields(
    raw: &[u8],
) -> Result<(&[u8], Option<&[u8]>), SmdpError> {
    let bad = |msg: &str| SmdpError::failed("8.1", "4.8", msg);
    let (tag, val, rest) = parse_tlv(raw).map_err(|e| bad(&format!("Invalid TLV: {e}")))?;
    if tag != 0xBF21 || !rest.is_empty() {
        return Err(bad("Expected 0xBF21 prepareDownloadResponse"));
    }
    if find_child_bytes(val, 0xA1).is_some() {
        return Err(SmdpError::failed(
            "8.2",
            "1.2",
            "prepareDownloadResponse indicates eUICC error",
        ));
    }
    let a0 = find_child_bytes(val, 0xA0)
        .ok_or_else(|| bad("prepareDownloadResponse missing 0xA0 ok body"))?;
    let euicc_signed2 = find_child_bytes(a0, 0x30)
        .ok_or_else(|| bad("prepareDownloadResponse missing 0x30 euiccSigned2"))?;
    if find_child_bytes(a0, 0x5F37).is_none_or(<[u8]>::is_empty) {
        return Err(bad("prepareDownloadResponse missing 0x5F37 signature"));
    }
    let tx = find_child_bytes(euicc_signed2, 0x80)
        .ok_or_else(|| bad("euiccSigned2 missing 0x80 transactionId"))?;
    Ok((tx, find_child_bytes(euicc_signed2, 0x04)))
}

pub(crate) fn extract_cancel_session_fields(raw: &[u8]) -> Result<(&[u8], u8), SmdpError> {
    let bad = |msg: &str| SmdpError::failed("8.1", "4.8", msg);
    let (tag, val, rest) = parse_tlv(raw).map_err(|e| bad(&format!("Invalid TLV: {e}")))?;
    if tag != 0xBF41 || !rest.is_empty() {
        return Err(bad("Expected 0xBF41 cancelSessionResponse"));
    }
    if find_child_bytes(val, 0xA1).is_some() {
        return Err(SmdpError::failed(
            "8.2",
            "1.2",
            "cancelSessionResponse indicates eUICC error",
        ));
    }
    let a0 = find_child_bytes(val, 0xA0)
        .ok_or_else(|| bad("cancelSessionResponse missing 0xA0 ok body"))?;
    if find_child_bytes(val, 0x5F37)
        .or_else(|| find_child_bytes(a0, 0x5F37))
        .is_none_or(<[u8]>::is_empty)
    {
        return Err(bad("cancelSessionResponse missing 0x5F37 signature"));
    }
    let signed = find_child_bytes(a0, 0x30).unwrap_or(a0);
    let tx = find_child_bytes(signed, 0x80)
        .filter(|b| !b.is_empty())
        .ok_or_else(|| bad("cancelSessionResponse missing 0x80 transactionId"))?;
    let reason_bytes = find_child_bytes(signed, 0x81)
        .ok_or_else(|| bad("cancelSessionResponse missing 0x81 reason"))?;
    if reason_bytes.len() != 1 || reason_bytes[0] > 3 {
        return Err(bad("cancelSessionResponse invalid reason code"));
    }
    Ok((tx, reason_bytes[0]))
}

pub(crate) fn extract_notifications_value(
    seq_number: Option<u64>,
    pending_notification: Option<&serde_json::Value>,
) -> Result<Vec<ParsedNotification>, SmdpError> {
    if let Some(seq) = seq_number {
        return Ok(vec![ParsedNotification {
            seq_number: seq,
            tx_bytes: None,
            install_success: None,
            is_other_signed: false,
        }]);
    }
    let Some(val) = pending_notification else {
        return Ok(Vec::new());
    };
    if let Some(seq) = val
        .get("seqNumber")
        .and_then(|n| n.as_u64())
        .or_else(|| val.as_u64())
    {
        return Ok(vec![ParsedNotification {
            seq_number: seq,
            tx_bytes: None,
            install_success: None,
            is_other_signed: false,
        }]);
    }
    let Some(b64_str) = val.as_str() else {
        return Err(SmdpError::failed(
            "8.1",
            "4.8",
            "Invalid pendingNotification format",
        ));
    };
    let raw = decode_b64(b64_str, "pendingNotification")?;
    parse_notification_payload(&raw)
        .map_err(|e| SmdpError::failed("8.1", "4.8", format!("Invalid notification TLV: {e}")))
}

pub(crate) fn build_bound_profile_package(
    tx_bytes: &[u8],
    cfg: &SmdpConfig,
) -> crate::Result<Vec<u8>> {
    let iccid_bcd = encode_iccid_bcd(&cfg.iccid)?;
    let mut meta1 = Vec::new();
    meta1.extend_from_slice(&encode_tlv(0x5A, &iccid_bcd));
    meta1.extend_from_slice(&encode_tlv(0x91, cfg.service_provider_name.as_bytes()));
    meta1.extend_from_slice(&encode_tlv(0x95, &[ProfileClass::Operational as u8]));
    if let Some(ppr) = encode_ppr_bitstring(&cfg.ppr_flags) {
        meta1.extend_from_slice(&encode_tlv(0x99, &ppr));
    }
    let profile_name = cfg
        .profile_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&cfg.service_provider_name);
    let meta2 = encode_tlv(0x92, profile_name.as_bytes());

    let mut a1_body = encode_tlv(0x88, &meta1);
    a1_body.extend_from_slice(&encode_tlv(0x88, &meta2));

    let mut a3_body = encode_tlv(0x86, b"SIM_PROFILE_PART1");
    a3_body.extend_from_slice(&encode_tlv(0x86, b"SIM_PROFILE_PART2"));

    let mut bpp_body = Vec::new();
    bpp_body.extend_from_slice(&encode_tlv(0xBF23, &encode_tlv(0x80, tx_bytes)));
    bpp_body.extend_from_slice(&encode_tlv(0xA0, &encode_tlv(0x87, b"SIM_FIRST_87")));
    bpp_body.extend_from_slice(&encode_tlv(0xA1, &a1_body));
    bpp_body.extend_from_slice(&encode_tlv(0xA2, &encode_tlv(0x87, b"SIM_SECOND_87")));
    bpp_body.extend_from_slice(&encode_tlv(0xA3, &a3_body));
    Ok(encode_tlv(0xBF36, &bpp_body))
}
