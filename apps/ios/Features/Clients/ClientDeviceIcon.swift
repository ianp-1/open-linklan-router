import SwiftUI

struct ClientIconOption: Identifiable, Hashable {
    var id: String { key }
    let key: String
    let label: String
    let category: ClientCategory
    let symbol: String
}

enum ClientDeviceIcon {
    static let options: [ClientIconOption] = [
        .init(key: "iphone", label: "iPhone", category: .phone, symbol: "iphone"),
        .init(key: "smartphone", label: "Phone", category: .phone, symbol: "smartphone"),
        .init(key: "ipad", label: "iPad", category: .tablet, symbol: "ipad"),
        .init(key: "tablet", label: "Tablet", category: .tablet, symbol: "ipad.landscape"),
        .init(key: "macbook", label: "MacBook", category: .laptop, symbol: "macbook"),
        .init(key: "laptop", label: "Laptop", category: .laptop, symbol: "laptopcomputer"),
        .init(key: "desktop", label: "Desktop", category: .laptop, symbol: "desktopcomputer"),
        .init(key: "apple-watch", label: "Apple Watch", category: .unknown, symbol: "applewatch"),
        .init(key: "watch", label: "Watch", category: .unknown, symbol: "watchface.applewatch.case"),
        .init(key: "apple-tv", label: "Apple TV", category: .unknown, symbol: "appletv"),
        .init(key: "tv", label: "TV", category: .unknown, symbol: "tv"),
        .init(key: "console", label: "Console", category: .unknown, symbol: "gamecontroller"),
        .init(key: "homepod", label: "HomePod", category: .unknown, symbol: "homepodmini"),
        .init(key: "speaker", label: "Speaker", category: .unknown, symbol: "hifispeaker"),
        .init(key: "iot", label: "Smart / IoT", category: .unknown, symbol: "cpu"),
        .init(key: "printer", label: "Printer", category: .unknown, symbol: "printer"),
        .init(key: "server", label: "Server / NAS", category: .laptop, symbol: "server.rack"),
        .init(key: "router", label: "Network", category: .unknown, symbol: "wifi.router"),
        .init(key: "usb", label: "USB Host", category: .laptop, symbol: "cable.connector"),
        .init(key: "device", label: "Device", category: .unknown, symbol: "wifi"),
    ]

    static func symbolName(category: ClientCategory, icon: String?) -> String {
        if let icon, let match = options.first(where: { $0.key == icon }) {
            return match.symbol
        }
        switch category {
        case .phone: return "smartphone"
        case .tablet: return "ipad"
        case .laptop: return "laptopcomputer"
        default: return "wifi"
        }
    }

    static func resolvedKey(category: ClientCategory, icon: String?) -> String {
        if let icon, options.contains(where: { $0.key == icon }) {
            return icon
        }
        switch category {
        case .phone: return "smartphone"
        case .tablet: return "tablet"
        case .laptop: return "laptop"
        default: return "device"
        }
    }

    static func identitySubtitle(for client: ConnectedClient) -> String? {
        let vendor = client.vendor?.trimmingCharacters(in: .whitespacesAndNewlines)
        let model = client.model?.trimmingCharacters(in: .whitespacesAndNewlines)
        let v = (vendor?.isEmpty == false) ? vendor : nil
        let m = (model?.isEmpty == false) ? model : nil
        let combined: String?
        if let v, let m, !m.localizedCaseInsensitiveContains(v) {
            combined = "\(v) · \(m)"
        } else {
            combined = m ?? v
        }
        guard let combined else { return nil }
        let trimmedName = client.name.trimmingCharacters(in: .whitespacesAndNewlines)
        return combined.caseInsensitiveCompare(trimmedName) == .orderedSame ? nil : combined
    }
}
