use std::collections::HashMap;
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::SystemTime;

use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};
use rand::rngs::SysRng;
use rand::TryRng;
use ring::digest::{digest as sha256_digest, SHA256};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

use crate::clock::{boottime_secs, now_rfc3339};
use crate::config::write_json_atomic_sync;
use crate::error::{AppError, AppResult};
use crate::state::AuthTokens;
use crate::types::TokenScope;

use super::sessions::SessionStore;

const RATE_LIMIT_MAX_FAILURES: u32 = 5;
const RATE_LIMIT_WINDOW_SECS: u64 = 60;
const MAX_LOGIN_FAILURE_ENTRIES: usize = 256;
const TOKEN_TOUCH_FLUSH_INTERVAL_SECS: u64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredAuthFile {
    pub password_hash: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredTokenRecord {
    pub id: String,
    pub label: String,
    pub token_prefix: String,
    pub token_hash_hex: String,
    #[serde(default)]
    pub scope: TokenScope,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub expires_boottime_s: Option<u64>,
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct StoredTokensFile {
    pub tokens: Vec<StoredTokenRecord>,
}

#[derive(Debug, Clone)]
struct LoginFailureState {
    count: u32,
    window_start_s: u64,
}

pub(super) type FileStamp = (SystemTime, u64, u64);

type TokensCacheEntry = (Option<FileStamp>, StoredTokensFile);

pub struct AuthManager {
    data_dir: PathBuf,
    pub(crate) argon_sem: Arc<Semaphore>,
    pub(crate) auth_lock: Arc<AsyncMutex<()>>,
    pub(crate) tokens_lock: Arc<AsyncMutex<()>>,
    pub(crate) sessions: SessionStore,
    login_failures: Mutex<HashMap<IpAddr, LoginFailureState>>,
    last_used_cache: Mutex<HashMap<String, (String, u64)>>,
    tokens_cache: RwLock<Option<TokensCacheEntry>>,
    password_configured: AtomicBool,
    pub loopback_tokens: Arc<AuthTokens>,
}

impl AuthManager {
    pub fn new(data_dir: &Path, loopback_tokens: Arc<AuthTokens>) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            argon_sem: Arc::new(Semaphore::new(1)),
            auth_lock: Arc::new(AsyncMutex::new(())),
            tokens_lock: Arc::new(AsyncMutex::new(())),
            sessions: SessionStore::new(data_dir),
            login_failures: Mutex::new(HashMap::new()),
            last_used_cache: Mutex::new(HashMap::new()),
            tokens_cache: RwLock::new(None),
            password_configured: AtomicBool::new(false),
            loopback_tokens,
        }
    }

    pub(crate) fn auth_path(&self) -> PathBuf {
        self.data_dir.join("state/auth.json")
    }

    pub(crate) fn mark_password_configured(&self) {
        self.password_configured.store(true, Ordering::Release);
    }

    pub(crate) fn clear_password_configured(&self) {
        self.password_configured.store(false, Ordering::Release);
    }

    pub(crate) async fn is_password_configured(&self) -> bool {
        let path = self.auth_path();
        if self.password_configured.load(Ordering::Acquire) {
            let still_valid = tokio::task::spawn_blocking(move || {
                matches!(read_or_quarantine_auth_sync(&path), Ok(Some(_)))
            })
            .await
            .unwrap_or(false);
            if !still_valid {
                self.password_configured.store(false, Ordering::Release);
            }
            return still_valid;
        }
        let exists = tokio::task::spawn_blocking(move || {
            matches!(read_or_quarantine_auth_sync(&path), Ok(Some(_)))
        })
        .await
        .unwrap_or(false);
        if exists {
            self.password_configured.store(true, Ordering::Release);
        }
        exists
    }

    pub(crate) fn tokens_path(&self) -> PathBuf {
        self.data_dir.join("state/tokens.json")
    }

    pub(crate) async fn read_tokens_async(&self) -> StoredTokensFile {
        let path = self.tokens_path();
        let mut file = tokio::task::spawn_blocking(move || read_tokens_sync(&path))
            .await
            .unwrap_or_default();
        self.prune_last_used_cache(&file);
        if let Ok(cache) = self.last_used_cache.lock() {
            for rec in &mut file.tokens {
                if let Some((ts, _)) = cache.get(&rec.id) {
                    rec.last_used_at = Some(ts.clone());
                }
            }
        }
        file
    }

    fn prune_last_used_cache(&self, file: &StoredTokensFile) {
        let mut cache = self
            .last_used_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !cache.is_empty() {
            cache.retain(|id, _| file.tokens.iter().any(|r| r.id == *id));
        }
    }

    pub(crate) async fn verify_and_touch_bearer(&self, raw_token: &str) -> Option<TokenScope> {
        let candidate_hash = sha256_hex(raw_token.as_bytes());
        let path = self.tokens_path();
        let now_boot = boottime_secs();
        let now_utc = OffsetDateTime::now_utc();
        let now_str = now_rfc3339();

        let stamp = file_stamp_async(&path).await;
        let cached_match = self
            .tokens_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(s, _)| *s == stamp)
            .map(|(_, file)| match_token(file, &candidate_hash, now_boot, now_utc));

        let matched = if let Some(hit) = cached_match {
            hit
        } else {
            let _guard = self.tokens_lock.lock().await;
            let stamp = file_stamp_async(&path).await;
            let rechecked = self
                .tokens_cache
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .filter(|(s, _)| *s == stamp)
                .map(|(_, file)| match_token(file, &candidate_hash, now_boot, now_utc));
            if let Some(hit) = rechecked {
                hit
            } else {
                let read_path = path.clone();
                let Ok((file, new_stamp)) = tokio::task::spawn_blocking(move || {
                    let s = file_stamp_sync(&read_path);
                    (read_tokens_sync(&read_path), s)
                })
                .await
                else {
                    return None;
                };
                let hit = match_token(&file, &candidate_hash, now_boot, now_utc);
                self.prune_last_used_cache(&file);
                *self.tokens_cache.write().unwrap_or_else(|e| e.into_inner()) =
                    Some((new_stamp, file));
                hit
            }
        };

        let (token_id, scope) = matched?;

        let should_flush = {
            let mut cache = self
                .last_used_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let due = cache.get(&token_id).is_none_or(|(_, last_flush)| {
                now_boot.saturating_sub(*last_flush) >= TOKEN_TOUCH_FLUSH_INTERVAL_SECS
            });
            let flush_boot = if due {
                now_boot
            } else {
                cache.get(&token_id).map(|(_, lf)| *lf).unwrap_or(now_boot)
            };
            cache.insert(token_id.clone(), (now_str.clone(), flush_boot));
            due
        };

        if should_flush {
            let _guard = self.tokens_lock.lock().await;
            let stamp = file_stamp_async(&path).await;
            let cached_file = self
                .tokens_cache
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .filter(|(s, _)| *s == stamp)
                .map(|(_, f)| f.clone());
            let mut file = match cached_file {
                Some(f) => f,
                None => {
                    let read_path = path.clone();
                    match tokio::task::spawn_blocking(move || read_tokens_sync(&read_path)).await {
                        Ok(f) => f,
                        Err(_) => return Some(scope),
                    }
                }
            };
            if let Some(rec) = file.tokens.iter_mut().find(|r| r.id == token_id) {
                rec.last_used_at = Some(now_str);
                let write_path = self.tokens_path();
                let updated = file.clone();
                if let Ok(Ok(new_stamp)) = tokio::task::spawn_blocking(move || {
                    write_tokens_sync(&write_path, &file)?;
                    Ok::<_, AppError>(file_stamp_sync(&write_path))
                })
                .await
                {
                    *self.tokens_cache.write().unwrap_or_else(|e| e.into_inner()) =
                        Some((new_stamp, updated));
                }
            }
        }
        Some(scope)
    }

    pub(crate) async fn revoke_token_by_id(&self, id: &str) -> AppResult<bool> {
        let _guard = self.tokens_lock.lock().await;
        let path = self.tokens_path();
        let id_owned = id.to_string();
        let (removed, file, new_stamp) = tokio::task::spawn_blocking(move || -> AppResult<_> {
            let mut file = read_tokens_strict(&path)?;
            let before = file.tokens.len();
            file.tokens.retain(|r| r.id != id_owned);
            let removed = file.tokens.len() != before;
            if removed {
                write_tokens_sync(&path, &file)?;
            }
            let stamp = file_stamp_sync(&path);
            Ok((removed, file, stamp))
        })
        .await
        .map_err(|e| AppError::internal(format!("tokens revoke join: {e}")))??;
        if removed {
            self.prune_last_used_cache(&file);
            *self.tokens_cache.write().unwrap_or_else(|e| e.into_inner()) = Some((new_stamp, file));
        }
        Ok(removed)
    }

    pub(crate) async fn append_token_record(&self, rec: StoredTokenRecord) -> AppResult<()> {
        let _guard = self.tokens_lock.lock().await;
        let path = self.tokens_path();
        let (file, new_stamp) = tokio::task::spawn_blocking(move || -> AppResult<_> {
            let mut file = read_tokens_strict(&path)?;
            file.tokens.push(rec);
            write_tokens_sync(&path, &file)?;
            let stamp = file_stamp_sync(&path);
            Ok((file, stamp))
        })
        .await
        .map_err(|e| AppError::internal(format!("tokens write join: {e}")))??;
        *self.tokens_cache.write().unwrap_or_else(|e| e.into_inner()) = Some((new_stamp, file));
        Ok(())
    }

    pub(crate) fn check_rate_limit(&self, ip: IpAddr) -> AppResult<()> {
        let now = boottime_secs();
        let mut guard = self
            .login_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(e) = guard.get(&ip) {
            if now.saturating_sub(e.window_start_s) < RATE_LIMIT_WINDOW_SECS {
                if e.count >= RATE_LIMIT_MAX_FAILURES {
                    return Err(AppError::RateLimited(
                        "too many failed login attempts".to_string(),
                    ));
                }
            } else {
                guard.remove(&ip);
            }
        }
        Ok(())
    }

    pub(crate) fn record_login_failure(&self, ip: IpAddr) {
        self.record_login_failure_at(ip, boottime_secs());
    }

    pub(crate) fn record_login_failure_at(&self, ip: IpAddr, now: u64) {
        let mut guard = self
            .login_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_LOGIN_FAILURE_ENTRIES || !guard.contains_key(&ip) {
            prune_login_failures(&mut guard, now, ip);
        }
        let e = guard.entry(ip).or_insert(LoginFailureState {
            count: 0,
            window_start_s: now,
        });
        if now.saturating_sub(e.window_start_s) >= RATE_LIMIT_WINDOW_SECS {
            e.count = 1;
            e.window_start_s = now;
        } else {
            e.count = e.count.saturating_add(1);
        }
    }

    #[cfg(test)]
    pub(crate) fn test_map_lens(&self) -> (usize, usize) {
        let failures = self
            .login_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len();
        let last_used = self
            .last_used_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len();
        (failures, last_used)
    }

    pub(crate) fn clear_login_failures(&self, ip: IpAddr) {
        if let Ok(mut guard) = self.login_failures.lock() {
            guard.remove(&ip);
        }
    }
}

fn prune_login_failures(map: &mut HashMap<IpAddr, LoginFailureState>, now: u64, keep: IpAddr) {
    map.retain(|_, v| now.saturating_sub(v.window_start_s) < RATE_LIMIT_WINDOW_SECS);
    while map.len() >= MAX_LOGIN_FAILURE_ENTRIES && !map.contains_key(&keep) {
        let Some(oldest_ip) = map
            .iter()
            .min_by_key(|(_, v)| v.window_start_s)
            .map(|(ip, _)| *ip)
        else {
            break;
        };
        map.remove(&oldest_ip);
    }
}

fn is_token_unexpired(rec: &StoredTokenRecord, now_boot: u64, now_utc: OffsetDateTime) -> bool {
    if rec.expires_boottime_s.is_some_and(|exp| exp <= now_boot) {
        return false;
    }
    if now_utc.year() >= 2025 {
        if let Some(ref exp_str) = rec.expires_at {
            if let Ok(exp_dt) = OffsetDateTime::parse(exp_str, &Rfc3339) {
                if exp_dt <= now_utc {
                    return false;
                }
            }
        }
    }
    true
}

fn meta_ino(meta: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        0
    }
}

pub(super) fn file_stamp_sync(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len(), meta_ino(&meta)))
}

pub(super) async fn file_stamp_async(path: &Path) -> Option<FileStamp> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    Some((meta.modified().ok()?, meta.len(), meta_ino(&meta)))
}

pub(crate) fn read_or_quarantine_auth_sync(path: &Path) -> AppResult<Option<StoredAuthFile>> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(AppError::internal(format!("failed to read auth.json: {e}"))),
    };
    if !bytes.is_empty() {
        if let Ok(stored) = serde_json::from_slice::<StoredAuthFile>(&bytes) {
            if !stored.password_hash.trim().is_empty() {
                return Ok(Some(stored));
            }
        }
    }
    let quarantine = path.with_extension("json.corrupt");
    if let Err(rename_err) = fs::rename(path, &quarantine) {
        let _ = fs::remove_file(path);
        tracing::error!(
            path = %path.display(),
            error = %rename_err,
            "removed corrupt or empty auth.json after quarantine rename failed; setup recovery enabled"
        );
    } else {
        tracing::error!(
            path = %path.display(),
            quarantine = %quarantine.display(),
            "quarantined corrupt or empty auth.json; device returned to unconfigured setup state"
        );
    }
    Ok(None)
}

fn match_token(
    file: &StoredTokensFile,
    candidate_hash: &str,
    now_boot: u64,
    now_utc: OffsetDateTime,
) -> Option<(String, TokenScope)> {
    let mut matched = None;
    for rec in &file.tokens {
        let eq = ct_str_eq(candidate_hash, &rec.token_hash_hex);
        if eq && is_token_unexpired(rec, now_boot, now_utc) {
            matched = Some((rec.id.clone(), rec.scope));
        }
    }
    matched
}

fn read_tokens_sync(path: &Path) -> StoredTokensFile {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn read_tokens_strict(path: &Path) -> AppResult<StoredTokensFile> {
    if !path.exists() {
        return Ok(StoredTokensFile::default());
    }
    let bytes = fs::read(path)
        .map_err(|e| AppError::internal(format!("failed to read tokens.json: {e}")))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| AppError::internal(format!("corrupt tokens.json; refusing to overwrite: {e}")))
}

fn write_tokens_sync(path: &Path, file: &StoredTokensFile) -> AppResult<()> {
    write_json_atomic_sync(path, file, 0o600)
}

pub fn ct_str_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

pub(crate) const PROD_ARGON2_M_COST: u32 = 16_384;
pub(crate) const PROD_ARGON2_T_COST: u32 = 2;
pub(crate) const PROD_ARGON2_P_COST: u32 = 1;

// Process-wide 1-at-a-time gate around Argon2id's 16 MiB working buffer so concurrent
// logins or password updates never stack multiple 16 MiB allocations in RAM.
static ARGON2_SERIALIZE: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) fn argon2_serialize_lock() -> &'static Mutex<()> {
    &ARGON2_SERIALIZE
}

fn argon2_params() -> AppResult<Argon2<'static>> {
    #[cfg(test)]
    let params = Params::new(Params::MIN_M_COST, 1, 1, None)
        .map_err(|e| AppError::internal(format!("argon2 params: {e}")))?;
    #[cfg(not(test))]
    let params = Params::new(
        PROD_ARGON2_M_COST,
        PROD_ARGON2_T_COST,
        PROD_ARGON2_P_COST,
        None,
    )
    .map_err(|e| AppError::internal(format!("argon2 params: {e}")))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

pub(crate) fn hash_password_blocking(password: String) -> AppResult<String> {
    let _serial = ARGON2_SERIALIZE.lock().unwrap_or_else(|e| e.into_inner());
    argon2_params()?
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| AppError::internal(format!("argon2 hash: {e}")))
}

pub(crate) fn verify_password_blocking(password: String, hash_str: String) -> AppResult<bool> {
    let _serial = ARGON2_SERIALIZE.lock().unwrap_or_else(|e| e.into_inner());
    let parsed = PasswordHash::new(&hash_str)
        .map_err(|e| AppError::internal(format!("invalid stored hash: {e}")))?;
    Ok(argon2_params()?
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

pub(crate) fn random_hex(num_bytes: usize) -> String {
    let mut buf = vec![0u8; num_bytes];
    SysRng.try_fill_bytes(&mut buf).expect("OS RNG unavailable");
    hex::encode(buf)
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    hex::encode(sha256_digest(&SHA256, data).as_ref())
}
