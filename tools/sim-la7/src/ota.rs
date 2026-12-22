use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use clap::ValueEnum;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair, Signature};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::Notify;

use crate::{Result, SimError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum OtaBehavior {
    Valid,
    Crash,
    Unhealthy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaManifest {
    pub schema: u32,
    pub channel: String,
    pub version: String,
    pub build_seq: u64,
    pub min_compatible_version: String,
    pub min_boot_stub_version: u32,
    pub binary_sha256: String,
    pub binary_size: usize,
    pub download_url: String,
    pub key_id: String,
}

#[derive(Debug, Clone)]
pub struct OtaConfig {
    pub channel: String,
    pub version: String,
    pub build_seq: u64,
    pub min_compatible_version: String,
    pub min_boot_stub_version: u32,
    pub key_id: String,
    pub behavior: OtaBehavior,
}

impl Default for OtaConfig {
    fn default() -> Self {
        Self {
            channel: "stable".to_string(),
            version: "1.1.0".to_string(),
            build_seq: 42,
            min_compatible_version: "1.0.0".to_string(),
            min_boot_stub_version: 1,
            key_id: "sim-ed25519-01".to_string(),
            behavior: OtaBehavior::Valid,
        }
    }
}

#[derive(Clone)]
pub struct OtaAppState {
    pub config: Arc<Mutex<OtaConfig>>,
    signing_key: Arc<Ed25519KeyPair>,
    pub base_url: String,
}

impl OtaAppState {
    pub fn public_key_bytes(&self) -> &[u8] {
        self.signing_key.public_key().as_ref()
    }

    pub fn pubkey_hex(&self) -> String {
        hex::encode(self.public_key_bytes())
    }

    pub fn current_payload(&self) -> Result<Vec<u8>> {
        let behavior = self
            .config
            .lock()
            .map_err(|e| SimError::Internal(format!("ota cfg lock poisoned: {e}")))?
            .behavior;
        Ok(build_slot_b_binary(behavior))
    }

    pub fn signed_manifest(&self) -> Result<(Vec<u8>, Signature)> {
        let cfg = self
            .config
            .lock()
            .map_err(|e| SimError::Internal(format!("ota cfg lock poisoned: {e}")))?
            .clone();
        let payload = build_slot_b_binary(cfg.behavior);
        let sha256 = hex::encode(Sha256::digest(&payload));
        let manifest = OtaManifest {
            schema: 1,
            channel: cfg.channel,
            version: cfg.version,
            build_seq: cfg.build_seq,
            min_compatible_version: cfg.min_compatible_version,
            min_boot_stub_version: cfg.min_boot_stub_version,
            binary_sha256: sha256,
            binary_size: payload.len(),
            download_url: format!("{}/binary", self.base_url),
            key_id: cfg.key_id,
        };
        let canonical = serde_json::to_vec(&manifest)?;
        let sig = self.signing_key.sign(&canonical);
        Ok((canonical, sig))
    }
}

pub struct MockOtaServer {
    pub addr: SocketAddr,
    pub state: OtaAppState,
    listener: TcpListener,
    shutdown: Arc<Notify>,
}

impl MockOtaServer {
    pub async fn bind(addr: SocketAddr, config: OtaConfig) -> Result<Self> {
        let listener = TcpListener::bind(addr).await?;
        let local_addr = listener.local_addr()?;
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
            .map_err(|_| SimError::Internal("ed25519 keygen failed".into()))?;
        let signing_key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
            .map_err(|_| SimError::Internal("ed25519 pkcs8 parse failed".into()))?;
        let base_url = format!("http://127.0.0.1:{}", local_addr.port());
        Ok(Self {
            addr: local_addr,
            state: OtaAppState {
                config: Arc::new(Mutex::new(config)),
                signing_key: Arc::new(signing_key),
                base_url,
            },
            listener,
            shutdown: Arc::new(Notify::new()),
        })
    }

    pub fn public_key_bytes(&self) -> &[u8] {
        self.state.public_key_bytes()
    }

    pub fn pubkey_hex(&self) -> String {
        self.state.pubkey_hex()
    }

    pub fn base_url(&self) -> &str {
        &self.state.base_url
    }

    pub fn shutdown_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.shutdown)
    }

    pub async fn run(self) -> Result<()> {
        let app = Router::new()
            .route("/manifest.v1.json", get(get_manifest))
            .route("/manifest.v1.json.sig", get(get_manifest_sig))
            .route("/pubkey.hex", get(get_pubkey_hex))
            .route("/binary", get(get_binary))
            .with_state(self.state);

        let shutdown = self.shutdown;
        axum::serve(self.listener, app)
            .with_graceful_shutdown(async move {
                shutdown.notified().await;
            })
            .await?;
        Ok(())
    }
}

pub fn build_slot_b_binary(behavior: OtaBehavior) -> Vec<u8> {
    let script = match behavior {
        OtaBehavior::Valid => {
            "#!/bin/sh\nif [ \"$1\" = \"--healthcheck\" ]; then exit 0; fi\nif [ -n \"$SIM_HEALTH_FILE\" ]; then printf 'ok' > \"$SIM_HEALTH_FILE\"; fi\nwhile true; do sleep 1; done\n"
        }
        OtaBehavior::Crash => {
            "#!/bin/sh\necho 'simulated slot B crash' >&2\nexit 1\n"
        }
        OtaBehavior::Unhealthy => {
            "#!/bin/sh\nif [ \"$1\" = \"--healthcheck\" ]; then exit 1; fi\nwhile true; do sleep 1; done\n"
        }
    };
    script.as_bytes().to_vec()
}

struct OtaHttpError(SimError);

impl From<SimError> for OtaHttpError {
    fn from(err: SimError) -> Self {
        Self(err)
    }
}

impl IntoResponse for OtaHttpError {
    fn into_response(self) -> Response {
        (StatusCode::INTERNAL_SERVER_ERROR, self.0.to_string()).into_response()
    }
}

async fn get_manifest(
    State(state): State<OtaAppState>,
) -> std::result::Result<Response, OtaHttpError> {
    let (bytes, _) = state.signed_manifest()?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

async fn get_manifest_sig(
    State(state): State<OtaAppState>,
) -> std::result::Result<Response, OtaHttpError> {
    let (_, sig) = state.signed_manifest()?;
    Ok((
        [(header::CONTENT_TYPE, "application/octet-stream")],
        sig.as_ref().to_vec(),
    )
        .into_response())
}

async fn get_pubkey_hex(State(state): State<OtaAppState>) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/plain")], state.pubkey_hex())
}

async fn get_binary(
    State(state): State<OtaAppState>,
) -> std::result::Result<Response, OtaHttpError> {
    let payload = state.current_payload()?;
    Ok((
        [(header::CONTENT_TYPE, "application/octet-stream")],
        payload,
    )
        .into_response())
}
