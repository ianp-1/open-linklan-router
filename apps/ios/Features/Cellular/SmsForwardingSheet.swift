import SwiftUI

struct SmsForwardingSheet: View {
    @Bindable var session: AppSession
    @Environment(\.dismiss) private var dismiss

    @State private var enabled = true
    @State private var extractOtp = true

    // Bark
    @State private var barkEnabled = false
    @State private var barkUrl = ""
    @State private var barkKey = ""
    @State private var barkE2eConfigured = false
    @State private var barkTimeSensitive = true

    // ntfy
    @State private var ntfyEnabled = false
    @State private var ntfyTopicUrl = ""
    @State private var ntfyToken = ""
    @State private var ntfyAuthConfigured = false

    // Webhook
    @State private var webhookEnabled = false
    @State private var webhookUrl = ""
    @State private var webhookHmacSecret = ""
    @State private var webhookHmacConfigured = false

    // SMTP
    @State private var smtpEnabled = false
    @State private var smtpHost = ""
    @State private var smtpPort = ""
    @State private var smtpRecipient = ""
    @State private var smtpPassword = ""
    @State private var smtpAuthConfigured = false

    // SMS-to-SMS
    @State private var smsToSmsEnabled = false
    @State private var smsToSmsAllowlist = ""

    // APNs
    @State private var apnsEnabled = false
    @State private var apnsPaidTeamOptedIn = false
    @State private var apnsDeviceCount = 0

    // Web Push (PWA)
    @State private var webPushEnabled = false
    @State private var webPushSubscriptionCount = 0
    @State private var webPushSubscriptions: [WebPushSubscriptionSummary] = []

    // Retry queue
    @State private var retryQueue: SmsForwardQueueStatus?

    @State private var testStatus: String?
    @State private var errorMessage: String?
    @State private var isWorking = false

    var body: some View {
        NavigationStack {
            Form {
                if let errorMessage { Section { ErrorBanner(errorMessage) { self.errorMessage = nil } } }
                if let testStatus { Section { StatusBanner(testStatus) { self.testStatus = nil } } }

                Section("Forwarding Engine") {
                    Toggle("Enable SMS Forwarding", isOn: $enabled).calmToggle()
                    if enabled {
                        Toggle("Extract OTP Codes", isOn: $extractOtp).calmToggle()
                        KeyValueRow(
                            "Retry Queue",
                            value: retryQueue.map { "\($0.pendingCount) / \($0.maxEntries)" } ?? "--",
                            style: .numeric
                        )
                    }
                }

                if enabled {
                    barkSection
                    ntfySection
                    webhookSection
                    smtpSection
                    smsToSmsSection
                    apnsSection
                    webPushSection
                    retryQueueSection
                }
            }
            .navigationTitle("SMS Forwarding")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Close") { clearSecrets(); dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { Task { await saveConfig() } }.disabled(isWorking)
                }
            }
            .task { await loadConfig() }
            .onDisappear { clearSecrets() }
        }
    }

    private var barkSection: some View {
        Section("1. Bark (iOS Push)") {
            Toggle("Enable Bark", isOn: $barkEnabled).calmToggle()
            if barkEnabled {
                urlField("https://bark.example.invalid/push", text: $barkUrl, label: "Bark push URL")
                SecureField(barkE2eConfigured ? "E2E key configured (leave blank to keep)" : "Optional E2E Key", text: $barkKey)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                Toggle("Time Sensitive Alert", isOn: $barkTimeSensitive).calmToggle()
                testButton("Bark", sink: "bark")
            }
        }
    }

    private var ntfySection: some View {
        Section("2. ntfy") {
            Toggle("Enable ntfy", isOn: $ntfyEnabled).calmToggle()
            if ntfyEnabled {
                urlField("https://ntfy.example.invalid/linklan", text: $ntfyTopicUrl, label: "ntfy topic URL")
                SecureField(ntfyAuthConfigured ? "Bearer token configured (leave blank to keep)" : "Optional Auth Token", text: $ntfyToken)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                testButton("ntfy", sink: "ntfy")
            }
        }
    }

    private var webhookSection: some View {
        Section("3. Webhook (JSON + HMAC)") {
            Toggle("Enable Webhook", isOn: $webhookEnabled).calmToggle()
            if webhookEnabled {
                urlField("https://hooks.example.invalid/sms", text: $webhookUrl, label: "Webhook URL")
                SecureField(webhookHmacConfigured ? "HMAC secret configured (leave blank to keep)" : "Optional HMAC Secret", text: $webhookHmacSecret)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                testButton("Webhook", sink: "webhook")
            }
        }
    }

    private var smtpSection: some View {
        Section("4. SMTP Email") {
            Toggle("Enable SMTP", isOn: $smtpEnabled).calmToggle()
            if smtpEnabled {
                TextField("smtp.example.invalid", text: $smtpHost)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                TextField("Port (e.g. 587)", text: $smtpPort).keyboardType(.numberPad)
                TextField("alerts@example.invalid", text: $smtpRecipient)
                    .textInputAutocapitalization(.never).autocorrectionDisabled().keyboardType(.emailAddress)
                SecureField(smtpAuthConfigured ? "Password configured (leave blank to keep)" : "SMTP Password", text: $smtpPassword)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                testButton("SMTP", sink: "smtp")
            }
        }
    }

    private var smsToSmsSection: some View {
        Section("5. SMS-to-SMS Relay") {
            Toggle("Enable SMS Relay", isOn: $smsToSmsEnabled).calmToggle()
            if smsToSmsEnabled {
                TextField("Allowlist (+15550100, +15550199)", text: $smsToSmsAllowlist)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                testButton("SMS-to-SMS", sink: "sms_to_sms")
            }
        }
    }

    private var apnsSection: some View {
        Section("6. APNs Direct Push") {
            Toggle("Enable APNs", isOn: $apnsEnabled).calmToggle()
            if apnsEnabled {
                Toggle("Paid Apple Developer Team Opt-In", isOn: $apnsPaidTeamOptedIn).calmToggle()
                KeyValueRow("Registered Devices", value: "\(apnsDeviceCount)", style: .numeric)
                testButton("APNs", sink: "apns")
            }
        }
    }

    private var webPushSection: some View {
        Section("7. Web Push (PWA)") {
            Toggle("Enable Web Push (PWA)", isOn: $webPushEnabled).calmToggle()
            if webPushEnabled {
                KeyValueRow("Subscribed Browsers", value: "\(webPushSubscriptionCount)", style: .numeric)
                ForEach(webPushSubscriptions.prefix(3)) { sub in
                    HStack {
                        Text(sub.label)
                            .font(DesignTokens.Typography.label)
                        Spacer()
                        Text(sub.endpointHost)
                            .font(DesignTokens.Typography.numericLabel)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                }
                testButton("Web Push (PWA)", sink: "web_push")
            }
        }
    }

    private var retryQueueSection: some View {
        let header = retryQueue.map { "Offline Retry Queue (\($0.pendingCount)/\($0.maxEntries))" } ?? "Offline Retry Queue"
        return Section(header) {
            Button("Refresh Retry Queue") { Task { await refreshQueue() } }
                .disabled(isWorking)
            if let retryQueue {
                if retryQueue.entries.isEmpty {
                    Text("Queue is empty. All forwarded messages delivered.")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                } else {
                    ForEach(retryQueue.entries) { entry in
                        VStack(alignment: .leading, spacing: 3) {
                            HStack {
                                Text("\(entry.sink.uppercased()) · \(entry.messageId)")
                                    .font(DesignTokens.Typography.body.weight(.medium))
                                Spacer()
                                Text("Try #\(entry.attempts)")
                                    .font(DesignTokens.Typography.numericLabel)
                                    .foregroundStyle(DesignTokens.Colors.amberCaution)
                            }
                            Text("Next retry: \(entry.nextRetryAt.formatted(date: .omitted, time: .shortened))")
                                .font(DesignTokens.Typography.numericLabel)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                            if let err = entry.lastError, !err.isEmpty {
                                Text(err)
                                    .font(DesignTokens.Typography.label)
                                    .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                            }
                        }
                    }
                }
            } else {
                Text("Loading retry queue…")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }
        }
    }

    private func urlField(_ placeholder: String, text: Binding<String>, label: String) -> some View {
        TextField(placeholder, text: text)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .keyboardType(.URL)
            .accessibilityLabel(label)
    }

    private func testButton(_ title: String, sink: String) -> some View {
        Button("Test \(title) Sink") { Task { await testSink(sink) } }
            .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
            .disabled(isWorking)
    }

    private func clearSecrets() {
        barkKey = ""
        ntfyToken = ""
        webhookHmacSecret = ""
        smtpPassword = ""
    }

    private func loadConfig() async {
        await performAction(onError: { errorMessage = $0 }) {
            let cfg = try await session.client.fetchSmsForwarding()
            enabled = cfg.enabled
            extractOtp = cfg.extractOtp
            barkEnabled = cfg.sinks.bark.enabled
            barkUrl = cfg.sinks.bark.serverUrl ?? ""
            barkE2eConfigured = cfg.sinks.bark.e2eConfigured
            barkTimeSensitive = cfg.sinks.bark.timeSensitive
            ntfyEnabled = cfg.sinks.ntfy.enabled
            ntfyTopicUrl = cfg.sinks.ntfy.topicUrl ?? ""
            ntfyAuthConfigured = cfg.sinks.ntfy.authConfigured
            webhookEnabled = cfg.sinks.webhook.enabled
            webhookUrl = cfg.sinks.webhook.url ?? ""
            webhookHmacConfigured = cfg.sinks.webhook.hmacConfigured
            smtpEnabled = cfg.sinks.smtp.enabled
            smtpHost = cfg.sinks.smtp.host ?? ""
            smtpPort = cfg.sinks.smtp.port.map(String.init) ?? ""
            smtpRecipient = cfg.sinks.smtp.recipient ?? ""
            smtpAuthConfigured = cfg.sinks.smtp.authConfigured
            smsToSmsEnabled = cfg.sinks.smsToSms.enabled
            smsToSmsAllowlist = cfg.sinks.smsToSms.allowlist.joined(separator: ", ")
            apnsEnabled = cfg.sinks.apns.enabled
            apnsPaidTeamOptedIn = cfg.sinks.apns.paidTeamOptedIn
            apnsDeviceCount = cfg.sinks.apns.deviceCount
            webPushEnabled = cfg.sinks.webPush.enabled
            webPushSubscriptionCount = cfg.sinks.webPush.subscriptionCount
            if let pushResp = try? await session.client.fetchPushSubscriptions(forceRefresh: true) {
                webPushSubscriptions = pushResp.subscriptions
                webPushSubscriptionCount = max(webPushSubscriptionCount, pushResp.subscriptions.count)
            }
            retryQueue = (try? await session.client.fetchSmsForwardingQueue(forceRefresh: true)) ?? cfg.retryQueue
        }
    }

    private func refreshQueue() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let queue = try await session.client.fetchSmsForwardingQueue(forceRefresh: true)
            retryQueue = queue
            testStatus = "Retry queue refreshed (\(queue.pendingCount) pending)."
        }
    }

    private func saveConfig() async {
        let parsedAllowlist = smsToSmsAllowlist
            .split(whereSeparator: { $0 == "," || $0.isWhitespace })
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        let req = SmsForwardingUpdateRequest(
            enabled: enabled,
            extractOtp: extractOtp,
            barkEnabled: barkEnabled,
            barkUrl: barkUrl.isEmpty ? nil : barkUrl,
            barkKey: barkKey.isEmpty ? nil : barkKey,
            barkTimeSensitive: barkTimeSensitive,
            ntfyEnabled: ntfyEnabled,
            ntfyTopicUrl: ntfyTopicUrl.isEmpty ? nil : ntfyTopicUrl,
            ntfyToken: ntfyToken.isEmpty ? nil : ntfyToken,
            webhookEnabled: webhookEnabled,
            webhookUrl: webhookUrl.isEmpty ? nil : webhookUrl,
            webhookHmacSecret: webhookHmacSecret.isEmpty ? nil : webhookHmacSecret,
            smtpEnabled: smtpEnabled,
            smtpHost: smtpHost.isEmpty ? nil : smtpHost,
            smtpPort: Int(smtpPort.trimmingCharacters(in: .whitespacesAndNewlines)),
            smtpRecipient: smtpRecipient.isEmpty ? nil : smtpRecipient,
            smtpPassword: smtpPassword.isEmpty ? nil : smtpPassword,
            smsToSmsEnabled: smsToSmsEnabled,
            smsToSmsAllowlist: parsedAllowlist,
            apnsEnabled: apnsEnabled,
            apnsPaidTeamOptedIn: apnsPaidTeamOptedIn,
            webPushEnabled: webPushEnabled
        )
        clearSecrets()
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            _ = try await session.client.updateSmsForwarding(req)
            dismiss()
        }
    }

    private func testSink(_ sink: String) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.testSmsForwarding(sink: sink)
            testStatus = "\(res.sink): \(res.message)"
        }
    }
}
