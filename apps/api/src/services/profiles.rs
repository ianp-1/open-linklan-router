use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{check_range, validate_display_name, validate_slug_id};
use crate::clock::now_rfc3339;
use crate::config_store::{ConfigStore, JsonStateStore};
use crate::error::{AppError, AppResult};
use crate::events::{publish_power_event, EventHub};
use crate::modem::ModemService;
use crate::net::NetManager;
use crate::redact::LogRing;
use crate::services::alert_bus::AlertBus;
use crate::services::lcd::LcdManager;
use crate::services::scheduler::{parse_hhmm, SchedulerManager};
use crate::services::thermal_service::ThermalGovernorManager;
use crate::sysfs::battery::{validate_sc_ibat_limit, validate_sc_tuisoc};
use crate::sysfs::SysfsAdapter;
use crate::types::{
    AdblockUpdateRequest, ConfigBackupDocument, ConfigProfile, ConfigProfileSnapshot,
    ConfigProfilesResponse, CreateConfigProfileRequest, DeskChargePreset, DohUpdateRequest,
    EthernetRoleUpdateRequest, LcdSettingsUpdateRequest, PowerChargingUpdateRequest,
    RestoreConfigProfileResponse, SchedulerUpdateRequest, WanPolicyUpdateRequest,
};

const PROFILES_FILE: &str = "state/config_profiles.json";
const MAX_PROFILES: usize = 24;
pub const BACKUP_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PersistedProfiles {
    active_profile_id: Option<String>,
    last_restored_at: Option<String>,
    profiles: Vec<ConfigProfile>,
}

pub struct ProfileApplyContext<'a> {
    pub config_store: &'a ConfigStore,
    pub sysfs: &'a SysfsAdapter,
    pub net: &'a NetManager,
    pub modem: &'a ModemService,
    pub lcd: &'a LcdManager,
    pub thermal: &'a ThermalGovernorManager,
    pub scheduler: &'a SchedulerManager,
    pub alerts: &'a AlertBus,
    pub events: &'a EventHub,
}

#[derive(Clone)]
pub struct ConfigProfilesManager {
    logs: LogRing,
    store: JsonStateStore<PersistedProfiles>,
}

impl ConfigProfilesManager {
    pub fn new(data_dir: PathBuf, logs: LogRing) -> Self {
        Self {
            store: JsonStateStore::load_or_default(data_dir.join(PROFILES_FILE), 0o600),
            logs,
        }
    }

    pub async fn list(&self) -> ConfigProfilesResponse {
        self.store.read_sync(|g| ConfigProfilesResponse {
            active_profile_id: g.active_profile_id.clone(),
            last_restored_at: g.last_restored_at.clone(),
            profiles: g.profiles.clone(),
        })
    }

    pub async fn get_profile(&self, id: &str) -> AppResult<ConfigProfile> {
        let norm = id.trim().to_ascii_lowercase();
        self.store.read_sync(|g| {
            g.profiles
                .iter()
                .find(|p| p.id == norm)
                .cloned()
                .ok_or_else(|| AppError::not_found(format!("profile '{norm}' not found")))
        })
    }

    pub async fn create_or_update(
        &self,
        req: CreateConfigProfileRequest,
        captured: ConfigProfileSnapshot,
    ) -> AppResult<ConfigProfile> {
        let name = validate_display_name(&req.name, "profile name", 48)?;
        let id = slugify_profile_id(&name)?;
        let snapshot = req.snapshot.unwrap_or(captured);
        validate_snapshot(&snapshot)?;
        let now = now_rfc3339();
        let incoming = ConfigProfile {
            id,
            name,
            created_at: now.clone(),
            updated_at: now,
            snapshot,
        };

        let saved = self
            .store
            .try_update(|g| {
                upsert_profile(&mut g.profiles, incoming).ok_or_else(|| {
                    AppError::bad_request(format!(
                        "maximum of {MAX_PROFILES} saved profiles reached"
                    ))
                })
            })
            .await?;

        self.logs.push(
            "INFO",
            "services::profiles",
            &format!("saved config profile '{}'", saved.id),
        );
        Ok(saved)
    }

    pub async fn delete(&self, id: &str) -> AppResult<ConfigProfilesResponse> {
        let norm = id.trim().to_ascii_lowercase();
        self.store
            .try_update(|g| {
                let before = g.profiles.len();
                g.profiles.retain(|p| p.id != norm);
                if g.profiles.len() == before {
                    return Err(AppError::not_found(format!("profile '{norm}' not found")));
                }
                if g.active_profile_id.as_deref() == Some(norm.as_str()) {
                    g.active_profile_id = None;
                }
                Ok(())
            })
            .await?;
        Ok(self.list().await)
    }

    pub async fn mark_restored(
        &self,
        profile_id: Option<&str>,
    ) -> AppResult<ConfigProfilesResponse> {
        let pid = profile_id.map(str::to_string);
        self.store
            .update(|g| {
                g.active_profile_id = pid;
                g.last_restored_at = Some(now_rfc3339());
            })
            .await?;
        Ok(self.list().await)
    }

    pub async fn export_backup(
        &self,
        device_name: String,
        snapshot: ConfigProfileSnapshot,
    ) -> ConfigBackupDocument {
        self.store.read_sync(|g| ConfigBackupDocument {
            schema_version: BACKUP_SCHEMA_VERSION,
            exported_at: now_rfc3339(),
            device_name,
            snapshot,
            profiles: g.profiles.clone(),
        })
    }

    pub async fn import_profiles(&self, incoming: Vec<ConfigProfile>) -> AppResult<usize> {
        if incoming.is_empty() {
            return Ok(0);
        }
        let mut validated = Vec::with_capacity(incoming.len());
        for p in incoming {
            let name = validate_display_name(&p.name, "profile name", 48)?;
            let id = validate_slug_id(&p.id.to_ascii_lowercase(), "profile id", 32, false)
                .or_else(|_| slugify_profile_id(&name))?;
            validate_snapshot(&p.snapshot)?;
            let now = now_rfc3339();
            validated.push(ConfigProfile {
                id,
                name,
                created_at: if p.created_at.trim().is_empty() {
                    now.clone()
                } else {
                    p.created_at
                },
                updated_at: now,
                snapshot: p.snapshot,
            });
        }

        self.store
            .update(|g| {
                validated
                    .into_iter()
                    .filter(|p| upsert_profile(&mut g.profiles, p.clone()).is_some())
                    .count()
            })
            .await
    }

    pub async fn restore_profile(
        &self,
        id: &str,
        ctx: &ProfileApplyContext<'_>,
    ) -> AppResult<RestoreConfigProfileResponse> {
        let profile = self.get_profile(id).await?;
        let applied_sections = apply_snapshot(&profile.snapshot, ctx, &self.logs).await?;
        let state = self.mark_restored(Some(&profile.id)).await?;
        self.logs.push(
            "INFO",
            "services::profiles",
            &format!(
                "restored config profile '{}' (sections={})",
                profile.id,
                applied_sections.join(",")
            ),
        );
        Ok(RestoreConfigProfileResponse {
            ok: true,
            profile_id: Some(profile.id),
            applied_sections,
            imported_profiles: 0,
            state,
        })
    }
}

pub async fn capture_snapshot(ctx: &ProfileApplyContext<'_>) -> ConfigProfileSnapshot {
    let cfg = ctx.config_store.read().await;
    let wan = ctx.net.wan.get_status().await.ok();
    let adblock_enabled = Some(ctx.net.doh.adblock().status().enabled);
    let charging = ctx.sysfs.get_charging().await.ok();
    let lcd = ctx.lcd.get_settings().await.ok();
    let (_, power_profile) = ctx.thermal.status_summary();
    let alerts = ctx.alerts.get_config().await;

    let enable_sc = charging
        .as_ref()
        .map(|c| c.enable_sc)
        .unwrap_or(cfg.power.enable_sc);
    let sc_tuisoc = charging
        .as_ref()
        .map(|c| c.sc_tuisoc)
        .unwrap_or(cfg.power.sc_tuisoc);
    let sc_ibat_limit = charging
        .as_ref()
        .map(|c| c.sc_ibat_limit)
        .unwrap_or(cfg.power.sc_ibat_limit);
    let desk_preset = charging
        .as_ref()
        .and_then(|c| c.desk_preset)
        .unwrap_or_else(|| DeskChargePreset::from_settings(enable_sc, sc_tuisoc));

    ConfigProfileSnapshot {
        device_name: Some(cfg.device_name),
        wan_mode: Some(wan.as_ref().map(|w| w.mode).unwrap_or(cfg.wan.mode)),
        wan_priority: Some(
            wan.as_ref()
                .map(|w| w.priority.clone())
                .unwrap_or(cfg.wan.priority),
        ),
        ethernet_role: Some(
            wan.as_ref()
                .map(|w| w.ethernet.role)
                .unwrap_or(cfg.wan.ethernet_role),
        ),
        quiet_ap_on_rndis: Some(
            wan.as_ref()
                .map(|w| w.ethernet.quiet_ap)
                .unwrap_or(cfg.wan.quiet_ap_on_rndis),
        ),
        auto_join_saved_wifi: Some(cfg.wan.auto_join_saved_wifi),
        doh_enabled: Some(cfg.doh_enabled),
        doh_provider: Some(cfg.doh_provider),
        doh_custom_url: cfg.doh_custom_url,
        doh_nextdns_id: cfg.doh_nextdns_id,
        adblock_enabled,
        tailscale_enabled: Some(cfg.tailscale_enabled),
        tailscale_exit_node: Some(cfg.tailscale_exit_node),
        tailscale_ipv6_leak_protection: Some(cfg.tailscale_ipv6_leak_protection),
        vpn_kill_switch: Some(cfg.vpn_kill_switch),
        power_profile: Some(power_profile),
        enable_sc: Some(enable_sc),
        sc_tuisoc: Some(sc_tuisoc),
        sc_ibat_limit: Some(sc_ibat_limit),
        desk_preset: Some(desk_preset),
        lcd_otp_overlay: Some(
            lcd.as_ref()
                .map(|l| l.otp_overlay_enabled)
                .unwrap_or(cfg.lcd_otp_overlay),
        ),
        lcd_stealth: Some(lcd.as_ref().map(|l| l.stealth).unwrap_or(cfg.lcd_stealth)),
        lcd_brightness: Some(
            lcd.as_ref()
                .map(|l| l.brightness)
                .unwrap_or(cfg.lcd_brightness),
        ),
        lcd_screen_timeout_s: Some(
            lcd.as_ref()
                .map(|l| l.screen_timeout_s)
                .unwrap_or(cfg.lcd_screen_timeout_s),
        ),
        nightly_reboot_enabled: Some(cfg.nightly_reboot_enabled),
        nightly_reboot_time: Some(cfg.nightly_reboot_time),
        timezone: Some(cfg.timezone),
        daily_quota_limit_bytes: cfg.daily_quota_limit_bytes,
        monthly_quota_limit_bytes: cfg.monthly_quota_limit_bytes,
        billing_day: Some(cfg.billing_day),
        debloat_tier1_enabled: Some(cfg.debloat_tier1_enabled),
        debloat_tier2_enabled: Some(cfg.debloat_tier2_enabled),
        alerts: Some(alerts),
    }
}

pub async fn apply_snapshot(
    snap: &ConfigProfileSnapshot,
    ctx: &ProfileApplyContext<'_>,
    logs: &LogRing,
) -> AppResult<Vec<String>> {
    validate_snapshot(snap)?;
    let mut applied = Vec::new();

    let mut config_touched = false;
    ctx.config_store
        .update(|cfg| {
            let mut touch = || config_touched = true;
            if let Some(ref name) = snap.device_name {
                cfg.device_name = name.trim().to_string();
                touch();
            }
            macro_rules! set_opt {
                ($field:ident) => {
                    if let Some(v) = snap.$field {
                        cfg.$field = v;
                        touch();
                    }
                };
            }
            set_opt!(tailscale_enabled);
            set_opt!(tailscale_exit_node);
            set_opt!(tailscale_ipv6_leak_protection);
            set_opt!(vpn_kill_switch);
            set_opt!(billing_day);
            set_opt!(debloat_tier1_enabled);
            set_opt!(debloat_tier2_enabled);
            if let Some(v) = snap.daily_quota_limit_bytes {
                cfg.daily_quota_limit_bytes = Some(v);
                touch();
            }
            if let Some(v) = snap.monthly_quota_limit_bytes {
                cfg.monthly_quota_limit_bytes = Some(v);
                touch();
            }
        })
        .await?;
    if config_touched {
        applied.push("device_config".into());
    }

    if snap.wan_mode.is_some() || snap.wan_priority.is_some() || snap.auto_join_saved_wifi.is_some()
    {
        if let Ok(cur) = ctx.net.wan.get_status().await {
            if ctx
                .net
                .wan
                .update_policy(WanPolicyUpdateRequest {
                    mode: snap.wan_mode.unwrap_or(cur.mode),
                    priority: snap.wan_priority.clone().unwrap_or(cur.priority),
                    auto_join_saved_wifi: snap.auto_join_saved_wifi,
                    probe: None,
                })
                .await
                .is_ok()
            {
                applied.push("wan_policy".into());
            } else {
                logs.push("WARN", "services::profiles", "failed to apply wan_policy");
            }
        }
    }

    if snap.ethernet_role.is_some() || snap.quiet_ap_on_rndis.is_some() {
        if let Ok(cur) = ctx.net.wan.get_status().await {
            if ctx
                .net
                .wan
                .set_ethernet_role(EthernetRoleUpdateRequest {
                    role: snap.ethernet_role.unwrap_or(cur.ethernet.role),
                    quiet_ap: snap.quiet_ap_on_rndis,
                })
                .await
                .is_ok()
            {
                applied.push("ethernet_role".into());
            }
        }
    }

    if snap.doh_enabled.is_some()
        || snap.doh_provider.is_some()
        || snap.doh_custom_url.is_some()
        || snap.doh_nextdns_id.is_some()
    {
        let cfg = ctx.config_store.read().await;
        if ctx
            .net
            .doh
            .update(DohUpdateRequest {
                enabled: snap.doh_enabled.unwrap_or(cfg.doh_enabled),
                provider: snap.doh_provider.unwrap_or(cfg.doh_provider),
                custom_url: snap.doh_custom_url.clone().or(cfg.doh_custom_url),
                nextdns_profile_id: snap.doh_nextdns_id.clone().or(cfg.doh_nextdns_id),
            })
            .await
            .is_ok()
        {
            applied.push("doh".into());
        } else {
            logs.push("WARN", "services::profiles", "failed to apply doh settings");
        }
    }

    if let Some(adblock_enabled) = snap.adblock_enabled {
        let cur = ctx.net.doh.adblock().status();
        if ctx
            .net
            .doh
            .adblock()
            .update(AdblockUpdateRequest {
                enabled: adblock_enabled,
                local_lan_dns: Some(cur.local_lan_dns),
                custom_deny: None,
                custom_allow: None,
                blocklist_domains: None,
            })
            .await
            .is_ok()
        {
            applied.push("adblock".into());
        }
    }

    if snap.enable_sc.is_some()
        || snap.sc_tuisoc.is_some()
        || snap.sc_ibat_limit.is_some()
        || snap.desk_preset.is_some()
    {
        let req = PowerChargingUpdateRequest {
            enable_sc: snap.enable_sc,
            sc_tuisoc: snap.sc_tuisoc,
            sc_ibat_limit: snap.sc_ibat_limit,
            desk_preset: snap.desk_preset,
        };
        if let Ok(updated) = ctx.sysfs.update_charging(req).await {
            let preset = updated.desk_preset.unwrap_or_else(|| {
                DeskChargePreset::from_settings(updated.enable_sc, updated.sc_tuisoc)
            });
            ctx.config_store
                .update(|cfg| {
                    cfg.power.enable_sc = updated.enable_sc;
                    cfg.power.sc_tuisoc = updated.sc_tuisoc;
                    cfg.power.sc_ibat_limit = updated.sc_ibat_limit;
                    cfg.power.desk_preset = preset;
                })
                .await?;
            publish_power_event(ctx.events, ctx.sysfs, &updated, now_rfc3339()).await;
            applied.push("charging".into());
        }
    }

    if let Some(profile) = snap.power_profile {
        if ctx.thermal.set_profile(profile, ctx.modem).await.is_ok() {
            ctx.config_store
                .update(|cfg| {
                    cfg.power.power_profile = profile;
                })
                .await?;
            applied.push("power_profile".into());
        }
    }

    if (snap.lcd_otp_overlay.is_some()
        || snap.lcd_stealth.is_some()
        || snap.lcd_brightness.is_some()
        || snap.lcd_screen_timeout_s.is_some())
        && ctx
            .lcd
            .update_settings(LcdSettingsUpdateRequest {
                otp_overlay_enabled: snap.lcd_otp_overlay,
                stealth: snap.lcd_stealth,
                brightness: snap.lcd_brightness,
                screen_timeout_s: snap.lcd_screen_timeout_s,
            })
            .await
            .is_ok()
    {
        applied.push("lcd".into());
    }

    if snap.nightly_reboot_enabled.is_some()
        || snap.nightly_reboot_time.is_some()
        || snap.timezone.is_some()
    {
        if let Ok(cur) = ctx.scheduler.get_config().await {
            if ctx
                .scheduler
                .update_config(SchedulerUpdateRequest {
                    nightly_reboot_enabled: snap
                        .nightly_reboot_enabled
                        .unwrap_or(cur.nightly_reboot_enabled),
                    nightly_reboot_time: snap
                        .nightly_reboot_time
                        .clone()
                        .unwrap_or(cur.nightly_reboot_time),
                    timezone: Some(snap.timezone.clone().unwrap_or(cur.timezone)),
                    rules: Some(cur.rules),
                })
                .await
                .is_ok()
            {
                applied.push("scheduler".into());
            }
        }
    }

    if let Some(ref alerts_cfg) = snap.alerts {
        if ctx.alerts.update_config(alerts_cfg.clone()).await.is_ok() {
            applied.push("alerts".into());
        }
    }

    Ok(applied)
}

fn upsert_profile(profiles: &mut Vec<ConfigProfile>, p: ConfigProfile) -> Option<ConfigProfile> {
    if let Some(existing) = profiles.iter_mut().find(|e| e.id == p.id) {
        existing.name = p.name;
        existing.updated_at = p.updated_at;
        existing.snapshot = p.snapshot;
        return Some(existing.clone());
    }
    if profiles.len() >= MAX_PROFILES {
        return None;
    }
    profiles.push(p.clone());
    Some(p)
}

fn slugify_profile_id(name: &str) -> AppResult<String> {
    let mut out = String::new();
    let mut last_sep = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_sep = false;
        } else if !last_sep && !out.is_empty() {
            out.push('-');
            last_sep = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_end_matches('-');
    let id = if trimmed.is_empty() {
        "profile"
    } else {
        trimmed
    };
    validate_slug_id(id, "profile id", 32, false)
}

fn validate_snapshot(snap: &ConfigProfileSnapshot) -> AppResult<()> {
    if let Some(ref name) = snap.device_name {
        validate_display_name(name, "device_name", 32)?;
    }
    if let Some(soc) = snap.sc_tuisoc {
        validate_sc_tuisoc(soc)?;
    }
    if let Some(ibat) = snap.sc_ibat_limit {
        validate_sc_ibat_limit(ibat)?;
    }
    if let Some(day) = snap.billing_day {
        check_range("billing_day", day, 1, 28)?;
    }
    if let Some(ref hhmm) = snap.nightly_reboot_time {
        parse_hhmm(hhmm)?;
    }
    if let Some(timeout) = snap.lcd_screen_timeout_s {
        check_range("lcd_screen_timeout_s", timeout, 0, 3600)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{PowerProfile, WanMode};

    #[tokio::test]
    async fn profiles_manager_crud_and_backup_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = ConfigProfilesManager::new(dir.path().to_path_buf(), LogRing::new());

        let snap = ConfigProfileSnapshot {
            device_name: Some("Travel-LA7".into()),
            wan_mode: Some(WanMode::AutoFailover),
            adblock_enabled: Some(true),
            power_profile: Some(PowerProfile::Balanced),
            enable_sc: Some(true),
            sc_tuisoc: Some(60),
            ..Default::default()
        };

        let created = mgr
            .create_or_update(
                CreateConfigProfileRequest {
                    name: "Hotel Travel".into(),
                    snapshot: Some(snap.clone()),
                },
                ConfigProfileSnapshot::default(),
            )
            .await
            .unwrap();
        assert_eq!(created.id, "hotel-travel");
        assert_eq!(mgr.list().await.profiles.len(), 1);

        let backup = mgr.export_backup("Travel-LA7".into(), snap.clone()).await;
        assert_eq!(backup.schema_version, BACKUP_SCHEMA_VERSION);
        assert_eq!(backup.profiles.len(), 1);

        let json = serde_json::to_string(&backup).unwrap();
        assert!(!json.contains("password"));
        assert!(!json.contains("private_key"));
        assert!(!json.contains("token"));

        let del = mgr.delete("hotel-travel").await.unwrap();
        assert!(del.profiles.is_empty());

        let imported = mgr.import_profiles(backup.profiles).await.unwrap();
        assert_eq!(imported, 1);
        assert_eq!(mgr.list().await.profiles[0].name, "Hotel Travel");
    }

    #[test]
    fn validate_snapshot_rejects_out_of_bounds_values() {
        assert!(validate_snapshot(&ConfigProfileSnapshot {
            sc_tuisoc: Some(45),
            ..Default::default()
        })
        .is_err());
        assert!(validate_snapshot(&ConfigProfileSnapshot {
            billing_day: Some(31),
            ..Default::default()
        })
        .is_err());
        assert!(validate_snapshot(&ConfigProfileSnapshot {
            nightly_reboot_time: Some("25:99".into()),
            ..Default::default()
        })
        .is_err());
    }
}
