use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPushSinkStatus {
    pub enabled: bool,
    pub subscription_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPushVapidKeyResponse {
    pub public_key: String,
    pub subject: String,
    pub subscription_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPushSubscriptionKeys {
    pub p256dh: String,
    pub auth: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPushSubscribeRequest {
    pub endpoint: String,
    pub keys: WebPushSubscriptionKeys,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPushSubscriptionSummary {
    pub id: String,
    pub label: String,
    pub endpoint_host: String,
    pub created_at: String,
    pub last_success_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPushSubscriptionsResponse {
    pub vapid_public_key: String,
    pub subscriptions: Vec<WebPushSubscriptionSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPushDeleteResponse {
    pub deleted: bool,
    pub remaining: u32,
}
