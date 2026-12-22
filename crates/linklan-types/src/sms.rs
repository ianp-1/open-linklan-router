use serde::{Deserialize, Serialize};

use super::push::WebPushSinkStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmsDeliveryStatus {
    Received,
    Queued,
    Sent,
    Delivered,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmsEncoding {
    Gsm7,
    Ucs2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmsMessage {
    pub id: String,
    pub thread_id: String,
    pub address: String,
    pub body: String,
    pub direction: String,
    pub slot: u8,
    pub subscription_id: i32,
    pub timestamp: String,
    pub unread: bool,
    pub is_flash: bool,
    pub otp_code: Option<String>,
    pub delivery_status: SmsDeliveryStatus,
    pub segments: u32,
    pub encoding: SmsEncoding,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmsThread {
    pub thread_id: String,
    pub address: String,
    pub last_message_at: String,
    pub unread_count: u32,
    pub latest_otp_code: Option<String>,
    pub messages: Vec<SmsMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmsThreadsResponse {
    pub total_unread: u32,
    pub threads: Vec<SmsThread>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendSmsRequest {
    pub recipient: String,
    pub body: String,
    #[serde(default)]
    pub slot: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteSmsResponse {
    pub deleted_count: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MarkSmsReadRequest {
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub message_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmsForwardQueueEntry {
    pub id: String,
    pub sink: String,
    pub message_id: String,
    pub attempts: u32,
    pub next_retry_at: String,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmsForwardQueueStatus {
    pub max_entries: u32,
    pub pending_count: usize,
    pub entries: Vec<SmsForwardQueueEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BarkSinkStatus {
    pub enabled: bool,
    pub server_url: Option<String>,
    pub e2e_configured: bool,
    pub time_sensitive: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NtfySinkStatus {
    pub enabled: bool,
    pub topic_url: Option<String>,
    pub auth_configured: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WebhookSinkStatus {
    pub enabled: bool,
    pub url: Option<String>,
    pub hmac_configured: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SmtpSinkStatus {
    pub enabled: bool,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub recipient: Option<String>,
    pub auth_configured: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SmsToSmsSinkStatus {
    pub enabled: bool,
    pub allowlist: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApnsSinkStatus {
    pub enabled: bool,
    pub paid_team_opted_in: bool,
    pub device_count: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SmsForwardingSinks {
    pub bark: BarkSinkStatus,
    pub ntfy: NtfySinkStatus,
    pub webhook: WebhookSinkStatus,
    pub smtp: SmtpSinkStatus,
    pub sms_to_sms: SmsToSmsSinkStatus,
    pub apns: ApnsSinkStatus,
    #[serde(default)]
    pub web_push: WebPushSinkStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmsForwardingConfig {
    pub enabled: bool,
    pub extract_otp: bool,
    pub sinks: SmsForwardingSinks,
    pub retry_queue: SmsForwardQueueStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SmsForwardingUpdateRequest {
    pub enabled: bool,
    pub extract_otp: bool,
    pub bark_enabled: Option<bool>,
    pub bark_url: Option<String>,
    pub bark_key: Option<String>,
    pub bark_time_sensitive: Option<bool>,
    pub ntfy_enabled: Option<bool>,
    pub ntfy_topic_url: Option<String>,
    pub ntfy_token: Option<String>,
    pub webhook_enabled: Option<bool>,
    pub webhook_url: Option<String>,
    pub webhook_hmac_secret: Option<String>,
    pub smtp_enabled: Option<bool>,
    pub smtp_host: Option<String>,
    pub smtp_port: Option<u16>,
    pub smtp_recipient: Option<String>,
    pub smtp_password: Option<String>,
    pub sms_to_sms_enabled: Option<bool>,
    pub sms_to_sms_allowlist: Option<Vec<String>>,
    pub apns_enabled: Option<bool>,
    pub apns_paid_team_opted_in: Option<bool>,
    pub web_push_enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SmsForwardTestRequest {
    #[serde(default)]
    pub sink: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmsForwardTestResponse {
    pub ok: bool,
    pub sink: String,
    pub status_code: Option<u16>,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::SmsForwardingUpdateRequest;

    #[test]
    fn sms_forwarding_update_request_roundtrips_smtp_and_apns_fields() {
        let raw = serde_json::json!({
            "enabled": true,
            "extract_otp": true,
            "smtp_enabled": true,
            "smtp_host": "smtp.example.test",
            "smtp_port": 587,
            "smtp_recipient": "alerts@example.test",
            "smtp_password": "example-password",
            "apns_enabled": true,
            "apns_paid_team_opted_in": true
        });
        let req: SmsForwardingUpdateRequest = serde_json::from_value(raw).unwrap();
        assert_eq!(req.smtp_enabled, Some(true));
        assert_eq!(req.smtp_host.as_deref(), Some("smtp.example.test"));
        assert_eq!(req.smtp_port, Some(587));
        assert_eq!(req.smtp_recipient.as_deref(), Some("alerts@example.test"));
        assert_eq!(req.smtp_password.as_deref(), Some("example-password"));
        assert_eq!(req.apns_enabled, Some(true));
        assert_eq!(req.apns_paid_team_opted_in, Some(true));

        let encoded = serde_json::to_value(&req).unwrap();
        assert_eq!(encoded["smtp_port"], 587);
        assert_eq!(encoded["apns_paid_team_opted_in"], true);
    }
}
