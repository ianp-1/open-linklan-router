use base64::Engine;
use linklan_modem::ber::{find_child_bytes, parse_tlv, segment_bound_profile_package};

use super::direct::close_proxy_channel;
use super::sgp22::{
    build_authenticate_server_tlv, build_prepare_download_tlv, cancel_reason_code,
    check_authenticate_server_resp, check_prepare_download_resp, decode_b64_clean, decode_tx_hex,
    encode_cancel_session_tlv, extract_tx_bytes, inspect_pir_metadata, strip_ascii_ws,
    Slot1RoutingGuard,
};
use super::{EsimService, B64};
use crate::error::{AppError, AppResult};
use crate::types::{
    Es10bAuthenticateServerRequest, Es10bAuthenticateServerResponse, Es10bCancelRequest,
    Es10bCancelResponse, Es10bChallengeRequest, Es10bChallengeResponse, Es10bLoadBppRequest,
    Es10bLoadBppResponse, Es10bPrepareDownloadRequest, Es10bPrepareDownloadResponse,
};

impl EsimService {
    pub async fn es10b_challenge(
        &self,
        req: Es10bChallengeRequest,
    ) -> AppResult<Es10bChallengeResponse> {
        let slot = match req.slot {
            Some(s) => s,
            None => self.active_slot().await,
        };
        let (prev_ch, prev_restore) = {
            let mut st = self.lock.lock().await;
            if st.active_mode.is_some_and(|m| m != "PhoneProxy") {
                return Err(AppError::conflict("another eSIM operation is active"));
            }
            let prev = st.phone_proxy_ch.take();
            let prev_restore = st.proxy_restore_slot.take();
            st.proxy_tx_bytes = None;
            (st.active_mode, st.active_key) = (Some("PhoneProxy"), Some("phone-proxy".into()));
            (prev, prev_restore)
        };
        if let Some(ch) = prev_ch {
            close_proxy_channel(&self.apdu, ch, &self.logs).await;
        }
        let restore_slot = if prev_restore.is_some() {
            prev_restore
        } else {
            Slot1RoutingGuard::acquire(&self.runner)
                .await
                .take_restore_slot()
        };
        match self.apdu.open_and_challenge().await {
            Ok((ch, c, i)) => {
                let mut st = self.lock.lock().await;
                st.phone_proxy_ch = Some(ch);
                st.proxy_restore_slot = restore_slot;
                let c_bytes = parse_tlv(&c)
                    .ok()
                    .and_then(|(_, v, _)| find_child_bytes(v, 0x80))
                    .unwrap_or(&c);
                Ok(Es10bChallengeResponse {
                    slot,
                    euicc_challenge: B64.encode(c_bytes),
                    euicc_info1: B64.encode(&i),
                })
            }
            Err(e) => {
                let st_restore = self.clear_proxy_lock().await;
                self.restore_slot_prop(st_restore.or(restore_slot)).await;
                Err(e)
            }
        }
    }

    pub async fn es10b_authenticate_server(
        &self,
        req: Es10bAuthenticateServerRequest,
    ) -> AppResult<Es10bAuthenticateServerResponse> {
        let signed1 = decode_b64_clean(&req.server_signed1, "server_signed1")?;
        let sig1 = decode_b64_clean(&req.server_signature1, "server_signature1")?;
        let cert = decode_b64_clean(&req.server_certificate, "server_certificate")?;
        let bf38 = build_authenticate_server_tlv(
            &signed1,
            &sig1,
            &req.euicc_ci_pk_id_to_be_used,
            &cert,
            req.matching_id.as_deref().unwrap_or(""),
            None,
        )?;
        let tx_bytes = extract_tx_bytes(&signed1, "").ok();
        let resp = self.transmit_on_proxy_channel(&bf38).await?;
        check_authenticate_server_resp(&resp)?;
        if let Some(tx) = tx_bytes {
            self.lock.lock().await.proxy_tx_bytes = Some(tx);
        }
        Ok(Es10bAuthenticateServerResponse {
            authenticate_server_response: B64.encode(resp),
        })
    }

    pub async fn es10b_prepare_download(
        &self,
        req: Es10bPrepareDownloadRequest,
    ) -> AppResult<Es10bPrepareDownloadResponse> {
        let signed2 = decode_b64_clean(&req.smdp_signed2, "smdp_signed2")?;
        let sig2 = decode_b64_clean(&req.smdp_signature2, "smdp_signature2")?;
        let cert = decode_b64_clean(&req.smdp_certificate, "smdp_certificate")?;
        let hash_cc = match req.hash_cc.as_deref().map(str::trim) {
            Some(h) if !h.is_empty() => {
                let cleaned = strip_ascii_ws(h);
                Some(
                    hex::decode(&cleaned)
                        .map_err(|e| AppError::bad_request(format!("hash_cc hex: {e}")))?,
                )
            }
            _ => None,
        };
        let bf21 = build_prepare_download_tlv(&signed2, &sig2, hash_cc.as_deref(), &cert);
        let resp = self.transmit_on_proxy_channel(&bf21).await?;
        check_prepare_download_resp(&resp)?;
        Ok(Es10bPrepareDownloadResponse {
            prepare_download_response: B64.encode(resp),
        })
    }

    pub async fn es10b_load_bpp(
        &self,
        req: Es10bLoadBppRequest,
    ) -> AppResult<Es10bLoadBppResponse> {
        let ch = {
            let mut st = self.lock.lock().await;
            if st.active_mode != Some("PhoneProxy") {
                return Err(AppError::conflict("no active phone-proxy session"));
            }
            let ch = st
                .phone_proxy_ch
                .take()
                .ok_or_else(|| AppError::conflict("no active phone-proxy session"))?;
            st.active_mode = Some("PhoneProxyLoading");
            ch
        };

        let bpp = match decode_b64_clean(&req.bound_profile_package, "bpp") {
            Ok(b) => b,
            Err(e) => {
                close_proxy_channel(&self.apdu, ch, &self.logs).await;
                self.teardown_proxy().await;
                return Err(e);
            }
        };

        let final_res = match segment_bound_profile_package(&bpp) {
            Ok(segments) => self.apdu.run_es10x_segments(ch, &segments).await,
            Err(e) => {
                close_proxy_channel(&self.apdu, ch, &self.logs).await;
                Err(e.into())
            }
        };
        self.teardown_proxy().await;
        self.invalidate_cache();
        self.schedule_notification_flush();
        let final_bytes = final_res?;
        let (iccid_masked, refresh_required) = inspect_pir_metadata(&final_bytes);
        Ok(Es10bLoadBppResponse {
            profile_installation_result: B64.encode(&final_bytes),
            iccid_masked,
            refresh_required,
        })
    }

    pub async fn es10b_cancel(&self, req: Es10bCancelRequest) -> AppResult<Es10bCancelResponse> {
        let (ch, stored_tx) = {
            let mut st = self.lock.lock().await;
            if matches!(st.active_mode, Some("Direct" | "Delete")) {
                return Err(AppError::conflict(
                    "direct eSIM operation in progress; cannot cancel via es10b proxy",
                ));
            }
            if st.active_mode == Some("PhoneProxyLoading") {
                return Err(AppError::conflict("phone-proxy load-bpp in progress"));
            }
            let ch = st.phone_proxy_ch.take();
            if ch.is_some() {
                st.active_mode = Some("PhoneProxyCancelling");
            }
            (ch, st.proxy_tx_bytes.clone())
        };
        let tx_bytes = decode_tx_hex(&req.transaction_id)
            .ok()
            .or(stored_tx)
            .unwrap_or_default();
        let reason_code = cancel_reason_code(&req.reason);
        let resp = if let Some(ch) = ch {
            match self.apdu.lock().await {
                Ok(_g) => {
                    let cancel_tlv = encode_cancel_session_tlv(&tx_bytes, reason_code);
                    let r = self
                        .apdu
                        .transmit_es10x(ch, &cancel_tlv)
                        .await
                        .unwrap_or_default();
                    self.apdu.close_channel(ch).await;
                    r
                }
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        };
        self.teardown_proxy().await;
        self.invalidate_cache();
        Ok(Es10bCancelResponse {
            cancel_session_response: B64.encode(&resp),
            channel_closed: true,
        })
    }

    async fn teardown_proxy(&self) {
        let restore = self.clear_proxy_lock().await;
        self.restore_slot_prop(restore).await;
    }

    async fn transmit_on_proxy_channel(&self, tlv: &[u8]) -> AppResult<Vec<u8>> {
        let ch = self.active_proxy_channel().await?;
        let _guard = self.apdu.lock().await?;
        self.apdu.transmit_es10x(ch, tlv).await
    }

    async fn active_proxy_channel(&self) -> AppResult<u8> {
        let st = self.lock.lock().await;
        if st.active_mode != Some("PhoneProxy") {
            return Err(AppError::conflict("no active phone-proxy session"));
        }
        st.phone_proxy_ch
            .ok_or_else(|| AppError::conflict("no active phone-proxy session"))
    }
}
