mod routes;
mod sgp22;

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use hyper::body::Incoming;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as HyperBuilder;
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, PKCS_ECDSA_P256_SHA256};
use rustls::ServerConfig;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_rustls::TlsAcceptor;
use tower_service::Service;

use self::routes::build_router;
use crate::euicc::EuiccState;
use crate::{Result, SimError};

const MAX_SMDP_SESSIONS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationCodeState {
    Released,
    Linked,
    Installed,
    Revoked,
}

#[derive(Debug, Clone)]
pub struct SmdpConfig {
    pub test_ca: bool,
    pub require_confirmation_code: Option<String>,
    pub ppr_flags: Vec<String>,
    pub iccid: String,
    pub service_provider_name: String,
    pub profile_name: Option<String>,
    pub euicc_ci_pk_id: Vec<u8>,
    /// Optional allowlist of valid matchingIds ("" represents EID-bound mode).
    /// When `None`, any matchingId starts lazily in `Released` state and still
    /// enforces single-use lifecycle transitions.
    pub allowed_matching_ids: Option<Vec<String>>,
}

impl Default for SmdpConfig {
    fn default() -> Self {
        Self {
            test_ca: false,
            require_confirmation_code: None,
            ppr_flags: Vec::new(),
            iccid: "8901000000000000002F".to_string(),
            service_provider_name: "SimCarrier".to_string(),
            profile_name: None,
            euicc_ci_pk_id: vec![0u8; 20],
            allowed_matching_ids: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TestCaBundle {
    pub ca_cert_der: Vec<u8>,
    pub server_cert_der: Vec<u8>,
    pub server_key_der: Vec<u8>,
}

impl TestCaBundle {
    pub fn generate() -> Result<Self> {
        let ca_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
            .map_err(|e| SimError::Tls(format!("CA keygen failed: {e}")))?;
        let mut ca_params = CertificateParams::new(Vec::<String>::new())
            .map_err(|e| SimError::Tls(format!("CA params failed: {e}")))?;
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca_cert = ca_params
            .self_signed(&ca_key)
            .map_err(|e| SimError::Tls(format!("CA self-sign failed: {e}")))?;
        let ca_issuer = Issuer::from_params(&ca_params, ca_key);

        let leaf_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
            .map_err(|e| SimError::Tls(format!("leaf keygen failed: {e}")))?;
        let leaf_params = CertificateParams::new(vec![
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            crate::euicc::DEFAULT_NOTIF_ADDR.to_string(),
        ])
        .map_err(|e| SimError::Tls(format!("leaf params failed: {e}")))?;
        let leaf_cert = leaf_params
            .signed_by(&leaf_key, &ca_issuer)
            .map_err(|e| SimError::Tls(format!("leaf sign failed: {e}")))?;

        Ok(Self {
            ca_cert_der: ca_cert.der().to_vec(),
            server_cert_der: leaf_cert.der().to_vec(),
            server_key_der: leaf_key.serialize_der(),
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SmdpSession {
    pub authenticated: bool,
    pub cancelled: bool,
    pub completed: bool,
    pub matching_id: Option<String>,
}

#[derive(Debug)]
pub(crate) struct SmdpInner {
    pub config: SmdpConfig,
    pub sessions: VecDeque<(String, SmdpSession)>,
    pub activation_codes: BTreeMap<String, ActivationCodeState>,
    pub next_tx: u64,
}

impl SmdpInner {
    pub fn new(config: SmdpConfig) -> Self {
        let mut activation_codes = BTreeMap::new();
        if let Some(ids) = &config.allowed_matching_ids {
            for id in ids {
                activation_codes.insert(id.clone(), ActivationCodeState::Released);
            }
        }
        Self {
            config,
            sessions: VecDeque::new(),
            activation_codes,
            next_tx: 1,
        }
    }

    pub fn create_session(&mut self) -> String {
        let tx_id = hex::encode_upper(self.next_tx.to_be_bytes());
        self.next_tx += 1;
        if self.sessions.len() >= MAX_SMDP_SESSIONS {
            self.sessions.pop_front();
        }
        self.sessions.push_back((
            tx_id.clone(),
            SmdpSession {
                authenticated: false,
                cancelled: false,
                completed: false,
                matching_id: None,
            },
        ));
        tx_id
    }

    pub fn get_session(&self, tx_id: &str) -> Option<&SmdpSession> {
        self.sessions
            .iter()
            .rev()
            .find(|(id, _)| id.eq_ignore_ascii_case(tx_id))
            .map(|(_, s)| s)
    }

    pub fn get_session_mut(&mut self, tx_id: &str) -> Option<&mut SmdpSession> {
        self.sessions
            .iter_mut()
            .rev()
            .find(|(id, _)| id.eq_ignore_ascii_case(tx_id))
            .map(|(_, s)| s)
    }

    pub fn set_code_state(&mut self, matching_id: &str, state: ActivationCodeState) {
        self.activation_codes.insert(matching_id.to_string(), state);
    }

    pub fn mark_session_installed(&mut self, tx_id: &str) {
        let matching_id = self.get_session_mut(tx_id).and_then(|sess| {
            sess.completed = true;
            sess.matching_id.clone()
        });
        if let Some(mid) = matching_id {
            self.set_code_state(&mid, ActivationCodeState::Installed);
        }
    }

    pub fn mark_latest_linked_installed(&mut self) {
        let found = self
            .sessions
            .iter_mut()
            .rev()
            .find(|(_, s)| s.authenticated && !s.cancelled && !s.completed)
            .and_then(|(_, s)| {
                s.completed = true;
                s.matching_id.clone()
            });
        if let Some(mid) = found {
            self.set_code_state(&mid, ActivationCodeState::Installed);
        }
    }
}

#[derive(Clone)]
pub struct SmdpAppState {
    pub(crate) inner: Arc<Mutex<SmdpInner>>,
    pub euicc: Arc<Mutex<EuiccState>>,
}

impl SmdpAppState {
    pub fn activation_code_state(&self, matching_id: &str) -> Option<ActivationCodeState> {
        self.inner
            .lock()
            .ok()
            .and_then(|g| g.activation_codes.get(matching_id).copied())
    }
}

pub struct MockSmdp {
    pub addr: SocketAddr,
    pub ca_cert_der: Vec<u8>,
    pub state: SmdpAppState,
    listener: TcpListener,
    acceptor: TlsAcceptor,
    shutdown: Arc<Notify>,
}

impl MockSmdp {
    pub async fn bind(
        addr: SocketAddr,
        config: SmdpConfig,
        euicc: Arc<Mutex<EuiccState>>,
    ) -> Result<Self> {
        if !config.test_ca {
            return Err(SimError::InvalidArg(
                "mock-smdp requires --test-ca (dev/CI ephemeral CA mode only)".to_string(),
            ));
        }

        let bundle = TestCaBundle::generate()?;
        let cert_chain = vec![CertificateDer::from(bundle.server_cert_der.clone())];
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(bundle.server_key_der.clone()));
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut tls_cfg = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| SimError::Tls(format!("rustls protocol setup failed: {e}")))?
            .with_no_client_auth()
            .with_single_cert(cert_chain, key_der)
            .map_err(|e| SimError::Tls(format!("rustls cert config failed: {e}")))?;
        tls_cfg.alpn_protocols = vec![b"http/1.1".to_vec()];

        let listener = TcpListener::bind(addr).await?;
        let local_addr = listener.local_addr()?;

        Ok(Self {
            addr: local_addr,
            ca_cert_der: bundle.ca_cert_der,
            state: SmdpAppState {
                inner: Arc::new(Mutex::new(SmdpInner::new(config))),
                euicc,
            },
            listener,
            acceptor: TlsAcceptor::from(Arc::new(tls_cfg)),
            shutdown: Arc::new(Notify::new()),
        })
    }

    pub fn base_url(&self) -> String {
        format!("https://127.0.0.1:{}", self.addr.port())
    }

    pub fn shutdown_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.shutdown)
    }

    pub async fn run(self) -> Result<()> {
        let router = build_router(self.state.clone());
        loop {
            tokio::select! {
                _ = self.shutdown.notified() => break,
                accepted = self.listener.accept() => {
                    let (tcp, _) = accepted?;
                    let acceptor = self.acceptor.clone();
                    let app = router.clone();
                    tokio::spawn(async move {
                        let Ok(tls_stream) = acceptor.accept(tcp).await else {
                            return;
                        };
                        let io = TokioIo::new(tls_stream);
                        let svc = hyper::service::service_fn(move |req: hyper::Request<Incoming>| {
                            let mut cloned = app.clone();
                            async move { cloned.call(req).await }
                        });
                        let _ = HyperBuilder::new(TokioExecutor::new())
                            .serve_connection(io, svc)
                            .await;
                    });
                }
            }
        }
        Ok(())
    }
}
