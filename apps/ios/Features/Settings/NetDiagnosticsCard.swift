import SwiftUI

struct NetDiagnosticsCard: View {
    let snapshot: NetDiagnosticsResponse
    let isLoading: Bool
    let onReload: () -> Void

    private var dnsDrift: Bool {
        snapshot.dns.effectiveOwner != snapshot.dns.desiredOwner
    }

    var body: some View {
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                Text("Network & Routing Plane")
                    .font(DesignTokens.Typography.sectionHeading)
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                Spacer(minLength: 8)
                if isLoading { ProgressView().controlSize(.small) }
                StatusPill(
                    snapshot.dns.captiveBypass ? "Captive Bypass" : "Normal DNS",
                    tone: snapshot.dns.captiveBypass ? .warn : .good
                )
            }

            CalmDisclosureSection(
                "Inspect Routing & DNS Plane",
                summary: snapshot.dns.effectiveOwner.displayLabel,
                defaultExpanded: dnsDrift || snapshot.dns.captiveBypass
            ) {
                KeyValueRow("IPv4 WAN Table", value: snapshot.netPlane.ipv4WanTable ?? "None", style: .monospaced)
                KeyValueRow("IPv6 WAN Table", value: snapshot.netPlane.ipv6WanTable ?? "None", style: .monospaced)
                KeyValueRow("BPF Offload", value: offloadSummary)
                KeyValueRow(
                    "IPv6 Leak Guard",
                    value: snapshot.netPlane.v6LeakOwners.isEmpty ? "Off" : snapshot.netPlane.v6LeakOwners.joined(separator: ", "),
                    style: .monospaced
                )
                KeyValueRow(
                    "LAN Interfaces",
                    value: snapshot.netPlane.lanInterfaces.isEmpty ? "None" : snapshot.netPlane.lanInterfaces.joined(separator: ", "),
                    style: .monospaced
                )
                KeyValueRow("DNS Desired", value: snapshot.dns.desiredOwner.displayLabel, style: .monospaced)
                KeyValueRow(
                    "DNS Effective",
                    value: snapshot.dns.effectiveOwner.displayLabel,
                    style: .monospaced,
                    valueColor: dnsDrift ? DesignTokens.Colors.amberCaution : DesignTokens.Colors.inkPrimary
                )

                Divider()

                Text("Registered VPNs")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                if snapshot.netPlane.registeredVpns.isEmpty {
                    CalmEmptyStateRow(icon: "lock.slash", message: "No VPN bypass rules registered.")
                } else {
                    ForEach(snapshot.netPlane.registeredVpns) { vpn in
                        KeyValueRow(
                            vpn.tunnelIface.map { "\(vpn.owner) (\($0))" } ?? vpn.owner,
                            value: "pref \(vpn.pref) · \(vpn.fwmark)",
                            style: .monospaced
                        )
                    }
                }

                Divider()

                Text("Client Policy Routes")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                if snapshot.netPlane.clientRoutes.isEmpty {
                    CalmEmptyStateRow(icon: "arrow.triangle.branch", message: "No per-client routes active.")
                } else {
                    ForEach(snapshot.netPlane.clientRoutes) { route in
                        KeyValueRow(route.ip, value: "table \(route.table) · pref \(route.pref)", style: .monospaced)
                    }
                }

                CalmDisclosureSection("LINKLAN_* Chain Counters") {
                    if snapshot.netPlane.chainCounters.isEmpty {
                        CalmEmptyStateRow(icon: "list.bullet.rectangle", message: "No LINKLAN_* chain counters recorded.")
                    } else {
                        ForEach(Array(snapshot.netPlane.chainCounters.enumerated()), id: \.offset) { _, line in
                            Text(line)
                                .font(DesignTokens.Typography.codeMono)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                                .textSelection(.enabled)
                        }
                    }
                }

                CalmDisclosureSection("Recent Redacted Commands") {
                    if snapshot.recentCommands.isEmpty {
                        CalmEmptyStateRow(icon: "terminal", message: "No recent commands recorded.")
                    } else {
                        ForEach(Array(snapshot.recentCommands.enumerated()), id: \.offset) { _, entry in
                            VStack(alignment: .leading, spacing: 2) {
                                Text("\(entry.tool) \(entry.argsRedacted)")
                                    .font(DesignTokens.Typography.codeMono)
                                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                                    .textSelection(.enabled)
                                Text("exit \(entry.exitCode.map(String.init) ?? "--") · \(entry.durationMs) ms")
                                    .font(DesignTokens.Typography.numericLabel)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                        }
                    }
                }

                CalmActionButton("Reload Snapshot", systemImage: "arrow.clockwise", role: .secondary, action: onReload)
                    .disabled(isLoading)
                    .accessibilityIdentifier("diagnostics.net.reload")
            }
        }
        .accessibilityIdentifier("diagnostics.net.card")
    }

    private var offloadSummary: String {
        let base = snapshot.netPlane.offloadDisabled ? "Disabled" : "Enabled"
        guard !snapshot.netPlane.offloadOwners.isEmpty else { return base }
        return "\(base) (\(snapshot.netPlane.offloadOwners.joined(separator: ", ")))"
    }
}

extension DnsOwner {
    var displayLabel: String {
        switch self {
        case .stock: "stock"
        case .doh(let port): "doh (:\(port))"
        case .vpnDns(let backend, let port): "vpn_dns:\(backend) (:\(port))"
        case .plugin(let id, let port): "plugin:\(id) (:\(port))"
        case .unknown(let kind): kind
        }
    }
}
