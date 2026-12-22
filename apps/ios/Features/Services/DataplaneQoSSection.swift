import SwiftUI

struct DataplaneQoSSection: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?
    var refreshTrigger: Int = 0
    var manualRefreshNonce: Int = 0

    private var status: DataplaneStatus? {
        get { session.featureCache.dataplane }
        nonmutating set { session.featureCache.dataplane = newValue }
    }
    @State private var qosEnabled = false
    @State private var downloadMbpsText = ""
    @State private var uploadMbpsText = ""
    @State private var clientCaps: [QosClientCap] = []

    @State private var newCapClientId = ""
    @State private var newCapIp = ""
    @State private var newCapDownText = ""
    @State private var newCapUpText = ""

    @State private var ttlEnabled = false
    @State private var ipv4Ttl: Int?
    @State private var ipv6Hl: Int?

    @State private var validationError: String?
    @State private var isWorking = false
    @State private var didHydrateDraft = false

    private var connectedClients: [ConnectedClient] {
        session.telemetryStore.clientsResponse.clients
    }

    private var clientIpPlaceholder: String {
        let parts = session.status.lanIp.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: ".")
        guard parts.count == 4, parts.allSatisfy({ Int($0).map { (0...255).contains($0) } ?? false }) else {
            return "Client LAN IP"
        }
        return "\(parts[0]).\(parts[1]).\(parts[2]).20"
    }

    var body: some View {
        Group {
            if let status {
                tunerAndBpfCard(status)
                qosCard(status)
                ttlCard(status)
            } else {
                CalmLoadingCard(title: "QoS & Tuning")
            }
        }
        .accessibilityIdentifier("dataplane.view")
        .onAppear {
            if !didHydrateDraft, let status {
                applyDraft(from: status)
            }
        }
        .calmRefreshTask(refreshTrigger: refreshTrigger, manualRefreshNonce: manualRefreshNonce) { force in
            await loadDataplane(forceRefresh: force)
        }
    }

    // MARK: - Boot Tuner & BPF Offload Card

    private func tunerAndBpfCard(_ status: DataplaneStatus) -> some View {
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmIconBadge(
                    systemImage: "speedometer",
                    fg: status.tuner.applied ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.amberCaution,
                    bg: status.tuner.applied ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.amberSoft,
                    size: 34
                )
                VStack(alignment: .leading, spacing: 2) {
                    Text("Boot Tuner & Offload")
                        .font(DesignTokens.Typography.sectionHeading)
                    Text("TCP \(status.tuner.tcpCongestion.uppercased()) · BPF \(status.bpfOffload.effectivelyBypassed ? "Bypassed" : "Active")")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Spacer(minLength: 8)
                if isWorking { ProgressView().controlSize(.small) }
                StatusPill(status.tuner.applied ? "Applied" : "Pending", tone: status.tuner.applied ? .good : .warn)
            }

            if !status.tuner.warnings.isEmpty {
                StatusBanner(status.tuner.warnings.joined(separator: " • "), tone: .warn)
            }

            CalmDisclosureSection(
                "Kernel Sysctl Details",
                summary: status.tuner.tcpCongestion.uppercased(),
                defaultExpanded: false
            ) {
                KeyValueRow("TCP Congestion", value: status.tuner.tcpCongestion.uppercased(), style: .monospaced)
                KeyValueRow("IPv6 TCPMSS Clamp", value: status.tuner.ipv6TcpmssClamped ? "Enabled" : "Off")
                KeyValueRow("IRQ Distribution", value: status.tuner.irqDistributed ? "Balanced" : "Default")
                KeyValueRow(
                    "RPS Interfaces",
                    value: status.tuner.rpsIfaces.isEmpty ? "None" : status.tuner.rpsIfaces.joined(separator: ", "),
                    style: .monospaced
                )
                KeyValueRow(
                    "Tailscale Runtime",
                    value: "\(status.tuner.tailscaleGomemlimit) · GOGC \(status.tuner.tailscaleGogc)",
                    style: .monospaced
                )
            }

            CalmDisclosureSection(
                "BPF Tether Offload",
                summary: status.bpfOffload.effectivelyBypassed ? "Bypassed" : "Active",
                defaultExpanded: false
            ) {
                KeyValueRow("Effective State", value: status.bpfOffload.effectivelyBypassed ? "Bypassed (Software Path)" : "Hardware/BPF Active")
                KeyValueRow("Setting Disabled", value: status.bpfOffload.settingDisabled ? "Yes" : "No")
                KeyValueRow(
                    "Bypass Owners",
                    value: status.bpfOffload.bypassOwners.isEmpty ? "None" : status.bpfOffload.bypassOwners.joined(separator: ", "),
                    style: .monospaced
                )
                KeyValueRow(
                    "Active Filters",
                    value: status.bpfOffload.activeFilters.isEmpty ? "None" : status.bpfOffload.activeFilters.joined(separator: ", "),
                    style: .monospaced
                )
            }

            CalmActionButton("Re-Apply Boot Tuner", systemImage: "arrow.clockwise", role: .secondary) {
                Task { await reapplyTuner() }
            }
            .disabled(isWorking)
            .accessibilityIdentifier("dataplane.tuner.reapply")
        }
    }

    // MARK: - Bidirectional HTB QoS Card

    private func qosCard(_ status: DataplaneStatus) -> some View {
        CalmCard {
            HStack {
                HStack(spacing: 4) {
                    Text("Bidirectional HTB QoS").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About HTB QoS",
                        text: "Shapes WAN upload and download with fq_codel + HTB to keep latency low under load and enforce optional per-client caps."
                    )
                }
                Spacer()
                StatusPill(qosEnabled ? "Enabled" : "Off", tone: qosEnabled ? .good : .neutral)
            }

            Toggle("Enable HTB Traffic Shaping", isOn: $qosEnabled)
                .calmToggle()
                .accessibilityIdentifier("dataplane.qos.toggle")

            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmLabeledField("Download Ceiling (Mbps)", placeholder: "250", text: $downloadMbpsText, keyboard: .numberPad)
                CalmLabeledField("Upload Ceiling (Mbps)", placeholder: "50", text: $uploadMbpsText, keyboard: .numberPad)
            }
            .disabled(!qosEnabled)
            .opacity(qosEnabled ? 1.0 : 0.6)

            if let wan = status.qos.wanIface, !wan.isEmpty {
                KeyValueRow("Shaped WAN Interface", value: wan, style: .monospaced)
            }

            CalmDisclosureSection(
                "Per-Client Bandwidth Caps",
                summary: clientCaps.isEmpty ? "None" : "\(clientCaps.count)",
                defaultExpanded: false
            ) {
                if clientCaps.isEmpty {
                    CalmEmptyStateRow(icon: "gauge.with.dots.needle.33percent", message: "No per-client caps configured.")
                } else {
                    ForEach(clientCaps) { cap in
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(displayLabel(for: cap))
                                    .font(DesignTokens.Typography.body.weight(.medium))
                                Text(capSummary(cap))
                                    .font(DesignTokens.Typography.numericLabel)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                            Spacer()
                            CalmActionButton("Remove", role: .destructive, fullWidth: false) {
                                clientCaps.removeAll { $0.clientId == cap.clientId }
                            }
                            .accessibilityLabel("Remove QoS cap for \(cap.clientId)")
                        }
                    }
                }

                Divider()
                if !connectedClients.isEmpty {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: DesignTokens.Spacing.xs) {
                            ForEach(connectedClients) { client in
                                Button {
                                    newCapClientId = client.id
                                    newCapIp = client.ip
                                } label: {
                                    Text(client.name)
                                        .font(DesignTokens.Typography.label)
                                        .padding(.horizontal, 12)
                                        .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                                        .background(
                                            newCapClientId == client.id ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.slateRail,
                                            in: Capsule()
                                        )
                                        .foregroundStyle(
                                            newCapClientId == client.id ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkPrimary
                                        )
                                        .contentShape(Capsule())
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                }

                HStack(spacing: DesignTokens.Spacing.sm) {
                    CalmLabeledField("Client ID", placeholder: "cli_wifi_01", text: $newCapClientId)
                    CalmLabeledField("Client IP (Optional)", placeholder: clientIpPlaceholder, text: $newCapIp, keyboard: .numbersAndPunctuation)
                }
                HStack(spacing: DesignTokens.Spacing.sm) {
                    CalmLabeledField("DL Cap (Mbps)", placeholder: "50", text: $newCapDownText, keyboard: .numberPad)
                    CalmLabeledField("UL Cap (Mbps)", placeholder: "20", text: $newCapUpText, keyboard: .numberPad)
                }
                CalmActionButton("Add Client Cap", systemImage: "plus", role: .secondary) {
                    addClientCap()
                }
                .disabled(newCapClientId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("dataplane.qos.addCap")
            }

            if let validationError {
                Text(validationError)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.crimsonDanger)
            }

            CalmActionButton("Save QoS Settings", role: .primary) {
                Task { await saveQos() }
            }
            .disabled(isWorking)
            .accessibilityIdentifier("dataplane.qos.save")
        }
    }

    // MARK: - Opt-In TTL / Hop Limit Card

    private func ttlCard(_ status: DataplaneStatus) -> some View {
        let currentV4 = ipv4Ttl ?? status.ttl.ipv4Ttl
        let currentV6 = ipv6Hl ?? status.ttl.ipv6Hl
        return CalmCard {
            HStack {
                HStack(spacing: 4) {
                    Text("TTL / Hop Limit Mangle").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About TTL / Hop Limit",
                        text: "Opt-in packet header TTL (IPv4) and Hop Limit (IPv6) normalization. Disabled by default and automatically bypasses hardware offload when enabled."
                    )
                }
                Spacer()
                StatusPill(ttlEnabled ? "Active (\(currentV4)/\(currentV6))" : "Off", tone: ttlEnabled ? .warn : .neutral)
            }

            Toggle("Enable Opt-In TTL / HL Override", isOn: $ttlEnabled)
                .calmToggle()
                .accessibilityIdentifier("dataplane.ttl.toggle")

            if ttlEnabled {
                HStack(spacing: DesignTokens.Spacing.xs) {
                    ForEach([64, 65, 128], id: \.self) { preset in
                        Button {
                            ipv4Ttl = preset
                            ipv6Hl = preset
                        } label: {
                            Text("Preset \(preset)")
                                .font(DesignTokens.Typography.numericLabel)
                                .padding(.horizontal, 12)
                                .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                                .background(
                                    (currentV4 == preset && currentV6 == preset)
                                        ? DesignTokens.Colors.navActiveBg
                                        : DesignTokens.Colors.slateRail,
                                    in: Capsule()
                                )
                                .foregroundStyle(
                                    (currentV4 == preset && currentV6 == preset)
                                        ? DesignTokens.Colors.cobaltText
                                        : DesignTokens.Colors.inkPrimary
                                )
                                .contentShape(Capsule())
                        }
                        .buttonStyle(.plain)
                    }
                }
                Stepper(
                    "IPv4 TTL: \(currentV4)",
                    value: Binding(get: { ipv4Ttl ?? status.ttl.ipv4Ttl }, set: { ipv4Ttl = $0 }),
                    in: 1...255
                )
                Stepper(
                    "IPv6 Hop Limit: \(currentV6)",
                    value: Binding(get: { ipv6Hl ?? status.ttl.ipv6Hl }, set: { ipv6Hl = $0 }),
                    in: 1...255
                )
            }

            CalmActionButton("Save TTL Settings", role: .secondary) {
                Task { await saveTtl() }
            }
            .disabled(isWorking)
            .accessibilityIdentifier("dataplane.ttl.save")
        }
    }

    // MARK: - Helpers & Actions

    private func displayLabel(for cap: QosClientCap) -> String {
        if let client = connectedClients.first(where: { $0.id == cap.clientId || $0.ip == cap.ip }) {
            return "\(client.name) (\(cap.ip ?? client.ip))"
        }
        return cap.ip.map { "\(cap.clientId) (\($0))" } ?? cap.clientId
    }

    private func capSummary(_ cap: QosClientCap) -> String {
        let dl = cap.downloadMbps.map { "↓ \($0) Mbps" } ?? "↓ Uncapped"
        let ul = cap.uploadMbps.map { "↑ \($0) Mbps" } ?? "↑ Uncapped"
        return "\(dl) · \(ul)"
    }

    private func applyDraft(from next: DataplaneStatus) {
        didHydrateDraft = true
        qosEnabled = next.qos.enabled
        downloadMbpsText = "\(next.qos.downloadMbps)"
        uploadMbpsText = "\(next.qos.uploadMbps)"
        clientCaps = next.qos.clientCaps
        ttlEnabled = next.ttl.enabled
        ipv4Ttl = next.ttl.ipv4Ttl
        ipv6Hl = next.ttl.ipv6Hl
    }

    private func apply(_ next: DataplaneStatus) {
        status = next
        applyDraft(from: next)
    }

    private func addClientCap() {
        let id = newCapClientId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !id.isEmpty else { return }
        let ip = newCapIp.trimmingCharacters(in: .whitespacesAndNewlines)
        let dl = Int(newCapDownText.trimmingCharacters(in: .whitespacesAndNewlines))
        let ul = Int(newCapUpText.trimmingCharacters(in: .whitespacesAndNewlines))
        if let dl, !(1...2000).contains(dl) {
            validationError = "Client download cap must be between 1 and 2000 Mbps."
            return
        }
        if let ul, !(1...2000).contains(ul) {
            validationError = "Client upload cap must be between 1 and 2000 Mbps."
            return
        }
        if dl == nil && ul == nil {
            validationError = "Specify at least a download or upload Mbps cap."
            return
        }
        validationError = nil
        let entry = QosClientCap(clientId: id, ip: ip.isEmpty ? nil : ip, mac: nil, downloadMbps: dl, uploadMbps: ul)
        if let idx = clientCaps.firstIndex(where: { $0.clientId == id }) {
            clientCaps[idx] = entry
        } else {
            clientCaps.append(entry)
        }
        newCapClientId = ""
        newCapIp = ""
        newCapDownText = ""
        newCapUpText = ""
    }

    private func loadDataplane(forceRefresh: Bool) async {
        await performAction(onError: { errorMessage = $0 }) {
            apply(try await session.client.fetchDataplane(forceRefresh: forceRefresh))
        }
    }

    private func reapplyTuner() async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            apply(try await session.client.updateDataplane(DataplaneUpdateRequest(reapplyTuner: true)))
            statusBanner = "Boot data-plane tuner re-applied."
        }
    }

    private func saveQos() async {
        guard let dl = Int(downloadMbpsText.trimmingCharacters(in: .whitespacesAndNewlines)),
              let ul = Int(uploadMbpsText.trimmingCharacters(in: .whitespacesAndNewlines)),
              (1...2000).contains(dl), (1...2000).contains(ul) else {
            validationError = "Download and upload ceilings must be integers between 1 and 2000 Mbps."
            return
        }
        validationError = nil
        errorMessage = nil
        let qos = QosConfig(
            enabled: qosEnabled,
            uploadMbps: ul,
            downloadMbps: dl,
            wanIface: status?.qos.wanIface,
            clientCaps: clientCaps
        )
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            apply(try await session.client.updateDataplane(DataplaneUpdateRequest(qos: qos)))
            statusBanner = qosEnabled ? "HTB QoS applied (\(dl)/\(ul) Mbps)." : "HTB QoS disabled."
        }
    }

    private func saveTtl() async {
        guard let v4 = ipv4Ttl ?? status?.ttl.ipv4Ttl,
              let v6 = ipv6Hl ?? status?.ttl.ipv6Hl else {
            return
        }
        errorMessage = nil
        let ttl = TtlConfig(enabled: ttlEnabled, ipv4Ttl: v4, ipv6Hl: v6)
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            apply(try await session.client.updateDataplane(DataplaneUpdateRequest(ttl: ttl)))
            statusBanner = ttlEnabled ? "TTL/HL mangle updated (v4=\(v4), v6=\(v6))." : "TTL/HL mangle disabled."
        }
    }
}
