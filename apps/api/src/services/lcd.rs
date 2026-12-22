use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, RwLock};

use super::{check_range, save_agent_config};
use crate::cache::TtlCache;
use crate::clock::now_rfc3339;
use crate::config::{write_atomic_bytes, write_json_atomic, AgentConfig};
use crate::error::{AppError, AppResult};
use crate::events::EventHub;
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::{
    LcdSettings, LcdSettingsUpdateRequest, SseEvent, SseLcdSettingsData, StockLcdMode,
};

const LCD_BASE_KEYS: &[&str] = &[
    "screen_brightness_mode",
    "screen_brightness",
    "screen_off_timeout",
];

pub const BATTERY_SCREEN_OFF_TIMEOUT_MS: u32 = 15_000;
pub const DEFAULT_SCREEN_OFF_TIMEOUT_MS: u32 = 60_000;

#[derive(Clone)]
pub struct LcdManager {
    runner: BinRunner,
    config: Arc<RwLock<AgentConfig>>,
    config_path: PathBuf,
    data_dir: PathBuf,
    events: Arc<EventHub>,
    logs: LogRing,
    settings: Arc<Mutex<LcdSettings>>,
    apply_lock: Arc<Mutex<()>>,
    stock_mode_cache: Arc<TtlCache<StockLcdMode>>,
    battery_timeout_active: Arc<AtomicBool>,
}

impl LcdManager {
    pub fn new(
        runner: BinRunner,
        config: Arc<RwLock<AgentConfig>>,
        data_dir: PathBuf,
        events: Arc<EventHub>,
        logs: LogRing,
    ) -> Self {
        let fallback_settings = || {
            config
                .try_read()
                .map(|cfg| lcd_settings_from_config(&cfg))
                .unwrap_or_else(|_| lcd_settings_from_config(&AgentConfig::default()))
        };
        let initial =
            if let Ok(raw) = std::fs::read_to_string(data_dir.join("state/lcd_settings.json")) {
                serde_json::from_str::<LcdSettings>(&raw).unwrap_or_else(|_| fallback_settings())
            } else {
                fallback_settings()
            };
        Self {
            runner,
            config,
            config_path: data_dir.join("config.toml"),
            data_dir,
            events,
            logs,
            settings: Arc::new(Mutex::new(initial)),
            apply_lock: Arc::new(Mutex::new(())),
            stock_mode_cache: Arc::new(TtlCache::new()),
            battery_timeout_active: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn invalidate_stock_lcd_mode(&self) {
        self.stock_mode_cache.invalidate();
    }

    pub async fn get_settings(&self) -> AppResult<LcdSettings> {
        Ok(self.settings.lock().await.clone())
    }

    async fn put_system_setting(&self, key: &str, val: &str) -> AppResult<()> {
        self.runner
            .run_ok("settings", ["put", "system", key, val])
            .await
            .map(|_| ())
    }

    /// Temporarily dims or restores LCD brightness for Stage 3 thermal protection
    /// without altering the user's persisted `config.toml` or `lcd_settings.json`.
    pub async fn set_thermal_dim(&self, dimmed: bool) {
        let _apply = self.apply_lock.lock().await;
        let current = self.settings.lock().await.clone();
        if current.stealth {
            return;
        }
        let target_brightness = if dimmed {
            current.brightness.min(25)
        } else {
            current.brightness
        };
        if let Err(err) = self
            .put_system_setting("screen_brightness", &target_brightness.to_string())
            .await
        {
            self.logs.push(
                "WARN",
                "services::lcd",
                &format!("thermal LCD dim={dimmed} failed: {err}"),
            );
        }
    }

    /// Reversibly shortens `screen_off_timeout` to `15000ms` while discharging on battery
    /// (respecting any shorter user timeout) and restores the user/baseline timeout (`60000ms`
    /// default) on AC without mutating persisted `config.toml` or `lcd_settings.json`.
    pub async fn set_battery_timeout_saver(&self, discharging: bool) -> AppResult<u32> {
        let _apply = self.apply_lock.lock().await;
        let current = self.settings.lock().await.clone();
        let target_ms = if discharging {
            u32::from(current.screen_timeout_s)
                .saturating_mul(1000)
                .min(BATTERY_SCREEN_OFF_TIMEOUT_MS)
        } else {
            self.effective_restore_timeout_ms(&current)
        };

        if self.battery_timeout_active.load(Ordering::Acquire) == discharging {
            return Ok(target_ms);
        }

        self.ensure_baseline_captured().await?;
        let applied_ms = if discharging {
            target_ms
        } else {
            // Re-evaluate after baseline capture in case baseline was just persisted.
            self.effective_restore_timeout_ms(&current)
        };
        self.put_system_setting("screen_off_timeout", &applied_ms.to_string())
            .await?;
        self.battery_timeout_active
            .store(discharging, Ordering::Release);
        self.logs.push(
            "INFO",
            "services::lcd",
            &format!("battery LCD timeout saver={discharging} screen_off_timeout={applied_ms}ms"),
        );
        Ok(applied_ms)
    }

    fn effective_restore_timeout_ms(&self, current: &LcdSettings) -> u32 {
        if self.data_dir.join("state/lcd_settings.json").is_file() {
            return u32::from(current.screen_timeout_s).saturating_mul(1000);
        }
        if let Some(base_ms) = read_baseline_timeout_ms(&self.data_dir) {
            return base_ms;
        }
        let configured = u32::from(current.screen_timeout_s).saturating_mul(1000);
        if configured > 0 {
            configured
        } else {
            DEFAULT_SCREEN_OFF_TIMEOUT_MS
        }
    }

    pub async fn reconcile_startup(&self) {
        if !self.data_dir.join("state/lcd_settings.json").is_file() {
            return;
        }
        let _apply = self.apply_lock.lock().await;
        let current = self.settings.lock().await.clone();
        if let Err(err) = self.apply_hardware_settings(&current, None).await {
            self.logs.push(
                "WARN",
                "services::lcd",
                &format!("startup LCD settings reconcile failed: {err}"),
            );
        }
    }

    pub async fn update_settings(&self, req: LcdSettingsUpdateRequest) -> AppResult<LcdSettings> {
        if let Some(t) = req.screen_timeout_s {
            check_range("screen_timeout_s", t, 10, 600)?;
        }

        let _apply = self.apply_lock.lock().await;
        let (prev_stealth, updated) = {
            let guard = self.settings.lock().await;
            let mut next = guard.clone();
            if let Some(v) = req.otp_overlay_enabled {
                next.otp_overlay_enabled = v;
            }
            if let Some(v) = req.stealth {
                next.stealth = v;
            }
            if let Some(v) = req.brightness {
                next.brightness = v;
            }
            if let Some(v) = req.screen_timeout_s {
                next.screen_timeout_s = v;
            }
            (guard.stealth, next)
        };

        self.apply_hardware_settings(&updated, Some(prev_stealth))
            .await?;
        self.battery_timeout_active.store(false, Ordering::Release);

        *self.settings.lock().await = updated.clone();

        save_agent_config(&self.config, &self.config_path, |cfg| {
            cfg.lcd_otp_overlay = updated.otp_overlay_enabled;
            cfg.lcd_stealth = updated.stealth;
            cfg.lcd_brightness = updated.brightness;
            cfg.lcd_screen_timeout_s = updated.screen_timeout_s;
        })
        .await?;

        write_json_atomic(
            self.data_dir.join("state/lcd_settings.json"),
            &updated,
            0o600,
        )
        .await?;

        self.logs.push(
            "INFO",
            "services::lcd",
            &format!(
                "applied LCD settings brightness={} timeout_s={} stealth={} otp_overlay={}",
                updated.brightness,
                updated.screen_timeout_s,
                updated.stealth,
                updated.otp_overlay_enabled
            ),
        );

        self.events
            .publish(SseEvent::LcdSettings(SseLcdSettingsData {
                timestamp: now_rfc3339(),
                otp_overlay_enabled: updated.otp_overlay_enabled,
                stealth: updated.stealth,
                brightness: updated.brightness,
                screen_timeout_s: updated.screen_timeout_s,
            }));

        Ok(updated)
    }

    async fn ensure_baseline_captured(&self) -> AppResult<()> {
        let base_path = self.data_dir.join("state/lcd_settings_base");
        if base_path.exists() {
            return Ok(());
        }
        let mut lines = String::new();
        for &key in LCD_BASE_KEYS {
            let raw = self
                .runner
                .run_ok("settings", ["get", "system", key])
                .await?;
            let trimmed = raw.trim();
            let val = if trimmed.is_empty() { "null" } else { trimmed };
            lines.push_str(&format!("{key}={val}\n"));
        }
        tokio::task::spawn_blocking(move || write_atomic_bytes(&base_path, lines.as_bytes(), 0o600))
            .await
            .map_err(|e| AppError::internal(format!("lcd baseline save join: {e}")))?
    }

    async fn apply_hardware_settings(
        &self,
        next: &LcdSettings,
        prev_stealth: Option<bool>,
    ) -> AppResult<()> {
        self.ensure_baseline_captured().await?;
        let brightness = next.brightness.to_string();
        let timeout_ms = (u32::from(next.screen_timeout_s) * 1000).to_string();
        for (k, v) in [
            ("screen_brightness_mode", "0"),
            ("screen_brightness", brightness.as_str()),
            ("screen_off_timeout", timeout_ms.as_str()),
        ] {
            self.put_system_setting(k, v).await?;
        }

        let keycode = if next.stealth && prev_stealth != Some(true) {
            Some("223")
        } else if !next.stealth && prev_stealth == Some(true) {
            Some("224")
        } else {
            None
        };
        if let Some(code) = keycode {
            if let Err(err) = self.runner.run_ok("input", ["keyevent", code]).await {
                self.logs.push(
                    "WARN",
                    "services::lcd",
                    &format!("LCD input keyevent {code} failed: {err}"),
                );
            }
        }
        Ok(())
    }

    pub async fn stock_lcd_mode(&self, disabled_packages: &[String]) -> StockLcdMode {
        let runner = self.runner.clone();
        let disabled = disabled_packages.to_vec();
        self.stock_mode_cache
            .get_or_load(Duration::from_secs(30), || async move {
                if let Ok(out) = runner.run_ok("pm", ["list", "packages", "-e"]).await {
                    if out
                        .lines()
                        .any(|l| l.trim() == "package:com.openlinklan.lcd")
                    {
                        return StockLcdMode::AppsLcd;
                    }
                    if out.lines().any(|l| l.trim() == "package:cn.kte.mifi") {
                        return StockLcdMode::CnKteMifi;
                    }
                    return StockLcdMode::Off;
                }
                if disabled.iter().any(|p| p == "cn.kte.mifi") {
                    StockLcdMode::Off
                } else {
                    StockLcdMode::AppsLcd
                }
            })
            .await
    }
}

fn read_baseline_timeout_ms(data_dir: &Path) -> Option<u32> {
    let raw = std::fs::read_to_string(data_dir.join("state/lcd_settings_base")).ok()?;
    for line in raw.lines() {
        if let Some(val) = line.strip_prefix("screen_off_timeout=") {
            if let Ok(ms) = val.trim().parse::<u32>() {
                if ms >= 1_000 {
                    return Some(ms);
                }
            }
        }
    }
    None
}

fn lcd_settings_from_config(cfg: &AgentConfig) -> LcdSettings {
    LcdSettings {
        otp_overlay_enabled: cfg.lcd_otp_overlay,
        stealth: cfg.lcd_stealth,
        brightness: cfg.lcd_brightness,
        screen_timeout_s: cfg.lcd_screen_timeout_s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn battery_timeout_saver_drops_to_15s_and_restores_baseline_or_user_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let bin_dir = dir.path().join("bin");
        let settings_log = dir.path().join("settings.log");
        let settings_script = format!(
            "#!/bin/sh\necho \"$@\" >> \"{}\"\nif [ \"$1\" = \"get\" ] && [ \"$2\" = \"system\" ]; then\n  case \"$3\" in\n    screen_brightness) echo 102 ;;\n    screen_brightness_mode) echo 0 ;;\n    screen_off_timeout) echo 60000 ;;\n    *) echo null ;;\n  esac\n  exit 0\nfi\nexit 0\n",
            settings_log.display()
        );
        crate::test_support::write_sh_stubs(
            &bin_dir,
            &[
                ("settings", &settings_script),
                ("input", "#!/bin/sh\nexit 0\n"),
                ("pm", "#!/bin/sh\nexit 0\n"),
            ],
        );
        let mgr = LcdManager::new(
            BinRunner::new(&bin_dir),
            Arc::new(RwLock::new(AgentConfig::default())),
            data_dir.clone(),
            Arc::new(EventHub::new()),
            LogRing::new(),
        );

        // No-op on AC before ever activating battery timeout saver.
        assert_eq!(mgr.set_battery_timeout_saver(false).await.unwrap(), 60_000);
        assert!(!settings_log.exists());

        // Discharging drops timeout to 15000ms and captures baseline without mutating LcdSettings.
        assert_eq!(mgr.set_battery_timeout_saver(true).await.unwrap(), 15_000);
        assert_eq!(mgr.get_settings().await.unwrap().screen_timeout_s, 60);
        let base = std::fs::read_to_string(data_dir.join("state/lcd_settings_base")).unwrap();
        assert!(base.contains("screen_off_timeout=60000\n"));

        // Repeat discharging call is an idempotent no-op.
        std::fs::write(&settings_log, "").unwrap();
        assert_eq!(mgr.set_battery_timeout_saver(true).await.unwrap(), 15_000);
        assert!(std::fs::read_to_string(&settings_log).unwrap().is_empty());

        // Returning to AC restores baseline 60000ms.
        assert_eq!(mgr.set_battery_timeout_saver(false).await.unwrap(), 60_000);
        let ac_calls = std::fs::read_to_string(&settings_log).unwrap();
        assert!(ac_calls.contains("put system screen_off_timeout 60000"));

        // With user-configured 45s timeout, discharging drops to 15000ms and AC restores 45000ms.
        mgr.update_settings(LcdSettingsUpdateRequest {
            otp_overlay_enabled: None,
            stealth: None,
            brightness: None,
            screen_timeout_s: Some(45),
        })
        .await
        .unwrap();
        std::fs::write(&settings_log, "").unwrap();
        assert_eq!(mgr.set_battery_timeout_saver(true).await.unwrap(), 15_000);
        assert_eq!(mgr.set_battery_timeout_saver(false).await.unwrap(), 45_000);
        let custom_calls = std::fs::read_to_string(&settings_log).unwrap();
        assert!(custom_calls.contains("put system screen_off_timeout 15000"));
        assert!(custom_calls.contains("put system screen_off_timeout 45000"));

        // If user already chose 10s, discharging preserves 10000ms rather than lengthening to 15000ms.
        mgr.update_settings(LcdSettingsUpdateRequest {
            otp_overlay_enabled: None,
            stealth: None,
            brightness: None,
            screen_timeout_s: Some(10),
        })
        .await
        .unwrap();
        assert_eq!(mgr.set_battery_timeout_saver(true).await.unwrap(), 10_000);
    }
}
