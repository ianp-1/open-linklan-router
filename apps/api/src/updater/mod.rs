mod state;

use std::collections::HashSet;
use std::fmt::Display;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ring::digest::{digest as sha256_digest, Context as DigestContext, SHA256};
use ring::signature::{UnparsedPublicKey, ED25519};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex as AsyncMutex, OnceCell, RwLock};

use self::state::{
    load_and_reconcile, ota_state_stamp, rollback_ota_sync, stage_ota_sync, OtaPersistedState,
    OtaStateStamp,
};
use crate::clock::{boottime_secs, now_rfc3339};
use crate::config::{AgentConfig, CliArgs};
use crate::dns::AndroidDnsResolver;
use crate::error::{AppError, AppResult};
use crate::events::EventHub;
use crate::shim_exec::BinRunner;
use crate::types::*;

// Signed A/B OTA is user-managed: no built-in signing keys are shipped in this repository.
// Pass --ota-pubkey <64-hex-chars> and configure ota_base_url (or --ota-url) to enable updates.

pub(crate) fn resolve_manifest_base(
    override_url: Option<&str>,
    cfg_base: &str,
    channel: OtaChannel,
) -> String {
    if let Some(u) = override_url {
        return u.trim_end_matches('/').to_string();
    }
    let base = cfg_base.trim().trim_end_matches('/');
    if base.is_empty() {
        return String::new();
    }
    if base.ends_with("/stable") || base.ends_with("/beta") || base.ends_with("/latest/download") {
        base.to_string()
    } else {
        format!("{base}/{}", channel.as_str())
    }
}

fn err_int<E: Display>(ctx: &str) -> impl Fn(E) -> AppError + '_ {
    move |e| AppError::internal(format!("{ctx}: {e}"))
}

pub(crate) fn download_percent(bytes_downloaded: u64, total_bytes: u64) -> u8 {
    if total_bytes == 0 {
        return 5;
    }
    let ratio = bytes_downloaded.min(total_bytes).saturating_mul(77) / total_bytes;
    (5 + ratio).min(82) as u8
}

pub(crate) fn trial_percent(timeout_s: u64, remaining_s: u64) -> u8 {
    if timeout_s == 0 {
        return 99;
    }
    let elapsed = timeout_s.saturating_sub(remaining_s.min(timeout_s));
    (94 + elapsed.saturating_mul(5) / timeout_s).min(99) as u8
}

fn ota_progress(
    phase: OtaProgressPhase,
    percent: u8,
    bytes_downloaded: u64,
    total_bytes: u64,
    target_version: Option<String>,
    detail: impl Into<String>,
) -> OtaProgress {
    OtaProgress {
        phase,
        percent,
        bytes_downloaded,
        total_bytes,
        target_version,
        detail: Some(detail.into()),
    }
}

struct ProgressResetGuard {
    slot: Arc<std::sync::RwLock<Option<OtaProgress>>>,
    armed: bool,
}

impl ProgressResetGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ProgressResetGuard {
    fn drop(&mut self) {
        if self.armed {
            *self.slot.write().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
}

pub struct OtaUpdater {
    data_dir: PathBuf,
    runner: BinRunner,
    ota_url_override: Option<String>,
    ota_pubkey_override: Option<[u8; 32]>,
    ca_der: Option<PathBuf>,
    trial_timeout_s: u64,
    start_boottime_s: u64,
    config: Arc<RwLock<AgentConfig>>,
    events: Arc<EventHub>,
    apply_lock: Arc<AsyncMutex<()>>,
    used_idem_keys: Arc<Mutex<HashSet<String>>>,
    state_cache: Arc<std::sync::RwLock<Option<(OtaStateStamp, OtaPersistedState)>>>,
    live_progress: Arc<std::sync::RwLock<Option<OtaProgress>>>,
    custom_http_client: Arc<OnceCell<reqwest::Client>>,
}

impl OtaUpdater {
    pub fn new(args: &CliArgs, config: Arc<RwLock<AgentConfig>>, events: Arc<EventHub>) -> Self {
        let ota_pubkey_override = args
            .ota_pubkey
            .as_deref()
            .and_then(|s| hex::decode(s.trim()).ok())
            .and_then(|b| b.try_into().ok());
        Self {
            data_dir: args.data_dir.clone(),
            runner: BinRunner::new(&args.bin_dir),
            ota_url_override: args.ota_url.clone(),
            ota_pubkey_override,
            ca_der: args.ca_der.clone(),
            trial_timeout_s: args.trial_timeout_s,
            start_boottime_s: boottime_secs(),
            config,
            events,
            apply_lock: Arc::new(AsyncMutex::new(())),
            used_idem_keys: Arc::new(Mutex::new(HashSet::new())),
            state_cache: Arc::new(std::sync::RwLock::new(None)),
            live_progress: Arc::new(std::sync::RwLock::new(None)),
            custom_http_client: Arc::new(OnceCell::new()),
        }
    }

    async fn http_client(&self) -> AppResult<reqwest::Client> {
        let Some(ca) = &self.ca_der else {
            return Ok(crate::config::shared_http_client(&self.runner));
        };
        let ca = ca.clone();
        let runner = self.runner.clone();
        self.custom_http_client
            .get_or_try_init(|| async move {
                crate::config::ensure_ring_tls();
                let der = tokio::task::spawn_blocking(move || fs::read(ca))
                    .await
                    .map_err(err_int("read ca join"))??;
                let mut roots = crate::config::shared_root_cert_store().clone();
                roots
                    .add(rustls_pki_types::CertificateDer::from(der))
                    .map_err(|e| AppError::bad_request(format!("invalid ca_der: {e}")))?;
                let mut tls_cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
                    crate::config::ring_crypto_provider(),
                ))
                .with_safe_default_protocol_versions()
                .map_err(err_int("rustls versions"))?
                .with_root_certificates(roots)
                .with_no_client_auth();
                tls_cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
                let resolver = AndroidDnsResolver::lazy(runner);
                reqwest::Client::builder()
                    .use_preconfigured_tls(tls_cfg)
                    .dns_resolver(resolver.into_arc())
                    .timeout(Duration::from_secs(60))
                    .build()
                    .map_err(err_int("http client init"))
            })
            .await
            .cloned()
    }

    fn verify_manifest(&self, manifest_bytes: &[u8], sig_bytes: &[u8]) -> AppResult<OtaManifest> {
        let m: OtaManifest = serde_json::from_slice(manifest_bytes)
            .map_err(|e| AppError::bad_request(format!("invalid manifest json: {e}")))?;
        if m.schema != 1 {
            return Err(AppError::bad_request("unsupported manifest schema"));
        }
        let pk = match self.ota_pubkey_override {
            Some(pk) => pk.to_vec(),
            None => {
                return Err(AppError::bad_request(
                    "OTA public key is not configured (pass --ota-pubkey to enable self-managed OTA)",
                ));
            }
        };
        if pk.len() != 32 || pk.iter().all(|&b| b == 0) {
            return Err(AppError::bad_request("invalid Ed25519 public key"));
        }
        UnparsedPublicKey::new(&ED25519, &pk)
            .verify(manifest_bytes, sig_bytes)
            .map_err(|_| AppError::forbidden("manifest Ed25519 signature verification failed"))?;
        Ok(m)
    }

    async fn fetch_and_verify_manifest_opt(
        &self,
        expected: OtaChannel,
    ) -> AppResult<Option<OtaManifest>> {
        let cfg_base = self.config.read().await.ota_base_url.clone();
        let base = resolve_manifest_base(self.ota_url_override.as_deref(), &cfg_base, expected);
        if base.is_empty() {
            return Ok(None);
        }
        let c = self.http_client().await?;
        let manifest_url = format!("{base}/manifest.v1.json");
        let Some(manifest_resp) = http_get_opt(&c, &manifest_url).await? else {
            return Ok(None);
        };
        let mb = manifest_resp.bytes().await.map_err(err_int("manifest"))?;
        let sig_url = format!("{base}/manifest.v1.json.sig");
        let Some(sig_resp) = http_get_opt(&c, &sig_url).await? else {
            return Ok(None);
        };
        let sb = sig_resp.bytes().await.map_err(err_int("sig"))?;
        let m = self.verify_manifest(&mb, &sb)?;
        if m.channel != expected {
            return Err(AppError::bad_request(format!(
                "manifest channel mismatch: got {}",
                m.channel.as_str()
            )));
        }
        Ok(Some(m))
    }

    async fn fetch_and_verify_manifest(&self, expected: OtaChannel) -> AppResult<OtaManifest> {
        self.fetch_and_verify_manifest_opt(expected)
            .await?
            .ok_or_else(|| {
                AppError::not_found(format!(
                    "no OTA release published on {} channel",
                    expected.as_str()
                ))
            })
    }

    fn invalidate_state_cache(&self) {
        *self.state_cache.write().unwrap_or_else(|e| e.into_inner()) = None;
    }

    async fn load_persisted_state(&self) -> AppResult<OtaPersistedState> {
        let dir = self.data_dir.clone();
        let cache = Arc::clone(&self.state_cache);
        tokio::task::spawn_blocking(move || {
            let stamp = ota_state_stamp(&dir);
            if let Some(hit) = cache
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .filter(|(s, _)| *s == stamp)
                .map(|(_, ps)| ps.clone())
            {
                return hit;
            }
            let ps = load_and_reconcile(&dir);
            let new_stamp = ota_state_stamp(&dir);
            *cache.write().unwrap_or_else(|e| e.into_inner()) = Some((new_stamp, ps.clone()));
            ps
        })
        .await
        .map_err(err_int("ota status join"))
    }

    fn effective_progress(&self, st: &OtaStatus) -> Option<OtaProgress> {
        if let Some(p) = self
            .live_progress
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return Some(p);
        }
        st.trial_active.then(|| {
            ota_progress(
                OtaProgressPhase::VerifyingBoot,
                trial_percent(self.trial_timeout_s, st.trial_seconds_remaining),
                0,
                0,
                st.pending_version.clone(),
                format!(
                    "Verifying update ({}s remaining)",
                    st.trial_seconds_remaining
                ),
            )
        })
    }

    fn publish_ota_state(&self, st: &OtaStatus, progress: Option<OtaProgress>) {
        self.events.publish(SseEvent::OtaState(SseOtaStateData {
            timestamp: now_rfc3339(),
            active_slot: st.active_slot.clone(),
            trial_slot: st.trial_slot.clone(),
            channel: st.channel,
            trial_active: st.trial_active,
            trial_attempts: st.trial_attempts,
            trial_seconds_remaining: st.trial_seconds_remaining,
            trial_status: st.trial_status,
            pending_version: st.pending_version.clone(),
            last_rollback_reason: st.last_rollback_reason.clone(),
            progress,
        }));
    }

    fn set_and_publish_progress(&self, st: &OtaStatus, progress: Option<OtaProgress>) {
        *self
            .live_progress
            .write()
            .unwrap_or_else(|e| e.into_inner()) = progress.clone();
        self.publish_ota_state(st, progress);
    }

    fn compute_status_sync(&self, channel: OtaChannel) -> OtaStatus {
        let ps = load_and_reconcile(&self.data_dir);
        let stamp = ota_state_stamp(&self.data_dir);
        *self.state_cache.write().unwrap_or_else(|e| e.into_inner()) = Some((stamp, ps.clone()));
        let mut s =
            build_status_from_state(ps, channel, self.trial_timeout_s, self.start_boottime_s);
        s.progress = self.effective_progress(&s);
        s
    }

    async fn compute_status(&self, channel: OtaChannel) -> AppResult<OtaStatus> {
        let ps = self.load_persisted_state().await?;
        let mut s =
            build_status_from_state(ps, channel, self.trial_timeout_s, self.start_boottime_s);
        s.progress = self.effective_progress(&s);
        Ok(s)
    }

    fn finish_ota_mutation(&self, ch: OtaChannel) -> OtaStatus {
        self.invalidate_state_cache();
        let s = self.compute_status_sync(ch);
        self.publish_ota_state(&s, s.progress.clone());
        s
    }

    async fn download_and_stage(
        &self,
        st: &OtaStatus,
        manifest: &OtaManifest,
        target: &str,
    ) -> AppResult<()> {
        let total_bytes = manifest.binary_size as u64;
        self.set_and_publish_progress(
            st,
            Some(ota_progress(
                OtaProgressPhase::Downloading,
                5,
                0,
                total_bytes,
                Some(manifest.version.clone()),
                "Downloading firmware",
            )),
        );
        let slot_dir = self.data_dir.join("slots").join(target);
        let (tmp, fin) = (
            slot_dir.join("linklan-agent.tmp"),
            slot_dir.join("linklan-agent"),
        );
        let mut resp = http_get(&self.http_client().await?, &manifest.download_url).await?;
        tokio::fs::create_dir_all(&slot_dir).await?;
        let dl: AppResult<()> = async {
            let mut file = tokio::fs::File::create(&tmp).await?;
            let (mut hasher, mut total, mut last_bytes) =
                (DigestContext::new(&SHA256), 0usize, 0usize);
            let mut last_emit = std::time::Instant::now();
            while let Some(chunk) = resp.chunk().await.map_err(err_int("chunk"))? {
                total = total.saturating_add(chunk.len());
                if total > manifest.binary_size {
                    return Err(AppError::bad_request("binary exceeds manifest binary_size"));
                }
                hasher.update(&chunk);
                file.write_all(&chunk).await?;
                if total.saturating_sub(last_bytes) >= 131_072
                    || last_emit.elapsed() >= Duration::from_millis(150)
                {
                    let dl_bytes = total as u64;
                    self.set_and_publish_progress(
                        st,
                        Some(ota_progress(
                            OtaProgressPhase::Downloading,
                            download_percent(dl_bytes, total_bytes),
                            dl_bytes,
                            total_bytes,
                            Some(manifest.version.clone()),
                            "Downloading firmware",
                        )),
                    );
                    last_bytes = total;
                    last_emit = std::time::Instant::now();
                }
            }
            self.set_and_publish_progress(
                st,
                Some(ota_progress(
                    OtaProgressPhase::Verifying,
                    86,
                    total as u64,
                    total_bytes,
                    Some(manifest.version.clone()),
                    "Verifying SHA-256 and staging slot",
                )),
            );
            if total != manifest.binary_size
                || hex::encode(hasher.finish().as_ref()) != manifest.binary_sha256
            {
                return Err(AppError::bad_request("binary size or sha256 mismatch"));
            }
            file.sync_all().await?;
            Ok(())
        }
        .await;
        if let Err(e) = dl {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
        let (dir, tgt, ver, seq, min_s) = (
            self.data_dir.clone(),
            target.to_string(),
            manifest.version.clone(),
            manifest.build_seq,
            manifest.min_boot_stub_version,
        );
        tokio::task::spawn_blocking(move || {
            stage_ota_sync(&dir, &tmp, &fin, &tgt, &ver, seq, min_s)
        })
        .await
        .map_err(err_int("ota finalize"))?
    }

    pub async fn check_ota(&self, req: OtaCheckRequest) -> AppResult<OtaCheckResponse> {
        let ch = req.channel.unwrap_or(self.config.read().await.ota_channel);
        self.invalidate_state_cache();
        let st = self.compute_status(ch).await?;
        let (avail, compat, latest, message) = if let Some(m) =
            self.fetch_and_verify_manifest_opt(ch).await?
        {
            let compat = m.min_boot_stub_version <= st.boot_stub_version;
            let mut avail = m.build_seq > st.current_build_seq;
            let mut same_binary = false;
            if avail {
                let bin_path = self
                    .data_dir
                    .join("slots")
                    .join(&st.active_slot)
                    .join("linklan-agent");
                if let Ok(Ok(bytes)) = tokio::task::spawn_blocking(move || fs::read(bin_path)).await
                {
                    same_binary = hex::encode(sha256_digest(&SHA256, &bytes).as_ref())
                        .eq_ignore_ascii_case(&m.binary_sha256);
                    if same_binary {
                        avail = false;
                    }
                }
            }
            let msg = if !compat {
                format!("boot-stub v{} required", m.min_boot_stub_version)
            } else if avail {
                format!("update available: {} ({})", m.version, m.build_seq)
            } else if same_binary {
                "already running latest binary".into()
            } else {
                "already on latest version".into()
            };
            (avail, compat, Some(m), msg)
        } else {
            (
                false,
                true,
                None,
                format!("no release published on {} channel", ch.as_str()),
            )
        };
        Ok(OtaCheckResponse {
            update_available: avail,
            current_version: st.current_version,
            current_build_seq: st.current_build_seq,
            latest_manifest: latest,
            boot_stub_compatible: compat,
            message,
        })
    }

    pub async fn apply_ota(
        &self,
        req: OtaApplyRequest,
        idem_key: Option<&str>,
    ) -> AppResult<OtaStatus> {
        let idem = idem_key.map(str::to_string);
        let _g = self
            .apply_lock
            .try_lock()
            .map_err(|_| AppError::conflict("OTA apply busy"))?;
        let dup = idem
            .as_ref()
            .is_some_and(|k| self.used_idem_keys.lock().is_ok_and(|g| g.contains(k)));
        if dup {
            return Err(AppError::conflict("duplicate Idempotency-Key"));
        }
        let ch = req.channel.unwrap_or(self.config.read().await.ota_channel);
        self.invalidate_state_cache();
        let st = self.compute_status(ch).await?;
        if st.trial_slot.is_some() {
            return Err(AppError::conflict("OTA trial already pending"));
        }
        let mut reset_guard = ProgressResetGuard {
            slot: Arc::clone(&self.live_progress),
            armed: true,
        };
        let res = self.run_apply_ota(&st, ch, &req).await;
        match res {
            Ok(m) => {
                reset_guard.disarm();
                if let Some(key) = idem {
                    if let Ok(mut g) = self.used_idem_keys.lock() {
                        g.insert(key);
                    }
                }
                *self
                    .live_progress
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = Some(ota_progress(
                    OtaProgressPhase::Restarting,
                    94,
                    m.binary_size as u64,
                    m.binary_size as u64,
                    Some(m.version),
                    "Restarting into new slot",
                ));
                Ok(self.finish_ota_mutation(ch))
            }
            Err(e) => {
                self.set_and_publish_progress(
                    &st,
                    Some(ota_progress(
                        OtaProgressPhase::Failed,
                        0,
                        0,
                        0,
                        req.version.clone(),
                        e.to_string(),
                    )),
                );
                Err(e)
            }
        }
    }

    async fn run_apply_ota(
        &self,
        st: &OtaStatus,
        ch: OtaChannel,
        req: &OtaApplyRequest,
    ) -> AppResult<OtaManifest> {
        self.set_and_publish_progress(
            st,
            Some(ota_progress(
                OtaProgressPhase::Checking,
                3,
                0,
                0,
                req.version.clone(),
                "Verifying signed manifest",
            )),
        );
        let m = self.fetch_and_verify_manifest(ch).await?;
        if m.build_seq <= st.current_build_seq {
            return Err(AppError::bad_request("anti-rollback rejected build_seq"));
        }
        if m.min_boot_stub_version > st.boot_stub_version {
            return Err(AppError::conflict("boot-stub update required"));
        }
        if req.version.as_ref().is_some_and(|v| v != &m.version)
            || req.build_seq.is_some_and(|s| s != m.build_seq)
        {
            return Err(AppError::bad_request("request does not match manifest"));
        }
        let tgt = if st.active_slot == "a" { "b" } else { "a" };
        self.download_and_stage(st, &m, tgt).await?;
        Ok(m)
    }

    pub async fn rollback_ota(&self) -> AppResult<OtaStatus> {
        let _g = self
            .apply_lock
            .try_lock()
            .map_err(|_| AppError::conflict("OTA operation busy"))?;
        let ch = self.config.read().await.ota_channel;
        self.invalidate_state_cache();
        let st = self.compute_status(ch).await?;
        let other = if st.active_slot == "a" { "b" } else { "a" };
        let alt = self.data_dir.join(format!("slots/{other}/linklan-agent"));
        if st.trial_slot.is_none() && !alt.is_file() {
            return Err(AppError::conflict("no alternate slot binary available"));
        }
        let dir = self.data_dir.clone();
        tokio::task::spawn_blocking(move || rollback_ota_sync(&dir))
            .await
            .map_err(err_int("rollback task"))??;
        Ok(self.finish_ota_mutation(ch))
    }

    pub async fn get_ota_status(&self) -> AppResult<OtaStatus> {
        self.compute_status(self.config.read().await.ota_channel)
            .await
    }

    pub async fn health_slot_info(&self) -> (String, String, u64, bool, u64, Option<String>) {
        let ch = self.config.read().await.ota_channel;
        let s = self
            .compute_status(ch)
            .await
            .unwrap_or_else(|_| self.compute_status_sync(ch));
        (
            s.active_slot,
            s.current_version,
            s.current_build_seq,
            s.trial_active,
            s.trial_seconds_remaining,
            s.last_rollback_reason,
        )
    }
}

async fn http_get_opt(client: &reqwest::Client, url: &str) -> AppResult<Option<reqwest::Response>> {
    let r = client
        .get(url)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(err_int("fetch"))?;
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !r.status().is_success() {
        return Err(AppError::internal(format!("GET {url} -> {}", r.status())));
    }
    Ok(Some(r))
}

async fn http_get(client: &reqwest::Client, url: &str) -> AppResult<reqwest::Response> {
    http_get_opt(client, url)
        .await?
        .ok_or_else(|| AppError::internal(format!("GET {url} -> 404 Not Found")))
}

fn build_status_from_state(
    ps: OtaPersistedState,
    channel: OtaChannel,
    trial_timeout_s: u64,
    start_boottime_s: u64,
) -> OtaStatus {
    let active = ps.trial_slot.is_some();
    let rem = if active {
        trial_timeout_s.saturating_sub(boottime_secs().saturating_sub(start_boottime_s))
    } else {
        0
    };
    let ts = if active {
        OtaTrialStatus::Running
    } else if ps.last_rollback_reason.is_some() {
        OtaTrialStatus::RolledBack
    } else {
        OtaTrialStatus::Idle
    };
    OtaStatus {
        slot_a_version: ps.slot_a_version,
        slot_b_version: ps.slot_b_version,
        active_slot: ps.active_slot,
        trial_slot: ps.trial_slot,
        channel,
        current_version: ps.current_version,
        current_build_seq: ps.current_build_seq,
        pending_version: active.then_some(ps.pending_version).flatten(),
        trial_active: active,
        trial_attempts: ps.trial_attempts,
        trial_seconds_remaining: rem,
        trial_status: ts,
        boot_stub_version: ps.boot_stub_version,
        min_boot_stub_version: ps.min_boot_stub_version,
        boot_stub_update_required: ps.boot_stub_version < ps.min_boot_stub_version,
        last_rollback_reason: ps.last_rollback_reason,
        progress: None,
    }
}

#[cfg(test)]
mod tests;
