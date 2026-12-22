use std::fs;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, USER_AGENT};
use reqwest::Client;
use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::CertificateDer;
use serde_json::{json, Value};

pub use crate::dns::AndroidDnsResolver;
use crate::error::{AppError, AppResult};
use crate::types::EsimProfileClass;

const ES9_USER_AGENT: &str = "gsma-rsp-lpad";
const ES9_ADMIN_PROTOCOL: &str = "gsma/rsp/v2.2.2";
const BUNDLED_GSMA_CI_DERS: &[&[u8]] = &[
    include_bytes!("../../certs/oiste-gsma-ci-g1.der"),
    include_bytes!("../../certs/gsma-rsp2-root-ci1.der"),
    include_bytes!("../../certs/entrust-esim-ca.der"),
    include_bytes!("../../certs/mc4-ot-root-ci-v1.der"),
    include_bytes!("../../certs/gd-subman-v4-2-ci.der"),
];

fn extra_der_certs(data_dir: &Path) -> Vec<std::path::PathBuf> {
    fs::read_dir(data_dir.join("certs"))
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("der"))
        })
        .collect()
}

fn build_tls_config(roots: RootCertStore) -> AppResult<ClientConfig> {
    let mut tls_cfg =
        ClientConfig::builder_with_provider(Arc::new(crate::config::ring_crypto_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| AppError::internal(format!("rustls versions: {e}")))?
            .with_root_certificates(roots)
            .with_no_client_auth();
    tls_cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(tls_cfg)
}

fn shared_base_gsma_tls_config() -> AppResult<ClientConfig> {
    static BASE_TLS: OnceLock<ClientConfig> = OnceLock::new();
    if let Some(cfg) = BASE_TLS.get() {
        return Ok(cfg.clone());
    }
    let roots = build_root_cert_store(None, Path::new("/nonexistent"))?;
    let cfg = build_tls_config(roots)?;
    let _ = BASE_TLS.set(cfg.clone());
    Ok(cfg)
}

fn build_root_cert_store(ca_der: Option<&Path>, data_dir: &Path) -> AppResult<RootCertStore> {
    let mut roots = crate::config::shared_root_cert_store().clone();
    for der in BUNDLED_GSMA_CI_DERS {
        roots
            .add(CertificateDer::from(*der))
            .map_err(|e| AppError::internal(format!("bundled GSMA CI DER: {e}")))?;
    }
    if let Some(path) = ca_der {
        load_der_cert(&mut roots, path)?;
    }
    for p in extra_der_certs(data_dir) {
        let _ = load_der_cert(&mut roots, &p);
    }
    Ok(roots)
}

#[derive(Debug, Clone)]
pub struct SmdpClient {
    http: Client,
    smdp_override: Option<String>,
}

impl SmdpClient {
    pub fn build(
        resolver: AndroidDnsResolver,
        ca_der: Option<&Path>,
        data_dir: &Path,
        smdp_override: Option<String>,
    ) -> AppResult<Self> {
        crate::config::ensure_ring_tls();
        let tls_cfg = if ca_der.is_none() && extra_der_certs(data_dir).is_empty() {
            shared_base_gsma_tls_config()?
        } else {
            let roots = build_root_cert_store(ca_der, data_dir)?;
            build_tls_config(roots)?
        };

        let http = Client::builder()
            .use_preconfigured_tls(tls_cfg)
            .dns_resolver(Arc::new(resolver))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| AppError::internal(format!("reqwest build: {e}")))?;

        Ok(Self {
            http,
            smdp_override: smdp_override.map(|u| u.trim_end_matches('/').to_string()),
        })
    }

    fn endpoint(&self, smdp_host: &str, path: &str) -> String {
        if let Some(base) = &self.smdp_override {
            format!("{base}{path}")
        } else if smdp_host.starts_with("http://") || smdp_host.starts_with("https://") {
            format!("{}{path}", smdp_host.trim_end_matches('/'))
        } else {
            format!("https://{smdp_host}{path}")
        }
    }

    pub async fn initiate_authentication(
        &self,
        smdp_host: &str,
        req: &InitiateAuthReq,
    ) -> AppResult<InitiateAuthResp> {
        let body = json!({
            "euiccChallenge": req.euicc_challenge,
            "euiccInfo1": req.euicc_info1,
            "smdpAddress": req.smdp_address,
        });
        let val = self
            .post_es9(
                smdp_host,
                "/gsma/rsp2/es9plus/initiateAuthentication",
                body.to_string(),
                "initiateAuthentication",
                false,
            )
            .await?;
        InitiateAuthResp::from_value(&val)
    }

    pub async fn authenticate_client(
        &self,
        smdp_host: &str,
        req: &AuthenticateClientReq,
    ) -> AppResult<AuthenticateClientResp> {
        let body = json!({
            "transactionId": req.transaction_id,
            "authenticateServerResponse": req.authenticate_server_response,
        });
        let val = self
            .post_es9(
                smdp_host,
                "/gsma/rsp2/es9plus/authenticateClient",
                body.to_string(),
                "authenticateClient",
                false,
            )
            .await?;
        AuthenticateClientResp::from_value(&val)
    }

    pub async fn get_bound_profile_package(
        &self,
        smdp_host: &str,
        req: &GetBppReq,
    ) -> AppResult<GetBppResp> {
        let body = json!({
            "transactionId": req.transaction_id,
            "prepareDownloadResponse": req.prepare_download_response,
        });
        let val = self
            .post_es9(
                smdp_host,
                "/gsma/rsp2/es9plus/getBoundProfilePackage",
                body.to_string(),
                "getBoundProfilePackage",
                false,
            )
            .await?;
        Ok(GetBppResp {
            transaction_id: req_str(&val, "transactionId")?,
            bound_profile_package: opt_str(&val, "boundProfilePackage"),
        })
    }

    pub async fn cancel_session(&self, smdp_host: &str, req: &CancelSessionReq) -> AppResult<()> {
        let mut obj = serde_json::Map::new();
        obj.insert("transactionId".into(), json!(req.transaction_id));
        if let Some(resp) = &req.cancel_session_response {
            obj.insert("cancelSessionResponse".into(), json!(resp));
        }
        self.post_es9(
            smdp_host,
            "/gsma/rsp2/es9plus/cancelSession",
            Value::Object(obj).to_string(),
            "cancelSession",
            true,
        )
        .await
        .map(|_| ())
    }

    pub async fn handle_notification(
        &self,
        smdp_host: &str,
        pending_notification_b64: &str,
    ) -> AppResult<()> {
        let host = smdp_host.trim();
        if host.is_empty() && self.smdp_override.is_none() {
            return Err(AppError::bad_request("missing SM-DP+ notification address"));
        }
        let body = json!({ "pendingNotification": pending_notification_b64 });
        self.post_es9(
            host,
            "/gsma/rsp2/es9plus/handleNotification",
            body.to_string(),
            "handleNotification",
            true,
        )
        .await
        .map(|_| ())
    }

    async fn post_es9(
        &self,
        smdp_host: &str,
        path: &str,
        body: String,
        op: &str,
        allow_empty: bool,
    ) -> AppResult<Value> {
        let url = self.endpoint(smdp_host, path);
        let resp = self
            .http
            .post(&url)
            .header(USER_AGENT, ES9_USER_AGENT)
            .header("X-Admin-Protocol", ES9_ADMIN_PROTOCOL)
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|e| AppError::internal(format!("SM-DP+ {op}: {e}")))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| AppError::internal(format!("SM-DP+ body read: {e}")))?;
        if !status.is_success() {
            let msg = format!("SM-DP+ {op} HTTP {status}: {text}");
            return Err(if allow_empty {
                AppError::internal(msg)
            } else {
                AppError::bad_request(msg)
            });
        }
        if allow_empty && text.trim().is_empty() {
            return Ok(Value::Null);
        }
        let val: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) if allow_empty => return Ok(Value::Null),
            Err(e) => return Err(AppError::internal(format!("SM-DP+ JSON decode: {e}"))),
        };
        check_es9_status(op, &val)?;
        Ok(val)
    }
}

pub(crate) fn check_es9_status(op: &str, val: &Value) -> AppResult<()> {
    let Some(exec) = val
        .get("header")
        .and_then(|h| h.get("functionExecutionStatus"))
    else {
        return Ok(());
    };
    let status = exec.get("status").and_then(Value::as_str).unwrap_or("");
    if matches!(status, "" | "Executed-Success" | "Executed-WithWarning") {
        return Ok(());
    }
    let mut parts = Vec::new();
    if let Some(d) = exec.get("statusCodeData") {
        for key in ["subjectCode", "reasonCode", "subjectIdentifier", "message"] {
            if let Some(v) = d.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()) {
                parts.push(format!("{key}={v}"));
            }
        }
    }
    let detail = if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join(", "))
    };
    Err(AppError::bad_request(format!(
        "SM-DP+ {op} returned status={status}{detail}"
    )))
}

fn req_str(val: &Value, key: &str) -> AppResult<String> {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| AppError::internal(format!("SM-DP+ missing field {key}")))
}

fn opt_str(val: &Value, key: &str) -> Option<String> {
    val.get(key).and_then(Value::as_str).map(str::to_string)
}

fn load_der_cert(store: &mut RootCertStore, path: &Path) -> AppResult<()> {
    let bytes = fs::read(path)
        .map_err(|e| AppError::internal(format!("read CA DER {}: {e}", path.display())))?;
    store
        .add(CertificateDer::from(bytes))
        .map_err(|e| AppError::internal(format!("invalid CA DER {}: {e}", path.display())))
}

#[derive(Debug)]
pub struct InitiateAuthReq {
    pub euicc_challenge: String,
    pub euicc_info1: String,
    pub smdp_address: String,
}

#[derive(Debug)]
pub struct InitiateAuthResp {
    pub transaction_id: String,
    pub server_signed1: String,
    pub server_signature1: String,
    pub euicc_ci_pk_id_to_be_used: String,
    pub server_certificate: String,
}

impl InitiateAuthResp {
    pub fn from_value(val: &Value) -> AppResult<Self> {
        let cipk = opt_str(val, "euiccCiPKIdToBeUsed")
            .or_else(|| opt_str(val, "euiccCiPkIdToBeUsed"))
            .ok_or_else(|| AppError::internal("SM-DP+ missing field euiccCiPKIdToBeUsed"))?;
        Ok(Self {
            transaction_id: req_str(val, "transactionId")?,
            server_signed1: req_str(val, "serverSigned1")?,
            server_signature1: req_str(val, "serverSignature1")?,
            euicc_ci_pk_id_to_be_used: cipk,
            server_certificate: req_str(val, "serverCertificate")?,
        })
    }
}

#[derive(Debug)]
pub struct AuthenticateClientReq {
    pub transaction_id: String,
    pub authenticate_server_response: String,
}

#[derive(Debug)]
pub struct SmdpProfileMetadata {
    pub iccid: String,
    pub service_provider_name: String,
    pub profile_class: Option<EsimProfileClass>,
    pub profile_policy_rules: Vec<String>,
}

impl SmdpProfileMetadata {
    fn from_value(val: &Value) -> AppResult<Self> {
        let profile_class = opt_str(val, "profileClass").and_then(|s| match s.as_str() {
            "operational" => Some(EsimProfileClass::Operational),
            "provisioning" => Some(EsimProfileClass::Provisioning),
            "testing" => Some(EsimProfileClass::Testing),
            _ => None,
        });
        let profile_policy_rules = val
            .get("profilePolicyRules")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            iccid: req_str(val, "iccid")?,
            service_provider_name: req_str(val, "serviceProviderName")?,
            profile_class,
            profile_policy_rules,
        })
    }
}

#[derive(Debug)]
pub struct AuthenticateClientResp {
    pub transaction_id: String,
    pub profile_metadata: Option<SmdpProfileMetadata>,
    pub confirmation_code_required: bool,
    pub smdp_signed2: Option<String>,
    pub smdp_signature2: Option<String>,
    pub smdp_certificate: Option<String>,
}

impl AuthenticateClientResp {
    pub fn from_value(val: &Value) -> AppResult<Self> {
        let profile_metadata = match val.get("profileMetadata") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) => {
                let bytes = super::sgp22::decode_b64_clean(raw, "profileMetadata")?;
                Some(super::sgp22::parse_profile_metadata_bf25(&bytes)?)
            }
            Some(obj @ Value::Object(_)) => Some(SmdpProfileMetadata::from_value(obj)?),
            Some(_) => return Err(AppError::bad_request("invalid profileMetadata JSON type")),
        };
        Ok(Self {
            transaction_id: req_str(val, "transactionId")?,
            profile_metadata,
            confirmation_code_required: val
                .get("confirmationCodeRequired")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            smdp_signed2: opt_str(val, "smdpSigned2"),
            smdp_signature2: opt_str(val, "smdpSignature2"),
            smdp_certificate: opt_str(val, "smdpCertificate"),
        })
    }

    pub fn resolved_metadata(&self) -> AppResult<Option<&SmdpProfileMetadata>> {
        Ok(self.profile_metadata.as_ref())
    }
}

#[derive(Debug)]
pub struct GetBppReq {
    pub transaction_id: String,
    pub prepare_download_response: String,
}

#[derive(Debug)]
pub struct GetBppResp {
    pub transaction_id: String,
    pub bound_profile_package: Option<String>,
}

#[derive(Debug)]
pub struct CancelSessionReq {
    pub transaction_id: String,
    pub cancel_session_response: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivationCode {
    pub smdp_address: String,
    pub matching_id: String,
    pub oid: Option<String>,
    pub cc_required_hint: bool,
}

pub fn parse_activation_code(raw: &str) -> AppResult<ActivationCode> {
    let parts: Vec<&str> = raw.trim().split('$').collect();
    let valid_prefix = parts[0].eq_ignore_ascii_case("LPA:1") || parts[0] == "1";
    if parts.len() < 2 || !valid_prefix || parts[1].trim().is_empty() {
        return Err(AppError::bad_request(
            "invalid LPA:1$<smdp>[$<matching_id>] activation code",
        ));
    }
    Ok(ActivationCode {
        smdp_address: parts[1].trim().to_string(),
        matching_id: parts.get(2).map(|s| s.trim()).unwrap_or("").to_string(),
        oid: parts
            .get(3)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        cc_required_hint: parts.get(4).is_some_and(|s| s.trim() == "1"),
    })
}

pub fn compute_hash_cc(confirmation_code: &str, tx_bytes: &[u8]) -> [u8; 32] {
    use ring::digest::{digest as sha256_digest, Context as DigestContext, SHA256};
    let inner = sha256_digest(&SHA256, confirmation_code.as_bytes());
    let mut h = DigestContext::new(&SHA256);
    h.update(inner.as_ref());
    h.update(tx_bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(h.finish().as_ref());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::digest::{digest as sha256_digest, Context as DigestContext, SHA256};

    #[test]
    fn parses_activation_code_and_computes_hash_cc() {
        let ac = parse_activation_code("LPA:1$smdp.example.com$MATCH-123$1.2.3$1").unwrap();
        assert_eq!(
            (
                ac.smdp_address.as_str(),
                ac.matching_id.as_str(),
                ac.cc_required_hint
            ),
            ("smdp.example.com", "MATCH-123", true)
        );
        assert!(parse_activation_code("INVALID").is_err());
        let bare = parse_activation_code("1$smdp.example.com$MATCH-123").unwrap();
        assert_eq!(
            (
                bare.smdp_address.as_str(),
                bare.matching_id.as_str(),
                bare.cc_required_hint
            ),
            ("smdp.example.com", "MATCH-123", false)
        );
        assert!(parse_activation_code("2$smdp.example.com$M").is_err());
        assert!(parse_activation_code("1$").is_err());
        assert!(parse_activation_code("1$$M").is_err());
        let roots = build_root_cert_store(None, Path::new("/nonexistent")).unwrap();
        assert_eq!(roots.len(), webpki_roots::TLS_SERVER_ROOTS.len() + 5);
        let tx = hex::decode("0000000000000001").unwrap();
        let mut manual = DigestContext::new(&SHA256);
        manual.update(sha256_digest(&SHA256, b"1234-CONF").as_ref());
        manual.update(&tx);
        let mut expected = [0u8; 32];
        expected.copy_from_slice(manual.finish().as_ref());
        assert_eq!(compute_hash_cc("1234-CONF", &tx), expected);
    }

    #[tokio::test]
    async fn handle_notification_rejects_empty_host_without_override() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = AndroidDnsResolver::lazy(crate::shim_exec::BinRunner::new(dir.path()));
        let client = SmdpClient::build(resolver, None, dir.path(), None).unwrap();
        let err = client.handle_notification("   ", "AA==").await.unwrap_err();
        assert!(
            matches!(err, AppError::BadRequest(_)),
            "unexpected: {err:?}"
        );
    }
}
