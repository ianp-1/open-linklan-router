import SwiftUI

enum RouterAlertPreset: String, CaseIterable, Identifiable, Sendable {
    case essential
    case all
    case custom

    var id: String { rawValue }

    var label: String {
        switch self {
        case .essential: "Essential"
        case .all: "All Alerts"
        case .custom: "Custom"
        }
    }

    static let essentialEvents: [RouterAlertKind] = [
        .wanFailover,
        .lowBattery,
        .thermalThrottle,
        .quotaCap,
    ]

    static func detect(for events: [RouterAlertKind]) -> RouterAlertPreset {
        let set = Set(events)
        if set.count == RouterAlertKind.allKnown.count && RouterAlertKind.allKnown.allSatisfy(set.contains) {
            return .all
        }
        if set.count == essentialEvents.count && essentialEvents.allSatisfy(set.contains) {
            return .essential
        }
        return .custom
    }

    static func formatCooldown(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let parsed = Double(trimmed), parsed.isFinite, parsed > 0 else {
            return "--"
        }
        let s = max(10, Int(parsed.rounded()))
        if s >= 3600 && s % 3600 == 0 { return "\(s / 3600)h" }
        if s >= 60 && s % 60 == 0 { return "\(s / 60)m" }
        return "\(s)s"
    }

    static func sinkDisplayName(_ raw: String) -> String {
        switch raw {
        case "bark": "Bark"
        case "ntfy": "ntfy"
        case "webhook": "Webhook"
        case "smtp": "SMTP"
        case "sms_to_sms": "SMS Relay"
        case "apns": "APNs"
        case "web_push": "PWA Push"
        default: raw.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    static func summarizeSinks(_ sinks: [String]) -> String {
        if sinks.isEmpty { return "None selected" }
        let labels = sinks.map(sinkDisplayName)
        if labels.count <= 2 { return labels.joined(separator: ", ") }
        return "\(labels.prefix(2).joined(separator: ", ")) +\(labels.count - 2)"
    }
}

struct RouterAlertsCard: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?
    var refreshTrigger: Int = 0
    var manualRefreshNonce: Int = 0

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var response: RouterAlertsResponse? {
        get { session.featureCache.routerAlerts }
        nonmutating set { session.featureCache.routerAlerts = newValue }
    }
    @State private var draft = RouterAlertConfig.defaultConfig
    @State private var cooldownText = ""
    @State private var lowBatteryText = ""
    @State private var quotaWarnText = ""
    @State private var testKind: RouterAlertKind = .wanFailover
    @State private var testSink = ""
    @State private var isWorking = false
    @State private var didHydrateDraft = false

    private var activePreset: RouterAlertPreset {
        RouterAlertPreset.detect(for: draft.enabledEvents)
    }

    var body: some View {
        Group {
            if let response {
                alertsCard(response)
            } else {
                CalmLoadingCard(title: "Notifications")
            }
        }
        .onAppear {
            if !didHydrateDraft, let response {
                syncDraft(response.config)
            }
        }
        .calmRefreshTask(refreshTrigger: refreshTrigger, manualRefreshNonce: manualRefreshNonce) { force in
            await loadAlerts(forceRefresh: force)
        }
    }

    private func alertsCard(_ response: RouterAlertsResponse) -> some View {
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.xs) {
                HStack(spacing: 4) {
                    Text("Notifications").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About Notifications",
                        text: "Manage which router events send alerts, where they are delivered, and how often they repeat."
                    )
                }
                Spacer()
                if isWorking { ProgressView().controlSize(.small) }
                if response.retryQueueDepth > 0 {
                    StatusPill("Retry Queue: \(response.retryQueueDepth)", tone: .warn)
                }
                StatusPill(draft.enabled ? "Active" : "Off", tone: draft.enabled ? .good : .neutral)
            }

            VStack(alignment: .leading, spacing: 2) {
                Toggle("Allow Notifications", isOn: $draft.enabled)
                    .calmToggle()
                    .accessibilityIdentifier("alerts.enabled.toggle")
                Text("Receive alerts for critical link, battery, thermal, and quota events.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }

            if draft.enabled {
                Divider()

                VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
                    Text("Alert Style")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                    presetSelectorBar
                }

                if draft.sinks.isEmpty {
                    Text("Choose a delivery channel below to receive push notifications.")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }

                CalmDisclosureSection(
                    "Notification Types",
                    summary: "\(draft.enabledEvents.count) of \(RouterAlertKind.allKnown.count) enabled"
                ) {
                    ForEach(RouterAlertKind.allKnown, id: \.self) { kind in
                        Toggle(isOn: Binding(
                            get: { draft.enabledEvents.contains(kind) },
                            set: { on in
                                if on {
                                    if !draft.enabledEvents.contains(kind) { draft.enabledEvents.append(kind) }
                                } else {
                                    draft.enabledEvents.removeAll { $0 == kind }
                                }
                            }
                        )) {
                            VStack(alignment: .leading, spacing: 1) {
                                Label(kind.displayLabel, systemImage: kind.symbolName)
                                    .font(DesignTokens.Typography.body)
                                Text(eventDescription(kind))
                                    .font(DesignTokens.Typography.label)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                        }
                        .calmToggle()
                    }
                }

                CalmDisclosureSection(
                    "Delivery Channels",
                    summary: RouterAlertPreset.summarizeSinks(draft.sinks)
                ) {
                    LazyVGrid(
                        columns: [GridItem(.adaptive(minimum: 96), spacing: DesignTokens.Spacing.xs)],
                        spacing: DesignTokens.Spacing.xs
                    ) {
                        ForEach(RouterAlertConfig.knownSinks, id: \.self) { sink in
                            let selected = draft.sinks.contains(sink)
                            Button {
                                if selected {
                                    draft.sinks.removeAll { $0 == sink }
                                } else {
                                    draft.sinks.append(sink)
                                }
                            } label: {
                                Text(RouterAlertPreset.sinkDisplayName(sink))
                                    .font(DesignTokens.Typography.label.weight(selected ? .semibold : .medium))
                                    .foregroundStyle(selected ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkPrimary)
                                    .frame(maxWidth: .infinity, minHeight: DesignTokens.Spacing.minTouchTarget)
                                    .background(
                                        selected ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.porcelainGround,
                                        in: RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous)
                                    )
                                    .overlay(
                                        RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous)
                                            .strokeBorder(selected ? DesignTokens.Colors.cobaltAction : DesignTokens.Colors.hairlineBorder, lineWidth: 1)
                                    )
                            }
                            .buttonStyle(CalmPressButtonStyle())
                        }
                    }
                }

                CalmDisclosureSection(
                    "Thresholds & Cooldown",
                    summary: "\(RouterAlertPreset.formatCooldown(cooldownText)) · \(lowBatteryText)% batt · \(quotaWarnText)% quota"
                ) {
                    LazyVGrid(
                        columns: [GridItem(.flexible()), GridItem(.flexible()), GridItem(.flexible())],
                        spacing: DesignTokens.Spacing.sm
                    ) {
                        CalmLabeledField("Cooldown (s)", placeholder: "300", text: $cooldownText, keyboard: .numberPad)
                        CalmLabeledField("Low Battery (%)", placeholder: "15", text: $lowBatteryText, keyboard: .numberPad)
                        CalmLabeledField("Quota Warning (%)", placeholder: "80", text: $quotaWarnText, keyboard: .numberPad)
                    }
                }
            }

            CalmActionButton("Save", role: .primary) {
                Task { await saveAlerts() }
            }
            .disabled(isWorking)
            .accessibilityIdentifier("alerts.save.button")

            CalmDisclosureSection(
                "Recent Alerts & Test",
                summary: response.recentAlerts.isEmpty ? "None" : "\(response.recentAlerts.count) recent"
            ) {
                VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
                    HStack {
                        Text("Test Event").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                        Spacer()
                        Picker("Test Event", selection: $testKind) {
                            ForEach(RouterAlertKind.allKnown, id: \.self) { kind in
                                Text(kind.displayLabel).tag(kind)
                            }
                        }
                        .pickerStyle(.menu)
                    }

                    HStack {
                        Text("Target Channel").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                        Spacer()
                        Picker("Target Channel", selection: $testSink) {
                            Text("All enabled channels").tag("")
                            ForEach(RouterAlertConfig.knownSinks, id: \.self) { sink in
                                Text(RouterAlertPreset.sinkDisplayName(sink)).tag(sink)
                            }
                        }
                        .pickerStyle(.menu)
                    }

                    CalmActionButton("Send Test Alert", systemImage: "paperplane", role: .secondary) {
                        Task { await sendTestAlert(kind: testKind, sink: testSink.isEmpty ? nil : testSink) }
                    }
                    .disabled(isWorking)
                    .accessibilityIdentifier("alerts.test.button")

                    Divider()

                    Text("Recent Alerts")
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)

                    if response.recentAlerts.isEmpty {
                        CalmEmptyStateRow(icon: "bell.slash", message: "No alerts dispatched yet.")
                    } else {
                        ForEach(response.recentAlerts.prefix(8)) { alert in
                            Divider()
                            recentAlertRow(alert)
                        }
                    }
                }
            }
        }
    }

    private var presetSelectorBar: some View {
        let trackShape = RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)
        let pillShape = RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous)

        return HStack(spacing: 3) {
            ForEach(RouterAlertPreset.allCases) { preset in
                let isSelected = activePreset == preset
                let isDisabled = preset == .custom
                Button {
                    switch preset {
                    case .essential:
                        draft.enabledEvents = RouterAlertPreset.essentialEvents
                    case .all:
                        draft.enabledEvents = RouterAlertKind.allKnown
                    case .custom:
                        break
                    }
                } label: {
                    Text(preset.label)
                        .font(DesignTokens.Typography.label.weight(isSelected ? .semibold : .medium))
                        .foregroundStyle(isSelected ? DesignTokens.Colors.inkPrimary : DesignTokens.Colors.inkMuted)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                        .padding(.horizontal, 8)
                        .frame(maxWidth: .infinity, minHeight: DesignTokens.Spacing.minTouchTarget)
                        .background {
                            if isSelected {
                                pillShape.fill(DesignTokens.Colors.segmentedPillActive)
                                    .overlay(pillShape.strokeBorder(DesignTokens.Colors.hairlineBorder.opacity(0.7), lineWidth: 1))
                            }
                        }
                        .contentShape(pillShape)
                }
                .buttonStyle(CalmPressButtonStyle())
                .disabled(isDisabled)
                .accessibilityIdentifier("alerts.preset.\(preset.rawValue)")
                .accessibilityAddTraits(isSelected ? [.isSelected] : [])
            }
        }
        .padding(3)
        .background(DesignTokens.Colors.slateRail, in: trackShape)
        .overlay(trackShape.strokeBorder(DesignTokens.Colors.hairlineBorder.opacity(0.75), lineWidth: 1))
        .calmAnimation(.easeOut(duration: 0.16), value: activePreset, reduceMotion: reduceMotion)
    }

    private func recentAlertRow(_ alert: RouterAlertEvent) -> some View {
        HStack(alignment: .top, spacing: DesignTokens.Spacing.sm) {
            CalmIconBadge(
                systemImage: alert.kind.symbolName,
                fg: severityTone(alert.severity).colors.fg,
                bg: severityTone(alert.severity).colors.bg
            )
            VStack(alignment: .leading, spacing: 2) {
                HStack {
                    Text(alert.title).font(DesignTokens.Typography.body.weight(.semibold))
                    Spacer()
                    Text(alert.timestamp.formatted(date: .omitted, time: .shortened))
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Text(alert.message)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                if !alert.dispatchedSinks.isEmpty || alert.queuedRetries > 0 {
                    let sinksText = alert.dispatchedSinks.map(RouterAlertPreset.sinkDisplayName).joined(separator: ", ")
                    Text("Channels: \(sinksText)\(alert.queuedRetries > 0 ? " · \(alert.queuedRetries) retry" : "")")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            }
        }
    }

    private func eventDescription(_ kind: RouterAlertKind) -> String {
        switch kind {
        case .wanFailover: "Active uplink switched or degraded."
        case .simAutoSwitch: "Autonomous SIM/eSIM slot or profile switch."
        case .quotaWarn: "Cellular usage crossed warning threshold."
        case .quotaCap: "Cellular data cap reached."
        case .thermalThrottle: "Governor entered cooldown stage."
        case .lowBattery: "Battery dropped below configured percentage."
        case .captivePortal: "Upstream Wi-Fi requires portal sign-in."
        case .unknownClient: "Unrecognized client joined LAN or SoftAP."
        default: "Router event notification."
        }
    }

    private func severityTone(_ severity: String) -> PillTone {
        switch severity.lowercased() {
        case "critical", "error": .bad
        case "warn", "warning": .warn
        case "info": .accent
        default: .neutral
        }
    }

    private func syncDraft(_ cfg: RouterAlertConfig) {
        didHydrateDraft = true
        draft = cfg
        cooldownText = String(cfg.cooldownS)
        lowBatteryText = String(cfg.lowBatteryPct)
        quotaWarnText = String(cfg.quotaWarnPct)
    }

    private func loadAlerts(forceRefresh: Bool) async {
        await performAction(onError: { errorMessage = $0 }) {
            let fetched = try await session.client.fetchRouterAlerts(forceRefresh: forceRefresh)
            response = fetched
            session.telemetryStore.seedRouterAlerts(fetched.recentAlerts)
            syncDraft(fetched.config)
        }
    }

    private func saveAlerts() async {
        var next = draft
        if let cd = Int(cooldownText.trimmingCharacters(in: .whitespacesAndNewlines)) {
            next.cooldownS = min(86_400, max(10, cd))
        }
        if let lb = Int(lowBatteryText.trimmingCharacters(in: .whitespacesAndNewlines)) {
            next.lowBatteryPct = min(50, max(5, lb))
        }
        if let qw = Int(quotaWarnText.trimmingCharacters(in: .whitespacesAndNewlines)) {
            next.quotaWarnPct = min(99, max(50, qw))
        }
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateRouterAlerts(next)
            response = updated
            syncDraft(updated.config)
            statusBanner = "Notification preferences saved."
        }
    }

    private func sendTestAlert(kind: RouterAlertKind, sink: String?) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.testRouterAlerts(RouterAlertTestRequest(kind: kind, sink: sink))
            statusBanner = res.message
            response = try await session.client.fetchRouterAlerts(forceRefresh: true)
        }
    }
}
