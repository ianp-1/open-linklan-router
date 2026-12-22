import Foundation

extension AgentClient {
    func removeCached(matching predicate: (String) -> Bool) {
        getCache = getCache.filter { !predicate($0.key) }
        inFlightGets = inFlightGets.filter { !predicate($0.key) }
        activeForceGets = activeForceGets.filter { !predicate($0.key) }
    }

    private func invalidateSubstrings(_ needles: [String]) {
        removeCached { key in needles.contains { key.contains($0) } }
    }

    func invalidateCache(for path: String) {
        if path == "/api/telemetry/ingest" { return }
        if let exact = Self.exactInvalidations[path] {
            invalidateSubstrings(exact)
            return
        }
        for (prefix, targets) in Self.prefixInvalidations where path.hasPrefix(prefix) {
            invalidateSubstrings(targets)
            return
        }
        clearCache()
    }

    private static let exactInvalidations: [String: [String]] = {
        let wanCore = ["/api/wan", "/api/bootstrap", "/api/status"]
        let modemRf = ["/api/modem/", "/api/bootstrap", "/api/status"]
        let modemFull = ["/api/modem/", "/api/esim/", "/api/bootstrap", "/api/status"]
        let powerCore = ["/api/power/", "/api/bootstrap", "/api/status"]
        let netCore = ["/api/net/", "/api/diagnostics/net", "/api/bootstrap", "/api/status"]
        let vpnCore = ["/api/vpn", "/api/net/dataplane", "/api/diagnostics/net", "/api/bootstrap", "/api/status"]
        let pluginsCore = ["/api/plugins", "/api/diagnostics/net", "/api/bootstrap", "/api/status"]
        return [
            "/api/sms": ["/api/sms"],
            "/api/sms/read": ["/api/sms"],
            "/api/modem/sim-slot": modemFull,
            "/api/modem/reset": modemFull,
            "/api/modem/bands": modemRf,
            "/api/modem/cell-lock": modemRf,
            "/api/modem/signal-finder": modemRf,
            "/api/modem/rf-auto": modemRf,
            "/api/wan": wanCore,
            "/api/wan/policy": wanCore,
            "/api/wan/wifi/scan": wanCore,
            "/api/wan/wifi/connect": wanCore,
            "/api/wan/wifi/disconnect": wanCore,
            "/api/wan/wifi/clone-client-mac": wanCore,
            "/api/wan/ethernet/role": wanCore,
            "/api/wan/captive-portal/assist": wanCore,
            "/api/plugins": pluginsCore,
            "/api/vpn": vpnCore,
            "/api/net/dataplane": ["/api/net/dataplane", "/api/diagnostics/net", "/api/status"],
            "/api/services/adblock": ["/api/services/adblock", "/api/services/doh", "/api/diagnostics/net"],
            "/api/wifi/acs": ["/api/wifi/softap", "/api/status"],
            "/api/power/charging": powerCore,
            "/api/power/top-up": powerCore,
            "/api/power/thermal-governor": powerCore,
            "/api/traffic/quota": ["/api/traffic"],
            "/api/traffic/reset": ["/api/traffic"],
            "/api/net/config": netCore,
            "/api/net/firewall": netCore,
            "/api/system/device": ["/api/status", "/api/bootstrap"],
        ]
    }()

    private static let prefixInvalidations: [(prefix: String, targets: [String])] = [
        ("/api/esim/", ["/api/esim/", "/api/modem/apns", "/api/status"]),
        ("/api/modem/rf-auto/", ["/api/modem/", "/api/bootstrap", "/api/status"]),
        ("/api/config/", ["/api/config/", "/api/wan", "/api/vpn", "/api/services/", "/api/power/", "/api/lcd/", "/api/system/", "/api/traffic", "/api/bootstrap", "/api/status"]),
        ("/api/services/alerts", ["/api/services/alerts", "/api/services/sms-forwarding"]),
        ("/api/services/sms-forwarding", ["/api/services/sms-forwarding", "/api/services/alerts", "/api/services/push/subscriptions"]),
        ("/api/wan/wifi/profiles", ["/api/wan"]),
        ("/api/plugins/", ["/api/plugins", "/api/diagnostics/net", "/api/bootstrap", "/api/status"]),
        ("/api/vpn/", ["/api/vpn", "/api/net/dataplane", "/api/diagnostics/net", "/api/bootstrap", "/api/status"]),
        ("/api/clients/", ["/api/clients", "/api/status", "/api/bootstrap"]),
    ]

    private static let cacheTTLs: [String: TimeInterval] = [
        "/api/esim/euicc": 60, "/api/esim/notifications": 60, "/api/modem/bands": 60, "/api/modem/apns": 60,
        "/api/modem/sim-slot": 60, "/api/wifi/softap": 60, "/api/services/doh": 60, "/api/services/scheduler": 60,
        "/api/system/debloat": 60, "/api/lcd/settings": 60, "/api/settings/observability": 60,
        "/api/esim/metadata": 60, "/api/config/profiles": 60, "/api/controls": 60,
        "/api/services/tailscale": 30, "/api/ota/status": 30, "/api/services/sms-forwarding": 30, "/api/auth/tokens": 30,
        "/api/wan": 15, "/api/modem/rf-auto": 15, "/api/esim/auto-policy": 15,
        "/api/services/alerts": 15, "/api/power/thermal-governor": 15, "/api/diagnostics/net": 15,
        "/api/wan/wifi/scan": 10, "/api/wan/wifi/profiles": 10, "/api/plugins": 10, "/api/vpn": 10,
        "/api/vpn/wireguard": 10, "/api/vpn/wireguard/profiles": 10, "/api/net/dataplane": 10,
        "/api/services/adblock": 10, "/api/services/push/subscriptions": 10, "/api/net/config": 10,
        "/api/net/firewall": 10, "/api/diagnostics/bundle": 10, "/api/health": 10,
        "/api/bootstrap": 2, "/api/status": 2, "/api/clients": 2, "/api/power/charging": 2,
        "/api/power/thermals": 2, "/api/power/hardware": 2, "/api/telemetry/history": 2,
        "/api/traffic": 2, "/api/sms": 2, "/api/modem/rf-diagnostics": 2, "/api/services/sms-forwarding/queue": 2,
    ]

    static func cacheTTL(for path: String) -> TimeInterval? {
        cacheTTLs[path]
    }
}
