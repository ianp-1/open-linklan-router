import SwiftUI

struct NetFirewallSection: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?
    var refreshTrigger: Int = 0
    var manualRefreshNonce: Int = 0

    @State private var ipv6TetherEnabled = false
    @State private var customDnsText = ""
    @State private var firewallEnabled = true
    @State private var dmzHost = ""
    @State private var ipBlocklist: [String] = []
    @State private var newBlockedIp = ""
    @State private var portForwards: [PortForwardRule] = []
    @State private var showingAddRule = false
    @State private var draftRuleName = ""
    @State private var draftProto: PortForwardProto = .tcp
    @State private var draftExtPort = ""
    @State private var draftIntIp = ""
    @State private var draftIntPort = ""
    @State private var isWorking = false

    private var lanIpPrefix: String? {
        let parts = session.status.lanIp.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: ".")
        guard parts.count == 4, parts.allSatisfy({ Int($0).map { (0...255).contains($0) } ?? false }) else {
            return nil
        }
        return "\(parts[0]).\(parts[1]).\(parts[2])."
    }

    var body: some View {
        Group {
            CalmCard {
                Text("IPv6 & Custom DNS").font(DesignTokens.Typography.sectionHeading)
                Toggle("IPv6 Tethering", isOn: $ipv6TetherEnabled).calmToggle().disabled(isWorking)
                CalmLabeledField("Custom DNS Servers (comma-separated)", placeholder: "1.1.1.1, 9.9.9.9", text: $customDnsText)
                    .disabled(isWorking)
                CalmActionButton("Save Network Config", role: .primary) {
                    Task { await saveNetConfig() }
                }
                .disabled(isWorking)
                .accessibilityIdentifier("net.config.save")
            }

            CalmCard {
                HStack {
                    Text("Firewall & DMZ").font(DesignTokens.Typography.sectionHeading)
                    Spacer()
                    StatusPill(firewallEnabled ? "Active" : "Off", tone: firewallEnabled ? .good : .neutral)
                }
                Toggle("Enable User Firewall", isOn: $firewallEnabled).calmToggle().disabled(isWorking)
                CalmLabeledField("DMZ Host IP (Optional)", placeholder: lanIpPrefix.map { "\($0)10" } ?? "Client LAN IP", text: $dmzHost)
                    .disabled(isWorking)

                Divider()
                Text("IP Blocklist").font(DesignTokens.Typography.body.weight(.semibold))
                HStack(spacing: DesignTokens.Spacing.sm) {
                    TextField("198.51.100.10 or CIDR", text: $newBlockedIp)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .font(DesignTokens.Typography.monoData)
                        .calmInputStyle()
                    CalmActionButton("Add", role: .secondary, fullWidth: false) {
                        addBlockedIp()
                    }
                    .disabled(isWorking || newBlockedIp.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }

                if ipBlocklist.isEmpty {
                    CalmEmptyStateRow(icon: "shield", message: "No blocked IPs configured.")
                } else {
                    ForEach(ipBlocklist, id: \.self) { ip in
                        HStack {
                            Text(ip).font(DesignTokens.Typography.monoData)
                            Spacer()
                            Button(role: .destructive) {
                                ipBlocklist.removeAll { $0 == ip }
                            } label: {
                                Image(systemName: "minus.circle.fill")
                                    .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                                    .frame(width: DesignTokens.Spacing.minTouchTarget, height: DesignTokens.Spacing.minTouchTarget)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Remove \(ip)")
                        }
                    }
                }
            }

            CalmCard {
                HStack {
                    Text("Port Forwards").font(DesignTokens.Typography.sectionHeading)
                    Spacer()
                    Button {
                        if draftIntIp.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, let prefix = lanIpPrefix {
                            draftIntIp = prefix
                        }
                        showingAddRule = true
                    } label: {
                        Label("Add Rule", systemImage: "plus")
                            .font(DesignTokens.Typography.label.weight(.semibold))
                            .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                            .contentShape(Rectangle())
                    }
                    .disabled(isWorking)
                    .accessibilityIdentifier("firewall.pf.add")
                }

                if portForwards.isEmpty {
                    CalmEmptyStateRow(icon: "arrow.left.arrow.right", message: "No port forwarding rules configured.")
                } else {
                    ForEach($portForwards) { $rule in
                        Divider()
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(rule.name).font(DesignTokens.Typography.body.weight(.semibold))
                                Text("\(rule.proto.displayLabel) :\(rule.externalPort) -> \(rule.internalIp):\(rule.internalPort)")
                                    .font(DesignTokens.Typography.monoData)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                            Spacer()
                            Toggle("Enabled", isOn: $rule.enabled)
                                .labelsHidden()
                                .calmToggle()
                            Button(role: .destructive) {
                                let targetId = rule.id
                                portForwards.removeAll { $0.id == targetId }
                            } label: {
                                Image(systemName: "trash")
                                    .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                                    .frame(width: DesignTokens.Spacing.minTouchTarget, height: DesignTokens.Spacing.minTouchTarget)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Delete \(rule.name)")
                        }
                    }
                }

                CalmActionButton("Save Firewall Rules", role: .primary) {
                    Task { await saveFirewall() }
                }
                .disabled(isWorking)
                .accessibilityIdentifier("firewall.save")
            }
        }
        .calmRefreshTask(refreshTrigger: refreshTrigger, manualRefreshNonce: manualRefreshNonce) { force in
            await loadAll(forceRefresh: force)
        }
        .sheet(isPresented: $showingAddRule) {
            NavigationStack {
                Form {
                    Section("Rule Details") {
                        TextField("Name (e.g. SSH Lab)", text: $draftRuleName)
                        Picker("Protocol", selection: $draftProto) {
                            ForEach(PortForwardProto.allCases) { p in
                                Text(p.displayLabel).tag(p)
                            }
                        }
                        TextField("External Port", text: $draftExtPort).keyboardType(.numberPad)
                        TextField("Internal IP", text: $draftIntIp)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        TextField("Internal Port", text: $draftIntPort).keyboardType(.numberPad)
                    }
                }
                .navigationTitle("Add Port Forward")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Cancel") { showingAddRule = false }
                    }
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Add") { addPortForwardRule() }
                            .disabled(!canAddRule)
                    }
                }
            }
        }
    }

    private var canAddRule: Bool {
        guard !draftRuleName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              let ext = Int(draftExtPort), (1...65535).contains(ext),
              let intP = Int(draftIntPort), (1...65535).contains(intP),
              !draftIntIp.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return false }
        return true
    }

    private func addBlockedIp() {
        let trimmed = newBlockedIp.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !ipBlocklist.contains(trimmed) else { return }
        ipBlocklist.append(trimmed)
        newBlockedIp = ""
    }

    private func addPortForwardRule() {
        guard let ext = Int(draftExtPort), let intP = Int(draftIntPort) else { return }
        let rule = PortForwardRule(
            id: "pf-\(UUID().uuidString.prefix(8).lowercased())",
            name: draftRuleName.trimmingCharacters(in: .whitespacesAndNewlines),
            proto: draftProto,
            externalPort: ext,
            internalIp: draftIntIp.trimmingCharacters(in: .whitespacesAndNewlines),
            internalPort: intP,
            enabled: true
        )
        portForwards.append(rule)
        draftRuleName = ""
        draftExtPort = ""
        draftIntPort = ""
        showingAddRule = false
    }

    private func loadAll(forceRefresh: Bool) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            async let cfgReq = session.client.fetchNetConfig(forceRefresh: forceRefresh)
            async let fwReq = session.client.fetchFirewallConfig(forceRefresh: forceRefresh)
            let (cfg, fw) = try await (cfgReq, fwReq)
            ipv6TetherEnabled = cfg.ipv6TetherEnabled
            customDnsText = cfg.customDnsServers.joined(separator: ", ")
            firewallEnabled = fw.firewallEnabled
            ipBlocklist = fw.ipBlocklist
            portForwards = fw.portForwards
            dmzHost = fw.dmzHost ?? ""
        }
    }

    private func saveNetConfig() async {
        errorMessage = nil
        let servers = customDnsText
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let saved = try await session.client.updateNetConfig(
                NetConfig(ipv6TetherEnabled: ipv6TetherEnabled, customDnsServers: servers)
            )
            ipv6TetherEnabled = saved.ipv6TetherEnabled
            customDnsText = saved.customDnsServers.joined(separator: ", ")
            statusBanner = "Network config saved"
        }
    }

    private func saveFirewall() async {
        errorMessage = nil
        let trimmedDmz = dmzHost.trimmingCharacters(in: .whitespacesAndNewlines)
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let saved = try await session.client.updateFirewallConfig(
                UserFirewallConfig(
                    firewallEnabled: firewallEnabled,
                    ipBlocklist: ipBlocklist,
                    portForwards: portForwards,
                    dmzHost: trimmedDmz.isEmpty ? nil : trimmedDmz
                )
            )
            firewallEnabled = saved.firewallEnabled
            ipBlocklist = saved.ipBlocklist
            portForwards = saved.portForwards
            dmzHost = saved.dmzHost ?? ""
            statusBanner = "Firewall rules saved"
        }
    }
}
