use std::sync::MutexGuard;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::sgp22::{
    build_bound_profile_package, decode_b64, decode_tx_hex, extract_auth_server_fields,
    extract_cancel_session_fields, extract_notifications_value, extract_prepare_download_fields,
    ok_header, validate_admin_protocol, ResponseHeader, SmdpError,
};
use super::{ActivationCodeState, SmdpAppState, SmdpInner};
use crate::euicc::{
    encode_iccid_bcd, encode_profile_metadata_bf25, encode_tlv, EuiccState, NotificationOp,
    ProfileClass,
};

pub fn build_router(state: SmdpAppState) -> Router {
    Router::new()
        .route(
            "/gsma/rsp2/es9plus/initiateAuthentication",
            post(initiate_authentication),
        )
        .route(
            "/gsma/rsp2/es9plus/authenticateClient",
            post(authenticate_client),
        )
        .route(
            "/gsma/rsp2/es9plus/getBoundProfilePackage",
            post(get_bound_profile_package),
        )
        .route("/gsma/rsp2/es9plus/cancelSession", post(cancel_session))
        .route(
            "/gsma/rsp2/es9plus/handleNotification",
            post(handle_notification),
        )
        .with_state(state)
}

fn lock_mutex<'a, T>(
    m: &'a std::sync::Mutex<T>,
    label: &str,
) -> std::result::Result<MutexGuard<'a, T>, SmdpError> {
    m.lock()
        .map_err(|e| SmdpError::internal(format!("{label} lock poisoned: {e}")))
}

fn lock_inner(state: &SmdpAppState) -> std::result::Result<MutexGuard<'_, SmdpInner>, SmdpError> {
    lock_mutex(&state.inner, "smdp inner")
}

fn lock_euicc(state: &SmdpAppState) -> std::result::Result<MutexGuard<'_, EuiccState>, SmdpError> {
    lock_mutex(&state.euicc, "euicc")
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InitiateAuthReq {
    euicc_challenge: String,
    euicc_info1: String,
    #[serde(default)]
    smdp_address: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InitiateAuthResp {
    header: ResponseHeader,
    transaction_id: String,
    server_signed1: String,
    server_signature1: String,
    #[serde(rename = "euiccCiPKIdToBeUsed")]
    euicc_ci_pk_id_to_be_used: String,
    server_certificate: String,
}

async fn initiate_authentication(
    State(state): State<SmdpAppState>,
    headers: HeaderMap,
    Json(req): Json<InitiateAuthReq>,
) -> std::result::Result<(StatusCode, Json<InitiateAuthResp>), SmdpError> {
    validate_admin_protocol(&headers)?;
    if req.euicc_challenge.trim().is_empty() || req.euicc_info1.trim().is_empty() {
        return Err(SmdpError::failed(
            "8.1",
            "4.8",
            "Missing euiccChallenge or euiccInfo1",
        ));
    }
    tracing::debug!(smdp_address = ?req.smdp_address, "mock-smdp initiateAuthentication");

    let (tx_id, ci_pk_id) = {
        let mut inner = lock_inner(&state)?;
        let tx = inner.create_session();
        (tx, inner.config.euicc_ci_pk_id.clone())
    };
    let tx_bytes = decode_tx_hex(&tx_id)?;
    let mut signed1_body = encode_tlv(0x80, &tx_bytes);
    if let Ok(chal) = decode_b64(&req.euicc_challenge, "euiccChallenge") {
        if chal.len() == 16 {
            signed1_body.extend_from_slice(&encode_tlv(0x81, &chal));
        }
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    Ok((
        StatusCode::OK,
        Json(InitiateAuthResp {
            header: ok_header(),
            transaction_id: tx_id,
            server_signed1: b64.encode(encode_tlv(0x30, &signed1_body)),
            server_signature1: b64.encode(encode_tlv(0x5F37, b"SIM_SERVER_SIG1")),
            euicc_ci_pk_id_to_be_used: b64.encode(encode_tlv(0x04, &ci_pk_id)),
            server_certificate: b64.encode(encode_tlv(0x30, b"SIM_SMDP_CERT")),
        }),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthenticateClientReq {
    transaction_id: String,
    authenticate_server_response: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthenticateClientResp {
    header: ResponseHeader,
    transaction_id: String,
    profile_metadata: String,
    smdp_signed2: String,
    smdp_signature2: String,
    smdp_certificate: String,
}

async fn authenticate_client(
    State(state): State<SmdpAppState>,
    headers: HeaderMap,
    Json(req): Json<AuthenticateClientReq>,
) -> std::result::Result<(StatusCode, Json<AuthenticateClientResp>), SmdpError> {
    validate_admin_protocol(&headers)?;
    if req.authenticate_server_response.trim().is_empty() {
        return Err(SmdpError::failed(
            "8.1",
            "4.8",
            "Missing authenticateServerResponse",
        ));
    }
    let tx_bytes = decode_tx_hex(&req.transaction_id)?;
    let auth_raw = decode_b64(
        &req.authenticate_server_response,
        "authenticateServerResponse",
    )?;
    let (auth_tx, matching_id) = extract_auth_server_fields(&auth_raw)?;
    if auth_tx != tx_bytes.as_slice() {
        return Err(SmdpError::failed(
            "8.1",
            "4.8",
            "transactionId mismatch in authenticateServerResponse",
        ));
    }

    let cfg = {
        let mut inner = lock_inner(&state)?;
        let (is_cancelled, is_authenticated) = match inner.get_session(&req.transaction_id) {
            Some(s) => (s.cancelled, s.authenticated),
            None => return Err(SmdpError::failed("8.1", "4.8", "Unknown transactionId")),
        };
        if is_cancelled {
            return Err(SmdpError::failed("8.1", "4.8", "Session cancelled"));
        }
        if is_authenticated {
            return Err(SmdpError::failed(
                "8.1",
                "4.8",
                "Session already authenticated",
            ));
        }

        let code_state = match inner.activation_codes.get(&matching_id).copied() {
            Some(st) => st,
            None if inner.config.allowed_matching_ids.is_some() => {
                return Err(SmdpError::failed(
                    "8.2.6",
                    "3.8",
                    format!("Unknown matchingId: {matching_id}"),
                ));
            }
            None => ActivationCodeState::Released,
        };
        match code_state {
            ActivationCodeState::Released => {}
            ActivationCodeState::Linked => {
                return Err(SmdpError::failed(
                    "8.2.6",
                    "3.8",
                    "Activation code already linked to an active session",
                ));
            }
            ActivationCodeState::Installed => {
                return Err(SmdpError::failed(
                    "8.2.6",
                    "3.8",
                    "Activation code already used",
                ));
            }
            ActivationCodeState::Revoked => {
                return Err(SmdpError::failed("8.2.6", "3.8", "Activation code revoked"));
            }
        }
        inner.set_code_state(&matching_id, ActivationCodeState::Linked);
        if let Some(sess) = inner.get_session_mut(&req.transaction_id) {
            sess.authenticated = true;
            sess.matching_id = Some(matching_id);
        }
        inner.config.clone()
    };

    let iccid_bcd = encode_iccid_bcd(&cfg.iccid)
        .map_err(|e| SmdpError::failed("8.1", "4.8", format!("Invalid configured ICCID: {e}")))?;
    let profile_metadata = encode_profile_metadata_bf25(
        &iccid_bcd,
        &cfg.service_provider_name,
        cfg.profile_name.as_deref(),
        ProfileClass::Operational as u8,
        &cfg.ppr_flags,
    );
    let cc_byte = if cfg.require_confirmation_code.is_some() {
        0xFF
    } else {
        0x00
    };
    let mut signed2_body = encode_tlv(0x80, &tx_bytes);
    signed2_body.extend_from_slice(&encode_tlv(0x01, &[cc_byte]));

    let b64 = base64::engine::general_purpose::STANDARD;
    Ok((
        StatusCode::OK,
        Json(AuthenticateClientResp {
            header: ok_header(),
            transaction_id: req.transaction_id,
            profile_metadata: b64.encode(profile_metadata),
            smdp_signed2: b64.encode(encode_tlv(0x30, &signed2_body)),
            smdp_signature2: b64.encode(encode_tlv(0x5F37, b"SIM_SMDP_SIG2")),
            smdp_certificate: b64.encode(encode_tlv(0x30, b"SIM_SMDP_CERT")),
        }),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GetBppReq {
    transaction_id: String,
    prepare_download_response: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GetBppResp {
    header: ResponseHeader,
    transaction_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    bound_profile_package: Option<String>,
}

async fn get_bound_profile_package(
    State(state): State<SmdpAppState>,
    headers: HeaderMap,
    Json(req): Json<GetBppReq>,
) -> std::result::Result<(StatusCode, Json<GetBppResp>), SmdpError> {
    validate_admin_protocol(&headers)?;
    if req.prepare_download_response.trim().is_empty() {
        return Err(SmdpError::failed(
            "8.1",
            "4.8",
            "Missing prepareDownloadResponse",
        ));
    }
    let tx_bytes = decode_tx_hex(&req.transaction_id)?;
    let cfg = {
        let inner = lock_inner(&state)?;
        let valid = inner
            .get_session(&req.transaction_id)
            .is_some_and(|s| s.authenticated && !s.cancelled && !s.completed);
        if !valid {
            return Err(SmdpError::failed(
                "8.1",
                "4.8",
                "Session not authenticated or cancelled",
            ));
        }
        inner.config.clone()
    };

    let prep_raw = decode_b64(&req.prepare_download_response, "prepareDownloadResponse")?;
    let (provided_tx, provided_hash_cc) = extract_prepare_download_fields(&prep_raw)?;
    if provided_tx != tx_bytes.as_slice() {
        return Err(SmdpError::failed(
            "8.1",
            "4.8",
            "transactionId mismatch in prepareDownloadResponse",
        ));
    }
    if let Some(expected_cc) = &cfg.require_confirmation_code {
        let mut hasher = Sha256::new();
        hasher.update(Sha256::digest(expected_cc.as_bytes()));
        hasher.update(&tx_bytes);
        if provided_hash_cc != Some(hasher.finalize().as_slice()) {
            return Err(SmdpError::failed("8.2.1", "3.1", "CC mismatch"));
        }
    }
    let bpp_tlv = build_bound_profile_package(&tx_bytes, &cfg)
        .map_err(|e| SmdpError::failed("8.1", "4.8", format!("Invalid BPP config: {e}")))?;
    Ok((
        StatusCode::OK,
        Json(GetBppResp {
            header: ok_header(),
            transaction_id: req.transaction_id,
            bound_profile_package: Some(base64::engine::general_purpose::STANDARD.encode(bpp_tlv)),
        }),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CancelSessionReq {
    transaction_id: String,
    #[serde(default)]
    cancel_session_response: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CancelSessionResp {
    header: ResponseHeader,
}

async fn cancel_session(
    State(state): State<SmdpAppState>,
    headers: HeaderMap,
    Json(req): Json<CancelSessionReq>,
) -> std::result::Result<(StatusCode, Json<CancelSessionResp>), SmdpError> {
    validate_admin_protocol(&headers)?;
    let tx_bytes = decode_tx_hex(&req.transaction_id)?;
    let cancel_b64 = req
        .cancel_session_response
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| SmdpError::failed("8.1", "4.8", "Missing cancelSessionResponse"))?;
    let cancel_raw = decode_b64(cancel_b64, "cancelSessionResponse")?;
    let (cancel_tx, reason) = extract_cancel_session_fields(&cancel_raw)?;
    if cancel_tx != tx_bytes.as_slice() {
        return Err(SmdpError::failed(
            "8.1",
            "4.8",
            "transactionId mismatch in cancelSessionResponse",
        ));
    }

    let mut inner = lock_inner(&state)?;
    let matching_id = match inner.get_session_mut(&req.transaction_id) {
        Some(sess) => {
            sess.cancelled = true;
            sess.matching_id.clone()
        }
        None => return Err(SmdpError::failed("8.1", "4.8", "Unknown transactionId")),
    };
    if let Some(mid) = matching_id {
        if inner.activation_codes.get(&mid).copied() == Some(ActivationCodeState::Linked) {
            let next = if reason == 0 {
                ActivationCodeState::Revoked
            } else {
                ActivationCodeState::Released
            };
            inner.set_code_state(&mid, next);
        }
    }
    tracing::debug!(transaction_id = %req.transaction_id, reason, "mock-smdp cancelSession");
    Ok((
        StatusCode::OK,
        Json(CancelSessionResp {
            header: ok_header(),
        }),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HandleNotificationReq {
    #[serde(default)]
    seq_number: Option<u64>,
    #[serde(default)]
    pending_notification: Option<serde_json::Value>,
}

async fn handle_notification(
    State(state): State<SmdpAppState>,
    headers: HeaderMap,
    Json(req): Json<HandleNotificationReq>,
) -> std::result::Result<StatusCode, SmdpError> {
    validate_admin_protocol(&headers)?;
    let parsed = extract_notifications_value(req.seq_number, req.pending_notification.as_ref())?;
    if !parsed.is_empty() {
        let mut install_ack_without_tx = false;
        {
            let mut euicc = lock_euicc(&state)?;
            for item in &parsed {
                if item.tx_bytes.is_none() && !item.is_other_signed {
                    if let Some(n) = euicc
                        .notifications
                        .iter()
                        .find(|n| n.seq_number == item.seq_number)
                    {
                        if n.operation == NotificationOp::Install {
                            install_ack_without_tx = true;
                        }
                    }
                }
                euicc.mark_notification_acked(item.seq_number);
            }
        }
        let mut inner = lock_inner(&state)?;
        for item in &parsed {
            if item.install_success == Some(true) {
                if let Some(tx) = &item.tx_bytes {
                    inner.mark_session_installed(&hex::encode_upper(tx));
                }
            }
        }
        if install_ack_without_tx {
            inner.mark_latest_linked_installed();
        }
    }
    Ok(StatusCode::NO_CONTENT)
}
