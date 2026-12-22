import SwiftUI

struct RootShellView: View {
    @Bindable var session: AppSession

    var body: some View {
        if session.showsMainShell {
            TabView(selection: $session.selectedTab) {
                ForEach(PrimaryTab.allCases) { tab in
                    tabStack(for: tab)
                        .tabItem {
                            Label(tab.title, systemImage: tab.symbolName)
                        }
                        .tag(tab)
                        .accessibilityIdentifier("tab.\(tab.rawValue)")
                }
            }
            .tint(DesignTokens.Colors.cobaltAction)
            .sheet(isPresented: $session.isAuthSheetPresented) {
                AuthSheetView(session: session)
            }
            .sheet(isPresented: $session.isNotificationsSheetPresented) {
                NotificationInboxSheet(session: session)
            }
            .onChange(of: session.selectedTab) { _, nextTab in
                guard !session.isDemoMode else { return }
                Task { await session.telemetry.recordNavigationSpan(screen: nextTab.rawValue) }
            }
            .onChange(of: session.settingsPath) { _, nextPath in
                guard !session.isDemoMode, let dest = nextPath.last else { return }
                Task { await session.telemetry.recordNavigationSpan(screen: "settings.\(dest)") }
            }
        } else {
            RouterConnectionView(session: session, isSheet: false)
        }
    }

    @ViewBuilder
    private func tabStack(for tab: PrimaryTab) -> some View {
        if tab == .settings {
            NavigationStack(path: $session.settingsPath) {
                SettingsView(session: session)
                    .navigationTitle(tab.title)
                    .toolbar { toolbarItems }
            }
        } else {
            NavigationStack {
                tabContent(for: tab)
                    .navigationTitle(tab.title)
                    .toolbar { toolbarItems }
            }
        }
    }

    @ViewBuilder
    private func tabContent(for tab: PrimaryTab) -> some View {
        switch tab {
        case .dashboard:
            DashboardView(session: session)
        case .internet:
            InternetView(session: session)
        case .network:
            NetworkView(session: session)
        case .services:
            ServicesView(session: session)
        case .settings:
            SettingsView(session: session)
        }
    }

    @ToolbarContentBuilder
    private var toolbarItems: some ToolbarContent {
        ToolbarItemGroup(placement: .topBarTrailing) {
            Button {
                session.isNotificationsSheetPresented = true
            } label: {
                ZStack(alignment: .topTrailing) {
                    Image(systemName: session.unreadNotificationCount > 0 ? "bell.badge.fill" : "bell")
                        .font(.body.weight(.semibold))
                        .foregroundStyle(
                            session.unreadNotificationCount > 0
                                ? DesignTokens.Colors.cobaltAction
                                : DesignTokens.Colors.inkPrimary
                        )
                        .frame(width: 28, height: 28)
                    if session.unreadNotificationCount > 0 {
                        Text(session.unreadNotificationCount > 99 ? "99+" : "\(session.unreadNotificationCount)")
                            .font(DesignTokens.Typography.numericLabel.weight(.bold))
                            .foregroundStyle(Color.white)
                            .padding(.horizontal, 5)
                            .frame(minWidth: 20, minHeight: 20)
                            .background(DesignTokens.Colors.crimsonDanger, in: Capsule())
                            .offset(x: 6, y: -4)
                    }
                }
                .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("shell.notifications.button")
            .accessibilityLabel(
                session.unreadNotificationCount > 0
                    ? "Notifications, \(session.unreadNotificationCount) unread"
                    : "Notifications"
            )
            .accessibilityHint("Opens router alerts and recent SMS notifications")

            let badge = freshnessBadge
            Button {
                session.isAuthSheetPresented = true
            } label: {
                HStack(spacing: 6) {
                    Circle()
                        .fill(badge.tone.colors.fg)
                        .frame(width: 7, height: 7)
                    Text(badge.label)
                        .font(DesignTokens.Typography.body.weight(.semibold))
                        .foregroundStyle(badge.tone.colors.fg)
                        .lineLimit(1)
                }
                .padding(.horizontal, 6)
                .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("shell.freshness.pill")
            .accessibilityLabel("Router connection status: \(badge.label), via \(session.endpoint.transport.rawValue)")
            .accessibilityHint("Opens router endpoint and authentication settings")
        }
    }

    private var freshnessBadge: (label: String, tone: PillTone) {
        if session.isDemoMode {
            return ("Demo", .accent)
        }
        switch session.sseClient?.state ?? .idle {
        case .live:
            if session.endpoint.transport.isDirect { return ("Direct", .good) }
            if session.endpoint.transport == .tailnetHttps { return ("Tailscale", .good) }
            return ("Live", .good)
        case .stale, .reconnecting:
            return ("Stale", .warn)
        case .unauthorized:
            return ("Sign In", .bad)
        case .offline:
            return ("Offline", .bad)
        case .idle, .connecting, .paused:
            return ("Syncing", .neutral)
        }
    }
}
