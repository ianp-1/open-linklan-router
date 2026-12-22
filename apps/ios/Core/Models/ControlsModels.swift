import Foundation

enum ControlsPreset: String, Codable, Hashable, Sendable, CaseIterable, Identifiable {
    case stock = "stock"
    case twoButtonNav = "two_button_nav"
    case fieldShortcuts = "field_shortcuts"
    case custom = "custom"

    var id: String { rawValue }

    static let selectablePresets: [ControlsPreset] = [.stock, .twoButtonNav, .fieldShortcuts]

    var displayName: String {
        switch self {
        case .stock: "Classic 1-Button"
        case .twoButtonNav: "Two-Button D-Pad"
        case .fieldShortcuts: "Field Shortcuts"
        case .custom: "Custom"
        }
    }

    var compactTitle: String {
        switch self {
        case .stock: "Classic 1-Btn"
        case .twoButtonNav: "2-Btn D-Pad"
        case .fieldShortcuts: "Shortcuts"
        case .custom: "Custom"
        }
    }

    var summary: String {
        switch self {
        case .stock: "Side button cycles and confirms while Power stays stock OS."
        case .twoButtonNav: "Power moves up, Side moves down, and pressing both confirms."
        case .fieldShortcuts: "Two-button navigation plus Side hold for Tailscale and Charge Cap cycling."
        case .custom: "Custom per-gesture remapping profile."
        }
    }

    var defaultInterceptPowerButton: Bool {
        self != .stock
    }

    var defaultBindings: ControlBindings {
        ControlBindings.forPreset(self)
    }
}

enum ControlHotspot: String, CaseIterable, Identifiable, Hashable, Sendable {
    case power
    case chord
    case side

    var id: String { rawValue }

    var title: String {
        switch self {
        case .power: "Power Button (Top)"
        case .side: "Side Button (Bottom)"
        case .chord: "Both Buttons (Chord)"
        }
    }

    var badgeTitle: String {
        switch self {
        case .power: "Power"
        case .side: "Side"
        case .chord: "Both (Chord)"
        }
    }

    var symbolName: String {
        switch self {
        case .power: "power"
        case .side: "arrow.down.circle"
        case .chord: "arrow.up.arrow.down.circle"
        }
    }

    var accessibilityIdentifier: String {
        "controls.hotspot.\(rawValue)"
    }

    var triggers: [ControlTrigger] {
        switch self {
        case .power: [.powerShort, .powerDouble, .powerLong]
        case .side: [.sideShort, .sideDouble, .sideLong]
        case .chord: [.chordShort, .chordLong]
        }
    }

    var requiresPowerIntercept: Bool {
        self != .side
    }
}

enum ControlTrigger: String, Codable, Hashable, Sendable, CaseIterable, Identifiable {
    case powerShort = "power_short"
    case powerDouble = "power_double"
    case powerLong = "power_long"
    case sideShort = "side_short"
    case sideDouble = "side_double"
    case sideLong = "side_long"
    case chordShort = "chord_short"
    case chordLong = "chord_long"

    var id: String { rawValue }

    var hotspot: ControlHotspot {
        switch self {
        case .powerShort, .powerDouble, .powerLong: .power
        case .sideShort, .sideDouble, .sideLong: .side
        case .chordShort, .chordLong: .chord
        }
    }

    var requiresPowerIntercept: Bool {
        hotspot.requiresPowerIntercept
    }

    var gestureTitle: String {
        switch self {
        case .powerShort, .sideShort: "Tap"
        case .powerDouble, .sideDouble: "Double-Tap"
        case .powerLong, .sideLong: "Hold"
        case .chordShort: "Press Together"
        case .chordLong: "Hold Together"
        }
    }

    var displayName: String {
        switch self {
        case .powerShort: "Power Tap"
        case .powerDouble: "Power Double-Tap"
        case .powerLong: "Power Hold"
        case .sideShort: "Side Tap"
        case .sideDouble: "Side Double-Tap"
        case .sideLong: "Side Hold"
        case .chordShort: "Chord Press"
        case .chordLong: "Chord Hold"
        }
    }
}

enum ControlActionCategory: String, CaseIterable, Identifiable, Hashable, Sendable {
    case lcdNavigation = "LCD Navigation"
    case networkPrivacy = "Network & Privacy"
    case cellularTroubleshooting = "Cellular & Troubleshooting"
    case powerSystem = "Power & System"

    var id: String { rawValue }

    var actions: [ControlAction] {
        ControlAction.allCases.filter { $0.category == self }
    }
}

enum ControlAction: String, Codable, Hashable, Sendable, CaseIterable, Identifiable {
    case none = "none"
    case navNext = "nav_next"
    case navPrev = "nav_prev"
    case confirm = "confirm"
    case navHome = "nav_home"
    case screenSleep = "screen_sleep"
    case cycleWifiQr = "cycle_wifi_qr"
    case toggleSignalFinder = "toggle_signal_finder"
    case toggleTailscale = "toggle_tailscale"
    case toggleWireguard = "toggle_wireguard"
    case toggleDoh = "toggle_doh"
    case toggleWifiAp = "toggle_wifi_ap"
    case wanReprobe = "wan_reprobe"
    case switchSimSlot = "switch_sim_slot"
    case clearRfLocks = "clear_rf_locks"
    case modemReset = "modem_reset"
    case runSpeedtest = "run_speedtest"
    case cycleChargePreset = "cycle_charge_preset"
    case toggleTopUp = "toggle_top_up"
    case toggleLcdStealth = "toggle_lcd_stealth"
    case rebootRouter = "reboot_router"

    var id: String { rawValue }

    var category: ControlActionCategory? {
        switch self {
        case .none:
            return nil
        case .navNext, .navPrev, .confirm, .navHome, .screenSleep, .cycleWifiQr, .toggleSignalFinder:
            return .lcdNavigation
        case .toggleTailscale, .toggleWireguard, .toggleDoh, .toggleWifiAp, .wanReprobe:
            return .networkPrivacy
        case .switchSimSlot, .clearRfLocks, .modemReset, .runSpeedtest:
            return .cellularTroubleshooting
        case .cycleChargePreset, .toggleTopUp, .toggleLcdStealth, .rebootRouter:
            return .powerSystem
        }
    }

    var title: String {
        switch self {
        case .none: "Disabled"
        case .navNext: "Next Item / Page"
        case .navPrev: "Previous Item / Page"
        case .confirm: "Confirm / Select"
        case .navHome: "Return to Home"
        case .screenSleep: "Sleep / Wake Screen"
        case .cycleWifiQr: "Show Wi-Fi QR"
        case .toggleSignalFinder: "Toggle Signal Finder"
        case .toggleTailscale: "Toggle Tailscale VPN"
        case .toggleWireguard: "Toggle WireGuard VPN"
        case .toggleDoh: "Toggle DoH Privacy DNS"
        case .toggleWifiAp: "Toggle Wi-Fi Hotspot"
        case .wanReprobe: "Re-probe Active WAN"
        case .switchSimSlot: "Switch SIM / eSIM Slot"
        case .clearRfLocks: "Clear Band & Cell Locks"
        case .modemReset: "Reset Cellular Modem"
        case .runSpeedtest: "Run Speedtest"
        case .cycleChargePreset: "Cycle Smart Charge Cap"
        case .toggleTopUp: "Toggle 100% Top-Up"
        case .toggleLcdStealth: "Toggle LCD Stealth Mode"
        case .rebootRouter: "Reboot Router"
        }
    }

    var shortLabel: String {
        switch self {
        case .none: "DISABLED"
        case .navNext: "NEXT"
        case .navPrev: "PREV"
        case .confirm: "OK"
        case .navHome: "HOME"
        case .screenSleep: "SLEEP"
        case .cycleWifiQr: "WIFI QR"
        case .toggleSignalFinder: "FINDER"
        case .toggleTailscale: "TAILSCALE"
        case .toggleWireguard: "WIREGUARD"
        case .toggleDoh: "DOH DNS"
        case .toggleWifiAp: "WIFI AP"
        case .wanReprobe: "WAN PROBE"
        case .switchSimSlot: "SWITCH SIM"
        case .clearRfLocks: "RF AUTO"
        case .modemReset: "MODEM RST"
        case .runSpeedtest: "SPEEDTEST"
        case .cycleChargePreset: "CHARGE CAP"
        case .toggleTopUp: "TOP-UP 100%"
        case .toggleLcdStealth: "LCD STEALTH"
        case .rebootRouter: "REBOOT"
        }
    }

    var symbolName: String {
        switch self {
        case .none: "nosign"
        case .navNext: "chevron.down.circle"
        case .navPrev: "chevron.up.circle"
        case .confirm: "checkmark.circle"
        case .navHome: "house"
        case .screenSleep: "moon"
        case .cycleWifiQr: "qrcode"
        case .toggleSignalFinder: "antenna.radiowaves.left.and.right"
        case .toggleTailscale: "shield.lefthalf.filled"
        case .toggleWireguard: "lock.shield"
        case .toggleDoh: "network.badge.shield.half.filled"
        case .toggleWifiAp: "wifi"
        case .wanReprobe: "arrow.triangle.2.circlepath"
        case .switchSimSlot: "simcard"
        case .clearRfLocks: "waveform.path.ecg"
        case .modemReset: "exclamationmark.arrow.circlepath"
        case .runSpeedtest: "gauge.with.dots.needle.67percent"
        case .cycleChargePreset: "battery.75percent"
        case .toggleTopUp: "bolt.batteryblock"
        case .toggleLcdStealth: "eye.slash"
        case .rebootRouter: "power.circle"
        }
    }

    var isDestructive: Bool {
        self == .modemReset || self == .rebootRouter
    }

    var lcdCommand: String? {
        switch self {
        case .navNext, .navPrev, .confirm, .navHome, .screenSleep, .cycleWifiQr, .toggleSignalFinder:
            return rawValue
        default:
            return nil
        }
    }
}

struct ControlBindings: Codable, Equatable, Sendable {
    var powerShort: ControlAction
    var powerDouble: ControlAction
    var powerLong: ControlAction
    var sideShort: ControlAction
    var sideDouble: ControlAction
    var sideLong: ControlAction
    var chordShort: ControlAction
    var chordLong: ControlAction

    static func forPreset(_ preset: ControlsPreset) -> ControlBindings {
        switch preset {
        case .stock:
            return ControlBindings(
                powerShort: .none,
                powerDouble: .none,
                powerLong: .none,
                sideShort: .navNext,
                sideDouble: .navPrev,
                sideLong: .confirm,
                chordShort: .none,
                chordLong: .none
            )
        case .twoButtonNav, .custom:
            return ControlBindings(
                powerShort: .navPrev,
                powerDouble: .screenSleep,
                powerLong: .screenSleep,
                sideShort: .navNext,
                sideDouble: .navPrev,
                sideLong: .toggleSignalFinder,
                chordShort: .confirm,
                chordLong: .clearRfLocks
            )
        case .fieldShortcuts:
            return ControlBindings(
                powerShort: .navPrev,
                powerDouble: .screenSleep,
                powerLong: .screenSleep,
                sideShort: .navNext,
                sideDouble: .cycleChargePreset,
                sideLong: .toggleTailscale,
                chordShort: .confirm,
                chordLong: .toggleWifiAp
            )
        }
    }

    subscript(_ trigger: ControlTrigger) -> ControlAction {
        get { action(for: trigger) }
        set { setAction(newValue, for: trigger) }
    }

    func action(for trigger: ControlTrigger) -> ControlAction {
        switch trigger {
        case .powerShort: powerShort
        case .powerDouble: powerDouble
        case .powerLong: powerLong
        case .sideShort: sideShort
        case .sideDouble: sideDouble
        case .sideLong: sideLong
        case .chordShort: chordShort
        case .chordLong: chordLong
        }
    }

    mutating func setAction(_ action: ControlAction, for trigger: ControlTrigger) {
        switch trigger {
        case .powerShort: powerShort = action
        case .powerDouble: powerDouble = action
        case .powerLong: powerLong = action
        case .sideShort: sideShort = action
        case .sideDouble: sideDouble = action
        case .sideLong: sideLong = action
        case .chordShort: chordShort = action
        case .chordLong: chordLong = action
        }
    }

    var usesPowerOrChord: Bool {
        ControlTrigger.allCases
            .filter(\.requiresPowerIntercept)
            .contains { action(for: $0) != .none }
    }

    func inferPreset(interceptPowerButton: Bool) -> ControlsPreset {
        if !interceptPowerButton && self == .forPreset(.stock) {
            return .stock
        }
        if interceptPowerButton && self == .forPreset(.twoButtonNav) {
            return .twoButtonNav
        }
        if interceptPowerButton && self == .forPreset(.fieldShortcuts) {
            return .fieldShortcuts
        }
        return .custom
    }
}

struct ControlTiming: Codable, Equatable, Sendable {
    static let holdRange = 500...2500
    static let doubleTapRange = 180...600
    static let chordWindowRange = 80...450
    static let poweroffHoldRange = 3000...6000

    static let defaults = ControlTiming(
        holdMs: 1200,
        doubleTapMs: 320,
        chordWindowMs: 240,
        poweroffHoldMs: 4000
    )

    var holdMs: Int
    var doubleTapMs: Int
    var chordWindowMs: Int
    var poweroffHoldMs: Int

    func clamped() -> ControlTiming {
        ControlTiming(
            holdMs: min(Self.holdRange.upperBound, max(Self.holdRange.lowerBound, holdMs)),
            doubleTapMs: min(Self.doubleTapRange.upperBound, max(Self.doubleTapRange.lowerBound, doubleTapMs)),
            chordWindowMs: min(Self.chordWindowRange.upperBound, max(Self.chordWindowRange.lowerBound, chordWindowMs)),
            poweroffHoldMs: min(Self.poweroffHoldRange.upperBound, max(Self.poweroffHoldRange.lowerBound, poweroffHoldMs))
        )
    }

    var isValid: Bool {
        Self.holdRange.contains(holdMs)
            && Self.doubleTapRange.contains(doubleTapMs)
            && Self.chordWindowRange.contains(chordWindowMs)
            && Self.poweroffHoldRange.contains(poweroffHoldMs)
    }
}

struct ControlsRuntimeStatus: Codable, Equatable, Sendable {
    var evdevAvailable: Bool
    var uinputAvailable: Bool
    var grabActive: Bool
    var inputDevice: String?
    var lastTrigger: ControlTrigger?
    var lastAction: ControlAction?
    var lastFeedback: String?
    var lastEventAt: Date?
}

struct ControlsState: Codable, Equatable, Sendable {
    var preset: ControlsPreset
    var interceptPowerButton: Bool
    var bindings: ControlBindings
    var timing: ControlTiming
    var runtime: ControlsRuntimeStatus
}

struct ControlsUpdateRequest: Codable, Equatable, Sendable {
    var preset: ControlsPreset?
    var interceptPowerButton: Bool?
    var bindings: ControlBindings?
    var timing: ControlTiming?

    init(
        preset: ControlsPreset? = nil,
        interceptPowerButton: Bool? = nil,
        bindings: ControlBindings? = nil,
        timing: ControlTiming? = nil
    ) {
        self.preset = preset
        self.interceptPowerButton = interceptPowerButton
        self.bindings = bindings
        self.timing = timing
    }
}

struct ControlSimulateRequest: Codable, Equatable, Sendable {
    var trigger: ControlTrigger
    var dryRun: Bool

    init(trigger: ControlTrigger, dryRun: Bool = false) {
        self.trigger = trigger
        self.dryRun = dryRun
    }
}

struct ControlSimulateResponse: Codable, Equatable, Sendable {
    var ok: Bool
    var trigger: ControlTrigger
    var action: ControlAction
    var executed: Bool
    var feedback: String
    var lcdCommand: String?
}

enum ControlsEventKind: String, Codable, Hashable, Sendable {
    case lcdCommand = "lcd_command"
    case feedback = "feedback"
    case configUpdated = "config_updated"
}

struct SseControlsEventData: Codable, Equatable, Sendable {
    var timestamp: Date
    var kind: ControlsEventKind
    var command: String? = nil
    var trigger: ControlTrigger? = nil
    var action: ControlAction? = nil
    var feedback: String? = nil
    var preset: ControlsPreset
    var interceptPowerButton: Bool
}
