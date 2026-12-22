use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ControlsPreset {
    #[default]
    Stock,
    TwoButtonNav,
    #[serde(alias = "travel_shortcuts")]
    FieldShortcuts,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlTrigger {
    PowerShort,
    PowerDouble,
    PowerLong,
    SideShort,
    SideDouble,
    SideLong,
    ChordShort,
    ChordLong,
}

impl ControlTrigger {
    pub const ALL: [Self; 8] = [
        Self::PowerShort,
        Self::PowerDouble,
        Self::PowerLong,
        Self::SideShort,
        Self::SideDouble,
        Self::SideLong,
        Self::ChordShort,
        Self::ChordLong,
    ];

    pub fn requires_power_intercept(self) -> bool {
        matches!(
            self,
            Self::PowerShort
                | Self::PowerDouble
                | Self::PowerLong
                | Self::ChordShort
                | Self::ChordLong
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::PowerShort => "power_short",
            Self::PowerDouble => "power_double",
            Self::PowerLong => "power_long",
            Self::SideShort => "side_short",
            Self::SideDouble => "side_double",
            Self::SideLong => "side_long",
            Self::ChordShort => "chord_short",
            Self::ChordLong => "chord_long",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ControlAction {
    #[default]
    None,
    NavNext,
    NavPrev,
    Confirm,
    NavHome,
    ScreenSleep,
    CycleWifiQr,
    ToggleSignalFinder,
    ToggleTailscale,
    ToggleWireguard,
    ToggleDoh,
    ToggleWifiAp,
    WanReprobe,
    SwitchSimSlot,
    ClearRfLocks,
    ModemReset,
    RunSpeedtest,
    CycleChargePreset,
    ToggleTopUp,
    ToggleLcdStealth,
    RebootRouter,
}

impl ControlAction {
    pub fn is_destructive(self) -> bool {
        matches!(self, Self::ModemReset | Self::RebootRouter)
    }

    pub fn lcd_command(self) -> Option<&'static str> {
        match self {
            Self::NavNext => Some("nav_next"),
            Self::NavPrev => Some("nav_prev"),
            Self::Confirm => Some("confirm"),
            Self::NavHome => Some("nav_home"),
            Self::ScreenSleep => Some("screen_sleep"),
            Self::CycleWifiQr => Some("cycle_wifi_qr"),
            Self::ToggleSignalFinder => Some("toggle_signal_finder"),
            _ => None,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::None => "DISABLED",
            Self::NavNext => "NEXT",
            Self::NavPrev => "PREV",
            Self::Confirm => "OK",
            Self::NavHome => "HOME",
            Self::ScreenSleep => "SLEEP",
            Self::CycleWifiQr => "WIFI QR",
            Self::ToggleSignalFinder => "FINDER",
            Self::ToggleTailscale => "TAILSCALE",
            Self::ToggleWireguard => "WIREGUARD",
            Self::ToggleDoh => "DOH DNS",
            Self::ToggleWifiAp => "WIFI AP",
            Self::WanReprobe => "WAN PROBE",
            Self::SwitchSimSlot => "SWITCH SIM",
            Self::ClearRfLocks => "RF AUTO",
            Self::ModemReset => "MODEM RST",
            Self::RunSpeedtest => "SPEEDTEST",
            Self::CycleChargePreset => "CHARGE CAP",
            Self::ToggleTopUp => "TOP-UP 100%",
            Self::ToggleLcdStealth => "LCD STEALTH",
            Self::RebootRouter => "REBOOT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlBindings {
    pub power_short: ControlAction,
    pub power_double: ControlAction,
    pub power_long: ControlAction,
    pub side_short: ControlAction,
    pub side_double: ControlAction,
    pub side_long: ControlAction,
    pub chord_short: ControlAction,
    pub chord_long: ControlAction,
}

impl ControlBindings {
    pub fn for_preset(preset: ControlsPreset) -> Self {
        match preset {
            ControlsPreset::Stock => Self {
                power_short: ControlAction::None,
                power_double: ControlAction::None,
                power_long: ControlAction::None,
                side_short: ControlAction::NavNext,
                side_double: ControlAction::NavPrev,
                side_long: ControlAction::Confirm,
                chord_short: ControlAction::None,
                chord_long: ControlAction::None,
            },
            ControlsPreset::TwoButtonNav | ControlsPreset::Custom => Self {
                power_short: ControlAction::NavPrev,
                power_double: ControlAction::ScreenSleep,
                power_long: ControlAction::ScreenSleep,
                side_short: ControlAction::NavNext,
                side_double: ControlAction::NavPrev,
                side_long: ControlAction::ToggleSignalFinder,
                chord_short: ControlAction::Confirm,
                chord_long: ControlAction::ClearRfLocks,
            },
            ControlsPreset::FieldShortcuts => Self {
                power_short: ControlAction::NavPrev,
                power_double: ControlAction::ScreenSleep,
                power_long: ControlAction::ScreenSleep,
                side_short: ControlAction::NavNext,
                side_double: ControlAction::CycleChargePreset,
                side_long: ControlAction::ToggleTailscale,
                chord_short: ControlAction::Confirm,
                chord_long: ControlAction::ToggleWifiAp,
            },
        }
    }

    pub fn action_for(&self, trigger: ControlTrigger) -> ControlAction {
        match trigger {
            ControlTrigger::PowerShort => self.power_short,
            ControlTrigger::PowerDouble => self.power_double,
            ControlTrigger::PowerLong => self.power_long,
            ControlTrigger::SideShort => self.side_short,
            ControlTrigger::SideDouble => self.side_double,
            ControlTrigger::SideLong => self.side_long,
            ControlTrigger::ChordShort => self.chord_short,
            ControlTrigger::ChordLong => self.chord_long,
        }
    }

    pub fn set_action(&mut self, trigger: ControlTrigger, action: ControlAction) {
        match trigger {
            ControlTrigger::PowerShort => self.power_short = action,
            ControlTrigger::PowerDouble => self.power_double = action,
            ControlTrigger::PowerLong => self.power_long = action,
            ControlTrigger::SideShort => self.side_short = action,
            ControlTrigger::SideDouble => self.side_double = action,
            ControlTrigger::SideLong => self.side_long = action,
            ControlTrigger::ChordShort => self.chord_short = action,
            ControlTrigger::ChordLong => self.chord_long = action,
        }
    }

    pub fn uses_power_or_chord(&self) -> bool {
        ControlTrigger::ALL
            .iter()
            .filter(|t| t.requires_power_intercept())
            .any(|t| self.action_for(*t) != ControlAction::None)
    }

    pub fn infer_preset(&self, intercept_power_button: bool) -> ControlsPreset {
        if !intercept_power_button && *self == Self::for_preset(ControlsPreset::Stock) {
            ControlsPreset::Stock
        } else if intercept_power_button && *self == Self::for_preset(ControlsPreset::TwoButtonNav)
        {
            ControlsPreset::TwoButtonNav
        } else if intercept_power_button
            && *self == Self::for_preset(ControlsPreset::FieldShortcuts)
        {
            ControlsPreset::FieldShortcuts
        } else {
            ControlsPreset::Custom
        }
    }
}

impl Default for ControlBindings {
    fn default() -> Self {
        Self::for_preset(ControlsPreset::Stock)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlTiming {
    pub hold_ms: u16,
    pub double_tap_ms: u16,
    pub chord_window_ms: u16,
    pub poweroff_hold_ms: u16,
}

impl Default for ControlTiming {
    fn default() -> Self {
        Self {
            hold_ms: 1200,
            double_tap_ms: 320,
            chord_window_ms: 240,
            poweroff_hold_ms: 4000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ControlsRuntimeStatus {
    pub evdev_available: bool,
    pub uinput_available: bool,
    pub grab_active: bool,
    pub input_device: Option<String>,
    pub last_trigger: Option<ControlTrigger>,
    pub last_action: Option<ControlAction>,
    pub last_feedback: Option<String>,
    pub last_event_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlsState {
    pub preset: ControlsPreset,
    pub intercept_power_button: bool,
    pub bindings: ControlBindings,
    pub timing: ControlTiming,
    pub runtime: ControlsRuntimeStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ControlsUpdateRequest {
    #[serde(default)]
    pub preset: Option<ControlsPreset>,
    #[serde(default)]
    pub intercept_power_button: Option<bool>,
    #[serde(default)]
    pub bindings: Option<ControlBindings>,
    #[serde(default)]
    pub timing: Option<ControlTiming>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlSimulateRequest {
    pub trigger: ControlTrigger,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlSimulateResponse {
    pub ok: bool,
    pub trigger: ControlTrigger,
    pub action: ControlAction,
    pub executed: bool,
    pub feedback: String,
    pub lcd_command: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlsEventKind {
    LcdCommand,
    Feedback,
    ConfigUpdated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseControlsEventData {
    pub timestamp: String,
    pub kind: ControlsEventKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<ControlTrigger>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<ControlAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
    pub preset: ControlsPreset,
    pub intercept_power_button: bool,
}
