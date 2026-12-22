use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::clock::{now_rfc3339, now_unix_secs};
use crate::config::{shared_http_client, write_json_atomic, write_json_atomic_sync};
use crate::error::{AppError, AppResult};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{
    WebPushDeleteResponse, WebPushSubscribeRequest, WebPushSubscriptionSummary,
    WebPushSubscriptionsResponse, WebPushVapidKeyResponse,
};

use super::load_json_or_default;
use super::web_push_crypto::{
    build_vapid_auth_header, decode_auth_secret, decode_p256dh, encrypt_aes128gcm, endpoint_id,
    generate_vapid_keypair, sanitize_label, validate_push_endpoint, validate_vapid_keypair,
    VapidKeyMaterial,
};

const VAPID_FILE: &str = "state/vapid.json";
const SUBS_FILE: &str = "state/web_push_subscriptions.json";
const MAX_SUBSCRIPTIONS: usize = 16;
const PUSH_HTTP_TIMEOUT: Duration = Duration::from_secs(8);
const VAPID_TTL_SECS: u64 = 43_200;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSubscription {
    id: String,
    label: String,
    endpoint: String,
    endpoint_host: String,
    p256dh: String,
    auth: String,
    created_at: String,
    last_success_at: Option<String>,
    last_error: Option<String>,
}

impl StoredSubscription {
    fn to_summary(&self) -> WebPushSubscriptionSummary {
        WebPushSubscriptionSummary {
            id: self.id.clone(),
            label: self.label.clone(),
            endpoint_host: self.endpoint_host.clone(),
            created_at: self.created_at.clone(),
            last_success_at: self.last_success_at.clone(),
            last_error: self.last_error.clone(),
        }
    }
}

#[derive(Debug)]
struct WebPushInner {
    vapid: VapidKeyMaterial,
    subscriptions: Vec<StoredSubscription>,
}

#[derive(Clone)]
pub struct WebPushManager {
    data_dir: PathBuf,
    logs: LogRing,
    http: reqwest::Client,
    inner: Arc<Mutex<WebPushInner>>,
}

impl WebPushManager {
    pub fn new(runner: &BinRunner, data_dir: PathBuf, logs: LogRing) -> Self {
        let vapid_path = data_dir.join(VAPID_FILE);
        let vapid = std::fs::read_to_string(&vapid_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<VapidKeyMaterial>(&raw).ok())
            .filter(|mat| validate_vapid_keypair(mat).is_ok())
            .unwrap_or_else(|| {
                let fresh = generate_vapid_keypair().expect("generate VAPID P-256 keypair");
                let _ = write_json_atomic_sync(&vapid_path, &fresh, 0o600);
                fresh
            });

        let subscriptions =
            load_json_or_default::<Vec<StoredSubscription>>(&data_dir.join(SUBS_FILE))
                .into_iter()
                .take(MAX_SUBSCRIPTIONS)
                .collect();

        Self {
            data_dir,
            logs,
            http: shared_http_client(runner),
            inner: Arc::new(Mutex::new(WebPushInner {
                vapid,
                subscriptions,
            })),
        }
    }

    pub async fn vapid_key(&self) -> WebPushVapidKeyResponse {
        let g = self.inner.lock().await;
        WebPushVapidKeyResponse {
            public_key: g.vapid.public_key_b64.clone(),
            subject: g.vapid.subject.clone(),
            subscription_count: g.subscriptions.len() as u32,
        }
    }

    pub async fn subscription_count(&self) -> u32 {
        self.inner.lock().await.subscriptions.len() as u32
    }

    pub async fn list_subscriptions(&self) -> WebPushSubscriptionsResponse {
        let g = self.inner.lock().await;
        WebPushSubscriptionsResponse {
            vapid_public_key: g.vapid.public_key_b64.clone(),
            subscriptions: g.subscriptions.iter().map(|s| s.to_summary()).collect(),
        }
    }

    pub async fn subscribe(
        &self,
        req: WebPushSubscribeRequest,
    ) -> AppResult<WebPushSubscriptionSummary> {
        let endpoint = req.endpoint.trim().to_string();
        let url = validate_push_endpoint(&endpoint)?;
        let endpoint_host = url
            .host_str()
            .ok_or_else(|| AppError::bad_request("endpoint missing host"))?
            .to_string();

        decode_p256dh(&req.keys.p256dh)?;
        decode_auth_secret(&req.keys.auth)?;

        let id = endpoint_id(&endpoint);
        let label = sanitize_label(req.label.as_deref(), &endpoint_host);
        let p256dh = req.keys.p256dh.trim().trim_end_matches('=').to_string();
        let auth = req.keys.auth.trim().trim_end_matches('=').to_string();

        let (summary, snapshot) = {
            let mut g = self.inner.lock().await;
            if let Some(existing) = g.subscriptions.iter_mut().find(|s| s.id == id) {
                existing.label = label;
                existing.endpoint = endpoint;
                existing.endpoint_host = endpoint_host;
                existing.p256dh = p256dh;
                existing.auth = auth;
                existing.last_error = None;
                (existing.to_summary(), g.subscriptions.clone())
            } else {
                if g.subscriptions.len() >= MAX_SUBSCRIPTIONS {
                    return Err(AppError::bad_request(format!(
                        "maximum {MAX_SUBSCRIPTIONS} web push subscriptions reached"
                    )));
                }
                let entry = StoredSubscription {
                    id,
                    label,
                    endpoint,
                    endpoint_host,
                    p256dh,
                    auth,
                    created_at: now_rfc3339(),
                    last_success_at: None,
                    last_error: None,
                };
                let summary = entry.to_summary();
                g.subscriptions.push(entry);
                (summary, g.subscriptions.clone())
            }
        };

        self.persist_subscriptions(&snapshot).await?;
        self.logs.push(
            "INFO",
            "services::web_push",
            &format!(
                "registered web push subscription id={} host={}",
                summary.id, summary.endpoint_host
            ),
        );
        Ok(summary)
    }

    pub async fn delete_subscription(&self, id: &str) -> AppResult<WebPushDeleteResponse> {
        let trimmed = id.trim();
        let (remaining, snapshot) = {
            let mut g = self.inner.lock().await;
            let before = g.subscriptions.len();
            g.subscriptions.retain(|s| s.id != trimmed);
            if g.subscriptions.len() == before {
                return Err(AppError::not_found(format!(
                    "web push subscription '{trimmed}' not found"
                )));
            }
            (g.subscriptions.len() as u32, g.subscriptions.clone())
        };
        self.persist_subscriptions(&snapshot).await?;
        Ok(WebPushDeleteResponse {
            deleted: true,
            remaining,
        })
    }

    pub async fn send_notification(
        &self,
        payload: &serde_json::Value,
        urgent: bool,
    ) -> AppResult<Option<u16>> {
        let (vapid, subs) = {
            let g = self.inner.lock().await;
            (g.vapid.clone(), g.subscriptions.clone())
        };
        if subs.is_empty() {
            return Err(AppError::bad_request(
                "no web push subscriptions registered",
            ));
        }
        let plain_bytes = serde_json::to_vec(payload)
            .map_err(|e| AppError::internal(format!("encode web push payload: {e}")))?;

        let mut pruned: HashSet<String> = HashSet::new();
        let mut updates: Vec<(String, Option<String>, Option<String>)> = Vec::new();
        let mut last_ok: Option<u16> = None;
        let mut last_err: Option<String> = None;

        for sub in &subs {
            match self.deliver_one(&vapid, sub, &plain_bytes, urgent).await {
                DeliveryOutcome::Ok(code) => {
                    last_ok = Some(code);
                    updates.push((sub.id.clone(), Some(now_rfc3339()), None));
                }
                DeliveryOutcome::Gone(code) => {
                    pruned.insert(sub.id.clone());
                    last_err = Some(format!("web push HTTP {code} (pruned)"));
                    self.logs.push(
                        "INFO",
                        "services::web_push",
                        &format!(
                            "pruning expired web push subscription id={} status={code}",
                            sub.id
                        ),
                    );
                }
                DeliveryOutcome::Failed(err) => {
                    last_err = Some(err.clone());
                    updates.push((sub.id.clone(), None, Some(err)));
                }
            }
        }

        let snapshot = {
            let mut g = self.inner.lock().await;
            g.subscriptions.retain(|s| !pruned.contains(&s.id));
            for (id, ok_at, err) in updates {
                if let Some(s) = g.subscriptions.iter_mut().find(|s| s.id == id) {
                    if let Some(ts) = ok_at {
                        s.last_success_at = Some(ts);
                        s.last_error = None;
                    } else if let Some(msg) = err {
                        s.last_error = Some(msg);
                    }
                }
            }
            g.subscriptions.clone()
        };
        let _ = self.persist_subscriptions(&snapshot).await;

        if last_ok.is_some() {
            Ok(last_ok)
        } else {
            Err(AppError::internal(
                last_err.unwrap_or_else(|| "web push delivery failed".to_string()),
            ))
        }
    }

    async fn deliver_one(
        &self,
        vapid: &VapidKeyMaterial,
        sub: &StoredSubscription,
        plain_bytes: &[u8],
        urgent: bool,
    ) -> DeliveryOutcome {
        let (url, auth_hdr, body) = match prepare_delivery(vapid, sub, plain_bytes) {
            Ok(parts) => parts,
            Err(e) => return DeliveryOutcome::Failed(e.to_string()),
        };

        let resp = self
            .http
            .post(url)
            .timeout(PUSH_HTTP_TIMEOUT)
            .header(CONTENT_TYPE, "application/octet-stream")
            .header(CONTENT_ENCODING, "aes128gcm")
            .header("TTL", if urgent { "300" } else { "3600" })
            .header("Urgency", if urgent { "high" } else { "normal" })
            .header(AUTHORIZATION, auth_hdr)
            .body(body)
            .send()
            .await;

        match resp {
            Ok(r) => {
                let code = r.status().as_u16();
                if r.status().is_success() {
                    DeliveryOutcome::Ok(code)
                } else if code == 404 || code == 410 {
                    DeliveryOutcome::Gone(code)
                } else {
                    DeliveryOutcome::Failed(format!("web push HTTP {code}"))
                }
            }
            Err(e) => DeliveryOutcome::Failed(format!("web push request: {e}")),
        }
    }

    async fn persist_subscriptions(&self, subs: &[StoredSubscription]) -> AppResult<()> {
        write_json_atomic(self.data_dir.join(SUBS_FILE), &subs, 0o600).await
    }
}

fn prepare_delivery(
    vapid: &VapidKeyMaterial,
    sub: &StoredSubscription,
    plain_bytes: &[u8],
) -> AppResult<(reqwest::Url, String, Vec<u8>)> {
    let ua_pub = decode_p256dh(&sub.p256dh)?;
    let auth = decode_auth_secret(&sub.auth)?;
    let body = encrypt_aes128gcm(&ua_pub, &auth, plain_bytes)?;
    let url = reqwest::Url::parse(&sub.endpoint)
        .map_err(|e| AppError::bad_request(format!("invalid endpoint URL: {e}")))?;
    let audience = url.origin().ascii_serialization();
    let auth_hdr = build_vapid_auth_header(
        vapid,
        &audience,
        now_unix_secs().saturating_add(VAPID_TTL_SECS),
    )?;
    Ok((url, auth_hdr, body))
}

enum DeliveryOutcome {
    Ok(u16),
    Gone(u16),
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::WebPushSubscriptionKeys;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::post;
    use axum::Router;
    use std::sync::atomic::{AtomicU16, Ordering};
    use tokio::net::TcpListener;

    const SAMPLE_P256DH: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const SAMPLE_AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

    fn sub_req(
        endpoint: &str,
        p256dh: &str,
        auth: &str,
        label: Option<&str>,
    ) -> WebPushSubscribeRequest {
        WebPushSubscribeRequest {
            endpoint: endpoint.into(),
            keys: WebPushSubscriptionKeys {
                p256dh: p256dh.into(),
                auth: auth.into(),
            },
            label: label.map(str::to_string),
        }
    }

    #[tokio::test]
    async fn subscribe_validates_inputs_upserts_and_redacts_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let runner = BinRunner::new(dir.path());
        let mgr = WebPushManager::new(&runner, dir.path().to_path_buf(), LogRing::new());

        assert!(mgr
            .subscribe(sub_req(
                "http://push.example.invalid/sub/1",
                SAMPLE_P256DH,
                SAMPLE_AUTH,
                None
            ))
            .await
            .is_err());
        assert!(mgr
            .subscribe(sub_req(
                "https://push.example.invalid/sub/1",
                "AAAA",
                SAMPLE_AUTH,
                None
            ))
            .await
            .is_err());
        assert!(mgr
            .subscribe(sub_req(
                "https://push.example.invalid/sub/1",
                SAMPLE_P256DH,
                "AAAA",
                None
            ))
            .await
            .is_err());

        let url = "https://push.example.invalid/sub/secret-token-xyz";
        let first = mgr
            .subscribe(sub_req(
                url,
                SAMPLE_P256DH,
                SAMPLE_AUTH,
                Some("iPhone Safari"),
            ))
            .await
            .unwrap();
        assert!(first.id.starts_with("wp_"));
        assert_eq!(first.endpoint_host, "push.example.invalid");

        let updated = mgr
            .subscribe(sub_req(
                url,
                SAMPLE_P256DH,
                SAMPLE_AUTH,
                Some("Renamed Browser"),
            ))
            .await
            .unwrap();
        assert_eq!(updated.id, first.id);
        assert_eq!(updated.label, "Renamed Browser");

        let listed = mgr.list_subscriptions().await;
        assert_eq!(listed.subscriptions.len(), 1);
        let serialized = serde_json::to_string(&listed).unwrap();
        assert!(!serialized.contains("secret-token-xyz"));
        assert!(!serialized.contains(SAMPLE_P256DH));
        assert!(!serialized.contains(SAMPLE_AUTH));

        let del = mgr.delete_subscription(&first.id).await.unwrap();
        assert!(del.deleted && del.remaining == 0);
        assert!(mgr.delete_subscription(&first.id).await.is_err());
    }

    #[tokio::test]
    async fn send_notification_delivers_encrypted_payload_and_prunes_410() {
        let dir = tempfile::tempdir().unwrap();
        let runner = BinRunner::new(dir.path());
        let mgr = WebPushManager::new(&runner, dir.path().to_path_buf(), LogRing::new());

        let status_code = Arc::new(AtomicU16::new(201));
        let received_headers = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let (st_clone, hdr_clone) = (Arc::clone(&status_code), Arc::clone(&received_headers));

        let app = Router::new().route(
            "/push/{id}",
            post(move |headers: HeaderMap, body: axum::body::Bytes| {
                let (st, hdrs) = (Arc::clone(&st_clone), Arc::clone(&hdr_clone));
                async move {
                    assert!(body.len() > 86, "encrypted aes128gcm body expected");
                    let mut guard = hdrs.lock().await;
                    *guard = headers
                        .iter()
                        .filter_map(|(k, v)| v.to_str().ok().map(|s| (k.as_str().into(), s.into())))
                        .collect();
                    StatusCode::from_u16(st.load(Ordering::SeqCst)).unwrap()
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let sub = mgr
            .subscribe(sub_req(
                &format!("http://{addr}/push/sub1"),
                SAMPLE_P256DH,
                SAMPLE_AUTH,
                Some("Local Mock"),
            ))
            .await
            .unwrap();

        let code = mgr
            .send_notification(&serde_json::json!({"title":"Alert","body":"Test"}), true)
            .await
            .unwrap();
        assert_eq!(code, Some(201));

        let hdrs = received_headers.lock().await.clone();
        assert!(hdrs
            .iter()
            .any(|(k, v)| k == "content-encoding" && v == "aes128gcm"));
        assert!(hdrs
            .iter()
            .any(|(k, v)| k == "authorization" && v.starts_with("vapid t=")));
        assert!(hdrs.iter().any(|(k, v)| k == "urgency" && v == "high"));

        let listed = mgr.list_subscriptions().await;
        assert_eq!(listed.subscriptions.len(), 1);
        assert!(listed.subscriptions[0].last_success_at.is_some());

        // Push service returns 410 Gone -> auto-pruned
        status_code.store(410, Ordering::SeqCst);
        assert!(mgr
            .send_notification(&serde_json::json!({"title":"Expired"}), false)
            .await
            .is_err());
        assert_eq!(mgr.subscription_count().await, 0);
        assert!(mgr.delete_subscription(&sub.id).await.is_err());

        server.abort();
    }
}
