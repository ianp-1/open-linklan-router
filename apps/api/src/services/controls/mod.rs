pub mod evdev;
pub mod executor;
pub mod fsm;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{watch, RwLock};
use tokio::task::JoinHandle;

use crate::clock::now_rfc3339;
use crate::config::write_json_atomic;
use crate::error::AppResult;
use crate::events::EventHub;
use crate::lifecycle::ShutdownSignal;
use crate::redact::LogRing;
use crate::services::check_range;
use crate::state::AppState;
use crate::types::{
    ControlAction, ControlBindings, ControlTiming, ControlTrigger, ControlsEventKind,
    ControlsPreset, ControlsRuntimeStatus, ControlsState, ControlsUpdateRequest,
    SseControlsEventData, SseEvent,
};

use self::evdev::{
    is_display_awake, probe_hardware, trigger_emergency_poweroff, trigger_wake_display,
    EvdevGrabHandle, GrabAttempt,
};
use self::fsm::{ControlsFsm, FsmOutput, RawKeyEvent};

const HOLD_MS_MIN: u16 = 500;
const HOLD_MS_MAX: u16 = 2500;
const DOUBLE_TAP_MS_MIN: u16 = 180;
const DOUBLE_TAP_MS_MAX: u16 = 600;
const CHORD_WINDOW_MS_MIN: u16 = 80;
const CHORD_WINDOW_MS_MAX: u16 = 450;
const POWEROFF_HOLD_MS_MIN: u16 = 3000;
const POWEROFF_HOLD_MS_MAX: u16 = 6000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedControlsConfig {
    preset: ControlsPreset,
    intercept_power_button: bool,
    bindings: ControlBindings,
    timing: ControlTiming,
}

impl Default for PersistedControlsConfig {
    fn default() -> Self {
        Self {
            preset: ControlsPreset::Stock,
            intercept_power_button: false,
            bindings: ControlBindings::for_preset(ControlsPreset::Stock),
            timing: ControlTiming::default(),
        }
    }
}

#[derive(Debug, Clone)]
struct WorkerConfigSnapshot {
    intercept_power_button: bool,
    bindings: ControlBindings,
    timing: ControlTiming,
}

#[derive(Clone)]
pub struct ControlsManager {
    state_path: PathBuf,
    sysfs_root: PathBuf,
    events: Arc<EventHub>,
    logs: LogRing,
    state: Arc<RwLock<ControlsState>>,
    config_tx: Arc<watch::Sender<WorkerConfigSnapshot>>,
}

impl ControlsManager {
    pub fn new(
        data_dir: PathBuf,
        sysfs_root: PathBuf,
        events: Arc<EventHub>,
        logs: LogRing,
    ) -> Self {
        let state_path = data_dir.join("state/controls.json");
        let persisted = load_persisted(&state_path, &logs);
        let probe = probe_hardware();
        let initial = ControlsState {
            preset: persisted
                .bindings
                .infer_preset(persisted.intercept_power_button),
            intercept_power_button: persisted.intercept_power_button,
            bindings: persisted.bindings.clone(),
            timing: persisted.timing.clone(),
            runtime: ControlsRuntimeStatus {
                evdev_available: probe.evdev_available,
                uinput_available: probe.uinput_available,
                grab_active: false,
                input_device: probe.input_device.map(|p| p.to_string_lossy().into_owned()),
                ..Default::default()
            },
        };
        let (tx, _rx) = watch::channel(WorkerConfigSnapshot {
            intercept_power_button: initial.intercept_power_button,
            bindings: initial.bindings.clone(),
            timing: initial.timing.clone(),
        });
        Self {
            state_path,
            sysfs_root,
            events,
            logs,
            state: Arc::new(RwLock::new(initial)),
            config_tx: Arc::new(tx),
        }
    }

    pub async fn get_state(&self) -> ControlsState {
        self.state.read().await.clone()
    }

    pub async fn update_controls(&self, req: ControlsUpdateRequest) -> AppResult<ControlsState> {
        if let Some(ref timing) = req.timing {
            validate_timing(timing)?;
        }

        let updated = {
            let mut st = self.state.write().await;
            let mut bindings = st.bindings.clone();
            let mut intercept = st.intercept_power_button;
            let mut timing = st.timing.clone();

            if let Some(t) = req.timing {
                timing = t;
            }

            if let Some(b) = req.bindings {
                bindings = b;
                intercept = match req.intercept_power_button {
                    Some(explicit) => explicit,
                    None if bindings.uses_power_or_chord() => true,
                    None if req.preset == Some(ControlsPreset::Stock) => false,
                    None => intercept,
                };
            } else if let Some(preset) = req.preset {
                if preset != ControlsPreset::Custom {
                    bindings = ControlBindings::for_preset(preset);
                    intercept = req
                        .intercept_power_button
                        .unwrap_or(preset != ControlsPreset::Stock);
                } else if let Some(explicit) = req.intercept_power_button {
                    intercept = explicit;
                }
            } else if let Some(explicit) = req.intercept_power_button {
                intercept = explicit;
            }

            let inferred_preset = bindings.infer_preset(intercept);
            let persisted = PersistedControlsConfig {
                preset: inferred_preset,
                intercept_power_button: intercept,
                bindings: bindings.clone(),
                timing: timing.clone(),
            };
            write_json_atomic(self.state_path.clone(), &persisted, 0o600).await?;

            st.preset = inferred_preset;
            st.intercept_power_button = intercept;
            st.bindings = bindings;
            st.timing = timing;
            if !intercept {
                st.runtime.grab_active = false;
            }
            st.clone()
        };

        self.config_tx.send_replace(WorkerConfigSnapshot {
            intercept_power_button: updated.intercept_power_button,
            bindings: updated.bindings.clone(),
            timing: updated.timing.clone(),
        });

        self.events
            .publish(SseEvent::ControlsEvent(SseControlsEventData {
                timestamp: now_rfc3339(),
                kind: ControlsEventKind::ConfigUpdated,
                command: None,
                trigger: None,
                action: None,
                feedback: None,
                preset: updated.preset,
                intercept_power_button: updated.intercept_power_button,
            }));

        Ok(updated)
    }

    pub async fn record_event(
        &self,
        trigger: ControlTrigger,
        action: ControlAction,
        feedback: String,
        timestamp: String,
    ) {
        let mut st = self.state.write().await;
        st.runtime.last_trigger = Some(trigger);
        st.runtime.last_action = Some(action);
        st.runtime.last_feedback = Some(feedback);
        st.runtime.last_event_at = Some(timestamp);
    }

    async fn update_runtime_probe(&self, grab_active: bool, input_device: Option<String>) {
        let mut st = self.state.write().await;
        st.runtime.grab_active = grab_active;
        if let Some(dev) = input_device {
            st.runtime.evdev_available = true;
            st.runtime.input_device = Some(dev);
        }
    }

    async fn mark_evdev_unavailable(&self) {
        let mut st = self.state.write().await;
        st.runtime.evdev_available = false;
        st.runtime.grab_active = false;
    }

    pub fn spawn_worker(&self, app: AppState, mut shutdown: ShutdownSignal) -> JoinHandle<()> {
        let manager = self.clone();
        let mut config_rx = self.config_tx.subscribe();
        tokio::spawn(async move {
            let epoch = Instant::now();
            let mut fsm = ControlsFsm::new();
            let mut grab: Option<EvdevGrabHandle> = None;
            let mut logged_unavailable = false;

            loop {
                if shutdown.is_triggered() {
                    break;
                }

                let cfg = config_rx.borrow_and_update().clone();
                if !cfg.intercept_power_button {
                    if release_grab(&mut grab, &mut fsm, &manager).await {
                        manager
                            .logs
                            .push("INFO", "controls", "released EVIOCGRAB (stock mode)");
                    }
                    if wait_or_interrupt(&mut shutdown, &mut config_rx, None).await {
                        break;
                    }
                    continue;
                }

                if grab.is_none() {
                    let probe = probe_hardware();
                    let Some(dev_path) = probe.input_device else {
                        manager.mark_evdev_unavailable().await;
                        if !logged_unavailable {
                            logged_unavailable = true;
                            manager.logs.push(
                                "INFO",
                                "controls",
                                "evdev input device unavailable; simulate API remains active",
                            );
                        }
                        if wait_or_interrupt(
                            &mut shutdown,
                            &mut config_rx,
                            Some(Duration::from_secs(5)),
                        )
                        .await
                        {
                            break;
                        }
                        continue;
                    };

                    match EvdevGrabHandle::try_acquire(&dev_path) {
                        GrabAttempt::Acquired(handle) => {
                            logged_unavailable = false;
                            let dev_str = handle.device_path().to_string_lossy().into_owned();
                            let uinput_wake = handle.has_uinput();
                            manager.logs.push(
                                "INFO",
                                "controls",
                                &format!(
                                    "acquired EVIOCGRAB on {dev_str} (uinput_wake={uinput_wake})"
                                ),
                            );
                            manager.update_runtime_probe(true, Some(dev_str)).await;
                            grab = Some(handle);
                        }
                        GrabAttempt::KeysHeld => {
                            // Formal invariant: defer EVIOCGRAB until physical keys are idle.
                            if wait_or_interrupt(
                                &mut shutdown,
                                &mut config_rx,
                                Some(Duration::from_millis(100)),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        GrabAttempt::Unavailable(reason) => {
                            manager.update_runtime_probe(false, None).await;
                            if !logged_unavailable {
                                logged_unavailable = true;
                                manager.logs.push(
                                    "INFO",
                                    "controls",
                                    &format!("evdev grab unavailable: {reason}"),
                                );
                            }
                            if wait_or_interrupt(
                                &mut shutdown,
                                &mut config_rx,
                                Some(Duration::from_secs(5)),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                    }
                }

                let deadline_fut = async {
                    if let Some(dl_ms) =
                        fsm.next_deadline_ms(&cfg.timing, cfg.intercept_power_button)
                    {
                        let now_ms = elapsed_ms(epoch);
                        let wait = dl_ms.saturating_sub(now_ms);
                        tokio::time::sleep(Duration::from_millis(wait)).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                };

                let Some(ref active_grab) = grab else {
                    continue;
                };

                let outputs = tokio::select! {
                    biased;
                    () = shutdown.wait() => break,
                    res = config_rx.changed() => {
                        if res.is_err() { break; }
                        Vec::new()
                    }
                    () = deadline_fut => {
                        fsm.tick(elapsed_ms(epoch), &cfg.bindings, &cfg.timing, cfg.intercept_power_button)
                    }
                    ev_res = active_grab.next_key_event() => match ev_res {
                        Ok((key, pressed)) => {
                            let awake = is_display_awake(&manager.sysfs_root);
                            fsm.on_key_event(
                                RawKeyEvent { key, pressed, now_ms: elapsed_ms(epoch) },
                                awake,
                                &cfg.bindings,
                                &cfg.timing,
                                cfg.intercept_power_button,
                            )
                        }
                        Err(err) => {
                            manager.logs.push("WARN", "controls", &format!("evdev read error: {err}"));
                            release_grab(&mut grab, &mut fsm, &manager).await;
                            Vec::new()
                        }
                    }
                };

                for out in outputs {
                    match out {
                        FsmOutput::ForwardPowerOff => {
                            release_grab(&mut grab, &mut fsm, &manager).await;
                            trigger_emergency_poweroff(&app.runner, &manager.logs).await;
                            break;
                        }
                        FsmOutput::WakeDisplay => {
                            trigger_wake_display(grab.as_ref(), &app.runner, &manager.logs).await;
                        }
                        FsmOutput::FireTrigger(trigger) => {
                            let _ = executor::execute_action(&app, trigger, false).await;
                        }
                    }
                }
            }

            if let Some(handle) = grab.take() {
                handle.release();
                manager.update_runtime_probe(false, None).await;
            }
        })
    }
}

async fn release_grab(
    grab: &mut Option<EvdevGrabHandle>,
    fsm: &mut ControlsFsm,
    manager: &ControlsManager,
) -> bool {
    let Some(handle) = grab.take() else {
        return false;
    };
    handle.release();
    fsm.reset();
    manager.update_runtime_probe(false, None).await;
    true
}

async fn wait_or_interrupt(
    shutdown: &mut ShutdownSignal,
    config_rx: &mut watch::Receiver<WorkerConfigSnapshot>,
    delay: Option<Duration>,
) -> bool {
    let sleep_fut = async {
        match delay {
            Some(d) => tokio::time::sleep(d).await,
            None => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        biased;
        () = shutdown.wait() => true,
        res = config_rx.changed() => res.is_err(),
        () = sleep_fut => false,
    }
}

pub fn validate_timing(t: &ControlTiming) -> AppResult<()> {
    for (name, val, min, max) in [
        ("hold_ms", t.hold_ms, HOLD_MS_MIN, HOLD_MS_MAX),
        (
            "double_tap_ms",
            t.double_tap_ms,
            DOUBLE_TAP_MS_MIN,
            DOUBLE_TAP_MS_MAX,
        ),
        (
            "chord_window_ms",
            t.chord_window_ms,
            CHORD_WINDOW_MS_MIN,
            CHORD_WINDOW_MS_MAX,
        ),
        (
            "poweroff_hold_ms",
            t.poweroff_hold_ms,
            POWEROFF_HOLD_MS_MIN,
            POWEROFF_HOLD_MS_MAX,
        ),
    ] {
        check_range(name, val, min, max)?;
    }
    Ok(())
}

fn elapsed_ms(epoch: Instant) -> u64 {
    u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn migrate_legacy_controls_value(val: &mut serde_json::Value) {
    if let Some(bindings) = val
        .get_mut("bindings")
        .and_then(serde_json::Value::as_object_mut)
    {
        for action in bindings.values_mut() {
            if action.as_str() == Some("cycle_travel_scene") {
                *action = serde_json::Value::String("cycle_charge_preset".to_string());
            }
        }
    }
}

fn load_persisted(path: &Path, logs: &LogRing) -> PersistedControlsConfig {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return PersistedControlsConfig::default();
    };
    let mut value = match serde_json::from_str::<serde_json::Value>(&raw) {
        Ok(v) => v,
        Err(err) => {
            logs.push(
                "WARN",
                "controls",
                &format!("failed to parse controls.json ({err}); resetting to stock"),
            );
            return PersistedControlsConfig::default();
        }
    };
    migrate_legacy_controls_value(&mut value);
    match serde_json::from_value::<PersistedControlsConfig>(value) {
        Ok(cfg) if validate_timing(&cfg.timing).is_ok() => cfg,
        Ok(_) => {
            logs.push(
                "WARN",
                "controls",
                "persisted controls.json had out-of-range timing; resetting to stock",
            );
            PersistedControlsConfig::default()
        }
        Err(err) => {
            logs.push(
                "WARN",
                "controls",
                &format!("failed to parse controls.json ({err}); resetting to stock"),
            );
            PersistedControlsConfig::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AppError;

    #[tokio::test]
    async fn manager_persists_presets_validates_timing_and_emits_sse() {
        let tmp = tempfile::tempdir().unwrap();
        let events = Arc::new(EventHub::new());
        let (mut sub, _) = events.subscribe(None);
        let mgr = ControlsManager::new(
            tmp.path().to_path_buf(),
            tmp.path().join("sys"),
            Arc::clone(&events),
            LogRing::new(),
        );

        let initial = mgr.get_state().await;
        assert_eq!(initial.preset, ControlsPreset::Stock);
        assert!(!initial.intercept_power_button);

        // Apply TwoButtonNav preset -> auto-enables intercept_power_button and persists to disk.
        let updated = mgr
            .update_controls(ControlsUpdateRequest {
                preset: Some(ControlsPreset::TwoButtonNav),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(updated.preset, ControlsPreset::TwoButtonNav);
        assert!(updated.intercept_power_button);
        assert_eq!(updated.bindings.chord_short, ControlAction::Confirm);
        assert!(tmp.path().join("state/controls.json").exists());

        let ev = sub.rx.recv().await.unwrap();
        match ev.event {
            SseEvent::ControlsEvent(d) => {
                assert_eq!(d.kind, ControlsEventKind::ConfigUpdated);
                assert_eq!(d.preset, ControlsPreset::TwoButtonNav);
                assert!(d.intercept_power_button);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // Reload from disk in a fresh manager instance.
        let reloaded = ControlsManager::new(
            tmp.path().to_path_buf(),
            tmp.path().join("sys"),
            Arc::clone(&events),
            LogRing::new(),
        )
        .get_state()
        .await;
        assert_eq!(reloaded.preset, ControlsPreset::TwoButtonNav);
        assert!(reloaded.intercept_power_button);

        // Out-of-bounds timing rejected with 400 BadRequest.
        let bad = mgr
            .update_controls(ControlsUpdateRequest {
                timing: Some(ControlTiming {
                    hold_ms: 100,
                    ..Default::default()
                }),
                ..Default::default()
            })
            .await;
        assert!(matches!(bad, Err(AppError::BadRequest(_))));
    }

    #[tokio::test]
    async fn load_persisted_migrates_legacy_travel_shortcuts_and_cycle_travel_scene() {
        let tmp = tempfile::tempdir().unwrap();
        let state_dir = tmp.path().join("state");
        std::fs::create_dir_all(&state_dir).unwrap();
        let legacy_json = serde_json::json!({
            "preset": "travel_shortcuts",
            "intercept_power_button": true,
            "bindings": {
                "power_short": "nav_prev",
                "power_double": "screen_sleep",
                "power_long": "screen_sleep",
                "side_short": "nav_next",
                "side_double": "cycle_travel_scene",
                "side_long": "toggle_tailscale",
                "chord_short": "confirm",
                "chord_long": "toggle_wifi_ap"
            },
            "timing": {
                "hold_ms": 1100,
                "double_tap_ms": 300,
                "chord_window_ms": 220,
                "poweroff_hold_ms": 4000
            }
        });
        std::fs::write(
            state_dir.join("controls.json"),
            serde_json::to_string_pretty(&legacy_json).unwrap(),
        )
        .unwrap();

        let mgr = ControlsManager::new(
            tmp.path().to_path_buf(),
            tmp.path().join("sys"),
            Arc::new(EventHub::new()),
            LogRing::new(),
        );
        let state = mgr.get_state().await;
        assert_eq!(state.preset, ControlsPreset::FieldShortcuts);
        assert!(state.intercept_power_button);
        assert_eq!(state.bindings.side_double, ControlAction::CycleChargePreset);
        assert_eq!(state.timing.hold_ms, 1100);
    }
}
