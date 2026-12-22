import SwiftUI

struct TopologyView: View {
    @Bindable var session: AppSession
    let clients: [ConnectedClient]

    var body: some View {
        CalmScreenScroll {
            CalmCard {
                Text("Upstream & Router Mesh")
                    .font(DesignTokens.Typography.sectionHeading)
                topologyNode(
                    title: session.status.carrierName,
                    detail: "\(session.status.networkMode) · \(session.status.caSummary)",
                    badge: String(format: "%.0f dBm", session.status.rsrp),
                    tone: .good,
                    icon: "antenna.radiowaves.left.and.right"
                )
                Divider()
                topologyNode(
                    title: "\(session.status.deviceName) (Router)",
                    detail: "LAN \(session.status.lanIp) · USB \(session.status.usbIp)",
                    badge: session.status.tailscaleConnected ? "Tailnet Up" : "Local",
                    tone: .accent,
                    icon: "wifi.router"
                )
            }

            CalmCard {
                Text("Downstream Interfaces")
                    .font(DesignTokens.Typography.sectionHeading)
                if clients.isEmpty {
                    Divider()
                    CalmEmptyStateRow(
                        icon: "point.3.connected.trianglepath.dotted",
                        message: "No downstream clients connected."
                    )
                } else {
                    ForEach(clients) { client in
                        Divider()
                        topologyNode(
                            title: client.name,
                            detail: client.signalDbm.map { "\(client.interfaceName) · \(client.ip) · \(Int($0.rounded())) dBm" } ?? "\(client.interfaceName) · \(client.ip)",
                            badge: client.blocked ? "Blocked" : connectionBadge(client.connection),
                            tone: client.blocked ? .bad : .neutral,
                            icon: ClientDeviceIcon.symbolName(category: client.category, icon: client.icon)
                        )
                    }
                }
            }
        }
    }

    private func connectionBadge(_ connection: ClientConnection) -> String {
        switch connection {
        case .wifi5g: "5 GHz"
        case .wifi2g4: "2.4 GHz"
        case .usbRndis: "USB"
        default: connection.rawValue
        }
    }

    private func topologyNode(
        title: String,
        detail: String,
        badge: String,
        tone: PillTone,
        icon: String
    ) -> some View {
        HStack(spacing: DesignTokens.Spacing.sm) {
            CalmIconBadge(
                systemImage: icon,
                fg: tone == .bad ? DesignTokens.Colors.crimsonDanger : DesignTokens.Colors.cobaltText,
                bg: tone == .bad ? DesignTokens.Colors.crimsonSoft : DesignTokens.Colors.navActiveBg,
                size: 34
            )
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(DesignTokens.Typography.body.weight(.semibold))
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    .lineLimit(1)
                Text(detail)
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            Spacer(minLength: 4)
            StatusPill(badge, tone: tone, showDot: false)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}
