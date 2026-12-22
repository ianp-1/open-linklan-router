import SwiftUI

struct NetworkView: View {
    @Bindable var session: AppSession

    private var clientsResp: ClientsResponse {
        get { session.clientsResponse }
        nonmutating set { session.clientsResponse = newValue }
    }
    @State private var searchQuery = ""
    @State private var togglingClientIds: Set<String> = []
    @State private var selectedClient: ConnectedClient?
    @State private var errorMessage: String?

    var body: some View {
        CalmSubTabShell(
            tabs: NetworkSubTab.allCases,
            selection: $session.networkSubTab,
            title: \.shortTitle,
            accessibilityTitle: \.title,
            identifier: { "network.subtab.\($0.rawValue)" }
        ) {
            switch session.networkSubTab {
            case .clients: connectedList
            case .wifiAp: SoftApView(session: session)
            case .topology: TopologyView(session: session, clients: activeClients)
            case .traffic: TrafficView(session: session)
            }
        }
        .sheet(item: $selectedClient) { client in
            NavigationStack {
                ClientDetailView(session: session, initialClient: client) { updated in
                    if let idx = clientsResp.clients.firstIndex(where: { $0.id == updated.id }) {
                        clientsResp.clients[idx] = updated
                        clientsResp.blockedCount = clientsResp.clients.filter(\.blocked).count
                    }
                }
            }
        }
        .task(id: session.reloadGeneration) { await loadClients() }
    }

    private var activeClients: [ConnectedClient] {
        session.lastClientsEvent?.clients ?? clientsResp.clients
    }

    private var filteredClients: [ConnectedClient] {
        let query = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !query.isEmpty else { return activeClients }
        return activeClients.filter { client in
            client.name.lowercased().contains(query)
                || client.ip.lowercased().contains(query)
                || client.macMasked.lowercased().contains(query)
                || (client.hostname?.lowercased().contains(query) ?? false)
                || (client.vendor?.lowercased().contains(query) ?? false)
        }
    }

    private var connectedList: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            onRetry: { Task { await loadClients() } },
            onDismissError: { errorMessage = nil },
            onRefresh: { await loadClients() },
            dismissKeyboard: true
        ) {
            CalmCard {
                HStack {
                    Text("Connected Devices").font(DesignTokens.Typography.sectionHeading)
                    Spacer()
                    StatusPill("\(activeClients.count) online · \(activeClients.filter(\.blocked).count) blocked", tone: .neutral, showDot: false)
                }

                CalmSearchField(placeholder: "Filter by name, IP, or MAC", text: $searchQuery)
                    .accessibilityIdentifier("clients.search")

                if filteredClients.isEmpty {
                    Divider()
                    CalmEmptyStateRow(
                        icon: "laptopcomputer.and.iphone",
                        message: activeClients.isEmpty ? "No devices currently connected to LAN or Wi-Fi SoftAP." : "No connected devices match \"\(searchQuery)\"."
                    )
                } else {
                    ForEach(filteredClients) { client in
                        Divider()
                        HStack(spacing: DesignTokens.Spacing.xs) {
                            Button { selectedClient = client } label: {
                                HStack(spacing: DesignTokens.Spacing.sm) {
                                    CalmIconBadge(
                                        systemImage: ClientDeviceIcon.symbolName(category: client.category, icon: client.icon),
                                        fg: client.blocked ? DesignTokens.Colors.crimsonDanger : DesignTokens.Colors.cobaltText,
                                        bg: client.blocked ? DesignTokens.Colors.crimsonSoft : DesignTokens.Colors.navActiveBg,
                                        size: 36
                                    )
                                    VStack(alignment: .leading, spacing: 2) {
                                        HStack(spacing: 6) {
                                            Text(client.name)
                                                .font(DesignTokens.Typography.body.weight(.semibold))
                                                .foregroundStyle(DesignTokens.Colors.inkPrimary)
                                                .lineLimit(1)
                                                .truncationMode(.tail)
                                            if client.blocked { StatusPill("Paused", tone: .bad, showDot: false) }
                                            if let limit = client.rateLimitMbps, limit > 0 {
                                                StatusPill("\(limit) Mbps", tone: .accent, showDot: false)
                                            }
                                        }
                                        if let sub = ClientDeviceIcon.identitySubtitle(for: client) {
                                            Text(sub)
                                                .font(DesignTokens.Typography.label)
                                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                                                .lineLimit(1)
                                                .truncationMode(.tail)
                                        }
                                        HStack(spacing: 4) {
                                            Text(client.ip)
                                                .font(DesignTokens.Typography.numericLabel)
                                                .lineLimit(1)
                                            Text("· \(shortConnectionLabel(client.connection))")
                                                .font(DesignTokens.Typography.label)
                                                .lineLimit(1)
                                            if let rssi = client.signalDbm {
                                                Text("· \(Int(rssi.rounded())) dBm")
                                                    .font(DesignTokens.Typography.numericLabel)
                                                    .lineLimit(1)
                                            }
                                        }
                                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                                    }
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    VStack(alignment: .trailing, spacing: 2) {
                                        if let rx = client.rxMbps, let tx = client.txMbps {
                                            DualRateReadout(dlMbps: rx, ulMbps: tx)
                                        } else if let rx = client.rxMbps {
                                            Text(String(format: "↓ %.1f Mbps", rx)).font(DesignTokens.Typography.numericLabel).foregroundStyle(DesignTokens.Colors.skyDownloadText)
                                        } else {
                                            Text(client.connection == .usbRndis ? "USB-C" : "--").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                                        }
                                        Text(Formatters.bytes(client.rxBytes + client.txBytes)).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                                    }
                                    .fixedSize(horizontal: true, vertical: false)
                                }
                                .frame(minHeight: DesignTokens.Spacing.minTouchTarget).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("clients.row.\(client.id)")

                            Button {
                                Task { await toggleClientPause(client) }
                            } label: {
                                if togglingClientIds.contains(client.id) {
                                    ProgressView().controlSize(.small)
                                        .frame(width: DesignTokens.Spacing.minTouchTarget, height: DesignTokens.Spacing.minTouchTarget)
                                } else {
                                    Image(systemName: client.blocked ? "play.circle.fill" : "pause.circle.fill")
                                        .font(.title3)
                                        .foregroundStyle(client.blocked ? DesignTokens.Colors.emeraldHealthy : DesignTokens.Colors.amberCaution)
                                        .frame(width: DesignTokens.Spacing.minTouchTarget, height: DesignTokens.Spacing.minTouchTarget)
                                        .contentShape(Rectangle())
                                }
                            }
                            .buttonStyle(.plain)
                            .disabled(togglingClientIds.contains(client.id))
                            .accessibilityLabel(client.blocked ? "Resume \(client.name)" : "Pause \(client.name)")
                            .accessibilityIdentifier("clients.pause.\(client.id)")
                        }
                    }
                }
            }
        }
    }

    private func shortConnectionLabel(_ connection: ClientConnection) -> String {
        switch connection {
        case .usbRndis: "USB"
        case .wifi5g: "5 GHz"
        case .wifi2g4: "2.4 GHz"
        default: connection.rawValue
        }
    }

    private func loadClients() async {
        await performAction(onError: { errorMessage = $0 }) { clientsResp = try await session.client.fetchClients() }
    }

    private func toggleClientPause(_ client: ConnectedClient) async {
        togglingClientIds.insert(client.id)
        defer { togglingClientIds.remove(client.id) }
        await performAction(onError: { errorMessage = $0 }) {
            let updated = try await session.client.setClientBlocked(id: client.id, blocked: !client.blocked)
            if let idx = clientsResp.clients.firstIndex(where: { $0.id == updated.id }) {
                clientsResp.clients[idx] = updated
                clientsResp.blockedCount = clientsResp.clients.filter(\.blocked).count
            }
        }
    }
}
