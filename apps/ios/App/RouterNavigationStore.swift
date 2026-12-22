import Foundation
import Observation

enum PrimaryTab: String, CaseIterable, Identifiable, Sendable {
    case dashboard, internet, network, services, settings
    var id: String { rawValue }
    var title: String {
        switch self {
        case .dashboard: "Dashboard"
        case .internet: "Internet"
        case .network: "Network"
        case .services: "Services"
        case .settings: "Settings"
        }
    }
    var symbolName: String {
        switch self {
        case .dashboard: "antenna.radiowaves.left.and.right"
        case .internet: "globe"
        case .network: "wifi"
        case .services: "shield.lefthalf.filled"
        case .settings: "gearshape"
        }
    }
}

enum InternetSubTab: String, CaseIterable, Identifiable, Sendable {
    case esim, bandsRf, wan, smsInbox, atConsole
    var id: String { rawValue }
    var title: String {
        switch self {
        case .esim: "Cellular & SIM"
        case .bandsRf: "Bands & RF"
        case .wan: "Multi-WAN"
        case .smsInbox: "SMS"
        case .atConsole: "AT Console"
        }
    }
    var shortTitle: String {
        switch self {
        case .esim: "SIM"
        case .bandsRf: "Bands"
        case .wan: "WAN"
        case .smsInbox: "SMS"
        case .atConsole: "AT"
        }
    }
}

enum NetworkSubTab: String, CaseIterable, Identifiable, Sendable {
    case clients, wifiAp, topology, traffic
    var id: String { rawValue }
    var title: String {
        switch self {
        case .clients: "Clients"
        case .wifiAp: "Wi-Fi AP"
        case .topology: "Topology"
        case .traffic: "Traffic & QoS"
        }
    }
    var shortTitle: String {
        switch self {
        case .clients: "Clients"
        case .wifiAp: "Wi-Fi AP"
        case .topology: "Topology"
        case .traffic: "Traffic"
        }
    }
}

enum ServicesSubTab: String, CaseIterable, Identifiable, Sendable {
    case vpn, dns, automation, plugins
    var id: String { rawValue }
    var title: String {
        switch self {
        case .vpn: "VPN"
        case .dns: "DNS & Firewall"
        case .automation: "Automation"
        case .plugins: "Plugins"
        }
    }
    var shortTitle: String {
        switch self {
        case .vpn: "VPN"
        case .dns: "DNS"
        case .automation: "Auto"
        case .plugins: "Plugins"
        }
    }
}

enum SettingsDestination: Hashable, Sendable {
    case generalPower, batteryThermals, lcdSettings, controls, security, updates, cleanup, networkTools, logsTelemetry
}

@MainActor
@Observable
final class RouterNavigationStore {
    var selectedTab: PrimaryTab = .dashboard
    var internetSubTab: InternetSubTab = .esim
    var networkSubTab: NetworkSubTab = .clients
    var servicesSubTab: ServicesSubTab = .vpn
    var settingsPath: [SettingsDestination] = []
    var pendingSmsThreadId: String?
    var pendingPairingPayload: PairingPayload?
    var pendingPairingURI: String?
    var pendingPairingError: String?
    var isAuthSheetPresented = false
    var isNotificationsSheetPresented = false

    @discardableResult
    func handleDeepLink(_ url: URL, defaultEndpoint: URL = EndpointPolicy.wifiURL) -> (host: String, route: String)? {
        guard url.scheme?.lowercased() == "openlinklan" else { return nil }
        let host = url.host?.lowercased() ?? ""
        let firstSegment = url.pathComponents.dropFirst().first ?? ""
        let route = firstSegment.isEmpty ? host : "\(host)/\(firstSegment)"
        if host == "sms" {
            pendingSmsThreadId = firstSegment.isEmpty ? nil : firstSegment
            internetSubTab = .smsInbox
            selectedTab = .internet
            isNotificationsSheetPresented = false
        } else if host == "alerts" {
            servicesSubTab = .automation
            selectedTab = .services
            isNotificationsSheetPresented = false
        } else if host == "pair" {
            do {
                let parsed = try PairingPayload.parse(url.absoluteString, defaultEndpoint: defaultEndpoint)
                pendingPairingPayload = parsed
                pendingPairingURI = url.absoluteString
                pendingPairingError = nil
            } catch {
                pendingPairingPayload = nil
                pendingPairingURI = nil
                pendingPairingError = "Invalid pairing link. Ensure it contains a valid token and allowed router URL."
            }
            isNotificationsSheetPresented = false
            isAuthSheetPresented = true
        }
        return (host, route)
    }

    func consumePendingPairing() {
        pendingPairingPayload = nil
        pendingPairingURI = nil
        pendingPairingError = nil
    }

    func openWanServices() {
        internetSubTab = .wan
        selectedTab = .internet
    }

    func openAlerts() {
        servicesSubTab = .automation
        selectedTab = .services
    }

    func openSettings(_ destination: SettingsDestination) {
        selectedTab = .settings
        settingsPath = [destination]
    }
}
