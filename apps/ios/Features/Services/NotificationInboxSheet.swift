import SwiftUI
import UserNotifications
#if canImport(UIKit)
import UIKit
#endif

struct NotificationInboxSheet: View {
    @Bindable var session: AppSession
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL

    @State private var statusBanner: String?

    var body: some View {
        NavigationStack {
            CalmScreenScroll(
                statusMessage: statusBanner,
                onDismissStatus: { statusBanner = nil }
            ) {
                deliverySettingsCard
                recentSmsCard
                routerAlertsCard
            }
            .navigationTitle("Notifications")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if session.unreadNotificationCount > 0 {
                    ToolbarItem(placement: .topBarLeading) {
                        Button("Mark Read") {
                            session.markAllNotificationsRead()
                        }
                        .accessibilityIdentifier("notifications.markRead.button")
                    }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") {
                        dismiss()
                    }
                    .accessibilityIdentifier("notifications.done.button")
                }
            }
            .task {
                await session.localNotifications.refreshAuthorizationStatus()
            }
        }
    }

    private var deliverySettingsCard: some View {
        CalmCard {
            HStack {
                HStack(spacing: 4) {
                    Text("Delivery Settings")
                        .font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About Notifications",
                        text: "Local banners work offline over LAN and USB. For background lock-screen delivery without APNs, enable Bark or HTTPS PWA Web Push in Services."
                    )
                }
                Spacer()
                StatusPill(permissionLabel, tone: permissionTone)
            }

            Toggle("Local Banners (LAN & USB)", isOn: Binding(
                get: { session.localNotifications.localNotificationsEnabled },
                set: { session.localNotifications.localNotificationsEnabled = $0 }
            ))
            .calmToggle()
            .accessibilityIdentifier("notifications.local.toggle")

            if session.localNotifications.authorizationStatus == .notDetermined {
                CalmActionButton("Enable iOS Notifications", systemImage: "bell.badge", role: .primary) {
                    Task {
                        let granted = await session.localNotifications.requestAuthorization()
                        statusBanner = granted
                            ? "iOS notifications enabled for live router alerts and SMS."
                            : "Notification permission was not granted."
                    }
                }
                .accessibilityIdentifier("notifications.enablePermission.button")
            } else if session.localNotifications.authorizationStatus == .denied {
                #if canImport(UIKit)
                CalmActionButton("Open iOS Notification Settings", systemImage: "gear", role: .secondary) {
                    if let url = URL(string: UIApplication.openSettingsURLString) {
                        openURL(url)
                    }
                }
                .accessibilityIdentifier("notifications.openSettings.button")
                #endif
            }
        }
    }

    private var recentSmsCard: some View {
        CalmCard {
            HStack {
                Text("Recent SMS & OTPs")
                    .font(DesignTokens.Typography.sectionHeading)
                Spacer()
                Text("\(session.recentSmsNotifications.count)")
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }

            if session.recentSmsNotifications.isEmpty {
                CalmEmptyStateRow(
                    icon: "bubble.left.and.text.bubble.right",
                    message: "Incoming live SMS and verification codes appear here."
                )
            } else {
                ForEach(Array(session.recentSmsNotifications.enumerated()), id: \.element.message.id) { index, sms in
                    if index > 0 { Divider() }
                    smsRow(sms)
                }
            }
        }
    }

    private func smsRow(_ sms: SseSmsReceivedData) -> some View {
        let otp = sms.otpCode ?? sms.message.otpCode
        return VStack(alignment: .leading, spacing: 6) {
            Button {
                dismiss()
                if let url = URL(string: "openlinklan://sms/\(sms.message.threadId)") {
                    session.handleDeepLink(url)
                }
            } label: {
                HStack(alignment: .top, spacing: DesignTokens.Spacing.sm) {
                    CalmIconBadge(
                        systemImage: otp != nil ? "key.fill" : "message.fill",
                        fg: DesignTokens.Colors.cobaltText,
                        bg: DesignTokens.Colors.navActiveBg
                    )
                    VStack(alignment: .leading, spacing: 2) {
                        HStack {
                            Text(sms.message.address)
                                .font(DesignTokens.Typography.body.weight(.semibold))
                                .foregroundStyle(DesignTokens.Colors.inkPrimary)
                                .lineLimit(1)
                            Spacer()
                            Text(sms.message.timestamp.formatted(date: .omitted, time: .shortened))
                                .font(DesignTokens.Typography.numericLabel)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                        }
                        Text(sms.message.body)
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                            .lineLimit(2)
                            .multilineTextAlignment(.leading)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if let otp, !otp.isEmpty {
                Button {
                    QrImageDecoder.copyToPasteboard(otp)
                    statusBanner = "Copied verification code \(otp)"
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "doc.on.doc")
                            .font(DesignTokens.Typography.label.weight(.semibold))
                            .accessibilityHidden(true)
                        Text("Copy OTP \(otp)")
                            .font(DesignTokens.Typography.numericLabel.weight(.semibold))
                    }
                    .foregroundStyle(DesignTokens.Colors.emeraldHealthy)
                    .padding(.horizontal, 12)
                    .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                    .background(DesignTokens.Colors.emeraldSoft, in: Capsule())
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .padding(.leading, 38)
            }
        }
    }

    private var routerAlertsCard: some View {
        CalmCard {
            HStack {
                Text("Router Alerts")
                    .font(DesignTokens.Typography.sectionHeading)
                Spacer()
                Text("\(session.recentRouterAlerts.count)")
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }

            if session.recentRouterAlerts.isEmpty {
                CalmEmptyStateRow(icon: "bell.slash", message: "No router alerts recorded yet.")
            } else {
                ForEach(Array(session.recentRouterAlerts.prefix(12).enumerated()), id: \.element.id) { index, alert in
                    if index > 0 { Divider() }
                    alertRow(alert)
                }
            }

            CalmActionButton("Manage Alert Rules", systemImage: "slider.horizontal.3", role: .secondary) {
                dismiss()
                session.openAlerts()
            }
            .accessibilityIdentifier("notifications.manageAlerts.button")
        }
    }

    private func alertRow(_ alert: RouterAlertEvent) -> some View {
        let tone = severityTone(alert.severity)
        return HStack(alignment: .top, spacing: DesignTokens.Spacing.sm) {
            CalmIconBadge(
                systemImage: alert.kind.symbolName,
                fg: tone.colors.fg,
                bg: tone.colors.bg
            )
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(alert.title)
                        .font(DesignTokens.Typography.body.weight(.semibold))
                        .lineLimit(1)
                    StatusPill(alert.severity.uppercased(), tone: tone, showDot: false)
                    Spacer()
                    Text(alert.timestamp.formatted(date: .omitted, time: .shortened))
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Text(alert.message)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                if !alert.dispatchedSinks.isEmpty || alert.queuedRetries > 0 {
                    let sinks = alert.dispatchedSinks.map(Self.sinkLabel).joined(separator: ", ")
                    let retryText = alert.queuedRetries > 0 ? " · \(alert.queuedRetries) retry" : ""
                    Text("Sinks: \(sinks.isEmpty ? "Local" : sinks)\(retryText)")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            }
        }
    }

    private var permissionLabel: String {
        switch session.localNotifications.authorizationStatus {
        case .authorized, .provisional, .ephemeral: "Allowed"
        case .denied: "Denied"
        case .notDetermined: "Not Enabled"
        @unknown default: "Unknown"
        }
    }

    private var permissionTone: PillTone {
        switch session.localNotifications.authorizationStatus {
        case .authorized, .provisional, .ephemeral: .good
        case .denied: .bad
        case .notDetermined: .neutral
        @unknown default: .neutral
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

    private static func sinkLabel(_ raw: String) -> String {
        switch raw {
        case "bark": "Bark"
        case "ntfy": "ntfy"
        case "webhook": "Webhook"
        case "smtp": "SMTP"
        case "sms_to_sms": "SMS Relay"
        case "apns": "APNs"
        case "web_push": "Web Push (PWA)"
        default: raw.uppercased()
        }
    }
}
