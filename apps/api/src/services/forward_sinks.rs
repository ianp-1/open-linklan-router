use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::rngs::SysRng;
use rand::TryRng;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::digest::{digest as sha256_digest, SHA256};
use ring::hmac as ring_hmac;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::shim_exec::BinRunner;
use crate::types::{
    ApnsSinkStatus, BarkSinkStatus, NtfySinkStatus, SmsForwardQueueStatus, SmsForwardingConfig,
    SmsForwardingSinks, SmsMessage, SmsToSmsSinkStatus, SmtpSinkStatus, WebPushSinkStatus,
    WebhookSinkStatus,
};

use super::broadcast_send_sms;
use super::web_push::WebPushManager;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertPushMeta {
    pub kind: String,
    pub severity: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ForwarderSecrets {
    pub enabled: bool,
    pub extract_otp: bool,
    pub bark_enabled: bool,
    pub bark_url: Option<String>,
    pub bark_key: Option<String>,
    pub bark_time_sensitive: bool,
    pub ntfy_enabled: bool,
    pub ntfy_topic_url: Option<String>,
    pub ntfy_token: Option<String>,
    pub webhook_enabled: bool,
    pub webhook_url: Option<String>,
    pub webhook_hmac_secret: Option<String>,
    pub sms_to_sms_enabled: bool,
    pub sms_to_sms_allowlist: Vec<String>,
    pub web_push_enabled: bool,
}

pub async fn dispatch_sink(
    http: &reqwest::Client,
    runner: &BinRunner,
    push: &WebPushManager,
    cfg: &ForwarderSecrets,
    sink: &str,
    msg: &SmsMessage,
    alert_meta: Option<&AlertPushMeta>,
) -> AppResult<Option<u16>> {
    match sink {
        "bark" => send_bark(http, cfg, msg).await,
        "ntfy" => send_ntfy(http, cfg, msg).await,
        "webhook" => send_webhook(http, cfg, msg).await,
        "sms_to_sms" => send_sms_to_sms(runner, cfg, msg).await.map(|_| None),
        "web_push" => send_web_push(push, msg, alert_meta).await,
        "smtp" => Err(AppError::bad_request("smtp sink not configured")),
        "apns" => Err(AppError::bad_request("apns sink not configured")),
        _ => Err(AppError::bad_request(format!("unsupported sink: {sink}"))),
    }
}

async fn send_web_push(
    push: &WebPushManager,
    msg: &SmsMessage,
    alert_meta: Option<&AlertPushMeta>,
) -> AppResult<Option<u16>> {
    let (payload, urgent) = if let Some(meta) = alert_meta {
        let urgent = matches!(meta.severity.as_str(), "critical" | "warn");
        (
            serde_json::json!({
                "title": meta.title,
                "body": meta.body,
                "tag": format!("alert-{}", meta.kind),
                "url": "/services/automation",
                "kind": meta.kind,
                "otp_code": serde_json::Value::Null,
                "severity": meta.severity,
                "timestamp": msg.timestamp,
            }),
            urgent,
        )
    } else {
        let (title, kind, severity) = match msg.otp_code.as_deref() {
            Some(otp) => (format!("OTP {otp} from {}", msg.address), "sms_otp", "warn"),
            None => (format!("SMS from {}", msg.address), "sms", "info"),
        };
        let urgent = msg.otp_code.is_some() || msg.is_flash;
        (
            serde_json::json!({
                "title": title,
                "body": msg.body,
                "tag": format!("sms-{}", msg.thread_id),
                "url": "/cellular/sms",
                "kind": kind,
                "otp_code": msg.otp_code,
                "severity": severity,
                "timestamp": msg.timestamp,
            }),
            urgent,
        )
    };
    push.send_notification(&payload, urgent).await
}

const SINK_HTTP_TIMEOUT: Duration = Duration::from_secs(8);

fn require_non_empty<'a>(opt: &'a Option<String>, field: &str) -> AppResult<&'a str> {
    opt.as_deref()
        .filter(|u| !u.trim().is_empty())
        .ok_or_else(|| AppError::bad_request(format!("{field} not configured")))
}

async fn send_bark(
    http: &reqwest::Client,
    cfg: &ForwarderSecrets,
    msg: &SmsMessage,
) -> AppResult<Option<u16>> {
    let url = require_non_empty(&cfg.bark_url, "bark_url")?;
    let mut payload = serde_json::json!({
        "title": format!("SMS from {}", msg.address),
        "body": msg.body,
        "level": if cfg.bark_time_sensitive { "timeSensitive" } else { "active" },
        "url": format!("openlinklan://sms/{}", msg.thread_id),
    });
    if let Some(ref otp) = msg.otp_code {
        payload["copy"] = serde_json::Value::String(otp.clone());
    }
    let resp = if let Some(key_str) = cfg.bark_key.as_deref().filter(|k| !k.is_empty()) {
        let plain = serde_json::to_vec(&payload)?;
        let (ciphertext, iv) = encrypt_bark_aes_gcm(key_str, &plain)?;
        http.post(url)
            .timeout(SINK_HTTP_TIMEOUT)
            .json(&serde_json::json!({ "ciphertext": ciphertext, "iv": iv }))
            .send()
            .await
    } else {
        http.post(url)
            .timeout(SINK_HTTP_TIMEOUT)
            .json(&payload)
            .send()
            .await
    }
    .map_err(|e| AppError::internal(format!("bark request: {e}")))?;
    check_ok("bark", resp)
}

async fn send_ntfy(
    http: &reqwest::Client,
    cfg: &ForwarderSecrets,
    msg: &SmsMessage,
) -> AppResult<Option<u16>> {
    let url = require_non_empty(&cfg.ntfy_topic_url, "ntfy_topic_url")?;
    let mut req = http
        .post(url)
        .timeout(SINK_HTTP_TIMEOUT)
        .header(
            "Title",
            format!("SMS from {}", sanitize_header(&msg.address)),
        )
        .header("Tags", "sms")
        .header(
            "Priority",
            if msg.otp_code.is_some() {
                "high"
            } else {
                "default"
            },
        )
        .body(msg.body.clone());
    if let Some(tok) = cfg.ntfy_token.as_deref().filter(|t| !t.is_empty()) {
        req = req.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| AppError::internal(format!("ntfy request: {e}")))?;
    check_ok("ntfy", resp)
}

async fn send_webhook(
    http: &reqwest::Client,
    cfg: &ForwarderSecrets,
    msg: &SmsMessage,
) -> AppResult<Option<u16>> {
    let url = require_non_empty(&cfg.webhook_url, "webhook_url")?;
    let body = serde_json::to_vec(&serde_json::json!({
        "id": msg.id,
        "thread_id": msg.thread_id,
        "address": msg.address,
        "body": msg.body,
        "otp_code": msg.otp_code,
        "timestamp": msg.timestamp,
        "slot": msg.slot,
    }))?;
    let mut req = http
        .post(url)
        .timeout(SINK_HTTP_TIMEOUT)
        .header(CONTENT_TYPE, "application/json");
    if let Some(secret) = cfg.webhook_hmac_secret.as_deref().filter(|s| !s.is_empty()) {
        let sig = sign_hmac_sha256(secret.as_bytes(), &body)?;
        req = req.header("X-Linklan-Signature-256", format!("sha256={sig}"));
    }
    let resp = req
        .body(body)
        .send()
        .await
        .map_err(|e| AppError::internal(format!("webhook request: {e}")))?;
    check_ok("webhook", resp)
}

fn check_ok(name: &str, resp: reqwest::Response) -> AppResult<Option<u16>> {
    let code = resp.status().as_u16();
    if !resp.status().is_success() {
        return Err(AppError::internal(format!("{name} HTTP {code}")));
    }
    Ok(Some(code))
}

async fn send_sms_to_sms(
    runner: &BinRunner,
    cfg: &ForwarderSecrets,
    msg: &SmsMessage,
) -> AppResult<()> {
    if cfg.sms_to_sms_allowlist.is_empty() {
        return Err(AppError::bad_request("sms_to_sms_allowlist is empty"));
    }
    let fwd_body = format!("[FWD {}] {}", msg.address, msg.body);
    let msg_id = format!("fwd_{}", msg.id);
    for target in &cfg.sms_to_sms_allowlist {
        broadcast_send_sms(runner, target, &fwd_body, &msg_id, Some(msg.slot)).await?;
    }
    Ok(())
}

pub fn encrypt_bark_aes_gcm(key_str: &str, plaintext: &[u8]) -> AppResult<(String, String)> {
    let key_bytes = derive_aes256_key(key_str);
    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes)
        .map_err(|_| AppError::internal("aes-gcm key init failed"))?;
    let cipher = LessSafeKey::new(unbound);
    let mut iv = [0u8; 12];
    SysRng
        .try_fill_bytes(&mut iv)
        .map_err(|_| AppError::internal("os rng failed"))?;
    let mut in_out = Vec::with_capacity(plaintext.len() + AES_256_GCM.tag_len());
    in_out.extend_from_slice(plaintext);
    cipher
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(iv), Aad::empty(), &mut in_out)
        .map_err(|_| AppError::internal("aes-gcm encrypt failed"))?;
    Ok((B64.encode(in_out), B64.encode(iv)))
}

fn derive_aes256_key(raw: &str) -> [u8; 32] {
    if raw.len() == 64 {
        if let Ok(decoded) = hex::decode(raw) {
            if decoded.len() == 32 {
                let mut out = [0u8; 32];
                out.copy_from_slice(&decoded);
                return out;
            }
        }
    }
    if raw.len() == 32 {
        let mut out = [0u8; 32];
        out.copy_from_slice(raw.as_bytes());
        return out;
    }
    let digest = sha256_digest(&SHA256, raw.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

pub fn sign_hmac_sha256(secret: &[u8], payload: &[u8]) -> AppResult<String> {
    let key = ring_hmac::Key::new(ring_hmac::HMAC_SHA256, secret);
    let tag = ring_hmac::sign(&key, payload);
    Ok(hex::encode(tag.as_ref()))
}

pub fn enabled_sink_names(cfg: &ForwarderSecrets) -> Vec<&'static str> {
    let mut out = Vec::new();
    if cfg.bark_enabled {
        out.push("bark");
    }
    if cfg.ntfy_enabled {
        out.push("ntfy");
    }
    if cfg.webhook_enabled {
        out.push("webhook");
    }
    if cfg.sms_to_sms_enabled {
        out.push("sms_to_sms");
    }
    if cfg.web_push_enabled {
        out.push("web_push");
    }
    out
}

pub fn redact_forwarding_config(
    cfg: &ForwarderSecrets,
    retry_queue: SmsForwardQueueStatus,
    web_push_subs: u32,
) -> SmsForwardingConfig {
    SmsForwardingConfig {
        enabled: cfg.enabled,
        extract_otp: cfg.extract_otp,
        sinks: SmsForwardingSinks {
            bark: BarkSinkStatus {
                enabled: cfg.bark_enabled,
                server_url: cfg.bark_url.clone(),
                e2e_configured: cfg.bark_key.as_deref().is_some_and(|s| !s.is_empty()),
                time_sensitive: cfg.bark_time_sensitive,
            },
            ntfy: NtfySinkStatus {
                enabled: cfg.ntfy_enabled,
                topic_url: cfg.ntfy_topic_url.clone(),
                auth_configured: cfg.ntfy_token.as_deref().is_some_and(|s| !s.is_empty()),
            },
            webhook: WebhookSinkStatus {
                enabled: cfg.webhook_enabled,
                url: cfg.webhook_url.clone(),
                hmac_configured: cfg
                    .webhook_hmac_secret
                    .as_deref()
                    .is_some_and(|s| !s.is_empty()),
            },
            smtp: SmtpSinkStatus::default(),
            sms_to_sms: SmsToSmsSinkStatus {
                enabled: cfg.sms_to_sms_enabled,
                allowlist: cfg.sms_to_sms_allowlist.clone(),
            },
            apns: ApnsSinkStatus::default(),
            web_push: WebPushSinkStatus {
                enabled: cfg.web_push_enabled,
                subscription_count: web_push_subs,
            },
        },
        retry_queue,
    }
}

fn sanitize_header(s: &str) -> String {
    s.chars().filter(|c| *c != '\r' && *c != '\n').collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bark_aes_gcm_roundtrips_and_hmac_signs() {
        let key = "0123456789abcdef0123456789abcdef";
        let (ct_b64, iv_b64) = encrypt_bark_aes_gcm(key, br#"{"copy":"482910"}"#).unwrap();
        let mut ct = B64.decode(ct_b64).unwrap();
        let iv: [u8; 12] = B64.decode(iv_b64).unwrap().try_into().unwrap();
        let cipher = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key.as_bytes()).unwrap());
        let plain = cipher
            .open_in_place(Nonce::assume_unique_for_key(iv), Aad::empty(), &mut ct)
            .unwrap();
        assert_eq!(plain, br#"{"copy":"482910"}"#);
        // RFC 4231 Test Case 2 (HMAC-SHA256)
        assert_eq!(
            sign_hmac_sha256(b"Jefe", b"what do ya want for nothing?").unwrap(),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
