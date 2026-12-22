import SwiftUI

struct SoftApView: View {
    @Bindable var session: AppSession

    @State private var enabled = false
    @State private var ssid = ""
    @State private var passphrase = ""
    @State private var savedPassphrase = ""
    @State private var savedPassphraseMasked = ""
    @State private var savedSecurityType: SoftApSecurityType = .wpa2Wpa3
    @State private var showPassphrase = false
    @State private var band: SoftApBand = .band5Ghz
    @State private var channel = 0
    @State private var hidden = false
    @State private var maxClients = 16
    @State private var securityType: SoftApSecurityType = .wpa2Wpa3
    @State private var apIsolate = false
    @State private var autoShutdownMinutes = 0
    @State private var txPower: SoftApTxPower = .normal
    @State private var txPowerSupported = false
    @State private var txPowerDbm: Int?
    @State private var channelWidth: SoftApChannelWidth = .auto
    @State private var hwMode: SoftApHwMode = .auto
    @State private var countryCodeSelection = ""
    @State private var bandwidth80mhz = false
    @State private var autoCountry = true
    @State private var didHydrateDraft = false

    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isSaving = false
    @State private var confirmApply = false

    private var hasExistingPassphrase: Bool {
        savedSecurityType != .open && (!savedPassphrase.isEmpty || !savedPassphraseMasked.isEmpty)
    }

    private var effectiveQrPassphrase: String {
        passphrase.isEmpty ? savedPassphrase : passphrase
    }

    private var canShowQr: Bool {
        !ssid.isEmpty && (securityType == .open || !effectiveQrPassphrase.isEmpty)
    }

    private var qrPayload: String {
        WifiQrPayload.build(ssid: ssid, passphrase: effectiveQrPassphrase, hidden: hidden, securityType: securityType)
    }

    private var ssidValidationError: String? {
        SoftApOptions.ssidError(ssid)
    }

    private var passphraseValidationError: String? {
        SoftApOptions.passphraseError(
            passphrase: passphrase,
            securityType: securityType,
            hasExistingPassphrase: hasExistingPassphrase
        )
    }

    private var canApply: Bool {
        ssidValidationError == nil && passphraseValidationError == nil
    }

    private var securityChoices: [SoftApSecurityType] {
        SoftApSecurityType.allKnown.contains(securityType)
            ? SoftApSecurityType.allKnown
            : SoftApSecurityType.allKnown + [securityType]
    }

    private var countryChoices: [String] {
        if !countryCodeSelection.isEmpty && !SoftApOptions.countryCodes.contains(countryCodeSelection) {
            return (SoftApOptions.countryCodes + [countryCodeSelection]).sorted()
        }
        return SoftApOptions.countryCodes
    }

    private var advancedSummary: String {
        let ch = SoftApOptions.channelLabel(channel)
        let sleep = SoftApOptions.autoShutdownLabel(autoShutdownMinutes)
        return "\(ch) · \(channelWidth.displayLabel) · Sleep: \(sleep)"
    }

    private var acsSummary: String {
        SoftApOptions.channelLabel(channel)
    }

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await loadSoftAp() } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await loadSoftAp() },
            dismissKeyboard: true
        ) {
            if session.featureCache.softAp != nil {
                qrCard
                configCard
            } else {
                CalmLoadingCard(title: "Wi-Fi AP")
            }
        }
        .onAppear {
            if !didHydrateDraft, let cached = session.featureCache.softAp {
                applyConfig(cached)
            }
        }
        .task(id: session.reloadGeneration) { await loadSoftAp() }
        .onChange(of: band) { _, nextBand in
            if channel != 0 && !SoftApOptions.validChannels(for: nextBand).contains(channel) {
                channel = 0
            }
            if !SoftApOptions.supportsChannelWidth(channelWidth, for: nextBand) {
                channelWidth = .auto
            }
            if nextBand == .band24Ghz {
                bandwidth80mhz = false
            }
            if !SoftApOptions.supportsHwMode(hwMode, for: nextBand) {
                hwMode = .auto
            }
        }
        .alert(
            enabled ? "Apply SoftAP Settings?" : "Disable Wi-Fi Hotspot?",
            isPresented: $confirmApply
        ) {
            Button("Cancel", role: .cancel) {}
            Button(enabled ? "Apply" : "Disable", role: enabled ? nil : .destructive) {
                Task { await saveSoftAp() }
            }
        } message: {
            Text(
                enabled
                    ? "Applying Wi-Fi settings restarts SoftAP and briefly disconnects connected Wi-Fi clients."
                    : "The Wi-Fi hotspot will turn off and connected Wi-Fi clients will disconnect until you re-enable it."
            )
        }
        .sensoryFeedback(.warning, trigger: confirmApply)
    }

    private var qrCard: some View {
        CalmCard {
            HStack {
                Text("Wi-Fi Share QR").font(DesignTokens.Typography.sectionHeading)
                Spacer()
                Text(securityType.displayLabel)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }
            if canShowQr {
                HStack { Spacer(); QrCodeView(payload: qrPayload, size: 172); Spacer() }
            } else {
                Text("QR unavailable until a network name and passphrase are set.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                    .frame(maxWidth: .infinity, alignment: .center)
                    .padding(.vertical, DesignTokens.Spacing.md)
            }
            VStack(spacing: 2) {
                Text(ssid.isEmpty ? "Unnamed Network" : ssid)
                    .font(DesignTokens.Typography.body.weight(.medium))
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                if !enabled {
                    Text("Hotspot disabled")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.amberCaution)
                }
            }
            .frame(maxWidth: .infinity, alignment: .center)
        }
    }

    private var configCard: some View {
        CalmCard {
            HStack {
                Text("SoftAP Configuration").font(DesignTokens.Typography.sectionHeading)
                Spacer()
                if isSaving { ProgressView().controlSize(.small) }
            }

            Toggle("Enable Wi-Fi Hotspot", isOn: $enabled)
                .calmToggle()
                .accessibilityLabel("Enable Wi-Fi Hotspot")
            if !enabled {
                Text("Connected Wi-Fi clients will disconnect when applied.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.amberCaution)
            }

            CalmLabeledField(
                "Network Name (SSID)",
                placeholder: "SSID",
                text: $ssid,
                font: DesignTokens.Typography.body,
                accessibilityLabel: "Network name SSID"
            )
            if let ssidError = ssidValidationError {
                Text(ssidError)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.amberCaution)
            }

            pickerRow("Security Type", selection: $securityType, accessibilityLabel: "Security type") {
                ForEach(securityChoices, id: \.self) { option in
                    Text(option.displayLabel).tag(option)
                }
            }

            if securityType == .open {
                Text("Open network: traffic is unencrypted and anyone nearby can join.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.amberCaution)
            } else {
                passphraseField
            }

            VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
                Text("Band")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                Picker("Band", selection: $band) {
                    Text("2.4 GHz").tag(SoftApBand.band24Ghz)
                    Text("5 GHz").tag(SoftApBand.band5Ghz)
                    Text("Dual").tag(SoftApBand.dual)
                }
                .pickerStyle(.segmented)
            }

            CalmDisclosureSection("Advanced Wi-Fi Options", summary: advancedSummary, defaultExpanded: false) {
                advancedOptions
            }

            CalmDisclosureSection("Wi-Fi Channel Optimization", summary: acsSummary, defaultExpanded: false) {
                WifiAcsCard(
                    session: session,
                    currentBand: band,
                    onChannelSwitched: { switchedChannel in
                        channel = switchedChannel
                    },
                    statusBanner: $statusBanner,
                    errorMessage: $errorMessage
                )
            }

            CalmActionButton("Apply SoftAP Settings", role: .primary) { confirmApply = true }
                .disabled(isSaving || !canApply)
        }
    }

    private var passphraseField: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
            Text("Wi-Fi Passphrase")
                .font(DesignTokens.Typography.label)
                .foregroundStyle(DesignTokens.Colors.inkMuted)
            let placeholder = hasExistingPassphrase ? "Leave blank to keep current" : "8-63 printable ASCII characters"
            HStack(spacing: DesignTokens.Spacing.sm) {
                Group {
                    if showPassphrase { TextField(placeholder, text: $passphrase) }
                    else { SecureField(placeholder, text: $passphrase) }
                }
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .calmInputStyle()
                .accessibilityLabel("Wi-Fi passphrase")
                CalmActionButton(showPassphrase ? "Hide" : "Show", role: .secondary, fullWidth: false) {
                    showPassphrase.toggle()
                }
                .accessibilityLabel(showPassphrase ? "Hide passphrase" : "Show passphrase")
            }
            if passphrase.isEmpty && hasExistingPassphrase {
                if showPassphrase && !savedPassphrase.isEmpty {
                    Text("Current: \(savedPassphrase)")
                        .font(DesignTokens.Typography.codeMono)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .textSelection(.enabled)
                } else if !savedPassphraseMasked.isEmpty {
                    Text("Current: \(savedPassphraseMasked) (leave blank to keep)")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            }
            if let passphraseError = passphraseValidationError {
                Text(passphraseError)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.amberCaution)
            }
        }
    }

    @ViewBuilder
    private var advancedOptions: some View {
        pickerRow("Channel", selection: $channel, accessibilityLabel: "Wi-Fi channel") {
            ForEach(SoftApOptions.validChannels(for: band), id: \.self) { ch in
                Text(SoftApOptions.channelLabel(ch)).tag(ch)
            }
        }

        CalmHintToggleRow(
            "Wi-Fi 6 · 80 MHz Wide Channel",
            subtitle: band == .band24Ghz ? "Requires 5 GHz or Dual band" : nil,
            hint: "Doubles 5 GHz Wi-Fi 6 channel bandwidth from 40 MHz to 80 MHz when supported by nearby spectrum.",
            isOn: Binding(
                get: { bandwidth80mhz && band != .band24Ghz },
                set: { next in
                    bandwidth80mhz = next
                    if next {
                        channelWidth = .mhz80
                        if hwMode == .auto { hwMode = .mode11ax }
                    } else if channelWidth == .mhz80 {
                        channelWidth = .auto
                    }
                }
            ),
            disabled: band == .band24Ghz
        )
        .accessibilityIdentifier("softap.bandwidth80mhz")

        pickerRow("Channel Width", selection: $channelWidth, accessibilityLabel: "Channel width") {
            ForEach(SoftApOptions.availableChannelWidths(for: band), id: \.self) { width in
                Text(width.displayLabel).tag(width)
            }
        }
        .onChange(of: channelWidth) { _, nextWidth in
            bandwidth80mhz = (nextWidth == .mhz80)
        }

        pickerRow("802.11 Mode", selection: $hwMode, accessibilityLabel: "802.11 mode") {
            ForEach(SoftApOptions.availableHwModes(for: band), id: \.self) { mode in
                Text(mode.displayLabel).tag(mode)
            }
        }

        VStack(alignment: .leading, spacing: 2) {
            pickerRow("TX Power", selection: $txPower, accessibilityLabel: "Transmit power") {
                ForEach(SoftApTxPower.allKnown, id: \.self) { power in
                    Text(power.displayLabel).tag(power)
                }
            }
            .disabled(!txPowerSupported)
            if let txPowerDbm {
                Text("Current output: \(txPowerDbm) dBm")
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }
            if !txPowerSupported {
                Text("TX power control is not supported by this router's Wi-Fi driver.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }
        }

        CalmHintToggleRow(
            "Guest Client Isolation",
            hint: "Prevents connected Wi-Fi clients from communicating directly with each other.",
            isOn: $apIsolate
        )
        .accessibilityIdentifier("softap.guestIsolation")

        pickerRow("Wi-Fi Auto-Sleep", selection: $autoShutdownMinutes, accessibilityLabel: "Wi-Fi auto-sleep") {
            ForEach(SoftApOptions.autoShutdownChoices, id: \.self) { minutes in
                Text(SoftApOptions.autoShutdownLabel(minutes)).tag(minutes)
            }
        }

        CalmHintToggleRow(
            "Auto Country (SIM / MCC)",
            subtitle: countryCodeSelection.isEmpty ? nil : "Active domain: \(countryCodeSelection)",
            hint: "Uses your cellular network country code (MCC) to choose legal 5 GHz channels automatically while traveling.",
            isOn: $autoCountry
        )
        .accessibilityIdentifier("softap.autoCountry")

        if !autoCountry {
            pickerRow("Country Code", selection: $countryCodeSelection, accessibilityLabel: "Country code") {
                Text("Auto / Default").tag("")
                ForEach(countryChoices, id: \.self) { code in
                    Text(code).tag(code)
                }
            }
        }

        Stepper("Max Clients: \(maxClients)", value: $maxClients, in: 1...32)
        Toggle("Hidden SSID", isOn: $hidden).calmToggle()
    }

    private func pickerRow<Selection: Hashable, Content: View>(
        _ title: String,
        selection: Binding<Selection>,
        accessibilityLabel: String,
        @ViewBuilder content: () -> Content
    ) -> some View {
        HStack {
            Text(title)
                .font(DesignTokens.Typography.body)
                .foregroundStyle(DesignTokens.Colors.inkPrimary)
            Spacer()
            Picker(title, selection: selection) {
                content()
            }
            .labelsHidden()
            .pickerStyle(.menu)
            .accessibilityLabel(accessibilityLabel)
        }
        .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
    }

    private func applyConfig(_ cfg: SoftApConfig) {
        didHydrateDraft = true
        enabled = cfg.enabled
        ssid = cfg.ssid
        passphrase = ""
        savedPassphrase = cfg.passphrase
        savedPassphraseMasked = cfg.passphraseMasked
        savedSecurityType = cfg.securityType
        band = cfg.band
        channel = SoftApOptions.validChannels(for: cfg.band).contains(cfg.channel) ? cfg.channel : 0
        hidden = cfg.hidden
        maxClients = cfg.maxClients
        securityType = cfg.securityType
        apIsolate = cfg.apIsolate
        autoShutdownMinutes = cfg.autoShutdownMinutes
        txPower = cfg.txPower
        txPowerSupported = cfg.txPowerSupported
        txPowerDbm = cfg.txPowerDbm
        channelWidth = SoftApOptions.supportsChannelWidth(cfg.channelWidth, for: cfg.band) ? cfg.channelWidth : .auto
        hwMode = SoftApOptions.supportsHwMode(cfg.hwMode, for: cfg.band) ? cfg.hwMode : .auto
        countryCodeSelection = cfg.countryCode ?? ""
        bandwidth80mhz = cfg.bandwidth80mhz ?? (channelWidth == .mhz80)
        autoCountry = cfg.autoCountry ?? false
    }

    private func loadSoftAp() async {
        await performAction(onError: { errorMessage = $0 }) {
            let cfg = try await session.client.fetchSoftAp()
            session.featureCache.softAp = cfg
            applyConfig(cfg)
        }
    }

    private func saveSoftAp() async {
        errorMessage = nil
        let req = SoftApUpdateRequest(
            enabled: enabled,
            ssid: ssid,
            passphrase: (securityType == .open || passphrase.isEmpty) ? nil : passphrase,
            securityType: securityType,
            band: band,
            channel: channel,
            hidden: hidden,
            maxClients: maxClients,
            apIsolate: apIsolate,
            autoShutdownMinutes: autoShutdownMinutes,
            txPower: txPowerSupported ? txPower : nil,
            channelWidth: channelWidth,
            hwMode: hwMode,
            countryCode: autoCountry ? nil : (countryCodeSelection.isEmpty ? nil : countryCodeSelection),
            bandwidth80mhz: band == .band24Ghz ? false : bandwidth80mhz,
            autoCountry: autoCountry
        )
        await performAction(busy: { isSaving = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateSoftAp(req)
            session.featureCache.softAp = updated
            applyConfig(updated)
            statusBanner = updated.enabled ? "SoftAP updated (\(updated.ssid))" : "Wi-Fi hotspot disabled"
        }
    }
}
