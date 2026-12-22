import AppIntents
import Foundation
import UIKit

private func resolveIntentClient(tokenStore: KeychainTokenStore = KeychainTokenStore()) async -> AgentClient {
    let savedURL = try? await tokenStore.loadEndpoint()
    if DemoMode.isEnabled {
        return AgentClient(baseURL: savedURL ?? EndpointPolicy.wifiURL, tokenStore: tokenStore, demoMode: true)
    }
    let resolved = await EndpointDiscovery.resolveBestEndpoint(savedEndpoint: savedURL)
    return AgentClient(baseURL: resolved.url, tokenStore: tokenStore, demoMode: false)
}

// MARK: - App Intent Parameter Enums

enum IntentSimSlot: Int, AppEnum, Sendable {
    case physical0 = 0
    case esim1 = 1

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "SIM Slot"
    static let caseDisplayRepresentations: [IntentSimSlot: DisplayRepresentation] = [
        .physical0: "Slot 0 (Physical SIM)",
        .esim1: "Slot 1 (eSIM)",
    ]
}

enum IntentVpnProvider: String, AppEnum, Sendable {
    case tailscale
    case wireguard

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "VPN Provider"
    static let caseDisplayRepresentations: [IntentVpnProvider: DisplayRepresentation] = [
        .tailscale: "Tailscale",
        .wireguard: "WireGuard",
    ]
}

enum IntentWanMode: String, AppEnum, Sendable {
    case autoFailover = "auto_failover"
    case cellularOnly = "cellular_only"
    case wifiOnly = "wifi_only"
    case ethernetOnly = "ethernet_only"

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "WAN Mode"
    static let caseDisplayRepresentations: [IntentWanMode: DisplayRepresentation] = [
        .autoFailover: "Auto Failover",
        .cellularOnly: "Cellular Only",
        .wifiOnly: "Wi-Fi Only",
        .ethernetOnly: "Ethernet Only",
    ]

    var contractMode: WanMode {
        WanMode(rawValue: rawValue)
    }
}

// MARK: - Existing SMS Intents

struct CopyLatestOtpIntent: AppIntent {
    static let title: LocalizedStringResource = "Copy Latest Router OTP"
    static let description = IntentDescription("Copies the newest SMS verification code received by your LA7-5G router.")
    static let openAppWhenRun = false

    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let code = try await resolveLatestOtp(), !code.isEmpty else {
            return .result(dialog: "No recent OTP code found on LA7-5G.")
        }
        await MainActor.run { UIPasteboard.general.string = code }
        return .result(dialog: "Copied OTP \(code) to clipboard.")
    }

    func resolveLatestOtp(client: AgentClient? = nil) async throws -> String? {
        if let cached = AppGroupSnapshotStore.load()?.latestOtpCode, !cached.isEmpty { return cached }
        let resolved: AgentClient
        if let client { resolved = client } else { resolved = await resolveIntentClient() }
        let threads = try await resolved.fetchSmsThreads().threads
        return threads.compactMap(\.latestOtpCode).first ?? threads.flatMap(\.messages).compactMap(\.otpCode).first
    }
}

struct SendRouterSmsIntent: AppIntent {
    static let title: LocalizedStringResource = "Send SMS via Router"
    static let description = IntentDescription("Sends an SMS message through your LA7-5G router modem.")
    static let openAppWhenRun = false

    @Parameter(title: "Recipient") var recipient: String
    @Parameter(title: "Message") var message: String
    @Parameter(title: "SIM Slot", default: 1) var slot: Int

    init() {}

    init(recipient: String, message: String, slot: Int = 1) {
        self.recipient = recipient; self.message = message; self.slot = slot
    }

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let to = recipient.trimmingCharacters(in: .whitespacesAndNewlines)
        let body = message.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !to.isEmpty, !body.isEmpty else { return .result(dialog: "Recipient and message are required.") }
        let client = await resolveIntentClient()
        let sent = try await client.sendSms(SendSmsRequest(recipient: to, body: body, slot: slot))
        return .result(dialog: "SMS \(sent.deliveryStatus.rawValue) to \(sent.address).")
    }
}

// MARK: - Wave 3 Expanded Router Control App Intents

struct SwitchSimSlotIntent: AppIntent {
    static let title: LocalizedStringResource = "Switch SIM Slot"
    static let description = IntentDescription("Switches the LA7-5G active cellular slot between eSIM (Slot 1) and Physical SIM (Slot 0).")
    static let openAppWhenRun = false

    @Parameter(title: "SIM Slot", default: .esim1) var slot: IntentSimSlot

    init() {}
    init(slot: IntentSimSlot) { self.slot = slot }

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let message = try await execute(client: nil)
        return .result(dialog: IntentDialog(stringLiteral: message))
    }

    func execute(client: AgentClient?) async throws -> String {
        let resolved: AgentClient
        if let client { resolved = client } else { resolved = await resolveIntentClient() }
        let result = try await resolved.setSimSlot(slot.rawValue)
        return "Switched LA7-5G to Slot \(result.slot) (\(result.activeSlotLabel))."
    }
}

struct ToggleVpnIntent: AppIntent {
    static let title: LocalizedStringResource = "Toggle Router VPN"
    static let description = IntentDescription("Connects or disconnects Tailscale or WireGuard on your LA7-5G router.")
    static let openAppWhenRun = false

    @Parameter(title: "VPN", default: .tailscale) var provider: IntentVpnProvider
    @Parameter(title: "Enabled", default: true) var enabled: Bool

    init() {}
    init(provider: IntentVpnProvider, enabled: Bool) {
        self.provider = provider
        self.enabled = enabled
    }

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let message = try await execute(client: nil)
        return .result(dialog: IntentDialog(stringLiteral: message))
    }

    func execute(client: AgentClient?) async throws -> String {
        let resolved: AgentClient
        if let client { resolved = client } else { resolved = await resolveIntentClient() }
        switch provider {
        case .tailscale:
            let status = enabled ? try await resolved.tailscaleUp() : try await resolved.tailscaleDown()
            return "Tailscale is now \(status.running ? "connected" : "stopped")."
        case .wireguard:
            let status = enabled ? try await resolved.wireGuardUp() : try await resolved.wireGuardDown()
            return "WireGuard is now \(status.status.running ? "connected" : "stopped")."
        }
    }
}

struct SwitchWanModeIntent: AppIntent {
    static let title: LocalizedStringResource = "Switch WAN Mode"
    static let description = IntentDescription("Changes the LA7-5G multi-WAN routing mode (Auto Failover, Cellular Only, Wi-Fi Only, or Ethernet Only).")
    static let openAppWhenRun = false

    @Parameter(title: "WAN Mode", default: .autoFailover) var mode: IntentWanMode

    init() {}
    init(mode: IntentWanMode) { self.mode = mode }

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let message = try await execute(client: nil)
        return .result(dialog: IntentDialog(stringLiteral: message))
    }

    func execute(client: AgentClient?) async throws -> String {
        let resolved: AgentClient
        if let client { resolved = client } else { resolved = await resolveIntentClient() }
        let current = try await resolved.fetchWanStatus(forceRefresh: true)
        let updated = try await resolved.updateWanPolicy(
            WanPolicyUpdateRequest(
                mode: mode.contractMode,
                priority: current.priority,
                autoJoinSavedWifi: current.autoJoinSavedWifi
            )
        )
        return "WAN mode set to \(updated.mode.displayLabel). Active uplink: \(updated.activeWan.displayLabel)."
    }
}

struct StartSignalFinderIntent: AppIntent {
    static let title: LocalizedStringResource = "Start Signal-Finder"
    static let description = IntentDescription("Starts high-rate RF signal polling on your LA7-5G router for placement tuning.")
    static let openAppWhenRun = false

    @Parameter(title: "Duration (seconds)", default: 120) var durationSeconds: Int

    init() {}
    init(durationSeconds: Int = 120) { self.durationSeconds = durationSeconds }

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let message = try await execute(client: nil)
        return .result(dialog: IntentDialog(stringLiteral: message))
    }

    func execute(client: AgentClient?) async throws -> String {
        let resolved: AgentClient
        if let client { resolved = client } else { resolved = await resolveIntentClient() }
        let clamped = min(600, max(15, durationSeconds))
        let res = try await resolved.setSignalFinder(enabled: true, durationS: clamped)
        return res.active
            ? "Signal-Finder active for \(res.expiresS)s (\(res.cadenceHz) Hz)."
            : "Signal-Finder status updated."
    }
}

struct RunSpeedtestIntent: AppIntent {
    static let title: LocalizedStringResource = "Run Router Speedtest"
    static let description = IntentDescription("Runs an on-demand throughput and bufferbloat test directly from your LA7-5G router.")
    static let openAppWhenRun = false

    @Parameter(title: "Duration (seconds)", default: 5) var durationSeconds: Int

    init() {}
    init(durationSeconds: Int = 5) { self.durationSeconds = durationSeconds }

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let message = try await execute(client: nil)
        return .result(dialog: IntentDialog(stringLiteral: message))
    }

    func execute(client: AgentClient?) async throws -> String {
        let resolved: AgentClient
        if let client { resolved = client } else { resolved = await resolveIntentClient() }
        let result = try await resolved.runSpeedtest(SpeedtestRequest(durationS: min(15, max(2, durationSeconds))))
        if !result.ok, let err = result.error, !err.isEmpty {
            return "Speedtest failed: \(err)"
        }
        return String(
            format: "LA7-5G Speedtest: %.1f Mbps down, %.1f Mbps up, Bufferbloat %@ (+%.0f ms).",
            result.dlMbps,
            result.ulMbps,
            result.grade.displayLabel,
            result.bloatMs
        )
    }
}

struct ResetModemIntent: AppIntent {
    static let title: LocalizedStringResource = "Reset Router Modem"
    static let description = IntentDescription("Cycles the LA7-5G cellular RF stack without rebooting Android or dropping Wi-Fi.")
    static let openAppWhenRun = false

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let message = try await execute(client: nil)
        return .result(dialog: IntentDialog(stringLiteral: message))
    }

    func execute(client: AgentClient?) async throws -> String {
        let resolved: AgentClient
        if let client { resolved = client } else { resolved = await resolveIntentClient() }
        let res = try await resolved.resetModem()
        return res.message
    }
}

struct GetRouterStatusIntent: AppIntent {
    static let title: LocalizedStringResource = "Get Router Status"
    static let description = IntentDescription("Reads live LA7-5G active WAN, cellular signal, throughput, and battery status.")
    static let openAppWhenRun = false

    func perform() async throws -> some IntentResult & ProvidesDialog & ReturnsValue<String> {
        let summary = try await execute(client: nil)
        return .result(value: summary, dialog: IntentDialog(stringLiteral: summary))
    }

    func execute(client: AgentClient?) async throws -> String {
        let resolved: AgentClient
        if let client { resolved = client } else { resolved = await resolveIntentClient() }
        let st = try await resolved.fetchStatus()
        let wan = st.activeWan?.displayLabel
            ?? (st.networkMode.isEmpty ? "Unknown" : st.networkMode)
        return String(
            format: "%@ on %@ (%@, %@): %.0f dBm %@, ↓%.1f ↑%.1f Mbps, battery %d%%.",
            st.deviceName,
            wan,
            st.carrierName,
            st.primaryBand,
            st.rsrp,
            st.signalQuality.displayLabel,
            st.dlMbps,
            st.ulMbps,
            st.batteryPct
        )
    }
}

// MARK: - App Shortcuts Provider

struct OpenLinklanAppShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: CopyLatestOtpIntent(),
            phrases: ["Copy latest router OTP in \(.applicationName)", "Copy LA7-5G OTP with \(.applicationName)"],
            shortTitle: "Copy Router OTP",
            systemImageName: "key.radiowaves.forward"
        )
        AppShortcut(
            intent: SendRouterSmsIntent(),
            phrases: ["Send SMS via router in \(.applicationName)", "Send LA7-5G SMS with \(.applicationName)"],
            shortTitle: "Send Router SMS",
            systemImageName: "paperplane"
        )
        AppShortcut(
            intent: GetRouterStatusIntent(),
            phrases: ["Get router status in \(.applicationName)", "Check LA7-5G signal with \(.applicationName)"],
            shortTitle: "Router Status",
            systemImageName: "antenna.radiowaves.left.and.right"
        )
        AppShortcut(
            intent: SwitchWanModeIntent(),
            phrases: ["Switch WAN mode in \(.applicationName)", "Change router uplink with \(.applicationName)"],
            shortTitle: "Switch WAN Mode",
            systemImageName: "arrow.triangle.branch"
        )
        AppShortcut(
            intent: ToggleVpnIntent(),
            phrases: ["Toggle router VPN in \(.applicationName)", "Toggle LA7-5G VPN with \(.applicationName)"],
            shortTitle: "Toggle VPN",
            systemImageName: "lock.shield"
        )
        AppShortcut(
            intent: SwitchSimSlotIntent(),
            phrases: ["Switch SIM slot in \(.applicationName)", "Change router SIM with \(.applicationName)"],
            shortTitle: "Switch SIM Slot",
            systemImageName: "simcard.2"
        )
        AppShortcut(
            intent: StartSignalFinderIntent(),
            phrases: ["Start signal finder in \(.applicationName)", "Find best cellular spot with \(.applicationName)"],
            shortTitle: "Signal-Finder",
            systemImageName: "dot.radiowaves.left.and.right"
        )
        AppShortcut(
            intent: RunSpeedtestIntent(),
            phrases: ["Run router speedtest in \(.applicationName)", "Test LA7-5G speed with \(.applicationName)"],
            shortTitle: "Run Speedtest",
            systemImageName: "speedometer"
        )
        AppShortcut(
            intent: ResetModemIntent(),
            phrases: ["Reset router modem in \(.applicationName)", "Restart LA7-5G modem with \(.applicationName)"],
            shortTitle: "Reset Modem",
            systemImageName: "arrow.clockwise"
        )
    }
}
