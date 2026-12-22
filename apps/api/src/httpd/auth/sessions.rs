use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};

use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use tokio::sync::Mutex as AsyncMutex;

use crate::clock::{boottime_secs, format_rfc3339_millis};
use crate::config::write_json_atomic_sync;
use crate::error::{AppError, AppResult};

use super::store::{
    ct_str_eq, file_stamp_async, file_stamp_sync, random_hex, sha256_hex, FileStamp,
};

pub(crate) const SESSION_COOKIE_NAME: &str = "linklan_session";
pub(crate) const SESSION_TTL_SECS: u64 = 86_400;
pub(crate) const REMEMBER_ME_TTL_SECS: u64 = 30 * 86_400;
const MAX_EPHEMERAL_SESSIONS: usize = 64;
const MAX_REMEMBERED_SESSIONS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionPersistence {
    Ephemeral,
    Remembered,
}

impl SessionPersistence {
    pub(crate) fn from_remember_me(remember_me: bool) -> Self {
        if remember_me {
            Self::Remembered
        } else {
            Self::Ephemeral
        }
    }

    pub(crate) fn ttl_secs(self) -> u64 {
        match self {
            Self::Ephemeral => SESSION_TTL_SECS,
            Self::Remembered => REMEMBER_ME_TTL_SECS,
        }
    }

    pub(crate) fn cookie_max_age(self) -> Option<u64> {
        match self {
            Self::Ephemeral => None,
            Self::Remembered => Some(REMEMBER_ME_TTL_SECS),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredSessionRecord {
    pub token_hash_hex: String,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub expires_boottime_s: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued_boottime_s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct StoredSessionsFile {
    pub sessions: Vec<StoredSessionRecord>,
}

type SessionsCacheEntry = (Option<FileStamp>, StoredSessionsFile);

pub(crate) fn current_boot_id() -> Option<String> {
    static BOOT_ID: OnceLock<Option<String>> = OnceLock::new();
    BOOT_ID
        .get_or_init(|| {
            fs::read_to_string("/proc/sys/kernel/random/boot_id")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .clone()
}

pub(crate) struct SessionStore {
    path: PathBuf,
    sessions_lock: AsyncMutex<()>,
    ephemeral: Mutex<HashMap<String, u64>>,
    remembered_cache: RwLock<Option<SessionsCacheEntry>>,
}

impl SessionStore {
    pub(crate) fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("state/sessions.json"),
            sessions_lock: AsyncMutex::new(()),
            ephemeral: Mutex::new(HashMap::new()),
            remembered_cache: RwLock::new(None),
        }
    }

    pub(crate) async fn issue(&self, persistence: SessionPersistence) -> AppResult<String> {
        let raw = random_hex(32);
        let hash = sha256_hex(raw.as_bytes());
        match persistence {
            SessionPersistence::Ephemeral => {
                let now = boottime_secs();
                let exp = now.saturating_add(SESSION_TTL_SECS);
                let mut guard = self.ephemeral.lock().unwrap_or_else(|e| e.into_inner());
                guard.retain(|_, v| *v > now);
                while guard.len() >= MAX_EPHEMERAL_SESSIONS {
                    let Some(oldest_key) = guard
                        .iter()
                        .min_by_key(|(_, exp_s)| **exp_s)
                        .map(|(k, _)| k.clone())
                    else {
                        break;
                    };
                    guard.remove(&oldest_key);
                }
                guard.insert(hash, exp);
                Ok(raw)
            }
            SessionPersistence::Remembered => {
                let _guard = self.sessions_lock.lock().await;
                let path = self.path.clone();
                let now_boot = boottime_secs();
                let now_utc = OffsetDateTime::now_utc();
                let record = StoredSessionRecord {
                    token_hash_hex: hash,
                    created_at: format_rfc3339_millis(now_utc),
                    expires_at: (now_utc.year() >= 2025).then(|| {
                        format_rfc3339_millis(
                            now_utc + Duration::seconds(REMEMBER_ME_TTL_SECS as i64),
                        )
                    }),
                    expires_boottime_s: now_boot.saturating_add(REMEMBER_ME_TTL_SECS),
                    issued_boottime_s: Some(now_boot),
                    boot_id: current_boot_id(),
                };
                let (file, new_stamp) = tokio::task::spawn_blocking(move || -> AppResult<_> {
                    let mut file = read_sessions_sync(&path);
                    file.sessions
                        .retain(|r| is_session_unexpired(r, now_boot, now_utc));
                    file.sessions.push(record);
                    if file.sessions.len() > MAX_REMEMBERED_SESSIONS {
                        let drop_count = file.sessions.len() - MAX_REMEMBERED_SESSIONS;
                        file.sessions.drain(0..drop_count);
                    }
                    write_json_atomic_sync(&path, &file, 0o600)?;
                    let stamp = file_stamp_sync(&path);
                    Ok((file, stamp))
                })
                .await
                .map_err(|e| AppError::internal(format!("sessions write join: {e}")))??;
                *self
                    .remembered_cache
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = Some((new_stamp, file));
                Ok(raw)
            }
        }
    }

    pub(crate) async fn verify(&self, raw: &str) -> bool {
        let candidate_hash = sha256_hex(raw.as_bytes());
        let now_boot = boottime_secs();
        let in_ephemeral = self
            .ephemeral
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&candidate_hash)
            .is_some_and(|exp| *exp > now_boot);
        if in_ephemeral {
            return true;
        }

        let now_utc = OffsetDateTime::now_utc();
        let stamp = file_stamp_async(&self.path).await;
        if let Some(hit) = self
            .remembered_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(s, _)| *s == stamp)
            .map(|(_, file)| match_session(file, &candidate_hash, now_boot, now_utc))
        {
            return hit;
        }

        let _guard = self.sessions_lock.lock().await;
        let stamp = file_stamp_async(&self.path).await;
        if let Some(hit) = self
            .remembered_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(s, _)| *s == stamp)
            .map(|(_, file)| match_session(file, &candidate_hash, now_boot, now_utc))
        {
            return hit;
        }

        if stamp.is_none() {
            *self
                .remembered_cache
                .write()
                .unwrap_or_else(|e| e.into_inner()) = Some((None, StoredSessionsFile::default()));
            return false;
        }

        let read_path = self.path.clone();
        let Ok((file, new_stamp)) = tokio::task::spawn_blocking(move || {
            let s = file_stamp_sync(&read_path);
            (read_sessions_sync(&read_path), s)
        })
        .await
        else {
            return false;
        };
        let hit = match_session(&file, &candidate_hash, now_boot, now_utc);
        *self
            .remembered_cache
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some((new_stamp, file));
        hit
    }

    pub(crate) async fn revoke(&self, raw: &str) -> AppResult<()> {
        let target_hash = sha256_hex(raw.as_bytes());
        self.ephemeral
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&target_hash);

        let _guard = self.sessions_lock.lock().await;
        let path = self.path.clone();
        let (stamp, file) = tokio::task::spawn_blocking(move || -> AppResult<_> {
            if !path.exists() {
                return Ok((None, StoredSessionsFile::default()));
            }
            let mut file = read_sessions_sync(&path);
            let before = file.sessions.len();
            file.sessions
                .retain(|r| !ct_str_eq(&target_hash, &r.token_hash_hex));
            if file.sessions.is_empty() {
                let _ = fs::remove_file(&path);
                return Ok((None, file));
            }
            if file.sessions.len() != before {
                write_json_atomic_sync(&path, &file, 0o600)?;
            }
            let stamp = file_stamp_sync(&path);
            Ok((stamp, file))
        })
        .await
        .map_err(|e| AppError::internal(format!("sessions revoke join: {e}")))??;
        *self
            .remembered_cache
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some((stamp, file));
        Ok(())
    }

    pub(crate) async fn revoke_except(&self, keep_raw: Option<&str>) -> AppResult<()> {
        let keep_hash = keep_raw.map(|r| sha256_hex(r.as_bytes()));
        {
            let mut guard = self.ephemeral.lock().unwrap_or_else(|e| e.into_inner());
            match keep_hash.as_deref() {
                Some(h) => guard.retain(|k, _| k == h),
                None => guard.clear(),
            }
        }

        let _guard = self.sessions_lock.lock().await;
        let path = self.path.clone();
        let (stamp, file) = tokio::task::spawn_blocking(move || -> AppResult<_> {
            if !path.exists() {
                return Ok((None, StoredSessionsFile::default()));
            }
            let mut file = read_sessions_sync(&path);
            let before = file.sessions.len();
            match keep_hash.as_deref() {
                Some(h) => file.sessions.retain(|r| ct_str_eq(h, &r.token_hash_hex)),
                None => file.sessions.clear(),
            }
            if file.sessions.is_empty() {
                let _ = fs::remove_file(&path);
                return Ok((None, file));
            }
            if file.sessions.len() != before {
                write_json_atomic_sync(&path, &file, 0o600)?;
            }
            let stamp = file_stamp_sync(&path);
            Ok((stamp, file))
        })
        .await
        .map_err(|e| AppError::internal(format!("sessions revoke_except join: {e}")))??;
        *self
            .remembered_cache
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some((stamp, file));
        Ok(())
    }
}

pub(crate) fn extract_session_cookie(headers: &HeaderMap) -> Option<&str> {
    for hdr in headers.get_all(COOKIE) {
        let Ok(raw) = hdr.to_str() else { continue };
        for part in raw.split(';') {
            if let Some(val) = part
                .trim()
                .strip_prefix(SESSION_COOKIE_NAME)
                .and_then(|r| r.strip_prefix('='))
            {
                let v = val.trim();
                if !v.is_empty() {
                    return Some(v);
                }
            }
        }
    }
    None
}

pub(crate) fn set_session_cookie_header(
    resp: &mut Response,
    val: &str,
    persistence: SessionPersistence,
) {
    let cookie = match persistence.cookie_max_age() {
        Some(max_age) => format!(
            "{SESSION_COOKIE_NAME}={val}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}"
        ),
        None => format!("{SESSION_COOKIE_NAME}={val}; HttpOnly; SameSite=Strict; Path=/"),
    };
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(SET_COOKIE, hv);
    }
}

pub(crate) fn clear_session_cookie_header(resp: &mut Response) {
    let cookie = format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0");
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(SET_COOKIE, hv);
    }
}

fn read_sessions_sync(path: &Path) -> StoredSessionsFile {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub(crate) fn is_session_unexpired_for_boot(
    rec: &StoredSessionRecord,
    now_boot: u64,
    now_utc: OffsetDateTime,
    active_boot_id: Option<&str>,
) -> bool {
    if rec.expires_boottime_s <= now_boot {
        return false;
    }
    if rec.expires_at.is_none() {
        // Pre-NTP remembered sessions have no wall-clock anchor; reject them if the boot
        // epoch changed or CLOCK_BOOTTIME reset so reboots cannot leave immortal sessions.
        if let Some(ref issued_bid) = rec.boot_id {
            if active_boot_id != Some(issued_bid.as_str()) {
                return false;
            }
        }
        if rec
            .issued_boottime_s
            .is_some_and(|issued| now_boot < issued)
        {
            return false;
        }
        if rec.expires_boottime_s.saturating_sub(now_boot) > REMEMBER_ME_TTL_SECS {
            return false;
        }
    }
    if now_utc.year() >= 2025 {
        if let Some(ref exp_str) = rec.expires_at {
            match OffsetDateTime::parse(exp_str, &Rfc3339) {
                Ok(exp_dt) if exp_dt <= now_utc => return false,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
    }
    true
}

fn is_session_unexpired(rec: &StoredSessionRecord, now_boot: u64, now_utc: OffsetDateTime) -> bool {
    let bid = current_boot_id();
    is_session_unexpired_for_boot(rec, now_boot, now_utc, bid.as_deref())
}

fn match_session(
    file: &StoredSessionsFile,
    candidate_hash: &str,
    now_boot: u64,
    now_utc: OffsetDateTime,
) -> bool {
    let mut matched = false;
    for rec in &file.sessions {
        if ct_str_eq(candidate_hash, &rec.token_hash_hex)
            && is_session_unexpired(rec, now_boot, now_utc)
        {
            matched = true;
        }
    }
    matched
}
