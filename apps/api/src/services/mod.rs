pub mod alert_bus;
pub mod controls;
pub mod debloat;
pub mod forward_sinks;
pub mod lcd;
pub mod profiles;
pub mod scheduler;
pub mod sms;
pub mod sms_forwarder;
pub mod sms_parse;
pub mod thermal_governor;
pub mod thermal_service;
pub mod web_push;
pub mod web_push_crypto;

use std::collections::VecDeque;
use std::fmt::Display;
use std::path::Path;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use tokio::sync::RwLock;

use crate::config::{AgentConfig, CliArgs};
use crate::error::{AppError, AppResult};
use crate::events::EventHub;
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::sysfs::SysfsAdapter;
use crate::types::StockLcdMode;

pub(crate) fn load_json_or_default<T: DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<T>(&raw).ok())
        .unwrap_or_default()
}

pub(crate) async fn save_agent_config(
    config: &RwLock<AgentConfig>,
    config_path: &Path,
    mutate: impl FnOnce(&mut AgentConfig),
) -> AppResult<()> {
    static SAVE_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    let _write_guard = SAVE_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let mut next = config.read().await.clone();
    mutate(&mut next);
    let to_save = next.clone();
    let path = config_path.to_path_buf();
    tokio::task::spawn_blocking(move || to_save.save_atomic(&path))
        .await
        .map_err(|e| AppError::internal(format!("config save join: {e}")))??;
    *config.write().await = next;
    Ok(())
}

pub(crate) fn push_bounded<T>(q: &mut VecDeque<T>, max: usize, item: T) {
    if q.len() >= max {
        q.pop_front();
    }
    q.push_back(item);
}

pub(crate) fn prune_window(q: &mut VecDeque<u64>, now: u64, window: u64, strict_gt: bool) {
    while let Some(&ts) = q.front() {
        let elapsed = now.saturating_sub(ts);
        if if strict_gt {
            elapsed > window
        } else {
            elapsed >= window
        } {
            q.pop_front();
        } else {
            break;
        }
    }
}

pub(crate) fn check_range<T: PartialOrd + Display>(
    name: &str,
    val: T,
    min: T,
    max: T,
) -> AppResult<()> {
    if val < min || val > max {
        return Err(AppError::bad_request(format!(
            "{name} must be between {min} and {max}"
        )));
    }
    Ok(())
}

pub(crate) fn validate_slug_id(
    raw: &str,
    label: &str,
    max_len: usize,
    allow_upper: bool,
) -> AppResult<String> {
    let id = raw.trim();
    if id.is_empty() || id.len() > max_len {
        return Err(AppError::bad_request(format!(
            "{label} must be 1..={max_len} characters"
        )));
    }
    let valid_byte = |b: u8| {
        b.is_ascii_lowercase()
            || b.is_ascii_digit()
            || b == b'_'
            || b == b'-'
            || (allow_upper && b.is_ascii_uppercase())
    };
    if !id.bytes().all(valid_byte) {
        let kind = if allow_upper {
            "ASCII letters, digits, '_' or '-'"
        } else {
            "lowercase letters, digits, '_' or '-'"
        };
        return Err(AppError::bad_request(format!(
            "{label} may only contain {kind}"
        )));
    }
    Ok(id.to_string())
}

pub(crate) fn validate_display_name(raw: &str, label: &str, max_len: usize) -> AppResult<String> {
    let name = raw.trim();
    if name.is_empty() || name.len() > max_len || name.chars().any(char::is_control) {
        return Err(AppError::bad_request(format!(
            "{label} must be 1..={max_len} printable characters"
        )));
    }
    Ok(name.to_string())
}

pub(crate) fn opt_trimmed_capped(raw: Option<&str>, max_chars: usize) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(max_chars).collect())
}

pub(crate) async fn broadcast_boot_stub(runner: &BinRunner, action: &str, extra: &[&str]) {
    let mut args = vec![
        "broadcast",
        "-n",
        "com.openlinklan.bootstub/.ControlReceiver",
        "-a",
        action,
    ];
    args.extend_from_slice(extra);
    let _ = runner.run("am", args).await;
}

pub(crate) async fn broadcast_send_sms(
    runner: &BinRunner,
    recipient: &str,
    body: &str,
    message_id: &str,
    slot: Option<u8>,
) -> AppResult<()> {
    let slot_str = slot.map(|s| s.min(1).to_string());
    let delivery_url = runner.delivery_url();
    let mut args = vec![
        "broadcast",
        "-a",
        "com.openlinklan.bootstub.ACTION_SEND_SMS",
        "-n",
        "com.openlinklan.bootstub/.ControlReceiver",
        "--es",
        "recipient",
        recipient,
        "--es",
        "body",
        body,
        "--es",
        "message_id",
        message_id,
    ];
    if let Some(ref s) = slot_str {
        args.extend_from_slice(&["--ei", "slot", s]);
    }
    if let Some(ref url) = delivery_url {
        args.extend_from_slice(&["--es", "delivery_url", url]);
    }
    runner.run_ok("am", args).await.map(|_| ())
}

use self::alert_bus::AlertBus;
use self::controls::ControlsManager;
use self::debloat::DebloatManager;
use self::lcd::LcdManager;
use self::profiles::ConfigProfilesManager;
use self::scheduler::SchedulerManager;
use self::sms::SmsStore;
use self::sms_forwarder::SmsForwarder;
use self::thermal_service::ThermalGovernorManager;
use self::web_push::WebPushManager;

#[derive(Clone)]
pub struct ServicesManager {
    pub sms: SmsStore,
    pub forwarder: SmsForwarder,
    pub push: WebPushManager,
    pub alerts: AlertBus,
    pub profiles: ConfigProfilesManager,
    pub scheduler: SchedulerManager,
    pub debloat: DebloatManager,
    pub lcd: LcdManager,
    pub thermal: ThermalGovernorManager,
    pub controls: ControlsManager,
}

impl ServicesManager {
    pub fn new(
        args: &CliArgs,
        config: Arc<RwLock<AgentConfig>>,
        runner: BinRunner,
        events: Arc<EventHub>,
        sysfs: Arc<SysfsAdapter>,
        logs: LogRing,
    ) -> Self {
        let push = WebPushManager::new(&runner, args.data_dir.clone(), logs.clone());
        let forwarder = SmsForwarder::new(
            runner.clone(),
            Arc::clone(&config),
            args.data_dir.clone(),
            logs.clone(),
            push.clone(),
        );
        let alerts = AlertBus::new(
            args.data_dir.clone(),
            forwarder.clone(),
            Arc::clone(&events),
            logs.clone(),
        );
        let profiles = ConfigProfilesManager::new(args.data_dir.clone(), logs.clone());
        let sms = SmsStore::new(
            runner.clone(),
            args.data_dir.clone(),
            Arc::clone(&events),
            logs.clone(),
            forwarder.clone(),
        );
        let scheduler = SchedulerManager::new(
            runner.clone(),
            Arc::clone(&config),
            args.data_dir.clone(),
            logs.clone(),
        );
        let debloat = DebloatManager::new(
            runner.clone(),
            Arc::clone(&config),
            args.data_dir.clone(),
            logs.clone(),
        );
        let lcd = LcdManager::new(
            runner,
            Arc::clone(&config),
            args.data_dir.clone(),
            Arc::clone(&events),
            logs.clone(),
        );
        let controls = ControlsManager::new(
            args.data_dir.clone(),
            args.sysfs_root.clone(),
            events,
            logs.clone(),
        );
        let thermal = ThermalGovernorManager::new(args, config, sysfs, lcd.clone(), logs);
        Self {
            sms,
            forwarder,
            push,
            alerts,
            profiles,
            scheduler,
            debloat,
            lcd,
            thermal,
            controls,
        }
    }

    pub fn start_background_tasks(&self) {
        self.forwarder.spawn_retry_worker();
        self.scheduler.spawn_timer();
        let debloat = self.debloat.clone();
        let lcd = self.lcd.clone();
        tokio::spawn(async move {
            debloat.reconcile_startup().await;
            lcd.reconcile_startup().await;
            lcd.invalidate_stock_lcd_mode();
        });
        let sms = self.sms.clone();
        tokio::spawn(async move {
            sms.warm_sync().await;
        });
    }

    pub async fn stock_lcd_mode(&self) -> StockLcdMode {
        let disabled = self.debloat.disabled_packages().await;
        self.lcd.stock_lcd_mode(&disabled).await
    }
}

#[cfg(test)]
mod tests;
