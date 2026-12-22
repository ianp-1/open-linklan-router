use std::collections::BTreeMap;
use std::path::Path;

use ring::digest::{digest as sha256_digest, SHA256};
use serde::{Deserialize, Serialize};

use crate::clock::now_rfc3339;
use crate::config_store::JsonStateStore;
use crate::error::{AppError, AppResult};
use crate::services::{check_range, opt_trimmed_capped, validate_display_name, validate_slug_id};
use crate::types::{
    AutoSimPolicyConfig, EsimMetadataListResponse, EsimProfileMetadata,
    EsimProfileMetadataUpdateRequest,
};

const ESIM_META_FILE: &str = "state/esim_meta.json";
const MAX_PROFILES: usize = 32;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PersistedEsimMeta {
    auto_policy: AutoSimPolicyConfig,
    profiles: BTreeMap<String, EsimProfileMetadata>,
}

/// Computes a privacy-preserving 16-hex profile key prefix from an ICCID without storing raw PII.
pub fn profile_key_from_iccid(iccid: &str) -> String {
    let digest = sha256_digest(&SHA256, iccid.trim().as_bytes());
    format!("p_{}", hex::encode(&digest.as_ref()[..8]))
}

pub fn validate_profile_key(raw: &str) -> AppResult<String> {
    let key = validate_slug_id(raw, "profile_key", 64, true)?;
    // Reject raw ICCID/IMEI/EID numeric identifiers (>= 15 consecutive digits).
    let mut digit_run = 0usize;
    for b in key.bytes() {
        if b.is_ascii_digit() {
            digit_run += 1;
            if digit_run >= 15 {
                return Err(AppError::bad_request(
                    "profile_key must use a hash prefix or alias, not raw ICCID/EID digits",
                ));
            }
        } else {
            digit_run = 0;
        }
    }
    Ok(key)
}

fn validate_mcc(mcc: &str) -> AppResult<String> {
    let trimmed = mcc.trim();
    if trimmed.len() != 3 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::bad_request(
            "country_mcc must be a 3-digit MCC string",
        ));
    }
    Ok(trimmed.to_string())
}

#[derive(Clone)]
pub struct EsimMetadataStore {
    store: JsonStateStore<PersistedEsimMeta>,
}

impl EsimMetadataStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            store: JsonStateStore::load_or_default_with(
                data_dir.join(ESIM_META_FILE),
                0o600,
                |loaded: &mut PersistedEsimMeta| {
                    loaded.auto_policy = loaded.auto_policy.clone().sanitized();
                },
            ),
        }
    }

    pub fn get_policy(&self) -> AutoSimPolicyConfig {
        self.store.read_sync(|g| g.auto_policy.clone())
    }

    pub async fn set_policy(&self, cfg: AutoSimPolicyConfig) -> AppResult<AutoSimPolicyConfig> {
        let clean = cfg.sanitized();
        self.store
            .update(|g| {
                g.auto_policy = clean.clone();
            })
            .await?;
        Ok(clean)
    }

    pub fn list(&self) -> EsimMetadataListResponse {
        self.store.read_sync(|g| {
            let mut profiles: Vec<EsimProfileMetadata> = g.profiles.values().cloned().collect();
            profiles.sort_by(|a, b| {
                a.priority
                    .cmp(&b.priority)
                    .then_with(|| a.profile_key.cmp(&b.profile_key))
            });
            EsimMetadataListResponse { profiles }
        })
    }

    pub fn get(&self, key: &str) -> Option<EsimProfileMetadata> {
        self.store.read_sync(|g| g.profiles.get(key).cloned())
    }

    pub fn active_profile_for_slot(&self, slot: u8) -> Option<EsimProfileMetadata> {
        self.list().profiles.into_iter().find(|p| p.slot == slot)
    }

    pub async fn upsert(
        &self,
        raw_key: &str,
        req: EsimProfileMetadataUpdateRequest,
    ) -> AppResult<EsimProfileMetadata> {
        let key = validate_profile_key(raw_key)?;
        let label = validate_display_name(&req.label, "label", 64)?;
        let country_mcc = match req.country_mcc.as_deref().map(str::trim) {
            Some("") | None => None,
            Some(m) => Some(validate_mcc(m)?),
        };
        if let Some(day) = req.billing_day {
            check_range("billing_day", day, 1, 28)?;
        }
        let slot = req.slot.unwrap_or(1);
        if slot > 1 {
            return Err(AppError::bad_request("slot must be 0 or 1"));
        }
        self.store
            .try_update(|g| {
                if !g.profiles.contains_key(&key) && g.profiles.len() >= MAX_PROFILES {
                    return Err(AppError::bad_request(format!(
                        "maximum of {MAX_PROFILES} profile metadata entries reached"
                    )));
                }
                let prev = g.profiles.get(&key);
                let meta = EsimProfileMetadata {
                    profile_key: key.clone(),
                    label,
                    carrier: opt_trimmed_capped(req.carrier.as_deref(), 64),
                    country_mcc,
                    roaming_allowed: req
                        .roaming_allowed
                        .unwrap_or_else(|| prev.is_some_and(|p| p.roaming_allowed)),
                    monthly_quota_mb: req.monthly_quota_mb,
                    billing_day: req.billing_day,
                    expires_at: opt_trimmed_capped(req.expires_at.as_deref(), 40),
                    priority: req.priority.unwrap_or(100).clamp(1, 1000),
                    bound_apn: opt_trimmed_capped(req.bound_apn.as_deref(), 64),
                    slot,
                    used_mb: req.used_mb.unwrap_or_else(|| prev.map_or(0, |p| p.used_mb)),
                    updated_at: now_rfc3339(),
                };
                g.profiles.insert(key, meta.clone());
                Ok(meta)
            })
            .await
    }

    pub async fn delete(&self, raw_key: &str) -> AppResult<EsimMetadataListResponse> {
        let key = validate_profile_key(raw_key)?;
        self.store
            .try_update(|g| {
                if g.profiles.remove(&key).is_none() {
                    return Err(AppError::not_found(format!(
                        "profile metadata '{key}' not found"
                    )));
                }
                Ok(())
            })
            .await?;
        Ok(self.list())
    }

    pub async fn add_usage_mb(&self, slot: u8, delta_mb: u64) {
        if delta_mb == 0 {
            return;
        }
        let _ = self
            .store
            .try_update_if(|g| {
                let target_key = g
                    .profiles
                    .values()
                    .filter(|p| p.slot == slot)
                    .min_by(|a, b| a.priority.cmp(&b.priority))
                    .map(|p| p.profile_key.clone());
                let Some(k) = target_key else {
                    return Ok(None);
                };
                if let Some(p) = g.profiles.get_mut(&k) {
                    p.used_mb = p.used_mb.saturating_add(delta_mb);
                }
                Ok(Some(()))
            })
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_key_rejects_raw_iccid_and_hashes_cleanly() {
        let hashed = profile_key_from_iccid("89000000000000000001");
        assert!(hashed.starts_with("p_"));
        assert_eq!(hashed.len(), 18);
        assert!(validate_profile_key(&hashed).is_ok());
        assert!(validate_profile_key("slot0_home").is_ok());
        assert!(validate_profile_key("89000000000000000001").is_err());
        assert!(validate_profile_key("esim_8900123456789012345").is_err());
        assert!(validate_profile_key("../bad").is_err());
    }

    #[tokio::test]
    async fn metadata_store_persists_sorts_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let store = EsimMetadataStore::new(dir.path());
        store
            .upsert(
                "p_b002",
                EsimProfileMetadataUpdateRequest {
                    label: "Backup Travel".into(),
                    carrier: Some("RoamCo".into()),
                    country_mcc: Some("234".into()),
                    roaming_allowed: Some(true),
                    monthly_quota_mb: Some(5000),
                    billing_day: Some(15),
                    priority: Some(200),
                    bound_apn: Some("roam.apn".into()),
                    slot: Some(1),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        store
            .upsert(
                "p_a001",
                EsimProfileMetadataUpdateRequest {
                    label: "Primary Home".into(),
                    country_mcc: Some("310".into()),
                    roaming_allowed: Some(false),
                    monthly_quota_mb: Some(20000),
                    priority: Some(10),
                    slot: Some(0),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        let reloaded = EsimMetadataStore::new(dir.path());
        let list = reloaded.list();
        assert_eq!(list.profiles.len(), 2);
        assert_eq!(list.profiles[0].profile_key, "p_a001");
        assert_eq!(list.profiles[1].profile_key, "p_b002");

        let after_del = reloaded.delete("p_a001").await.unwrap();
        assert_eq!(after_del.profiles.len(), 1);
        assert!(reloaded.delete("p_a001").await.is_err());
    }
}
