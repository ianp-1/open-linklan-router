use std::time::Duration;

use crate::clock::now_rfc3339;
use crate::error::AppResult;
use crate::events::publish_power_event;
use crate::net::speedtest::run_speedtest;
use crate::net_plane::WG_DEFAULT_ID;
use crate::state::AppState;
use crate::types::{
    ControlAction, ControlSimulateResponse, ControlTrigger, ControlsEventKind, DeskChargePreset,
    DohUpdateRequest, LcdSettingsUpdateRequest, PowerChargingUpdateRequest, SpeedtestRequest,
    SseControlsEventData, SseEvent,
};

pub async fn execute_action(
    app: &AppState,
    trigger: ControlTrigger,
    dry_run: bool,
) -> AppResult<ControlSimulateResponse> {
    let snapshot = app.services.controls.get_state().await;
    let action = snapshot.bindings.action_for(trigger);
    let lcd_command = action.lcd_command().map(str::to_string);

    if dry_run || action == ControlAction::None {
        return Ok(ControlSimulateResponse {
            ok: true,
            trigger,
            action,
            executed: false,
            feedback: if dry_run {
                format!("DRY RUN: {}", action.short_label())
            } else {
                action.short_label().to_string()
            },
            lcd_command: dry_run.then_some(lcd_command).flatten(),
        });
    }

    let is_lcd_action = matches!(
        action,
        ControlAction::NavNext
            | ControlAction::NavPrev
            | ControlAction::Confirm
            | ControlAction::NavHome
            | ControlAction::CycleWifiQr
            | ControlAction::ToggleSignalFinder
            | ControlAction::ScreenSleep
    );
    if is_lcd_action {
        if action == ControlAction::ScreenSleep {
            if let Err(err) = app.runner.run("input", ["keyevent", "223"]).await {
                app.logs.push(
                    "DEBUG",
                    "controls",
                    &format!("screen_sleep input keyevent 223 failed: {err}"),
                );
            }
        }
        let feedback = action.short_label().to_string();
        record_and_broadcast(
            app,
            ControlsEventKind::LcdCommand,
            lcd_command.clone(),
            trigger,
            action,
            &feedback,
            snapshot.preset,
            snapshot.intercept_power_button,
        )
        .await;
        return Ok(ControlSimulateResponse {
            ok: true,
            trigger,
            action,
            executed: true,
            feedback,
            lcd_command,
        });
    }

    let (ok, executed, feedback) = match run_router_action(app, action).await {
        Ok((ok, executed, msg)) => (ok, executed, msg),
        Err(e) => {
            app.logs.push(
                "WARN",
                "controls",
                &format!("action {} failed: {e}", action.short_label()),
            );
            (false, false, format!("{} ERR", action.short_label()))
        }
    };
    record_and_broadcast(
        app,
        ControlsEventKind::Feedback,
        None,
        trigger,
        action,
        &feedback,
        snapshot.preset,
        snapshot.intercept_power_button,
    )
    .await;

    Ok(ControlSimulateResponse {
        ok,
        trigger,
        action,
        executed,
        feedback,
        lcd_command: None,
    })
}

async fn run_router_action(
    app: &AppState,
    action: ControlAction,
) -> AppResult<(bool, bool, String)> {
    let ok = |msg: &str| Ok((true, true, msg.to_string()));
    match action {
        ControlAction::ToggleTailscale => {
            let st = app.net.tailscale.get_status().await?;
            if st.enabled || st.running {
                app.net.tailscale.down().await?;
                ok("TAILSCALE OFF")
            } else {
                app.net.tailscale.up().await?;
                ok("TAILSCALE ON")
            }
        }
        ControlAction::ToggleWireguard => {
            let Some(backend) = app.net.vpn.get(WG_DEFAULT_ID) else {
                return Ok((false, false, "WG NOT CONFIGURED".to_string()));
            };
            if backend.status().await?.running {
                backend.stop().await?;
                ok("WG OFF")
            } else {
                backend.start().await?;
                ok("WG ON")
            }
        }
        ControlAction::ToggleDoh => {
            let st = app.net.doh.get_status().await?;
            let next_enabled = !st.enabled;
            app.net
                .doh
                .update(DohUpdateRequest {
                    enabled: next_enabled,
                    provider: st.provider,
                    custom_url: st.custom_url,
                    nextdns_profile_id: st.nextdns_profile_id,
                })
                .await?;
            ok(if next_enabled { "DOH ON" } else { "DOH OFF" })
        }
        ControlAction::ToggleWifiAp => {
            let next = !app.net.softap.get_softap().await?.enabled;
            app.net.softap.set_enabled(next).await?;
            ok(if next { "WIFI AP ON" } else { "WIFI AP OFF" })
        }
        ControlAction::WanReprobe => {
            app.net.wan.trigger_probe_now().await?;
            ok("WAN PROBE OK")
        }
        ControlAction::SwitchSimSlot => {
            let next_slot = u8::from(app.modem.get_sim_slot().await?.slot == 0);
            app.modem.set_sim_slot(next_slot).await?;
            app.esim.invalidate_hardware_cache();
            Ok((true, true, format!("SIM SLOT {}", next_slot + 1)))
        }
        ControlAction::ClearRfLocks => {
            app.modem.reset_radio_defaults().await?;
            ok("RF AUTO")
        }
        ControlAction::ModemReset => {
            app.modem.reset_modem().await?;
            app.esim.invalidate_hardware_cache();
            ok("MODEM RESET")
        }
        ControlAction::RunSpeedtest => {
            let app_bg = app.clone();
            tokio::spawn(async move {
                let msg =
                    match run_speedtest(app_bg.net.runner(), SpeedtestRequest::default()).await {
                        Ok(res) => format!("DL {:.0}M UL {:.0}M", res.dl_mbps, res.ul_mbps),
                        Err(err) => {
                            app_bg.logs.push(
                                "WARN",
                                "controls",
                                &format!("speedtest action failed: {err}"),
                            );
                            "SPEEDTEST ERR".to_string()
                        }
                    };
                let snap = app_bg.services.controls.get_state().await;
                app_bg
                    .events
                    .publish(SseEvent::ControlsEvent(SseControlsEventData {
                        timestamp: now_rfc3339(),
                        kind: ControlsEventKind::Feedback,
                        command: None,
                        trigger: None,
                        action: Some(ControlAction::RunSpeedtest),
                        feedback: Some(msg),
                        preset: snap.preset,
                        intercept_power_button: snap.intercept_power_button,
                    }));
            });
            ok("SPEEDTEST...")
        }
        ControlAction::CycleChargePreset => {
            let chg = app.sysfs.get_enriched_charging().await?;
            let cur = chg
                .desk_preset
                .unwrap_or_else(|| DeskChargePreset::from_settings(chg.enable_sc, chg.sc_tuisoc));
            let next = match cur {
                DeskChargePreset::Off => DeskChargePreset::Desk50,
                DeskChargePreset::Desk50 => DeskChargePreset::Desk60,
                DeskChargePreset::Desk60 => DeskChargePreset::Daily80,
                DeskChargePreset::Daily80 | DeskChargePreset::Custom => DeskChargePreset::Off,
            };
            let updated = app
                .sysfs
                .update_charging(PowerChargingUpdateRequest {
                    desk_preset: Some(next),
                    ..Default::default()
                })
                .await?;
            let _ = app
                .config_store
                .update(|cfg| {
                    cfg.power.enable_sc = updated.enable_sc;
                    cfg.power.sc_tuisoc = updated.sc_tuisoc;
                    cfg.power.sc_ibat_limit = updated.sc_ibat_limit;
                    cfg.power.desk_preset = next;
                })
                .await;
            publish_power_event(&app.events, &app.sysfs, &updated, now_rfc3339()).await;
            ok(match next {
                DeskChargePreset::Desk50 => "CAP 50%",
                DeskChargePreset::Desk60 => "CAP 60%",
                DeskChargePreset::Daily80 => "CAP 80%",
                DeskChargePreset::Off | DeskChargePreset::Custom => "CAP OFF",
            })
        }
        ControlAction::ToggleTopUp => {
            let chg = app.sysfs.get_enriched_charging().await?;
            let msg = if chg.top_up_active.unwrap_or(false) {
                app.sysfs.cancel_top_up().await?;
                "TOP-UP OFF"
            } else {
                app.sysfs.start_top_up(None).await?;
                "TOP-UP 100%"
            };
            let updated = app.sysfs.get_enriched_charging().await?;
            publish_power_event(&app.events, &app.sysfs, &updated, now_rfc3339()).await;
            ok(msg)
        }
        ControlAction::ToggleLcdStealth => {
            let next = !app.services.lcd.get_settings().await?.stealth;
            app.services
                .lcd
                .update_settings(LcdSettingsUpdateRequest {
                    stealth: Some(next),
                    ..Default::default()
                })
                .await?;
            ok(if next { "STEALTH ON" } else { "STEALTH OFF" })
        }
        ControlAction::RebootRouter => {
            app.logs.push(
                "INFO",
                "controls",
                "device reboot requested via hardware control (delay=2s)",
            );
            let (runner, logs) = (app.runner.clone(), app.logs.clone());
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                if let Err(err) = runner.run("svc", ["power", "reboot"]).await {
                    logs.push(
                        "WARN",
                        "controls",
                        &format!("svc power reboot failed: {err}"),
                    );
                }
            });
            ok("REBOOT 2S")
        }
        _ => Ok((true, false, action.short_label().to_string())),
    }
}

#[allow(clippy::too_many_arguments)]
async fn record_and_broadcast(
    app: &AppState,
    kind: ControlsEventKind,
    command: Option<String>,
    trigger: ControlTrigger,
    action: ControlAction,
    feedback: &str,
    preset: crate::types::ControlsPreset,
    intercept_power_button: bool,
) {
    let ts = now_rfc3339();
    app.services
        .controls
        .record_event(trigger, action, feedback.to_string(), ts.clone())
        .await;
    app.events
        .publish(SseEvent::ControlsEvent(SseControlsEventData {
            timestamp: ts,
            kind,
            command,
            trigger: Some(trigger),
            action: Some(action),
            feedback: Some(feedback.to_string()),
            preset,
            intercept_power_button,
        }));
}
