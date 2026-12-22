use std::sync::atomic::Ordering;
use std::time::Duration;

use base64::Engine;
use linklan_modem::ber::{
    encode_tlv, extract_notifications, extract_profiles, find_child_bytes, parse_tlv,
    segment_bound_profile_package, RawNotification,
};

use super::apdu::EuiccApdu;
use super::euicc_info::parse_euicc_info2;
use super::notifications::{flush_with_apdu_impl, list_notifications_meta};
use super::sgp22::{
    build_authenticate_server_tlv, build_prepare_download_tlv, check_authenticate_server_resp,
    check_prepare_download_resp, decode_b64_clean, encode_cancel_session_tlv,
    extract_pir_notif_address, extract_tx_bytes, is_cc_required, parse_profile_installation_result,
    CANCEL_END_USER_REJECTION, CANCEL_POSTPONED,
};
use super::smdp::{
    compute_hash_cc, ActivationCode, AndroidDnsResolver, AuthenticateClientReq, CancelSessionReq,
    GetBppReq, InitiateAuthReq, SmdpClient,
};
use super::{EsimService, B64};
use crate::clock::now_rfc3339;
use crate::error::{AppError, AppResult};
use crate::events::EventHub;
use crate::redact::{LogRedactor, LogRing};
use crate::types::{
    EsimDownloadAcceptedResponse, EsimDownloadPhase, EsimDownloadRequest, EsimProfile,
    EsimProfileState, EuiccInfo, SseEsimProgressData, SseEvent,
};

pub(crate) const PROFILE_INFO_TAG_LIST: &[u8] = &[0x5A, 0x90, 0x91, 0x92, 0x95, 0x9F, 0x70];

pub(crate) async fn get_smdp_client_impl(svc: &EsimService) -> AppResult<SmdpClient> {
    let mut guard = svc.smdp_client.lock().await;
    if let Some(c) = guard.as_ref() {
        return Ok(c.clone());
    }
    let resolver = AndroidDnsResolver::lazy(svc.runner.clone());
    let client = SmdpClient::build(
        resolver,
        svc.ca_der.as_deref(),
        &svc.data_dir,
        svc.smdp_url.clone(),
    )?;
    *guard = Some(client.clone());
    Ok(client)
}

async fn with_isdr_retry<T, F, Fut>(apdu: &EuiccApdu, mut f: F) -> AppResult<T>
where
    F: FnMut(u8) -> Fut,
    Fut: std::future::Future<Output = AppResult<T>>,
{
    let _guard = apdu.lock().await?;
    for attempt in 0..3 {
        let ch = apdu.open_isdr_channel_guarded().await?;
        let res = f(ch.channel()).await;
        ch.close().await;
        match res {
            Ok(v) => return Ok(v),
            Err(e) if attempt < 2 && EuiccApdu::is_wedged_channel_error(&e) => {
                apdu.sweep_channels_locked().await;
                tokio::time::sleep(Duration::from_millis(250 * (attempt as u64 + 1))).await;
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

pub(crate) async fn send_isdr_tlv(apdu: &EuiccApdu, tlv: &[u8]) -> AppResult<Vec<u8>> {
    with_isdr_retry(apdu, |ch| apdu.transmit_es10x(ch, tlv)).await
}

pub(crate) fn emit_esim_progress(
    events: &EventHub,
    session_id: &str,
    phase: EsimDownloadPhase,
    step: u32,
    label: &str,
    iccid_masked: Option<String>,
    err: Option<String>,
) {
    let active = !matches!(
        phase,
        EsimDownloadPhase::Idle
            | EsimDownloadPhase::Complete
            | EsimDownloadPhase::Cancelled
            | EsimDownloadPhase::Error
    );
    events.publish(SseEvent::EsimProgress(SseEsimProgressData {
        timestamp: now_rfc3339(),
        session_id: session_id.to_string(),
        active,
        phase,
        step,
        total_steps: 5,
        phase_label: label.to_string(),
        iccid_masked,
        error_message: err,
    }));
}

pub(crate) async fn run_direct_download_impl(
    svc: &EsimService,
    apdu: &EuiccApdu,
    session_id: &str,
    req: &EsimDownloadRequest,
    ac: &ActivationCode,
) -> AppResult<EsimDownloadAcceptedResponse> {
    let smdp = get_smdp_client_impl(svc).await?;
    emit_esim_progress(
        &svc.events,
        session_id,
        EsimDownloadPhase::Authenticating,
        1,
        "Opening ISD-R channel",
        None,
        None,
    );
    let s = svc.acquire_slot1().await;
    let outcome = async {
        let _esim_guard = apdu.lock().await?;
        let ch = apdu.open_isdr_channel_guarded().await?;
        let res = run_direct_on_channel(svc, apdu, ch.channel(), &smdp, session_id, req, ac).await;
        ch.close().await;
        res
    }
    .await;
    if matches!(
        outcome.as_ref().map(|r| r.phase),
        Ok(EsimDownloadPhase::Complete)
    ) {
        let _ = flush_with_apdu_impl(svc, apdu).await;
    }
    s.release().await;
    outcome
}

fn is_direct_cancelled(svc: &EsimService) -> bool {
    svc.direct_cancel.load(Ordering::Acquire)
}

pub(crate) fn cancelled_download_resp(session_id: &str) -> EsimDownloadAcceptedResponse {
    EsimDownloadAcceptedResponse {
        session_id: session_id.into(),
        phase: EsimDownloadPhase::Cancelled,
        iccid_masked: None,
        ppr_required: false,
        confirmation_code_required: false,
    }
}

struct DownloadCtx<'a> {
    svc: &'a EsimService,
    apdu: &'a EuiccApdu,
    ch: u8,
    smdp: &'a SmdpClient,
    session_id: &'a str,
    ac: &'a ActivationCode,
    tx_id: &'a str,
    tx_bytes: &'a [u8],
}

impl DownloadCtx<'_> {
    async fn cancel_session(&self, reason: u64) {
        let cancel_req = encode_cancel_session_tlv(self.tx_bytes, reason);
        let cancel_session_response = self
            .apdu
            .transmit_es10x(self.ch, &cancel_req)
            .await
            .ok()
            .filter(|b| !b.is_empty())
            .map(|b| B64.encode(b));
        let _ = self
            .smdp
            .cancel_session(
                &self.ac.smdp_address,
                &CancelSessionReq {
                    transaction_id: self.tx_id.to_string(),
                    cancel_session_response,
                },
            )
            .await;
    }

    async fn cancel_if_requested(&self) -> bool {
        if !is_direct_cancelled(self.svc) {
            return false;
        }
        self.cancel_session(CANCEL_END_USER_REJECTION).await;
        true
    }

    fn emit(&self, phase: EsimDownloadPhase, step: u32, label: &str, iccid: Option<String>) {
        emit_esim_progress(
            &self.svc.events,
            self.session_id,
            phase,
            step,
            label,
            iccid,
            None,
        );
    }
}

enum PreInstallOutcome {
    Paused(EsimDownloadAcceptedResponse),
    Cancelled,
    Ready {
        iccid_masked: Option<String>,
        segments: Vec<Vec<u8>>,
    },
}

async fn run_pre_install_steps(
    ctx: &DownloadCtx<'_>,
    req: &EsimDownloadRequest,
    init: &super::smdp::InitiateAuthResp,
) -> AppResult<PreInstallOutcome> {
    let server_signed1 = decode_b64_clean(&init.server_signed1, "serverSigned1")?;
    let server_sig1 = decode_b64_clean(&init.server_signature1, "serverSignature1")?;
    let server_cert = decode_b64_clean(&init.server_certificate, "serverCertificate")?;
    let bf38_req = build_authenticate_server_tlv(
        &server_signed1,
        &server_sig1,
        &init.euicc_ci_pk_id_to_be_used,
        &server_cert,
        &ctx.ac.matching_id,
        None,
    )?;
    let auth_tlv = ctx.apdu.transmit_es10x(ctx.ch, &bf38_req).await?;
    check_authenticate_server_resp(&auth_tlv)?;
    if ctx.cancel_if_requested().await {
        return Ok(PreInstallOutcome::Cancelled);
    }

    let auth = ctx
        .smdp
        .authenticate_client(
            &ctx.ac.smdp_address,
            &AuthenticateClientReq {
                transaction_id: init.transaction_id.clone(),
                authenticate_server_response: B64.encode(&auth_tlv),
            },
        )
        .await?;
    if ctx.cancel_if_requested().await {
        return Ok(PreInstallOutcome::Cancelled);
    }

    let metadata = auth.resolved_metadata()?;
    let iccid_masked = metadata
        .as_ref()
        .filter(|m| !m.iccid.is_empty())
        .map(|m| LogRedactor::mask_iccid(&m.iccid));
    let has_ppr = metadata
        .as_ref()
        .is_some_and(|m| !m.profile_policy_rules.is_empty());
    let smdp_signed2 = auth
        .smdp_signed2
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| decode_b64_clean(s, "smdpSigned2"))
        .transpose()?
        .unwrap_or_default();
    let cc_required = is_cc_required(&smdp_signed2, auth.confirmation_code_required);
    let cc_trimmed = req
        .confirmation_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let need_cc = cc_required && cc_trimmed.is_none();
    let need_ppr = has_ppr && !req.ppr_confirmed;
    if need_cc || need_ppr {
        ctx.cancel_session(CANCEL_POSTPONED).await;
        let (phase, label) = if need_cc {
            (EsimDownloadPhase::CcRequired, "Confirmation code required")
        } else {
            (EsimDownloadPhase::PprRequired, "PPR confirmation required")
        };
        ctx.emit(phase, 2, label, iccid_masked.clone());
        return Ok(PreInstallOutcome::Paused(EsimDownloadAcceptedResponse {
            session_id: ctx.session_id.into(),
            phase,
            iccid_masked,
            ppr_required: need_ppr,
            confirmation_code_required: need_cc,
        }));
    }

    ctx.emit(
        EsimDownloadPhase::Fetching,
        3,
        "Fetching Bound Profile Package",
        iccid_masked.clone(),
    );
    if smdp_signed2.is_empty() {
        return Err(AppError::bad_request("missing smdpSigned2"));
    }
    let smdp_sig2 = decode_b64_clean(
        auth.smdp_signature2.as_deref().unwrap_or(""),
        "smdpSignature2",
    )?;
    let smdp_cert = decode_b64_clean(
        auth.smdp_certificate.as_deref().unwrap_or(""),
        "smdpCertificate",
    )?;
    let hash_cc = cc_required
        .then(|| cc_trimmed.map(|cc| compute_hash_cc(cc, ctx.tx_bytes)))
        .flatten();
    let bf21_req = build_prepare_download_tlv(
        &smdp_signed2,
        &smdp_sig2,
        hash_cc.as_ref().map(|h| h.as_slice()),
        &smdp_cert,
    );
    let prep_resp = ctx.apdu.transmit_es10x(ctx.ch, &bf21_req).await?;
    check_prepare_download_resp(&prep_resp)?;
    if ctx.cancel_if_requested().await {
        return Ok(PreInstallOutcome::Cancelled);
    }

    let bpp_resp = ctx
        .smdp
        .get_bound_profile_package(
            &ctx.ac.smdp_address,
            &GetBppReq {
                transaction_id: init.transaction_id.clone(),
                prepare_download_response: B64.encode(&prep_resp),
            },
        )
        .await?;
    let bpp_bytes = decode_b64_clean(
        bpp_resp.bound_profile_package.as_deref().unwrap_or(""),
        "bpp",
    )?;
    let segments = segment_bound_profile_package(&bpp_bytes)?;
    Ok(PreInstallOutcome::Ready {
        iccid_masked,
        segments,
    })
}

async fn run_direct_on_channel(
    svc: &EsimService,
    apdu: &EuiccApdu,
    ch: u8,
    smdp: &SmdpClient,
    session_id: &str,
    req: &EsimDownloadRequest,
    ac: &ActivationCode,
) -> AppResult<EsimDownloadAcceptedResponse> {
    if is_direct_cancelled(svc) {
        return Ok(cancelled_download_resp(session_id));
    }
    let chal_resp = apdu.transmit_es10x(ch, &encode_tlv(0xBF2E, &[])).await?;
    let info1_resp = apdu.transmit_es10x(ch, &encode_tlv(0xBF20, &[])).await?;
    if is_direct_cancelled(svc) {
        return Ok(cancelled_download_resp(session_id));
    }
    let chal_bytes = parse_tlv(&chal_resp)
        .ok()
        .and_then(|(_, v, _)| find_child_bytes(v, 0x80))
        .unwrap_or(&chal_resp);
    let init = smdp
        .initiate_authentication(
            &ac.smdp_address,
            &InitiateAuthReq {
                euicc_challenge: B64.encode(chal_bytes),
                euicc_info1: B64.encode(&info1_resp),
                smdp_address: ac.smdp_address.clone(),
            },
        )
        .await?;

    let signed1_bytes = decode_b64_clean(&init.server_signed1, "serverSigned1")?;
    let tx_bytes = extract_tx_bytes(&signed1_bytes, &init.transaction_id)?;
    let ctx = DownloadCtx {
        svc,
        apdu,
        ch,
        smdp,
        session_id,
        ac,
        tx_id: &init.transaction_id,
        tx_bytes: &tx_bytes,
    };
    if ctx.cancel_if_requested().await {
        return Ok(cancelled_download_resp(session_id));
    }
    let (iccid_masked, segments) = match run_pre_install_steps(&ctx, req, &init).await {
        Ok(PreInstallOutcome::Paused(resp)) => return Ok(resp),
        Ok(PreInstallOutcome::Cancelled) => return Ok(cancelled_download_resp(session_id)),
        Ok(PreInstallOutcome::Ready {
            iccid_masked,
            segments,
        }) => (iccid_masked, segments),
        Err(err) => {
            ctx.cancel_session(CANCEL_POSTPONED).await;
            return Err(err);
        }
    };

    ctx.emit(
        EsimDownloadPhase::Installing,
        4,
        "Installing profile on eUICC",
        iccid_masked.clone(),
    );
    let mut final_res = Vec::new();
    for seg in &segments {
        if ctx.cancel_if_requested().await {
            return Ok(cancelled_download_resp(session_id));
        }
        let r = apdu.transmit_es10x(ch, seg).await?;
        if !r.is_empty() {
            final_res = r;
            break;
        }
    }
    let pir = match parse_profile_installation_result(&final_res) {
        Ok(pir) => pir,
        Err(pir_err) => {
            if parse_tlv(&final_res).ok().is_some_and(|(tag, val, _)| {
                tag == 0xBF37 && find_child_bytes(val, 0xBF27).is_some()
            }) {
                let notif_addr = extract_pir_notif_address(&final_res)
                    .unwrap_or_else(|| ac.smdp_address.clone());
                match smdp
                    .handle_notification(&notif_addr, &B64.encode(&final_res))
                    .await
                {
                    Ok(()) => svc.logs.push(
                        "INFO",
                        "esim::sgp22",
                        &format!("forwarded failed ProfileInstallationResult to {notif_addr}"),
                    ),
                    Err(e) => svc.logs.push(
                        "WARN",
                        "esim::sgp22",
                        &format!(
                            "failed forwarding ProfileInstallationResult to {notif_addr}: {e}"
                        ),
                    ),
                }
            }
            return Err(pir_err);
        }
    };
    let masked = pir
        .iccid
        .as_deref()
        .map(LogRedactor::mask_iccid)
        .or(iccid_masked);
    if pir.refresh_required {
        svc.logs.push(
            "INFO",
            "esim::sgp22",
            "proactive refreshFlag=true observed; recovering profile list",
        );
        let _ = apdu.transmit_es10x(ch, &encode_tlv(0xBF2D, &[])).await;
    }
    Ok(EsimDownloadAcceptedResponse {
        session_id: session_id.into(),
        phase: EsimDownloadPhase::Complete,
        iccid_masked: masked,
        ppr_required: false,
        confirmation_code_required: false,
    })
}

fn parse_eid_from_bf3e(tlv: &[u8]) -> Option<String> {
    parse_tlv(tlv)
        .ok()
        .and_then(|(_, v, _)| find_child_bytes(v, 0x5A))
        .map(hex::encode_upper)
        .filter(|s| !s.is_empty())
}

pub(crate) async fn query_profiles_on_channel(
    apdu: &EuiccApdu,
    ch: u8,
    slot: u8,
    taglist_unsupported: bool,
) -> AppResult<(Vec<EsimProfile>, bool)> {
    let mut newly_unsupported = false;
    if !taglist_unsupported {
        let req = encode_tlv(0xBF2D, &encode_tlv(0x5C, PROFILE_INFO_TAG_LIST));
        match apdu.transmit_es10x(ch, &req).await {
            Ok(raw) => {
                if let Ok(profiles) = extract_profiles(&raw, slot) {
                    return Ok((profiles, false));
                }
                newly_unsupported = true;
            }
            Err(e) if EuiccApdu::is_wedged_channel_error(&e) => return Err(e),
            Err(e) if EuiccApdu::is_apdu_rejection_error(&e) => {
                newly_unsupported = true;
            }
            Err(e) => return Err(e),
        }
    }
    let profiles = extract_profiles(
        &apdu.transmit_es10x(ch, &encode_tlv(0xBF2D, &[])).await?,
        slot,
    )?;
    Ok((profiles, newly_unsupported))
}

async fn transmit_optional(apdu: &EuiccApdu, ch: u8, tlv: &[u8]) -> AppResult<Option<Vec<u8>>> {
    match apdu.transmit_es10x(ch, tlv).await {
        Ok(raw) => Ok(Some(raw)),
        Err(e) if EuiccApdu::is_wedged_channel_error(&e) => Err(e),
        Err(_) => Ok(None),
    }
}

pub(crate) async fn get_euicc_apdu(
    apdu: &EuiccApdu,
    slot: u8,
    locked: bool,
    cached_eid: Option<&str>,
    taglist_unsupported: bool,
) -> AppResult<((EuiccInfo, Vec<RawNotification>), bool)> {
    let (eid, profiles, raw_notifs, newly_unsupported, euicc_info2) =
        with_isdr_retry(apdu, |ch| async move {
            let eid = if let Some(known) = cached_eid.filter(|s| !s.is_empty()) {
                known.to_string()
            } else {
                let primary =
                    transmit_optional(apdu, ch, &encode_tlv(0xBF3E, &encode_tlv(0x5C, &[0x5A])))
                        .await?
                        .and_then(|tlv| parse_eid_from_bf3e(&tlv));
                match primary {
                    Some(eid) => eid,
                    None => {
                        let fb = apdu
                            .transmit_es10x(ch, &encode_tlv(0xBF3E, &encode_tlv(0x5C, &[])))
                            .await?;
                        parse_eid_from_bf3e(&fb).unwrap_or_default()
                    }
                }
            };
            let (profiles, newly_unsupported) =
                query_profiles_on_channel(apdu, ch, slot, taglist_unsupported).await?;
            let raw_notifs = match list_notifications_meta(apdu, Some(ch)).await {
                Ok(raw) => extract_notifications(&raw).unwrap_or_default(),
                Err(e) if EuiccApdu::is_wedged_channel_error(&e) => return Err(e),
                Err(_) => Vec::new(),
            };
            let bf22 = transmit_optional(apdu, ch, &encode_tlv(0xBF22, &[])).await?;
            let bf20 = transmit_optional(apdu, ch, &encode_tlv(0xBF20, &[])).await?;
            let euicc_info2 = bf22
                .as_deref()
                .and_then(|raw2| parse_euicc_info2(raw2, bf20.as_deref()));
            Ok((eid, profiles, raw_notifs, newly_unsupported, euicc_info2))
        })
        .await?;
    let active_iccid = profiles
        .iter()
        .find(|p| p.state == EsimProfileState::Enabled)
        .map(|p| p.iccid.clone());
    let info = EuiccInfo {
        slot,
        eid_masked: LogRedactor::mask_eid(&eid),
        eid,
        active_iccid,
        single_flight_locked: locked,
        pending_notifications_count: raw_notifs.len(),
        profiles,
        euicc_info2,
    };
    Ok(((info, raw_notifs), newly_unsupported))
}

pub(crate) fn is_es10x_ok(tlv: &[u8], expected_tag: u16) -> bool {
    parse_tlv(tlv)
        .ok()
        .filter(|(t, _, _)| *t == expected_tag)
        .and_then(|(_, v, _)| find_child_bytes(v, 0x80))
        .is_some_and(|b| b == [0x00])
}

pub(crate) async fn close_proxy_channel(apdu: &EuiccApdu, ch: u8, logs: &LogRing) {
    match apdu.lock().await {
        Ok(_g) => apdu.close_channel(ch).await,
        Err(e) => logs.push(
            "WARN",
            "esim::sgp22",
            &format!("failed to lock apdu to close channel {ch}: {e}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::esim::EsimConfig;
    use crate::modem::RildClient;
    use crate::shim_exec::BinRunner;

    #[tokio::test]
    async fn reset_smdp_client_clears_cached_client() {
        let dir = tempfile::tempdir().unwrap();
        let rild = RildClient::spawn(dir.path().join("rild.sock"), LogRing::new());
        let svc = EsimService::new(
            rild,
            BinRunner::new(dir.path().join("bin")),
            EsimConfig {
                data_dir: dir.path().to_path_buf(),
                ca_der: None,
                smdp_url: None,
            },
            Arc::new(EventHub::new()),
            LogRing::new(),
        );

        assert!(svc.smdp_client.lock().await.is_none());
        let _ = get_smdp_client_impl(&svc).await.unwrap();
        assert!(svc.smdp_client.lock().await.is_some());

        svc.reset_smdp_client().await;
        assert!(svc.smdp_client.lock().await.is_none());
    }
}
