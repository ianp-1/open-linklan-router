import SwiftUI

struct TailscaleView: View {
    @Bindable var session: AppSession

    private var status: TailscaleStatus? {
        get { session.featureCache.tailscale }
        nonmutating set { session.featureCache.tailscale = newValue }
    }
    @State private var enabled = false
    @State private var exitNodeEnabled = false
    @State private var exitNodeId: String?
    @State private var advertiseSubnet = false
    @State private var extraRoutesText = ""
    @State private var ipv6LeakProtection = false
    @State private var serverMode: TailscaleServerMode = .cloud
    @State private var loginServerUrl = ""
    @State private var serverValidationError: String?
    @State private var searchText = ""
    @State private var deviceFilter: TailscaleDeviceFilter = .all
    @State private var showExitNodeSheet = false
    @State private var authUrl: String?
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isWorking = false
    @State private var copiedSelfIp = false
    @State private var copiedPeerId: String?
    @State private var wireGuardRefreshNonce = 0
    @State private var didHydrateDraft = false

    private var lanSubnetCidr: String? {
        Self.subnet24Cidr(from: session.status.lanIp)
    }

    private var usbSubnetCidr: String? {
        Self.subnet24Cidr(from: session.status.usbIp)
    }

    private static func subnet24Cidr(from ip: String) -> String? {
        let parts = ip.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: ".")
        guard parts.count == 4, parts.allSatisfy({ Int($0).map { (0...255).contains($0) } ?? false }) else {
            return nil
        }
        return "\(parts[0]).\(parts[1]).\(parts[2]).0/24"
    }

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await loadTailscale() } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: {
                wireGuardRefreshNonce += 1
                await loadTailscale()
            },
            dismissKeyboard: true
        ) {
            if let status {
                TailscaleHeroCard(
                    status: status,
                    isWorking: isWorking,
                    copiedIp: copiedSelfIp,
                    onToggleRunning: { up in Task { await toggleRunning(up) } },
                    onCopyIp: { ip in
                        QrImageDecoder.copyToPasteboard(ip)
                        copiedSelfIp = true
                        statusBanner = "Copied Tailnet IP \(ip)"
                    }
                )
                if let authUrl {
                    TailscaleAuthCard(
                        authUrl: authUrl,
                        onCopy: { QrImageDecoder.copyToPasteboard(authUrl); statusBanner = "Copied Tailscale sign-in URL" },
                        onDismiss: { self.authUrl = nil }
                    )
                }
                TailscaleExitNodeSummaryCard(status: status, isWorking: isWorking) { showExitNodeSheet = true }
                TailscaleDevicesCard(
                    peers: status.peers,
                    running: status.running,
                    searchText: $searchText,
                    filter: $deviceFilter,
                    copiedPeerId: copiedPeerId,
                    onCopyIp: { peer in
                        QrImageDecoder.copyToPasteboard(peer.tailscaleIp)
                        copiedPeerId = peer.id
                        statusBanner = "Copied \(peer.hostname) IP"
                    }
                )
                accountAndRoutingCard(status)
            } else {
                CalmLoadingCard(title: "Tailscale VPN")
            }
            WireGuardSection(
                session: session,
                statusBanner: $statusBanner,
                errorMessage: $errorMessage,
                refreshTrigger: session.reloadGeneration,
                manualRefreshNonce: wireGuardRefreshNonce
            )
        }
        .onAppear {
            if !didHydrateDraft, let status {
                applyDraft(from: status)
            }
        }
        .task(id: session.reloadGeneration) { await loadTailscale() }
        .sheet(isPresented: $showExitNodeSheet) {
            TailscaleExitNodeSheet(peers: status?.peers ?? [], activeExitId: exitNodeId, exitNodeEnabled: exitNodeEnabled) { nextId in
                exitNodeEnabled = nextId != nil
                exitNodeId = nextId
                Task { await saveConfig(exitOverride: nextId, clearExit: nextId == nil) }
            }
            .presentationDetents([.medium, .large])
        }
        .sensoryFeedback(.selection, trigger: status?.running ?? false)
    }

    private func accountAndRoutingCard(_ status: TailscaleStatus) -> some View {
        CalmCard {
            Text("Account & Routing").font(DesignTokens.Typography.sectionHeading).foregroundStyle(DesignTokens.Colors.inkPrimary)
            CalmActionButton(serverMode == .custom ? "Sign In to Custom Server" : "Sign In / Re-authenticate", systemImage: "key.fill", role: .secondary) {
                Task { await fetchLoginUrl() }
            }
            .disabled(isWorking)
            Divider()
            CalmHintToggleRow("Auto-Start on Boot", hint: "Automatically reconnects to your tailnet whenever the router restarts.", isOn: $enabled)
            CalmHintToggleRow(
                "Advertise LAN Subnet",
                hint: lanSubnetCidr.map { "Shares \($0) devices over your tailnet so remote Tailscale devices can reach Wi-Fi and USB clients." }
                    ?? "Shares your router's LAN subnet over your tailnet once a LAN IP is reported.",
                isOn: $advertiseSubnet,
                disabled: isWorking || lanSubnetCidr == nil
            )
            CalmHintToggleRow("IPv6 Leak Protection", hint: "Blocks IPv6 traffic outside the encrypted tunnel while using an exit node.", isOn: $ipv6LeakProtection)

            CalmDisclosureSection("Advanced Routing & Server", defaultExpanded: false) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Control Server").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                    SegmentedPillBar(
                        tabs: TailscaleServerMode.allCases,
                        selection: $serverMode,
                        title: \.rawValue,
                        identifier: { "tailscale.server.mode.\($0 == .cloud ? "cloud" : "custom")" }
                    )
                    if serverMode == .custom {
                        CalmLabeledField("Custom Server URL (Headscale or self-hosted)", placeholder: "https://headscale.example.com", text: $loginServerUrl, keyboard: .URL, accessibilityLabel: "Custom Tailscale login server URL")
                        if let serverValidationError {
                            Text(serverValidationError).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.crimsonDanger)
                        }
                    } else {
                        Text("Uses your Tailscale account (login.tailscale.com).").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                }
                CalmLabeledField("Extra Advertised CIDRs", placeholder: usbSubnetCidr ?? "Comma-separated CIDRs", text: $extraRoutesText, accessibilityLabel: "Extra advertised CIDR routes")
                KeyValueRow("Hardware Offload Guard", value: status.tetherOffloadDisabled ? "Protected" : "Stock")
            }
            CalmActionButton("Apply Settings", role: .primary) { Task { await saveConfig() } }.disabled(isWorking)
        }
    }

    private func loadTailscale() async {
        await performAction(onError: { errorMessage = $0 }) { applyState(try await session.client.fetchTailscale()) }
    }

    private func applyDraft(from fetched: TailscaleStatus) {
        didHydrateDraft = true
        enabled = fetched.enabled; exitNodeEnabled = fetched.exitNodeEnabled; exitNodeId = fetched.exitNodeId
        let lanCidr = lanSubnetCidr
        advertiseSubnet = lanCidr.map { fetched.advertiseRoutes.contains($0) } ?? false
        extraRoutesText = fetched.advertiseRoutes.filter { $0 != lanCidr }.joined(separator: ", ")
        ipv6LeakProtection = fetched.ipv6LeakProtection
        if let server = fetched.loginServer, !server.isEmpty { serverMode = .custom; loginServerUrl = server }
        else { serverMode = .cloud; loginServerUrl = "" }
        serverValidationError = nil
        if let url = fetched.authUrl { authUrl = url }
    }

    private func applyState(_ fetched: TailscaleStatus) {
        status = fetched
        applyDraft(from: fetched)
    }

    private func validatedServer() -> String? {
        guard serverMode == .custom else { serverValidationError = nil; return "" }
        let trimmed = loginServerUrl.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard !trimmed.isEmpty, trimmed.range(of: #"^https?://\S+$"#, options: [.regularExpression, .caseInsensitive]) != nil else {
            serverValidationError = "Enter a valid server URL starting with https:// or http://"
            return nil
        }
        serverValidationError = nil
        return trimmed
    }

    private func saveConfig(exitOverride: String? = nil, clearExit: Bool = false) async {
        guard let server = validatedServer() else { return }
        let nextExitId = clearExit ? nil : (exitOverride ?? exitNodeId)
        let nextExitEnabled = clearExit ? false : (exitOverride != nil ? true : exitNodeEnabled)
        let custom = extraRoutesText.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        let lanRoutes = (advertiseSubnet ? lanSubnetCidr.map { [$0] } : nil) ?? []
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let req = TailscaleUpdateRequest(
                enabled: enabled,
                exitNodeEnabled: nextExitEnabled,
                exitNodeId: nextExitEnabled ? nextExitId : nil,
                advertiseRoutes: lanRoutes + custom,
                ipv6LeakProtection: ipv6LeakProtection,
                loginServer: server
            )
            applyState(try await session.client.updateTailscale(req))
            statusBanner = (exitOverride != nil || clearExit) ? "Updated Tailscale exit node" : "Tailscale settings saved"
        }
    }

    private func toggleRunning(_ up: Bool) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            applyState(up ? try await session.client.tailscaleUp() : try await session.client.tailscaleDown())
            statusBanner = up ? "Tailscale connected" : "Tailscale disconnected"
        }
    }

    private func fetchLoginUrl() async {
        guard let server = validatedServer() else { return }
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            authUrl = try await session.client.tailscaleLogin(loginServer: server).authUrl
            statusBanner = "Tailscale sign-in link ready"
        }
    }
}
