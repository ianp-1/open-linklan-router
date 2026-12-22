use std::time::Duration;

use crate::error::{AppError, AppResult};
use crate::modem::{EsimLockGuard, PriorityLane, RildClient};

pub const ISDR_AID: &str = "A0000005591010FFFFFFFF8900000100";
pub const MAX_CAT_BUSY_RETRIES: usize = 5;
const MAX_LE_RETRIES: usize = 3;
const MAX_GET_RESPONSE_CHUNKS: usize = 256;
const APDU_TIMEOUT: Duration = Duration::from_secs(20);

pub struct ChannelGuard {
    apdu: EuiccApdu,
    ch: u8,
    active: bool,
}

impl ChannelGuard {
    pub fn channel(&self) -> u8 {
        self.ch
    }

    pub async fn close(mut self) {
        self.active = false;
        self.apdu.close_channel(self.ch).await;
    }
}

impl Drop for ChannelGuard {
    fn drop(&mut self) {
        if self.active {
            let apdu = self.apdu.clone();
            let ch = self.ch;
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    if let Ok(_guard) = apdu.lock().await {
                        apdu.close_channel(ch).await;
                    }
                });
            }
        }
    }
}

#[derive(Clone)]
pub struct EuiccApdu {
    rild: RildClient,
}

impl EuiccApdu {
    pub fn new(rild: RildClient) -> Self {
        Self { rild }
    }

    pub async fn lock(&self) -> AppResult<EsimLockGuard> {
        self.rild.acquire_esim_lock().await
    }

    pub fn is_wedged_channel_error(err: &AppError) -> bool {
        let msg = err.to_string();
        msg.contains("SW=6D00") || msg.contains("SW=6E00")
    }

    pub fn is_apdu_rejection_error(err: &AppError) -> bool {
        let msg = err.to_string();
        msg.contains("eUICC APDU failed: SW=") && !Self::is_wedged_channel_error(err)
    }

    /// Closes logical channels 1..=4. Caller must hold `self.lock()`.
    pub async fn sweep_channels_locked(&self) {
        for ch in 1..=4u8 {
            self.close_channel(ch).await;
        }
    }

    pub async fn sweep_stale_channels(&self) -> AppResult<()> {
        let _guard = self.lock().await?;
        self.sweep_channels_locked().await;
        Ok(())
    }

    pub async fn open_channel(&self, aid: &str) -> AppResult<u8> {
        let cmd = format!("AT+CCHO=\"{}\"", aid.trim().trim_matches('"'));
        let reply = self
            .rild
            .send(PriorityLane::Esim, &cmd, APDU_TIMEOUT)
            .await?;
        if !reply.ok {
            return Err(AppError::internal(format!(
                "AT+CCHO failed (CME {:?}): {}",
                reply.cme_error,
                reply.raw.trim()
            )));
        }
        parse_ccho_channel(&reply.raw)
    }

    pub async fn close_channel(&self, ch: u8) {
        let _ = self
            .rild
            .send(PriorityLane::Esim, &format!("AT+CCHC={ch}"), APDU_TIMEOUT)
            .await;
    }

    /// Opens ISD-R logical channel with drop-safe cleanup and one stale-channel sweep retry.
    /// Caller must hold `self.lock()`.
    pub async fn open_isdr_channel_guarded(&self) -> AppResult<ChannelGuard> {
        let ch = match self.open_channel(ISDR_AID).await {
            Ok(ch) => ch,
            Err(_) => {
                self.sweep_channels_locked().await;
                self.open_channel(ISDR_AID).await?
            }
        };
        Ok(ChannelGuard {
            apdu: self.clone(),
            ch,
            active: true,
        })
    }

    pub async fn run_es10x_segments(&self, ch: u8, segments: &[Vec<u8>]) -> AppResult<Vec<u8>> {
        let _guard = self.lock().await?;
        let mut final_res = Vec::new();
        let mut err = None;
        for seg in segments {
            match self.transmit_es10x(ch, seg).await {
                Ok(r) => {
                    final_res = r;
                    if !final_res.is_empty() {
                        break;
                    }
                }
                Err(e) => {
                    err = Some(e);
                    break;
                }
            }
        }
        self.close_channel(ch).await;
        if let Some(e) = err {
            return Err(e);
        }
        Ok(final_res)
    }

    pub async fn open_and_challenge(&self) -> AppResult<(u8, Vec<u8>, Vec<u8>)> {
        let _guard = self.lock().await?;
        for attempt in 0..2 {
            let mut ch_guard = self.open_isdr_channel_guarded().await?;
            let ch = ch_guard.channel();
            let c = self.transmit_es10x(ch, &[0xBF, 0x2E, 0x00]).await;
            let i = match &c {
                Ok(_) => self.transmit_es10x(ch, &[0xBF, 0x20, 0x00]).await,
                Err(_) => Err(AppError::internal("skipped")),
            };
            match (c, i) {
                (Ok(chal), Ok(info1)) => {
                    ch_guard.active = false;
                    return Ok((ch, chal, info1));
                }
                (Err(e), _) | (_, Err(e)) => {
                    ch_guard.close().await;
                    if attempt == 0 && Self::is_wedged_channel_error(&e) {
                        self.sweep_channels_locked().await;
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        unreachable!()
    }

    pub async fn transmit_es10x(&self, ch: u8, tlv: &[u8]) -> AppResult<Vec<u8>> {
        let chunks: Vec<&[u8]> = if tlv.is_empty() {
            vec![&[][..]]
        } else {
            tlv.chunks(255).collect()
        };
        let mut last_bytes = Vec::new();
        for (idx, chunk) in chunks.iter().enumerate() {
            let is_last = idx + 1 == chunks.len();
            let p1 = if is_last { 0x91u8 } else { 0x11u8 };
            let p2 = (idx & 0xFF) as u8;
            let apdu = format!(
                "80E2{p1:02X}{p2:02X}{:02X}{}",
                chunk.len(),
                hex::encode_upper(chunk)
            );
            last_bytes = self.send_cgla_with_cat_busy(ch, &apdu).await?;
            if !is_last
                && !(last_bytes.len() == 2 && is_normal_completion(last_bytes[0], last_bytes[1]))
            {
                return Err(AppError::internal(format!(
                    "intermediate 80E211 failed with SW {}",
                    hex::encode_upper(&last_bytes)
                )));
            }
        }
        if last_bytes.len() < 2 {
            return Err(AppError::internal("short APDU response"));
        }
        let sw1 = last_bytes[last_bytes.len() - 2];
        let sw2 = last_bytes[last_bytes.len() - 1];
        if is_normal_completion(sw1, sw2) {
            return Ok(last_bytes[..last_bytes.len() - 2].to_vec());
        }
        if sw1 != 0x61 {
            return Err(AppError::internal(format!(
                "eUICC APDU failed: SW={sw1:02X}{sw2:02X}"
            )));
        }

        self.fetch_get_response(ch, sw2).await
    }

    async fn send_cgla_with_cat_busy(&self, ch: u8, apdu_hex: &str) -> AppResult<Vec<u8>> {
        let cmd = format!("AT+CGLA={ch},{},\"{apdu_hex}\"", apdu_hex.len());
        let mut attempt = 0usize;
        loop {
            let reply = self
                .rild
                .send(PriorityLane::Esim, &cmd, APDU_TIMEOUT)
                .await?;
            if !reply.ok {
                return Err(AppError::internal(format!(
                    "AT+CGLA failed: {}",
                    reply.raw.trim()
                )));
            }
            let bytes = parse_cgla_response(&reply.raw)?;
            if bytes.as_slice() == [0x93, 0x00] {
                if attempt >= MAX_CAT_BUSY_RETRIES {
                    return Err(AppError::internal("eUICC catBusy (9300) retries exhausted"));
                }
                let backoff = Duration::from_millis(25u64 << attempt);
                attempt += 1;
                tokio::time::sleep(backoff).await;
                continue;
            }
            return Ok(bytes);
        }
    }

    async fn fetch_get_response(&self, ch: u8, initial_le: u8) -> AppResult<Vec<u8>> {
        let mut out = Vec::new();
        let mut next_le = initial_le;
        for _ in 0..MAX_GET_RESPONSE_CHUNKS {
            let mut resp = Vec::new();
            for _ in 0..=MAX_LE_RETRIES {
                // Strictly 00 C0 00 00 <Le>; LA7-5G rejects proprietary 80 C0 with 6982.
                let get_apdu = format!("00C00000{next_le:02X}");
                let bytes = self.send_cgla_with_cat_busy(ch, &get_apdu).await?;
                if bytes.len() < 2 {
                    return Err(AppError::internal("short 00C0 response"));
                }
                let (sw1, sw2) = (bytes[bytes.len() - 2], bytes[bytes.len() - 1]);
                if sw1 == 0x6C {
                    next_le = sw2;
                    continue;
                }
                resp = bytes;
                break;
            }
            if resp.len() < 2 {
                return Err(AppError::internal("00C0 SW=6CXX retries exhausted"));
            }
            let (sw1, sw2) = (resp[resp.len() - 2], resp[resp.len() - 1]);
            out.extend_from_slice(&resp[..resp.len() - 2]);
            if is_normal_completion(sw1, sw2) {
                return Ok(out);
            }
            if sw1 == 0x61 {
                next_le = sw2;
                continue;
            }
            return Err(AppError::internal(format!(
                "00C0 unexpected SW={sw1:02X}{sw2:02X}"
            )));
        }
        Err(AppError::internal("00C0 GET RESPONSE chunk limit exceeded"))
    }
}

fn is_normal_completion(sw1: u8, sw2: u8) -> bool {
    (sw1 == 0x90 && sw2 == 0x00) || sw1 == 0x91
}

pub fn parse_ccho_channel(raw: &str) -> AppResult<u8> {
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() || t.eq_ignore_ascii_case("OK") {
            continue;
        }
        let num_str = match t.get(..6) {
            Some(head) if head.eq_ignore_ascii_case("+CCHO:") => t[6..].trim(),
            _ => t,
        };
        if let Ok(ch) = num_str.parse::<u8>() {
            if (1..=4).contains(&ch) {
                return Ok(ch);
            }
        }
    }
    Err(AppError::internal(format!(
        "invalid AT+CCHO response: {}",
        raw.trim()
    )))
}

pub fn parse_cgla_response(raw: &str) -> AppResult<Vec<u8>> {
    for line in raw.lines() {
        let t = line.trim();
        if t.get(..6)
            .is_some_and(|head| head.eq_ignore_ascii_case("+CGLA:"))
        {
            let rest = t[6..].trim();
            let (_, hex_part) = rest
                .split_once(',')
                .ok_or_else(|| AppError::internal(format!("malformed +CGLA: {rest}")))?;
            let clean = hex_part.trim().trim_matches('"');
            return hex::decode(clean)
                .map_err(|e| AppError::internal(format!("invalid +CGLA hex: {e}")));
        }
    }
    Err(AppError::internal(format!(
        "missing +CGLA line: {}",
        raw.trim()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bare_and_prefixed_ccho_and_cgla() {
        assert_eq!(parse_ccho_channel("\r\n1\r\nOK\r\n").unwrap(), 1);
        assert_eq!(parse_ccho_channel("\r\n+CCHO: 3\r\n\r\nOK\r\n").unwrap(), 3);
        assert!(parse_ccho_channel("\r\n0\r\nOK\r\n").is_err());

        let bytes = parse_cgla_response("\r\n+CGLA: 4,\"6126\"\r\n\r\nOK\r\n").unwrap();
        assert_eq!(bytes, vec![0x61, 0x26]);
    }
}
