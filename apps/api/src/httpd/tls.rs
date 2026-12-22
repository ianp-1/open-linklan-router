use std::fmt;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use axum::extract::ConnectInfo;
use axum::Router;
use hyper::body::Incoming;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as HyperBuilder;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tower_service::Service;

use crate::config::{ring_crypto_provider, CliArgs};
use crate::error::{AppError, AppResult};
use crate::lifecycle::ShutdownSignal;
use crate::redact::LogRing;
use crate::state::AppState;

pub const DEFAULT_TLS_PORT: u16 = 443;
const CERT_RELOAD_CHECK_INTERVAL: Duration = Duration::from_secs(30);
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

type FileStamp = Option<(Option<SystemTime>, u64)>;

fn file_stamp(path: &Path) -> FileStamp {
    fs::metadata(path)
        .ok()
        .map(|meta| (meta.modified().ok(), meta.len()))
}

pub fn cert_paths(data_dir: &Path) -> (PathBuf, PathBuf) {
    let certs_dir = data_dir.join("certs");
    (
        certs_dir.join("fullchain.pem"),
        certs_dir.join("privkey.pem"),
    )
}

fn load_certified_key(cert_path: &Path, key_path: &Path) -> AppResult<Arc<CertifiedKey>> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert_path)
        .map_err(|e| AppError::internal(format!("open TLS cert {}: {e}", cert_path.display())))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| AppError::internal(format!("parse TLS cert {}: {e}", cert_path.display())))?;
    if certs.is_empty() {
        return Err(AppError::internal(format!(
            "TLS cert file {} contains no certificates",
            cert_path.display()
        )));
    }
    let key = PrivateKeyDer::from_pem_file(key_path)
        .map_err(|e| AppError::internal(format!("parse TLS key {}: {e}", key_path.display())))?;
    let signing_key = rustls::crypto::ring::sign::any_supported_type(&key).map_err(|e| {
        AppError::internal(format!("load TLS signing key {}: {e}", key_path.display()))
    })?;
    Ok(Arc::new(CertifiedKey::new(certs, signing_key)))
}

struct CachedCert {
    certified_key: Arc<CertifiedKey>,
    cert_stamp: FileStamp,
    key_stamp: FileStamp,
    last_checked: Instant,
}

pub struct ReloadingCertResolver {
    cert_path: PathBuf,
    key_path: PathBuf,
    check_interval: Duration,
    state: Mutex<CachedCert>,
}

impl fmt::Debug for ReloadingCertResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReloadingCertResolver")
            .field("cert_path", &self.cert_path)
            .field("key_path", &self.key_path)
            .finish()
    }
}

impl ReloadingCertResolver {
    pub fn new(cert_path: PathBuf, key_path: PathBuf) -> AppResult<Self> {
        Self::with_check_interval(cert_path, key_path, CERT_RELOAD_CHECK_INTERVAL)
    }

    pub fn with_check_interval(
        cert_path: PathBuf,
        key_path: PathBuf,
        check_interval: Duration,
    ) -> AppResult<Self> {
        let cert_stamp = file_stamp(&cert_path);
        let key_stamp = file_stamp(&key_path);
        let certified_key = load_certified_key(&cert_path, &key_path)?;
        Ok(Self {
            cert_path,
            key_path,
            check_interval,
            state: Mutex::new(CachedCert {
                certified_key,
                cert_stamp,
                key_stamp,
                last_checked: Instant::now(),
            }),
        })
    }

    fn resolve_current(&self) -> Arc<CertifiedKey> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if now.saturating_duration_since(guard.last_checked) >= self.check_interval {
            guard.last_checked = now;
            let new_cert_stamp = file_stamp(&self.cert_path);
            let new_key_stamp = file_stamp(&self.key_path);
            if new_cert_stamp != guard.cert_stamp || new_key_stamp != guard.key_stamp {
                match load_certified_key(&self.cert_path, &self.key_path) {
                    Ok(updated) => {
                        guard.certified_key = updated;
                        guard.cert_stamp = new_cert_stamp;
                        guard.key_stamp = new_key_stamp;
                        tracing::info!(
                            cert = %self.cert_path.display(),
                            "reloaded TLS certificate from disk"
                        );
                    }
                    Err(err) => {
                        tracing::warn!(
                            "TLS certificate reload failed; keeping previous valid certificate: {err}"
                        );
                    }
                }
            }
        }
        Arc::clone(&guard.certified_key)
    }
}

impl ResolvesServerCert for ReloadingCertResolver {
    fn resolve(&self, _client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.resolve_current())
    }
}

pub struct TlsBinding {
    pub addr: SocketAddr,
    pub explicit: bool,
    pub acceptor: TlsAcceptor,
}

pub fn build_tls_acceptor(resolver: Arc<ReloadingCertResolver>) -> AppResult<TlsAcceptor> {
    let provider = Arc::new(ring_crypto_provider());
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| AppError::internal(format!("rustls protocol versions: {e}")))?
        .with_no_client_auth()
        .with_cert_resolver(resolver);
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(cfg)))
}

pub fn resolve_tls_config(args: &CliArgs) -> AppResult<Option<TlsBinding>> {
    let (cert_path, key_path) = cert_paths(&args.data_dir);
    let certs_present = cert_path.is_file() && key_path.is_file();
    let (addr, explicit) = match args.tls_listen {
        Some(addr) => {
            if !certs_present {
                return Err(AppError::internal(format!(
                    "TLS listener requested on {addr} but cert/key missing ({}, {})",
                    cert_path.display(),
                    key_path.display()
                )));
            }
            (addr, true)
        }
        None => {
            if !certs_present || args.listen.port() == 0 {
                return Ok(None);
            }
            (
                SocketAddr::from((Ipv4Addr::UNSPECIFIED, DEFAULT_TLS_PORT)),
                false,
            )
        }
    };
    let resolver = Arc::new(ReloadingCertResolver::new(cert_path, key_path)?);
    let acceptor = build_tls_acceptor(resolver)?;
    Ok(Some(TlsBinding {
        addr,
        explicit,
        acceptor,
    }))
}

pub async fn maybe_spawn_tls(
    app: &AppState,
    router: Router,
    shutdown: ShutdownSignal,
) -> AppResult<Option<JoinHandle<()>>> {
    let binding = match resolve_tls_config(&app.args) {
        Ok(Some(b)) => b,
        Ok(None) => return Ok(None),
        Err(err) if app.args.tls_listen.is_none() => {
            tracing::warn!("auto-TLS disabled; failed to load certs: {err}");
            app.logs
                .push("WARN", "tls", &format!("auto-TLS disabled: {err}"));
            return Ok(None);
        }
        Err(err) => return Err(err),
    };
    match TcpListener::bind(binding.addr).await {
        Ok(listener) => {
            let logs = app.logs.clone();
            Ok(Some(tokio::spawn(async move {
                serve_tls_on_listener(listener, binding.acceptor, router, shutdown, logs).await;
            })))
        }
        Err(err) if !binding.explicit => {
            tracing::warn!(
                "auto-TLS bind {} failed ({err}); continuing with plain HTTP only",
                binding.addr
            );
            app.logs.push(
                "WARN",
                "tls",
                &format!(
                    "auto-TLS bind {} failed ({err}); continuing with plain HTTP",
                    binding.addr
                ),
            );
            Ok(None)
        }
        Err(err) => Err(AppError::internal(format!(
            "bind TLS {} failed: {err}",
            binding.addr
        ))),
    }
}

pub async fn serve_tls_on_listener(
    listener: TcpListener,
    acceptor: TlsAcceptor,
    router: Router,
    mut shutdown: ShutdownSignal,
    logs: LogRing,
) {
    let bind_desc = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| "unknown".to_string());
    tracing::info!("HTTPS listener active on {bind_desc} (ALPN h2, http/1.1)");
    logs.push(
        "INFO",
        "tls",
        &format!("HTTPS listener active on {bind_desc}"),
    );

    loop {
        let accepted = tokio::select! {
            _ = shutdown.wait() => break,
            res = listener.accept() => res,
        };
        let (tcp_stream, peer_addr) = match accepted {
            Ok(pair) => pair,
            Err(err) => {
                tracing::warn!("TLS accept error on {bind_desc}: {err}");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let _ = tcp_stream.set_nodelay(true);
        let acceptor = acceptor.clone();
        let router = router.clone();
        tokio::spawn(async move {
            let tls_stream = match tokio::time::timeout(
                TLS_HANDSHAKE_TIMEOUT,
                acceptor.accept(tcp_stream),
            )
            .await
            {
                Ok(Ok(stream)) => stream,
                Ok(Err(err)) => {
                    tracing::debug!("TLS handshake failed from {peer_addr}: {err}");
                    return;
                }
                Err(_) => {
                    tracing::debug!("TLS handshake timed out from {peer_addr}");
                    return;
                }
            };
            let io = TokioIo::new(tls_stream);
            let svc = hyper::service::service_fn(move |mut req: hyper::Request<Incoming>| {
                req.extensions_mut().insert(ConnectInfo(peer_addr));
                let mut app = router.clone();
                async move { app.call(req).await }
            });
            if let Err(err) = HyperBuilder::new(TokioExecutor::new())
                .serve_connection_with_upgrades(io, svc)
                .await
            {
                tracing::debug!("TLS connection closed ({peer_addr}): {err}");
            }
        });
    }
}

#[cfg(test)]
#[path = "tls_tests.rs"]
mod tests;
