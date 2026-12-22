import SwiftUI

struct WireGuardSection: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?
    var refreshTrigger: Int = 0
    var manualRefreshNonce: Int = 0

    private var config: WireGuardConfigStatus? {
        get { session.featureCache.wireGuardConfig }
        nonmutating set { session.featureCache.wireGuardConfig = newValue }
    }
    private var profilesState: WireGuardProfilesResponse? {
        get { session.featureCache.wireGuardProfiles }
        nonmutating set { session.featureCache.wireGuardProfiles = newValue }
    }
    private var clientRoutes: [ClientRouteEntry] {
        get { session.featureCache.vpnList?.clientRoutes ?? [] }
        nonmutating set {
            if var current = session.featureCache.vpnList {
                current.clientRoutes = newValue
                session.featureCache.vpnList = current
            }
        }
    }
    private var clientPolicies: [ClientVpnPolicyEntry] {
        get { session.featureCache.vpnList?.clientPolicies ?? [] }
        nonmutating set {
            if var current = session.featureCache.vpnList {
                current.clientPolicies = newValue
                session.featureCache.vpnList = current
            }
        }
    }
    @State private var killSwitch = false
    @State private var showImportConfSheet = false
    @State private var endpoint = ""
    @State private var interfaceAddress = ""
    @State private var peerPublicKey = ""
    @State private var privateKey = ""
    @State private var presharedKey = ""
    @State private var allowedIpsText = ""
    @State private var mtuText = ""
    @State private var keepaliveText = ""
    @State private var enabled = false
    @State private var autoStart = false
    @State private var newRouteIp = ""
    @State private var newRouteTable = ""
    @State private var validationError: String?
    @State private var isWorking = false
    @State private var didHydrateDraft = false
    @State private var lastManualNonce: Int?

    private var statePill: (label: String, tone: PillTone) {
        guard let config else { return ("Loading", .neutral) }
        if config.status.connected { return ("Connected", .good) }
        if config.status.running { return ("Running", .warn) }
        return ("Stopped", .neutral)
    }

    var body: some View {
        Group {
            if let config {
                wireGuardCard(config)
            } else {
                CalmLoadingCard(title: "WireGuard VPN")
            }
        }
        .accessibilityIdentifier("wireguard.section")
        .onAppear {
            if !didHydrateDraft, let config { applyDraft(from: config) }
            if let profilesState { killSwitch = session.featureCache.vpnList?.killSwitch ?? profilesState.killSwitch }
        }
        .task(id: "\(refreshTrigger)-\(manualRefreshNonce)") {
            let shouldForce = lastManualNonce != nil && lastManualNonce != manualRefreshNonce
            lastManualNonce = manualRefreshNonce
            await loadAll(forceRefresh: shouldForce)
        }
        .sheet(isPresented: $showImportConfSheet) {
            WireGuardImportConfSheet { req in
                let updatedProfiles = try await session.client.importWireGuardConf(req)
                profilesState = updatedProfiles
                killSwitch = updatedProfiles.killSwitch
                applyConfig(try await session.client.fetchWireGuard(forceRefresh: true))
                statusBanner = "Imported WireGuard profile."
            }
            .presentationDetents([.large])
        }
        .onDisappear { privateKey = ""; presharedKey = "" }
    }

    private func wireGuardCard(_ config: WireGuardConfigStatus) -> some View {
        let profiles = profilesState?.profiles ?? []
        return CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmIconBadge(
                    systemImage: "lock.shield.fill",
                    fg: config.status.connected ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkMuted,
                    bg: config.status.connected ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.slateRail,
                    size: 34
                )
                VStack(alignment: .leading, spacing: 2) {
                    Text("WireGuard VPN")
                        .font(DesignTokens.Typography.sectionHeading)
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    Text(config.endpoint.isEmpty ? "Not configured" : config.endpoint)
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                Spacer(minLength: 8)
                if isWorking { ProgressView().controlSize(.small) }
                StatusPill(statePill.label, tone: statePill.tone)
            }

            if let lastError = config.status.lastError, !lastError.isEmpty {
                StatusBanner(lastError, tone: .bad)
            }

            if config.privateKeyConfigured || config.status.running {
                HStack(spacing: DesignTokens.Spacing.sm) {
                    CalmActionButton("Up", systemImage: "arrow.up.circle.fill", role: .primary) {
                        Task { await setTunnelRunning(true) }
                    }
                    .disabled(isWorking || config.status.connected)
                    .accessibilityIdentifier("wireguard.up")

                    CalmActionButton("Down", systemImage: "arrow.down.circle", role: .secondary) {
                        Task { await setTunnelRunning(false) }
                    }
                    .disabled(isWorking || !config.status.running)
                    .accessibilityIdentifier("wireguard.down")
                }
            }

            CalmHintToggleRow(
                "VPN Kill Switch",
                subtitle: "Block direct LAN-to-WAN traffic whenever VPN is down",
                hint: "Prevents unencrypted traffic leaks if WireGuard or Tailscale disconnects unexpectedly.",
                isOn: Binding(
                    get: { killSwitch },
                    set: { next in Task { await toggleKillSwitch(next) } }
                ),
                disabled: isWorking
            )
            .accessibilityIdentifier("wireguard.killswitch")

            WireGuardProfilesDisclosure(
                profiles: profiles,
                activeLabel: activeProfileLabel,
                isWorking: isWorking,
                onActivate: { profile in Task { await activateProfile(profile) } },
                onDelete: { profile in Task { await deleteProfile(profile) } },
                onImport: { showImportConfSheet = true }
            )

            CalmDisclosureSection("Configure WireGuard Tunnel") {
                KeyValueRow("Interface", value: config.status.tunnelIface, style: .monospaced)
                KeyValueRow("Bypass Pref / Fwmark", value: "\(config.status.bypassPref) · \(config.status.bypassFwmark)", style: .monospaced)

                HStack(spacing: DesignTokens.Spacing.xs) {
                    StatusPill(
                        config.privateKeyConfigured ? "Private Key Set" : "Private Key Missing",
                        tone: config.privateKeyConfigured ? .good : .bad
                    )
                    StatusPill(
                        config.presharedKeyConfigured ? "Preshared Key Set" : "No PSK",
                        tone: config.presharedKeyConfigured ? .good : .neutral,
                        showDot: config.presharedKeyConfigured
                    )
                }

                CalmLabeledField("Endpoint", placeholder: "198.51.100.10:51820", text: $endpoint, keyboard: .URL)
                CalmLabeledField("Interface Address", placeholder: "10.66.66.2/32", text: $interfaceAddress)
                CalmLabeledField("Peer Public Key", placeholder: "Base64 peer public key", text: $peerPublicKey)

                VStack(alignment: .leading, spacing: 4) {
                    Text("Private Key (Write-Only)")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                    SecureField(
                        config.privateKeyConfigured ? "Leave blank to keep existing key" : "Required base64 private key",
                        text: $privateKey
                    )
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .font(DesignTokens.Typography.monoData)
                    .calmInputStyle()
                }

                VStack(alignment: .leading, spacing: 4) {
                    Text("Preshared Key (Optional, Write-Only)")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                    SecureField(
                        config.presharedKeyConfigured ? "Leave blank to keep existing PSK" : "Optional base64 preshared key",
                        text: $presharedKey
                    )
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .font(DesignTokens.Typography.monoData)
                    .calmInputStyle()
                }

                CalmLabeledField("Allowed IPs (comma-separated)", placeholder: "0.0.0.0/0, ::/0", text: $allowedIpsText)

                HStack(spacing: DesignTokens.Spacing.sm) {
                    CalmLabeledField("MTU (1280-9000)", placeholder: "1420", text: $mtuText, keyboard: .numberPad)
                    CalmLabeledField("Keepalive (s)", placeholder: "25", text: $keepaliveText, keyboard: .numberPad)
                }

                CalmHintToggleRow(
                    "Enable WireGuard Backend",
                    hint: "Registers WireGuard with the router's routing and DNS policy coordinator.",
                    isOn: $enabled,
                    disabled: isWorking
                )

                CalmHintToggleRow(
                    "Auto-Start WireGuard",
                    hint: "Automatically starts wg0 after router reboot when WireGuard is enabled.",
                    isOn: $autoStart,
                    disabled: isWorking
                )
                .accessibilityIdentifier("wireguard.autostart")

                if let validationError {
                    Text(validationError)
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                }

                CalmActionButton("Save WireGuard Config", role: .primary) {
                    Task { await saveConfig() }
                }
                .disabled(isWorking)
                .accessibilityIdentifier("wireguard.save")
            }

            WireGuardClientPoliciesDisclosure(
                clients: session.telemetryStore.clientsResponse.clients,
                clientPolicies: clientPolicies,
                isWorking: isWorking,
                onSelect: { client, next in Task { await updateClientPolicy(client: client, policy: next) } }
            )

            WireGuardRoutesDisclosure(
                clientRoutes: clientRoutes,
                clientIpPlaceholder: clientIpPlaceholder,
                tablePlaceholder: "Table ID or name",
                newRouteIp: $newRouteIp,
                newRouteTable: $newRouteTable,
                isWorking: isWorking,
                onRemove: { ip in Task { await removeRoute(ip: ip) } },
                onAdd: { Task { await addRoute() } }
            )
        }
    }

    private var clientIpPlaceholder: String {
        let parts = session.status.lanIp.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: ".")
        guard parts.count == 4, parts.allSatisfy({ Int($0).map { (0...255).contains($0) } ?? false }) else {
            return "Client LAN IP"
        }
        return "\(parts[0]).\(parts[1]).\(parts[2]).20"
    }

    private var activeProfileLabel: String {
        let profiles = profilesState?.profiles ?? []
        if let active = profiles.first(where: \.active) {
            return active.name
        }
        return "\(profiles.count) saved"
    }

    private func applyDraft(from next: WireGuardConfigStatus) {
        didHydrateDraft = true
        endpoint = next.endpoint
        interfaceAddress = next.interfaceAddress
        peerPublicKey = next.peerPublicKey
        allowedIpsText = next.allowedIps.joined(separator: ", ")
        mtuText = next.mtu.map(String.init) ?? ""
        keepaliveText = next.persistentKeepalive.map(String.init) ?? ""
        enabled = next.enabled
        autoStart = next.autoStart
        if let ks = next.killSwitch { killSwitch = ks }
        if newRouteTable.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            newRouteTable = clientRoutes.first?.table ?? ""
        }
        privateKey = ""
        presharedKey = ""
    }

    private func applyConfig(_ next: WireGuardConfigStatus) {
        config = next
        applyDraft(from: next)
    }

    private func loadAll(forceRefresh: Bool) async {
        await performAction(onError: { errorMessage = $0 }) {
            async let wgReq = session.client.fetchWireGuard(forceRefresh: forceRefresh)
            async let vpnReq = session.client.fetchVpn(forceRefresh: forceRefresh)
            async let profilesReq = session.client.fetchWireGuardProfiles(forceRefresh: forceRefresh)
            let (wg, vpn, profiles) = try await (wgReq, vpnReq, profilesReq)
            session.featureCache.vpnList = vpn
            applyConfig(wg)
            profilesState = profiles
            killSwitch = vpn.killSwitch ?? profiles.killSwitch
            session.servicesStore.tunnels = vpn.backends
        }
    }

    private func saveConfig() async {
        guard let config else { return }
        let trimmedEndpoint = endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedAddress = interfaceAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedPeerKey = peerPublicKey.trimmingCharacters(in: .whitespacesAndNewlines)
        let allowedIps = allowedIpsText.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        guard !trimmedEndpoint.isEmpty, !trimmedAddress.isEmpty, !trimmedPeerKey.isEmpty, !allowedIps.isEmpty else {
            validationError = "Endpoint, interface address, peer public key, and allowed IPs are required."
            return
        }
        if !config.privateKeyConfigured && privateKey.isEmpty {
            validationError = "A private key is required before saving WireGuard for the first time."
            return
        }
        let parsedMtu: Int?
        let mtuTrimmed = mtuText.trimmingCharacters(in: .whitespacesAndNewlines)
        if mtuTrimmed.isEmpty {
            parsedMtu = nil
        } else if let value = Int(mtuTrimmed), (1280...9000).contains(value) {
            parsedMtu = value
        } else {
            validationError = "MTU must be an integer between 1280 and 9000."
            return
        }
        let parsedKeepalive: Int?
        let keepTrimmed = keepaliveText.trimmingCharacters(in: .whitespacesAndNewlines)
        if keepTrimmed.isEmpty {
            parsedKeepalive = nil
        } else if let value = Int(keepTrimmed), (0...65535).contains(value) {
            parsedKeepalive = value
        } else {
            validationError = "Keepalive must be an integer between 0 and 65535."
            return
        }

        validationError = nil
        errorMessage = nil
        let req = WireGuardUpdateRequest(
            endpoint: trimmedEndpoint,
            interfaceAddress: trimmedAddress,
            peerPublicKey: trimmedPeerKey,
            privateKey: privateKey.isEmpty ? nil : privateKey,
            presharedKey: presharedKey.isEmpty ? nil : presharedKey,
            allowedIps: allowedIps,
            mtu: parsedMtu,
            persistentKeepalive: parsedKeepalive,
            enabled: enabled,
            autoStart: autoStart,
            killSwitch: killSwitch
        )
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateWireGuard(req)
            applyConfig(updated)
            let vpn = try await session.client.fetchVpn(forceRefresh: true)
            session.servicesStore.tunnels = vpn.backends
            statusBanner = "WireGuard configuration saved."
        }
    }

    private func setTunnelRunning(_ up: Bool) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = up ? try await session.client.wireGuardUp() : try await session.client.wireGuardDown()
            applyConfig(updated)
            let vpn = try await session.client.fetchVpn(forceRefresh: true)
            session.servicesStore.tunnels = vpn.backends
            statusBanner = up ? "WireGuard tunnel brought up." : "WireGuard tunnel brought down."
        }
    }

    private func addRoute() async {
        let ip = newRouteIp.trimmingCharacters(in: .whitespacesAndNewlines)
        let table = newRouteTable.trimmingCharacters(in: .whitespacesAndNewlines)
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            _ = try await session.client.setClientVpnRoute(ClientRouteRequest(ip: ip, table: table))
            let vpn = try await session.client.fetchVpn(forceRefresh: true)
            clientRoutes = vpn.clientRoutes
            newRouteIp = ""
            statusBanner = "Added policy route for \(ip) -> table \(table)."
        }
    }

    private func removeRoute(ip: String) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            try await session.client.deleteClientVpnRoute(ip: ip)
            let vpn = try await session.client.fetchVpn(forceRefresh: true)
            clientRoutes = vpn.clientRoutes
            statusBanner = "Removed policy route for \(ip)."
        }
    }

    private func toggleKillSwitch(_ enabled: Bool) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let vpn = try await session.client.setVpnKillSwitch(enabled: enabled)
            session.featureCache.vpnList = vpn
            killSwitch = vpn.killSwitch ?? enabled
            session.servicesStore.tunnels = vpn.backends
            statusBanner = killSwitch ? "VPN Kill Switch enabled." : "VPN Kill Switch disabled."
        }
    }

    private func activateProfile(_ profile: WireGuardProfileSummary) async {
        errorMessage = nil
        let req = WireGuardProfileUpsertRequest(
            id: profile.id,
            name: profile.name,
            endpoint: profile.endpoint,
            interfaceAddress: profile.interfaceAddress,
            peerPublicKey: profile.peerPublicKey,
            allowedIps: profile.allowedIps,
            dns: profile.dns,
            mtu: profile.mtu,
            persistentKeepalive: profile.persistentKeepalive,
            activate: true
        )
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            profilesState = try await session.client.upsertWireGuardProfile(req)
            let wg = try await session.client.fetchWireGuard(forceRefresh: true)
            applyConfig(wg)
            statusBanner = "Switched WireGuard profile to \(profile.name)."
        }
    }

    private func deleteProfile(_ profile: WireGuardProfileSummary) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            profilesState = try await session.client.deleteWireGuardProfile(id: profile.id)
            let wg = try await session.client.fetchWireGuard(forceRefresh: true)
            applyConfig(wg)
            statusBanner = "Deleted WireGuard profile \(profile.name)."
        }
    }

    private func updateClientPolicy(client: ConnectedClient, policy: VpnPolicyTarget) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            _ = try await session.client.setClientVpnPolicy(
                ClientVpnPolicyRequest(clientId: client.id, mac: nil, ip: client.ip, policy: policy)
            )
            let vpn = try await session.client.fetchVpn(forceRefresh: true)
            clientPolicies = vpn.clientPolicies ?? []
            clientRoutes = vpn.clientRoutes
            statusBanner = "Updated \(client.name) VPN policy to \(policy.displayLabel)."
        }
    }
}
