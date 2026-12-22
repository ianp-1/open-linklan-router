import SwiftUI

struct WifiConnectTarget: Identifiable, Equatable {
    let id = UUID()
    let profileId: String?
    let ssid: String
    let security: WifiSecurity
    let bssid: String?
    let preferOppositeBand: Bool
    let isSaved: Bool
    let isHiddenEntry: Bool
}

struct WanWifiRepeaterSection: View {
    let wifi: WifiWanStatus
    let scan: WifiWanScanResponse?
    let profiles: [WifiWanProfile]
    let clients: [ConnectedClient]
    let isScanning: Bool
    let isWorking: Bool
    let onScan: () -> Void
    let onDisconnect: () -> Void
    let onSelectNetwork: (WifiScanNetwork) -> Void
    let onAddHidden: () -> Void
    let onConnectProfile: (WifiWanProfile) -> Void
    let onRequestForget: (WifiWanProfile) -> Void
    let onUpdateMac: (WanMacUpdateRequest) -> Void
    let onCloneClientMac: (String) -> Void

    private var concurrencyTone: PillTone {
        switch wifi.concurrency {
        case .dbdc: .good
        case .scc, .mcc: .warn
        default: .neutral
        }
    }

    var body: some View {
        CalmCard {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 4) {
                        Text("Wi-Fi Repeater").font(DesignTokens.Typography.sectionHeading)
                        CalmInfoHint(
                            "About DBDC",
                            text: "Prefer 2.4 GHz upstream to keep 5 GHz local ap0 on opposite-band DBDC concurrency."
                        )
                    }
                    Text(wifi.radioEnabled ? (wifi.connectedSsid ?? "Radio ready (standby)") : "Radio asleep")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Spacer()
                StatusPill(wifi.concurrency.displayLabel, tone: concurrencyTone, showDot: false)
            }

            if wifi.connectedSsid != nil {
                KeyValueRow("Concurrency Mode", value: wifi.concurrency.detailLabel)
                if let band = wifi.band, let freq = wifi.freqMhz {
                    KeyValueRow("Upstream Radio", value: "\(band.displayLabel) · \(freq) MHz", style: .numeric)
                }
                if let rssi = wifi.rssiDbm {
                    KeyValueRow("Signal / Link", value: wifi.linkSpeedMbps.map { "\(rssi) dBm · \($0) Mbps" } ?? "\(rssi) dBm", style: .numeric)
                }
                if let score = wifi.score {
                    KeyValueRow("Route Score", value: "\(score) (\(score >= 60 ? "Promoted" : "Standby"))", style: .numeric)
                }
            }

            if let apCh = wifi.apChannel {
                KeyValueRow("Router AP Channel", value: wifi.apDrifted ? "Ch \(apCh) (drifted)" : "Ch \(apCh)", style: .numeric, valueColor: wifi.apDrifted ? DesignTokens.Colors.amberCaution : DesignTokens.Colors.inkPrimary)
            }

            if wifi.apDrifted || wifi.concurrency == .scc {
                StatusBanner(
                    "Same-band join moved router ap0 via driver CSA. Prefer 2.4 GHz upstream to request DBDC opposite-band concurrency.",
                    tone: .warn
                )
            }

            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmActionButton(isScanning ? "Scanning..." : "Scan Wi-Fi", systemImage: "dot.radiowaves.left.and.right", role: .secondary, action: onScan)
                    .disabled(isScanning || isWorking)
                    .accessibilityIdentifier("wan.wifi.scan")

                if wifi.connectedSsid != nil {
                    CalmActionButton("Disconnect", role: .destructive, fullWidth: false, action: onDisconnect)
                        .disabled(isWorking)
                        .accessibilityIdentifier("wan.wifi.disconnect")
                }
            }

            Divider()
            HStack {
                Text("Nearby Networks").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                Spacer()
                Button("Hidden Network", action: onAddHidden)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.cobaltText)
                    .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                    .contentShape(Rectangle())
            }

            if let networks = scan?.networks, !networks.isEmpty {
                ForEach(networks) { net in
                    Button { onSelectNetwork(net) } label: {
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            Image(systemName: "wifi")
                                .foregroundStyle(net.dbdcPreferred ? DesignTokens.Colors.emeraldHealthy : DesignTokens.Colors.inkMuted)
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    Text(net.ssid)
                                        .font(DesignTokens.Typography.body.weight(.medium))
                                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                                        .lineLimit(1)
                                    if net.saved {
                                        Text("Saved")
                                            .font(DesignTokens.Typography.label)
                                            .foregroundStyle(DesignTokens.Colors.cobaltText)
                                    }
                                }
                                HStack(spacing: 6) {
                                    Text("\(net.band.displayLabel) · \(net.security.displayLabel) · \(net.rssiDbm) dBm")
                                        .font(DesignTokens.Typography.numericLabel)
                                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                                    if net.dbdcPreferred {
                                        Text("DBDC")
                                            .font(DesignTokens.Typography.label.weight(.semibold))
                                            .foregroundStyle(DesignTokens.Colors.emeraldHealthy)
                                    }
                                }
                            }
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                                .accessibilityHidden(true)
                        }
                        .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(isWorking)
                }
            } else {
                CalmEmptyStateRow(icon: "wifi.exclamationmark", message: "No cached scan results. Tap Scan Wi-Fi to wake wlan0.")
            }

            if !profiles.isEmpty {
                Divider()
                Text("Saved Profiles").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                ForEach(profiles) { prof in
                    HStack(spacing: DesignTokens.Spacing.sm) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(prof.ssid)
                                .font(DesignTokens.Typography.body.weight(.medium))
                                .foregroundStyle(DesignTokens.Colors.inkPrimary)
                                .lineLimit(1)
                            Text("\(prof.security.displayLabel) · \(prof.pskSaved ? "Key saved" : "Open")\(prof.hidden ? " · Hidden" : "")\(prof.preferOppositeBand ? " · DBDC" : "")\(prof.autoRandomizeMac ? " · Auto-MAC" : "")")
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                        }
                        Spacer()
                        Button("Join") { onConnectProfile(prof) }
                            .font(DesignTokens.Typography.label.weight(.semibold))
                            .foregroundStyle(DesignTokens.Colors.cobaltText)
                            .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                            .contentShape(Rectangle())
                            .disabled(isWorking)
                        Button { onRequestForget(prof) } label: {
                            Image(systemName: "trash")
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                                .frame(width: DesignTokens.Spacing.minTouchTarget, height: DesignTokens.Spacing.minTouchTarget)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(isWorking)
                        .accessibilityLabel("Forget \(prof.ssid)")
                    }
                }
            }

            WanMacCloneSection(
                source: .wifi,
                currentMac: wifi.macClone,
                defaultLabel: "Factory / randomized",
                note: "Disables Android MAC randomization while active. Applying a new MAC disconnects active Wi-Fi.",
                isWorking: isWorking,
                onUpdate: onUpdateMac
            )

            if !clients.isEmpty {
                CalmDisclosureSection("1-Tap Clone Connected Client MAC") {
                    HStack(spacing: 4) {
                        Text("Connected Devices").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                        CalmInfoHint(
                            "About Client MAC Clone",
                            text: "Clones a connected device's MAC onto Wi-Fi WAN (useful for hotel/airline captive portals) without exposing raw MACs in logs."
                        )
                    }
                    ForEach(clients.prefix(6)) { client in
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(client.name).font(DesignTokens.Typography.body.weight(.medium))
                                Text("\(client.ip) · \(client.macMasked)")
                                    .font(DesignTokens.Typography.monoData)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                            Spacer()
                            CalmActionButton("Clone", role: .secondary, fullWidth: false) {
                                onCloneClientMac(client.id)
                            }
                            .disabled(isWorking)
                            .accessibilityIdentifier("wan.wifi.clone.\(client.id)")
                        }
                    }
                }
            }
        }
    }
}

struct WanWifiConnectSheet: View {
    @Environment(\.dismiss) private var dismiss
    let target: WifiConnectTarget
    let isWorking: Bool
    let onSubmit: (WifiWanConnectRequest) -> Void

    @State private var ssid: String
    @State private var security: WifiSecurity
    @State private var passphrase = ""
    @State private var saveProfile = true
    @State private var preferOppositeBand: Bool
    @State private var autoRandomizeMac = false

    init(target: WifiConnectTarget, isWorking: Bool, onSubmit: @escaping (WifiWanConnectRequest) -> Void) {
        self.target = target
        self.isWorking = isWorking
        self.onSubmit = onSubmit
        _ssid = State(initialValue: target.ssid)
        _security = State(initialValue: target.security)
        _preferOppositeBand = State(initialValue: target.preferOppositeBand)
    }

    private var canSubmit: Bool {
        let trimmedSsid = ssid.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedSsid.isEmpty else { return false }
        if !security.requiresPassphrase || target.isSaved { return true }
        return !passphrase.isEmpty
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Network") {
                    if target.isHiddenEntry {
                        TextField("SSID", text: $ssid)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                    } else {
                        LabeledContent("SSID", value: ssid)
                    }
                    Picker("Security", selection: $security) {
                        ForEach(WifiSecurity.selectableForConnect, id: \.self) { sec in
                            Text(sec.displayLabel).tag(sec)
                        }
                    }
                    if security.requiresPassphrase {
                        SecureField(target.isSaved ? "Leave blank to use saved key" : "Passphrase", text: $passphrase)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                    }
                }
                Section("Concurrency & Storage") {
                    Toggle("Prefer Opposite Band (DBDC)", isOn: $preferOppositeBand)
                    Toggle("Auto-Randomize MAC on Join", isOn: $autoRandomizeMac)
                    Toggle("Save Profile on Router", isOn: $saveProfile)
                    Text("Passphrases are sent write-only over the local router connection and never returned or logged.")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            }
            .navigationTitle("Connect Wi-Fi WAN")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") {
                        passphrase = ""
                        dismiss()
                    }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Connect") {
                        let secret = passphrase.isEmpty ? nil : passphrase
                        let req = WifiWanConnectRequest(
                            profileId: target.profileId,
                            ssid: ssid.trimmingCharacters(in: .whitespacesAndNewlines),
                            security: security,
                            passphrase: secret,
                            saveProfile: saveProfile,
                            preferOppositeBand: preferOppositeBand,
                            bssid: target.bssid,
                            hidden: target.isHiddenEntry ? true : nil,
                            autoRandomizeMac: autoRandomizeMac
                        )
                        passphrase = ""
                        onSubmit(req)
                    }
                    .disabled(isWorking || !canSubmit)
                }
            }
            .onDisappear { passphrase = "" }
        }
        .accessibilityIdentifier("wan.wifi.connect.sheet")
    }
}
