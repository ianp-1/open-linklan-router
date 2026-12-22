use clap::{Args, Subcommand};
use linklan_types::{
    ControlAction, ControlSimulateRequest, ControlSimulateResponse, ControlTiming, ControlTrigger,
    ControlsPreset, ControlsState, ControlsUpdateRequest,
};

use super::cli_enum;
use crate::client::Client;
use crate::error::CliResult;
use crate::output::{render_kv_card, render_table, OutputConfig};

#[derive(Debug, Args)]
pub struct ControlsArgs {
    #[command(subcommand)]
    pub command: Option<ControlsCommand>,
}

#[derive(Debug, Subcommand)]
pub enum ControlsCommand {
    /// Read current hardware button remapping preset, bindings, timing, and evdev grab status
    Get,
    /// Switch to a built-in button remapping preset
    Preset {
        #[arg(value_enum)]
        preset: CliControlsPreset,
    },
    /// Remap a single trigger to an action (and optionally adjust intercept or timing)
    Set {
        #[arg(long, value_enum)]
        trigger: CliControlTrigger,
        #[arg(long, value_enum)]
        action: CliControlAction,
        #[arg(long)]
        intercept: Option<bool>,
        #[arg(long)]
        hold_ms: Option<u16>,
        #[arg(long)]
        double_tap_ms: Option<u16>,
        #[arg(long)]
        chord_window_ms: Option<u16>,
        #[arg(long)]
        poweroff_hold_ms: Option<u16>,
    },
    /// Simulate or server-side dry-run (--dry-run) a remapped hardware button trigger
    Simulate {
        #[arg(value_enum)]
        trigger: CliControlTrigger,
    },
}

cli_enum! {
    #[value(rename_all = "snake_case")]
    pub enum CliControlsPreset => ControlsPreset {
        Stock,
        #[value(alias = "two-button-nav")] TwoButtonNav,
        #[value(alias = "field-shortcuts", alias = "travel-shortcuts", alias = "travel_shortcuts")] FieldShortcuts,
    }
}

cli_enum! {
    #[value(rename_all = "snake_case")]
    pub enum CliControlTrigger => ControlTrigger {
        #[value(alias = "power-short")] PowerShort,
        #[value(alias = "power-double")] PowerDouble,
        #[value(alias = "power-long")] PowerLong,
        #[value(alias = "side-short")] SideShort,
        #[value(alias = "side-double")] SideDouble,
        #[value(alias = "side-long")] SideLong,
        #[value(alias = "chord-short")] ChordShort,
        #[value(alias = "chord-long")] ChordLong,
    }
}

cli_enum! {
    #[value(rename_all = "snake_case")]
    pub enum CliControlAction => ControlAction {
        None, NavNext, NavPrev, Confirm, NavHome, ScreenSleep, CycleWifiQr, ToggleSignalFinder,
        ToggleTailscale, ToggleWireguard, ToggleDoh, ToggleWifiAp, WanReprobe, SwitchSimSlot,
        ClearRfLocks, ModemReset, RunSpeedtest, CycleChargePreset, ToggleTopUp,
        ToggleLcdStealth, RebootRouter,
    }
}

pub async fn run_controls(
    client: &Client,
    out: &OutputConfig,
    args: ControlsArgs,
) -> CliResult<()> {
    match args.command.unwrap_or(ControlsCommand::Get) {
        ControlsCommand::Get => emit_controls_state(out, &client.get_json("/api/controls").await?),
        ControlsCommand::Preset { preset } => {
            let req = ControlsUpdateRequest {
                preset: Some(preset.into()),
                ..Default::default()
            };
            if client.dry_run_if(
                out,
                "PUT",
                "/api/controls",
                serde_json::to_value(&req).ok(),
                Some("Updates LA7-5G hardware button remapping preset"),
            )? {
                return Ok(());
            }
            emit_controls_state(out, &client.put_json("/api/controls", &req).await?)
        }
        ControlsCommand::Set {
            trigger,
            action,
            intercept,
            hold_ms,
            double_tap_ms,
            chord_window_ms,
            poweroff_hold_ms,
        } => {
            let cur: ControlsState = client.get_json("/api/controls").await?;
            let mut bindings = cur.bindings.clone();
            bindings.set_action(trigger.into(), action.into());
            let timing = (hold_ms.is_some()
                || double_tap_ms.is_some()
                || chord_window_ms.is_some()
                || poweroff_hold_ms.is_some())
            .then(|| ControlTiming {
                hold_ms: hold_ms.unwrap_or(cur.timing.hold_ms),
                double_tap_ms: double_tap_ms.unwrap_or(cur.timing.double_tap_ms),
                chord_window_ms: chord_window_ms.unwrap_or(cur.timing.chord_window_ms),
                poweroff_hold_ms: poweroff_hold_ms.unwrap_or(cur.timing.poweroff_hold_ms),
            });
            let req = ControlsUpdateRequest {
                preset: None,
                intercept_power_button: intercept,
                bindings: Some(bindings),
                timing,
            };
            if client.dry_run_if(
                out,
                "PUT",
                "/api/controls",
                serde_json::to_value(&req).ok(),
                Some("Updates LA7-5G hardware button binding"),
            )? {
                return Ok(());
            }
            emit_controls_state(out, &client.put_json("/api/controls", &req).await?)
        }
        ControlsCommand::Simulate { trigger } => {
            let req = ControlSimulateRequest {
                trigger: trigger.into(),
                dry_run: out.dry_run,
            };
            let res: ControlSimulateResponse = client
                .post_json("/api/controls/simulate", Some(&req))
                .await?;
            out.emit_data(&res, |r| {
                format!(
                    "ok={} trigger={} action={} executed={} feedback={} lcd_command={}",
                    r.ok,
                    r.trigger.as_str(),
                    r.action.short_label(),
                    r.executed,
                    r.feedback,
                    r.lcd_command.as_deref().unwrap_or("-")
                )
            })
        }
    }
}

fn emit_controls_state(out: &OutputConfig, st: &ControlsState) -> CliResult<()> {
    out.emit_data(st, |c| {
        let card = render_kv_card(
            "Hardware Controls",
            &[
                ("Preset", format!("{:?}", c.preset)),
                ("Intercept Power", c.intercept_power_button.to_string()),
                (
                    "evdev / uinput / grab",
                    format!(
                        "{} / {} / {} ({})",
                        c.runtime.evdev_available,
                        c.runtime.uinput_available,
                        c.runtime.grab_active,
                        c.runtime.input_device.as_deref().unwrap_or("-")
                    ),
                ),
                (
                    "Timing (ms)",
                    format!(
                        "hold={} double={} chord={} poweroff={}",
                        c.timing.hold_ms,
                        c.timing.double_tap_ms,
                        c.timing.chord_window_ms,
                        c.timing.poweroff_hold_ms
                    ),
                ),
                (
                    "Last Event",
                    match (&c.runtime.last_trigger, &c.runtime.last_feedback) {
                        (Some(t), Some(fb)) => format!("{} -> {fb}", t.as_str()),
                        _ => "-".into(),
                    },
                ),
            ],
            out.no_color,
        );
        let rows: Vec<Vec<String>> = ControlTrigger::ALL
            .iter()
            .map(|t| {
                vec![
                    t.as_str().into(),
                    c.bindings.action_for(*t).short_label().into(),
                ]
            })
            .collect();
        format!(
            "{card}\n{}",
            render_table(&["TRIGGER", "ACTION"], &rows, out.no_color)
        )
    })
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::*;
    use crate::commands::{Cli, Commands};
    use crate::sse::normalize_event_type;

    #[test]
    fn cli_controls_subcommands_parse_and_serialize_cleanly() {
        Cli::command().debug_assert();

        let parsed_get = Cli::try_parse_from(["linklan", "controls", "get"]).unwrap();
        assert!(matches!(
            parsed_get.command,
            Commands::Controls(ControlsArgs {
                command: Some(ControlsCommand::Get)
            })
        ));

        let parsed_preset =
            Cli::try_parse_from(["linklan", "controls", "preset", "two_button_nav"]).unwrap();
        match parsed_preset.command {
            Commands::Controls(ControlsArgs {
                command: Some(ControlsCommand::Preset { preset }),
            }) => {
                let req = ControlsUpdateRequest {
                    preset: Some(preset.into()),
                    ..Default::default()
                };
                assert_eq!(
                    serde_json::to_value(&req).unwrap()["preset"],
                    "two_button_nav"
                );
            }
            other => panic!("unexpected command: {other:?}"),
        }

        for alias in ["field_shortcuts", "field-shortcuts", "travel-shortcuts"] {
            let parsed_field =
                Cli::try_parse_from(["linklan", "controls", "preset", alias]).unwrap();
            match parsed_field.command {
                Commands::Controls(ControlsArgs {
                    command: Some(ControlsCommand::Preset { preset }),
                }) => {
                    let req = ControlsUpdateRequest {
                        preset: Some(preset.into()),
                        ..Default::default()
                    };
                    assert_eq!(
                        serde_json::to_value(&req).unwrap()["preset"],
                        "field_shortcuts"
                    );
                }
                other => panic!("unexpected command: {other:?}"),
            }
        }

        let parsed_set = Cli::try_parse_from([
            "linklan",
            "controls",
            "set",
            "--trigger",
            "chord_long",
            "--action",
            "toggle_tailscale",
        ])
        .unwrap();
        match parsed_set.command {
            Commands::Controls(ControlsArgs {
                command:
                    Some(ControlsCommand::Set {
                        trigger, action, ..
                    }),
            }) => {
                let trig: ControlTrigger = trigger.into();
                let act: ControlAction = action.into();
                assert_eq!(trig, ControlTrigger::ChordLong);
                assert_eq!(act, ControlAction::ToggleTailscale);
                assert_eq!(serde_json::to_value(trig).unwrap(), "chord_long");
                assert_eq!(serde_json::to_value(act).unwrap(), "toggle_tailscale");
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let parsed_sim = Cli::try_parse_from([
            "linklan",
            "controls",
            "simulate",
            "chord_short",
            "--dry-run",
        ])
        .unwrap();
        assert!(parsed_sim.global.dry_run);
        match parsed_sim.command {
            Commands::Controls(ControlsArgs {
                command: Some(ControlsCommand::Simulate { trigger }),
            }) => {
                let v = serde_json::to_value(&ControlSimulateRequest {
                    trigger: trigger.into(),
                    dry_run: parsed_sim.global.dry_run,
                })
                .unwrap();
                assert_eq!(v["trigger"], "chord_short");
                assert_eq!(v["dry_run"], true);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        assert_eq!(normalize_event_type("controls"), "controls");
        assert_eq!(normalize_event_type("ControlsEvent"), "controls");
        assert_eq!(normalize_event_type("controls_event"), "controls");
    }
}
