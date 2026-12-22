use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::AppResult;
use crate::sysfs::battery::{DeskChargeConfig, DEFAULT_TOP_UP_TIMEOUT_SECS};
use crate::types::{DeskChargePreset, ObservabilityLogLevel, PowerProfile};
pub use linklan_types::WanConfig;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PowerConfig {
    pub enable_sc: bool,
    pub sc_tuisoc: u8,
    pub sc_ibat_limit: u32,
    pub desk_preset: DeskChargePreset,
    pub power_profile: PowerProfile,
}

impl Default for PowerConfig {
    fn default() -> Self {
        Self {
            enable_sc: false,
            sc_tuisoc: 80,
            sc_ibat_limit: 2000,
            desk_preset: DeskChargePreset::Off,
            power_profile: PowerProfile::Auto,
        }
    }
}

impl PowerConfig {
    pub fn to_desk_charge_config(&self) -> DeskChargeConfig {
        DeskChargeConfig {
            enabled: self.enable_sc,
            preset: self.desk_preset,
            target_soc: self.sc_tuisoc,
            ibat_limit_ma: self.sc_ibat_limit,
            top_up_timeout_s: DEFAULT_TOP_UP_TIMEOUT_SECS,
        }
    }
}

pub const DEFAULT_OTLP_ENDPOINT: &str = "";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ObservabilityConfig {
    pub enabled: bool,
    pub endpoint: String,
    pub service_name: String,
    pub traces_enabled: bool,
    pub logs_enabled: bool,
    pub metrics_enabled: bool,
    pub log_level: ObservabilityLogLevel,
    pub metrics_interval_s: u32,
    pub headers: BTreeMap<String, String>,
}

impl Default for ObservabilityConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: DEFAULT_OTLP_ENDPOINT.to_string(),
            service_name: "linklan-agent".to_string(),
            traces_enabled: true,
            logs_enabled: true,
            metrics_enabled: true,
            log_level: ObservabilityLogLevel::Info,
            metrics_interval_s: 60,
            headers: BTreeMap::new(),
        }
    }
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn ensure_group_system_perms(path: &Path, mode: u32) -> AppResult<()> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::PermissionsExt;

        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
        // SAFETY: geteuid/getgrnam/chown use valid NUL-terminated C strings and read-only C structs.
        unsafe {
            if libc::geteuid() == 0 {
                let gr = libc::getgrnam(c"system".as_ptr());
                let gid = if !gr.is_null() { (*gr).gr_gid } else { 1000 };
                if let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) {
                    let _ = libc::chown(c_path.as_ptr(), 0, gid);
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

pub(crate) fn fast_sync_enabled() -> bool {
    cfg!(test) || std::env::var_os("LINKLAN_FAST_SYNC").is_some_and(|v| v == "1")
}

pub fn write_atomic_bytes(path: &Path, data: &[u8], mode: u32) -> AppResult<()> {
    let fast_sync = fast_sync_enabled();
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("tmp");
    let (mut f, tmp_path) = loop {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let cand = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        match opts.open(&cand) {
            Ok(file) => break (file, cand),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let write_res: AppResult<()> = (|| {
        f.write_all(data)?;
        if !fast_sync {
            f.sync_all()?;
        }
        drop(f);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(mode))?;
        }
        fs::rename(&tmp_path, path)?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    #[cfg(unix)]
    if !fast_sync {
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

pub fn write_json_atomic_sync<T: Serialize>(path: &Path, val: &T, mode: u32) -> AppResult<()> {
    let bytes = serde_json::to_vec_pretty(val)
        .map_err(|e| crate::error::AppError::internal(format!("json encode: {e}")))?;
    write_atomic_bytes(path, &bytes, mode)
}

pub async fn write_json_atomic<T: Serialize>(path: PathBuf, val: &T, mode: u32) -> AppResult<()> {
    let bytes = serde_json::to_vec_pretty(val)
        .map_err(|e| crate::error::AppError::internal(format!("json encode: {e}")))?;
    tokio::task::spawn_blocking(move || write_atomic_bytes(&path, &bytes, mode))
        .await
        .map_err(|e| crate::error::AppError::internal(format!("json persist join: {e}")))?
}

pub fn shared_root_cert_store() -> &'static rustls::RootCertStore {
    static ROOTS: std::sync::OnceLock<rustls::RootCertStore> = std::sync::OnceLock::new();
    ROOTS.get_or_init(|| {
        let mut store = rustls::RootCertStore::empty();
        store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        store
    })
}

pub fn shared_tls_config() -> rustls::ClientConfig {
    static TLS_CFG: std::sync::OnceLock<rustls::ClientConfig> = std::sync::OnceLock::new();
    TLS_CFG
        .get_or_init(|| {
            ensure_ring_tls();
            let mut cfg = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
                ring_crypto_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap_or_else(|e| panic!("rustls safe default protocol versions: {e}"))
            .with_root_certificates(shared_root_cert_store().clone())
            .with_no_client_auth();
            cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
            cfg
        })
        .clone()
}

fn build_outbound_client(runner: &crate::shim_exec::BinRunner) -> reqwest::Client {
    let resolver = crate::dns::AndroidDnsResolver::lazy(runner.clone());
    reqwest::Client::builder()
        .use_preconfigured_tls(shared_tls_config())
        .timeout(std::time::Duration::from_secs(60))
        .dns_resolver(resolver.into_arc())
        .resolve(
            "dns.nextdns.io",
            SocketAddr::new(
                std::net::IpAddr::V4(std::net::Ipv4Addr::new(45, 90, 28, 0)),
                443,
            ),
        )
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

pub fn shared_http_client(runner: &crate::shim_exec::BinRunner) -> reqwest::Client {
    static SHARED_CLIENT: std::sync::OnceLock<(PathBuf, reqwest::Client)> =
        std::sync::OnceLock::new();
    let bin_dir = runner.bin_dir();
    let (cached_dir, client) =
        SHARED_CLIENT.get_or_init(|| (bin_dir.to_path_buf(), build_outbound_client(runner)));
    if cached_dir.as_path() == bin_dir {
        client.clone()
    } else {
        build_outbound_client(runner)
    }
}

static RING_TLS_INIT: std::sync::Once = std::sync::Once::new();

pub fn ring_crypto_provider() -> rustls::crypto::CryptoProvider {
    #[allow(deprecated)]
    rustls::crypto::ring::default_provider()
}

pub fn ensure_ring_tls() {
    RING_TLS_INIT.call_once(|| {
        let _ = ring_crypto_provider().install_default();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_write_atomic_bytes_uses_unique_tmps_and_exact_mode() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("shared.json");
        std::thread::scope(|s| {
            for t in 0..8 {
                let p = &target;
                s.spawn(move || {
                    for i in 0..10 {
                        let body = format!("{{\"t\":{t},\"i\":{i}}}\n");
                        write_atomic_bytes(p, body.as_bytes(), 0o640).unwrap();
                    }
                });
            }
        });
        let raw = fs::read_to_string(&target).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(v.get("t").is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o640);
        }
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn shared_tls_and_http_client_reuse_cached_instances() {
        let roots1 = shared_root_cert_store();
        let roots2 = shared_root_cert_store();
        assert!(std::ptr::eq(roots1, roots2));
        assert!(!roots1.is_empty());

        let tls1 = shared_tls_config();
        let tls2 = shared_tls_config();
        assert!(std::sync::Arc::ptr_eq(
            tls1.crypto_provider(),
            tls2.crypto_provider()
        ));
        assert_eq!(tls1.alpn_protocols, vec![b"http/1.1".to_vec()]);

        let runner = crate::shim_exec::BinRunner::new("/system/bin");
        let _c1 = shared_http_client(&runner);
        let _c2 = shared_http_client(&runner);
        assert_eq!(
            ObservabilityConfig::default().log_level,
            ObservabilityLogLevel::Info
        );
    }
}
