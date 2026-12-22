import SwiftUI

enum TailscaleDeviceFilter: String, CaseIterable, Identifiable {
    case all = "All"
    case online = "Online"
    case exitNodes = "Exit Nodes"

    var id: String { rawValue }
}

enum TailscaleServerMode: String, CaseIterable, Identifiable {
    case cloud = "Tailscale Cloud"
    case custom = "Custom Server"

    var id: String { rawValue }
}

struct TailscaleHeroCard: View {
    let status: TailscaleStatus
    let isWorking: Bool
    let copiedIp: Bool
    let onToggleRunning: (Bool) -> Void
    let onCopyIp: (String) -> Void

    private var stateTone: PillTone {
        if status.running { return .good }
        return status.state == .needsLogin || status.state == .starting ? .warn : .neutral
    }

    var body: some View {
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmIconBadge(
                    systemImage: "shield.lefthalf.filled",
                    fg: status.running ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkMuted,
                    bg: status.running ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.slateRail,
                    size: 36
                )

                VStack(alignment: .leading, spacing: 2) {
                    Text(status.tailnetName ?? "Tailscale Mesh")
                        .font(DesignTokens.Typography.sectionHeading)
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    Text(status.loginServer ?? "Tailscale coordination")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }

                Spacer(minLength: 8)

                if isWorking {
                    ProgressView()
                        .controlSize(.small)
                }

                Toggle(
                    "Connect Tailscale",
                    isOn: Binding(
                        get: { status.running },
                        set: { onToggleRunning($0) }
                    )
                )
                .labelsHidden()
                .calmToggle()
                .disabled(isWorking)
                .accessibilityLabel("Connect Tailscale")
            }

            HStack(spacing: DesignTokens.Spacing.sm) {
                StatusPill(
                    status.state.rawValue.replacingOccurrences(of: "_", with: " ").capitalized,
                    tone: stateTone
                )
                Spacer()
                Text("\(status.peersOnline) devices online")
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }

            Divider()

            HStack(spacing: DesignTokens.Spacing.sm) {
                Text("This Device")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                Spacer()
                if let ip = status.tailnetIp {
                    Button {
                        onCopyIp(ip)
                    } label: {
                        HStack(spacing: 6) {
                            Text(ip)
                                .font(DesignTokens.Typography.monoData)
                                .foregroundStyle(DesignTokens.Colors.cobaltText)
                            Image(systemName: copiedIp ? "checkmark" : "doc.on.doc")
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(copiedIp ? DesignTokens.Colors.emeraldHealthy : DesignTokens.Colors.cobaltText)
                        }
                        .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(CalmPressButtonStyle())
                    .accessibilityLabel("Copy router Tailnet IP \(ip)")
                } else {
                    Text("Unassigned")
                        .font(DesignTokens.Typography.body)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            }

            KeyValueRow("MagicDNS", value: status.magicDnsName ?? "Unavailable", style: .monospaced)
        }
    }
}

struct TailscaleAuthCard: View {
    let authUrl: String
    let onCopy: () -> Void
    let onDismiss: () -> Void

    var body: some View {
        CalmCard {
            HStack {
                Text("Authenticate This Router")
                    .font(DesignTokens.Typography.sectionHeading)
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                Spacer()
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Dismiss login link")
            }

            HStack {
                Spacer()
                QrCodeView(payload: authUrl, size: 148)
                Spacer()
            }

            Text(authUrl)
                .font(DesignTokens.Typography.monoData)
                .foregroundStyle(DesignTokens.Colors.cobaltText)
                .textSelection(.enabled)

            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmActionButton("Copy URL", systemImage: "doc.on.doc", role: .secondary) {
                    onCopy()
                }
                if let url = URL(string: authUrl) {
                    Link(destination: url) {
                        CalmButtonLabel("Open Login", systemImage: "arrow.up.right.square", role: .primary)
                    }
                    .buttonStyle(CalmPressButtonStyle())
                }
            }
        }
    }
}

struct TailscaleExitNodeSummaryCard: View {
    let status: TailscaleStatus
    let isWorking: Bool
    let onOpenPicker: () -> Void

    private var activeSummary: String {
        guard status.exitNodeEnabled, let exitId = status.exitNodeId, !exitId.isEmpty else {
            return "None (Direct WAN)"
        }
        if let peer = status.peers.first(where: { $0.id == exitId || $0.hostname == exitId }) {
            return "\(peer.hostname) · \(peer.tailscaleIp)"
        }
        return exitId
    }

    var body: some View {
        CalmCard {
            Button(action: onOpenPicker) {
                HStack(spacing: DesignTokens.Spacing.sm) {
                    CalmIconBadge(
                        systemImage: "globe.americas.fill",
                        fg: status.exitNodeEnabled ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkMuted,
                        bg: status.exitNodeEnabled ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.slateRail,
                        size: 34
                    )

                    VStack(alignment: .leading, spacing: 2) {
                        Text("Exit Node")
                            .font(DesignTokens.Typography.sectionHeading)
                            .foregroundStyle(DesignTokens.Colors.inkPrimary)
                        Text(activeSummary)
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(status.exitNodeEnabled ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkMuted)
                            .lineLimit(1)
                    }

                    Spacer()

                    Image(systemName: "chevron.right")
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                .contentShape(Rectangle())
            }
            .buttonStyle(CalmPressButtonStyle())
            .disabled(isWorking)
        }
    }
}

struct TailscaleExitNodeSheet: View {
    @Environment(\.dismiss) private var dismiss
    let peers: [TailscalePeer]
    let activeExitId: String?
    let exitNodeEnabled: Bool
    let onSelect: (String?) -> Void

    @State private var customId = ""

    private var exitOptions: [TailscalePeer] {
        peers.filter { $0.exitNodeOption || $0.isExitNode }
    }

    var body: some View {
        NavigationStack {
            List {
                Section("Routing") {
                    Button {
                        onSelect(nil)
                        dismiss()
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("None (Direct WAN)")
                                    .font(DesignTokens.Typography.body.weight(.medium))
                                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                                Text("Send internet traffic directly over the active WAN.")
                                    .font(DesignTokens.Typography.label)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                            Spacer()
                            if !exitNodeEnabled || activeExitId == nil {
                                Image(systemName: "checkmark")
                                    .font(DesignTokens.Typography.body.weight(.semibold))
                                    .foregroundStyle(DesignTokens.Colors.cobaltText)
                            }
                        }
                    }
                    .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                }

                Section("Available Exit Nodes") {
                    if exitOptions.isEmpty {
                        Text("Connect Tailscale to discover exit nodes in your tailnet.")
                            .font(DesignTokens.Typography.body)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                    } else {
                        ForEach(exitOptions) { peer in
                            let selected = exitNodeEnabled && (activeExitId == peer.id || activeExitId == peer.hostname)
                            Button {
                                onSelect(peer.id)
                                dismiss()
                            } label: {
                                HStack(spacing: DesignTokens.Spacing.sm) {
                                    Circle()
                                        .fill(peer.online ? DesignTokens.Colors.emeraldHealthy : DesignTokens.Colors.inkMuted.opacity(0.45))
                                        .frame(width: 8, height: 8)
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(peer.hostname)
                                            .font(DesignTokens.Typography.body.weight(.medium))
                                            .foregroundStyle(DesignTokens.Colors.inkPrimary)
                                        Text([peer.tailscaleIp, peer.os, peer.relay?.uppercased()].compactMap { $0 }.joined(separator: " · "))
                                            .font(DesignTokens.Typography.numericLabel)
                                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                                    }
                                    Spacer()
                                    if selected {
                                        Image(systemName: "checkmark")
                                            .font(DesignTokens.Typography.body.weight(.semibold))
                                            .foregroundStyle(DesignTokens.Colors.cobaltText)
                                    }
                                }
                            }
                            .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                        }
                    }
                }

                Section("Custom Exit Node ID") {
                    TextField("node_exit_01 or hostname", text: $customId)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .font(DesignTokens.Typography.monoData)
                    CalmActionButton("Use Custom Node", role: .secondary) {
                        let trimmed = customId.trimmingCharacters(in: .whitespacesAndNewlines)
                        onSelect(trimmed.isEmpty ? nil : trimmed)
                        dismiss()
                    }
                }
            }
            .navigationTitle("Select Exit Node")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .onAppear {
                if exitNodeEnabled, let activeExitId, !exitOptions.contains(where: { $0.id == activeExitId || $0.hostname == activeExitId }) {
                    customId = activeExitId
                }
            }
        }
    }
}

struct TailscaleDevicesCard: View {
    private static let collapsedLimit = 8

    let peers: [TailscalePeer]
    let running: Bool
    @Binding var searchText: String
    @Binding var filter: TailscaleDeviceFilter
    let copiedPeerId: String?
    let onCopyIp: (TailscalePeer) -> Void

    @State private var showAll = false

    private var trimmedQuery: String {
        searchText.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var filteredPeers: [TailscalePeer] {
        let q = trimmedQuery.lowercased()
        return peers.filter { peer in
            if filter == .online && !peer.online { return false }
            if filter == .exitNodes && !peer.exitNodeOption && !peer.isExitNode { return false }
            guard !q.isEmpty else { return true }
            return peer.hostname.lowercased().contains(q)
                || peer.tailscaleIp.lowercased().contains(q)
                || (peer.os ?? "").lowercased().contains(q)
                || (peer.dnsName ?? "").lowercased().contains(q)
        }
    }

    private var shouldCapList: Bool {
        trimmedQuery.isEmpty && filteredPeers.count > Self.collapsedLimit
    }

    private var displayedPeers: [TailscalePeer] {
        shouldCapList && !showAll ? Array(filteredPeers.prefix(Self.collapsedLimit)) : filteredPeers
    }

    private func iconForOs(_ os: String?) -> String {
        let lower = (os ?? "").lowercased()
        if lower.contains("ios") || lower.contains("android") { return "iphone" }
        if lower.contains("linux") { return "server.rack" }
        return "desktopcomputer"
    }

    var body: some View {
        CalmCard {
            HStack {
                Text("Network Devices")
                    .font(DesignTokens.Typography.sectionHeading)
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                Spacer()
                Text("\(peers.filter(\.online).count) / \(peers.count) online")
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }

            CalmSearchField(placeholder: "Search devices, IPs, or OS", text: $searchText)

            SegmentedPillBar(
                tabs: TailscaleDeviceFilter.allCases,
                selection: $filter,
                title: { $0.rawValue },
                identifier: { "tailscale.devices.filter.\($0.rawValue.lowercased())" }
            )

            if !running && peers.isEmpty {
                CalmEmptyStateRow(
                    icon: "network.slash",
                    message: "Tailscale is disconnected. Turn on the mesh switch above to view your devices."
                )
            } else if filteredPeers.isEmpty {
                CalmEmptyStateRow(
                    icon: "magnifyingglass",
                    message: "No devices match your current search or filter."
                )
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(displayedPeers.enumerated()), id: \.element.id) { index, peer in
                        if index > 0 { Divider() }
                        peerRow(peer)
                    }
                }
                if shouldCapList {
                    Divider()
                    Button {
                        showAll.toggle()
                    } label: {
                        HStack {
                            Text(showAll ? "Show Less" : "Show All (\(filteredPeers.count))")
                                .font(DesignTokens.Typography.label.weight(.semibold))
                                .foregroundStyle(DesignTokens.Colors.cobaltText)
                            Spacer()
                            Image(systemName: showAll ? "chevron.up" : "chevron.down")
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                                .accessibilityHidden(true)
                        }
                        .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    private func peerRow(_ peer: TailscalePeer) -> some View {
        HStack(spacing: DesignTokens.Spacing.sm) {
            CalmIconBadge(
                systemImage: iconForOs(peer.os),
                fg: peer.online ? DesignTokens.Colors.inkPrimary : DesignTokens.Colors.inkMuted,
                bg: DesignTokens.Colors.slateRail,
                size: 34
            )

            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Circle()
                        .fill(peer.online ? DesignTokens.Colors.emeraldHealthy : DesignTokens.Colors.inkMuted.opacity(0.45))
                        .frame(width: 7, height: 7)
                    Text(peer.hostname)
                        .font(DesignTokens.Typography.body.weight(.medium))
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                        .lineLimit(1)
                }
                HStack(spacing: 4) {
                    Text([peer.os ?? "Device", peer.online ? "Online" : "Offline", peer.relay?.uppercased()].compactMap { $0 }.joined(separator: " · "))
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                    if peer.isExitNode {
                        Text("· Exit")
                            .font(DesignTokens.Typography.label.weight(.semibold))
                            .foregroundStyle(DesignTokens.Colors.cobaltText)
                    }
                }
                .lineLimit(1)
            }

            Spacer(minLength: 6)

            Button {
                onCopyIp(peer)
            } label: {
                HStack(spacing: 4) {
                    Text(peer.tailscaleIp)
                        .font(DesignTokens.Typography.monoData)
                        .foregroundStyle(DesignTokens.Colors.cobaltText)
                    Image(systemName: copiedPeerId == peer.id ? "checkmark" : "doc.on.doc")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(copiedPeerId == peer.id ? DesignTokens.Colors.emeraldHealthy : DesignTokens.Colors.inkMuted)
                }
                .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                .contentShape(Rectangle())
            }
            .buttonStyle(CalmPressButtonStyle())
            .accessibilityLabel("Copy \(peer.hostname) IP \(peer.tailscaleIp)")
        }
        .padding(.vertical, 4)
    }
}
