import SwiftUI

struct ClientDetailView: View {
    @Bindable var session: AppSession
    let initialClient: ConnectedClient
    let onUpdated: (ConnectedClient) -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var client: ConnectedClient
    @State private var confirmBlock = false
    @State private var isEditing = false
    @State private var draftName: String
    @State private var draftIcon: String
    @State private var vpnPolicy: VpnPolicyTarget = .defaultPolicy
    @State private var vpnPolicyNotice: String?
    @State private var draftRateLimitMbps: String
    @State private var errorMessage: String?
    @State private var isWorking = false

    init(session: AppSession, initialClient: ConnectedClient, onUpdated: @escaping (ConnectedClient) -> Void) {
        self.session = session
        self.initialClient = initialClient
        self.onUpdated = onUpdated
        self._client = State(initialValue: initialClient)
        self._draftName = State(initialValue: initialClient.name)
        self._draftIcon = State(initialValue: ClientDeviceIcon.resolvedKey(category: initialClient.category, icon: initialClient.icon))
        self._draftRateLimitMbps = State(initialValue: initialClient.rateLimitMbps.map { $0 > 0 ? String($0) : "" } ?? "")
    }

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            onDismissError: { errorMessage = nil },
            dismissKeyboard: true
        ) {
            CalmCard {
                    HStack(spacing: DesignTokens.Spacing.sm) {
                        CalmIconBadge(
                            systemImage: ClientDeviceIcon.symbolName(category: client.category, icon: client.icon),
                            fg: client.blocked ? DesignTokens.Colors.crimsonDanger : DesignTokens.Colors.cobaltText,
                            bg: client.blocked ? DesignTokens.Colors.crimsonSoft : DesignTokens.Colors.navActiveBg,
                            size: 40
                        )
                        VStack(alignment: .leading, spacing: 2) {
                            Text(client.name)
                                .font(DesignTokens.Typography.sectionHeading)
                            if let sub = ClientDeviceIcon.identitySubtitle(for: client) {
                                Text(sub)
                                    .font(DesignTokens.Typography.label)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                        }
                        Spacer()
                        StatusPill(client.blocked ? "Blocked" : "Active", tone: client.blocked ? .bad : .good)
                    }
                    KeyValueRow("IP Address", value: client.ip, style: .monospaced)
                    KeyValueRow(
                        "MAC (Masked)",
                        value: client.macRandomized == true ? "\(client.macMasked) (Private)" : client.macMasked,
                        style: .monospaced
                    )
                    if let host = client.hostname, host.caseInsensitiveCompare(client.name) != .orderedSame {
                        KeyValueRow("Hostname", value: host, style: .monospaced)
                    }
                    KeyValueRow("Interface", value: client.interfaceName, style: .monospaced)
                    KeyValueRow("Channel", value: client.channel ?? (client.connection == .usbRndis ? "Wired USB RNDIS" : "--"))
                    KeyValueRow("Session Uptime", value: Formatters.duration(client.connectedS), style: .numeric)
                }

                if isEditing {
                    CalmCard {
                        Text("Edit Device Identity")
                            .font(DesignTokens.Typography.sectionHeading)
                        TextField("Display Name", text: $draftName)
                            .calmInputStyle()
                            .accessibilityIdentifier("client.edit.name")
                        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 5), spacing: 8) {
                            ForEach(ClientDeviceIcon.options) { opt in
                                let active = draftIcon == opt.key
                                Button {
                                    draftIcon = opt.key
                                } label: {
                                    Image(systemName: opt.symbol)
                                        .frame(maxWidth: .infinity, minHeight: DesignTokens.Spacing.minTouchTarget)
                                        .foregroundStyle(active ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkMuted)
                                        .background(active ? DesignTokens.Colors.navActiveBg : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(active ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.hairlineBorder, lineWidth: 1))
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel(opt.label)
                            }
                        }
                        HStack(spacing: 8) {
                            CalmActionButton("Save", role: .primary) {
                                Task { await saveIdentity(reset: false) }
                            }
                            .disabled(isWorking || draftName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                            if client.customName == true {
                                CalmActionButton("Reset", role: .secondary) {
                                    Task { await saveIdentity(reset: true) }
                                }
                                .disabled(isWorking)
                            }
                        }
                    }
                }

                CalmCard {
                    Text("Link & Transfer Telemetry")
                        .font(DesignTokens.Typography.sectionHeading)
                    KeyValueRow(
                        "Download Rate",
                        value: client.rxMbps.map { String(format: "↓ %.1f Mbps", $0) } ?? "--",
                        style: .numeric,
                        valueColor: client.rxMbps != nil ? DesignTokens.Colors.skyDownloadText : DesignTokens.Colors.inkMuted
                    )
                    KeyValueRow(
                        "Upload Rate",
                        value: client.txMbps.map { String(format: "↑ %.1f Mbps", $0) } ?? "--",
                        style: .numeric,
                        valueColor: client.txMbps != nil ? DesignTokens.Colors.violetUploadText : DesignTokens.Colors.inkMuted
                    )
                    KeyValueRow("Wi-Fi RSSI", value: client.signalDbm.map { String(format: "%.0f dBm", $0) } ?? "--", style: .numeric)
                    Divider()
                    KeyValueRow("Total Received", value: Formatters.bytes(client.rxBytes), style: .numeric, valueColor: DesignTokens.Colors.skyDownloadText)
                    KeyValueRow("Total Transmitted", value: Formatters.bytes(client.txBytes), style: .numeric, valueColor: DesignTokens.Colors.violetUploadText)
                    KeyValueRow("Rate Limit", value: client.rateLimitMbps.flatMap { $0 > 0 ? "\($0) Mbps" : nil } ?? "Unlimited", style: .numeric)
                }

                CalmCard {
                    HStack(spacing: 4) {
                        Text("Rate Limit (Mbps)").font(DesignTokens.Typography.sectionHeading)
                        CalmInfoHint(
                            "About Rate Limit",
                            text: "Caps per-client throughput via router traffic shaping. Set 0 or leave blank for unlimited."
                        )
                    }
                    HStack(spacing: DesignTokens.Spacing.sm) {
                        TextField("0 = unlimited", text: $draftRateLimitMbps)
                            .keyboardType(.numberPad)
                            .font(DesignTokens.Typography.numericValue)
                            .calmInputStyle()
                            .accessibilityIdentifier("client.ratelimit.input")
                        CalmActionButton("Apply", role: .secondary, fullWidth: false) {
                            Task { await saveRateLimit() }
                        }
                        .disabled(isWorking)
                        .accessibilityIdentifier("client.ratelimit.save")
                    }
                }

                CalmCard {
                    HStack {
                        HStack(spacing: 4) {
                            Text("VPN Routing Policy").font(DesignTokens.Typography.sectionHeading)
                            CalmInfoHint(
                                "About Client VPN Policy",
                                text: "\(vpnPolicy.shortDescription) Assigns a MAC-sticky split-tunnel rule across WireGuard, Tailscale, or direct WAN."
                            )
                        }
                        Spacer()
                        StatusPill(vpnPolicy.displayLabel, tone: vpnPolicy == .defaultPolicy ? .neutral : .accent)
                    }
                    Picker("VPN Policy", selection: Binding(
                        get: { vpnPolicy },
                        set: { next in Task { await applyVpnPolicy(next) } }
                    )) {
                        ForEach(VpnPolicyTarget.allKnown, id: \.self) { target in
                            Text(target.displayLabel).tag(target)
                        }
                    }
                    .pickerStyle(.segmented)
                    .disabled(isWorking)
                    .accessibilityIdentifier("client.vpnPolicy.picker")

                    if let vpnPolicyNotice {
                        Text(vpnPolicyNotice)
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.emeraldHealthy)
                    }
                }

                CalmCard {
                    CalmActionButton(
                        client.blocked ? "Unblock Client" : "Block Client",
                        role: client.blocked ? .primary : .destructiveProminent
                    ) {
                        if client.blocked {
                            Task { await setBlocked(false) }
                        } else {
                            confirmBlock = true
                        }
                    }
                    .disabled(isWorking)
                }
        }
        .navigationTitle("Client Detail")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button("Done") { dismiss() }
                    .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
            }
            ToolbarItem(placement: .topBarTrailing) {
                if isWorking {
                    ProgressView()
                } else {
                    Button(isEditing ? "Cancel" : "Edit") {
                        isEditing.toggle()
                        draftName = client.name
                        draftIcon = ClientDeviceIcon.resolvedKey(category: client.category, icon: client.icon)
                    }
                    .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                }
            }
        }
        .alert("Block Client Access?", isPresented: $confirmBlock) {
            Button("Block", role: .destructive) {
                Task { await setBlocked(true) }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Drops WAN/LAN forwarding for \(client.name) (\(client.ip)) via iptables.")
        }
        .sensoryFeedback(.warning, trigger: confirmBlock)
        .onChange(of: session.lastClientsEvent) { _, event in
            guard !isWorking, !isEditing,
                  let updated = event?.clients.first(where: { $0.id == client.id }) else { return }
            client = updated
        }
        .task { await loadVpnPolicy() }
    }

    private func loadVpnPolicy() async {
        do {
            let vpn = try await session.client.fetchVpn()
            if let existing = vpn.clientPolicies?.first(where: { $0.clientId == client.id || $0.ip == client.ip }) {
                vpnPolicy = existing.policy
            } else {
                vpnPolicy = .defaultPolicy
            }
        } catch {
            // Non-fatal if VPN policy state is unavailable on older agents.
        }
    }

    private func applyVpnPolicy(_ next: VpnPolicyTarget) async {
        errorMessage = nil
        vpnPolicyNotice = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let applied = try await session.client.setClientVpnPolicy(
                ClientVpnPolicyRequest(clientId: client.id, mac: nil, ip: client.ip, policy: next)
            )
            vpnPolicy = applied.policy
            vpnPolicyNotice = "Routing updated to \(applied.policy.displayLabel)."
        }
    }

    private func saveIdentity(reset: Bool) async {
        let trimmed = draftName.trimmingCharacters(in: .whitespacesAndNewlines)
        let opt = ClientDeviceIcon.options.first { $0.key == draftIcon }
        let req = reset
            ? UpdateClientRequest(reset: true)
            : UpdateClientRequest(name: trimmed, category: opt?.category ?? client.category, icon: draftIcon, reset: false)
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateClient(id: client.id, request: req)
            client = updated
            draftName = updated.name
            draftIcon = ClientDeviceIcon.resolvedKey(category: updated.category, icon: updated.icon)
            draftRateLimitMbps = updated.rateLimitMbps.map { $0 > 0 ? String($0) : "" } ?? ""
            isEditing = false
            onUpdated(updated)
        }
    }

    private func saveRateLimit() async {
        let trimmed = draftRateLimitMbps.trimmingCharacters(in: .whitespacesAndNewlines)
        let parsedLimit: Int
        if trimmed.isEmpty {
            parsedLimit = 0
        } else if let v = Int(trimmed), v >= 0 {
            parsedLimit = v
        } else {
            errorMessage = "Enter a valid non-negative integer for Mbps."
            return
        }
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateClient(
                id: client.id,
                request: UpdateClientRequest(rateLimitMbps: parsedLimit)
            )
            client = updated
            draftRateLimitMbps = updated.rateLimitMbps.map { $0 > 0 ? String($0) : "" } ?? ""
            onUpdated(updated)
        }
    }

    private func setBlocked(_ blocked: Bool) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.setClientBlocked(id: client.id, blocked: blocked)
            client = updated
            onUpdated(updated)
        }
    }
}
