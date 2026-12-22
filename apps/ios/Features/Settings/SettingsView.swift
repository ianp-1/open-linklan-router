import SwiftUI

struct SettingsView: View {
    @Bindable var session: AppSession

    var body: some View {
        List {
            Section("Device") {
                linkRow(.generalPower, "General & Power", "Device name, profiles, backup & reboot", "cpu", DesignTokens.Colors.cobaltText, DesignTokens.Colors.navActiveBg, "settings.row.general")
                linkRow(.batteryThermals, "Battery & Thermals", batteryThermalsSubtitle, "battery.75percent", DesignTokens.Colors.emeraldHealthy, DesignTokens.Colors.emeraldSoft, "settings.row.battery")
                linkRow(.lcdSettings, "Front Display", "OTP overlay, stealth, brightness & timeout", "display", DesignTokens.Colors.skyDownloadText, DesignTokens.Colors.skyDownload.opacity(0.14), "settings.row.lcd")
                linkRow(.controls, "Hardware Buttons", "Button remapping & chord shortcuts", "switch.2", DesignTokens.Colors.cobaltText, DesignTokens.Colors.navActiveBg, "settings.row.controls")
            }
            Section("Access") {
                Button { session.isAuthSheetPresented = true } label: {
                    HStack(spacing: DesignTokens.Spacing.sm) {
                        settingsRow("Router Connection & Auth", "\(session.endpoint.transport.rawValue) (\(session.endpoint.url.host ?? "Not connected"))", "link.circle", DesignTokens.Colors.cobaltText, DesignTokens.Colors.navActiveBg)
                        Spacer(minLength: 4)
                        Image(systemName: "chevron.right")
                            .font(DesignTokens.Typography.label.weight(.semibold))
                            .foregroundStyle(DesignTokens.Colors.inkMuted.opacity(0.65))
                            .accessibilityHidden(true)
                    }
                }
                .foregroundStyle(DesignTokens.Colors.inkPrimary)
                .contentShape(Rectangle())
                .accessibilityIdentifier("settings.row.auth")

                linkRow(.security, "Admin Password", "Update router admin password", "lock.shield", DesignTokens.Colors.amberCaution, DesignTokens.Colors.amberSoft, "settings.row.security")
            }
            Section("System") {
                linkRow(.updates, "Software Update", session.status.version.isEmpty ? "Check version & channel" : "Version v\(session.status.version)", "arrow.triangle.2.circlepath", DesignTokens.Colors.cobaltText, DesignTokens.Colors.navActiveBg, "settings.row.updates")
                linkRow(.cleanup, "System Cleanup", "Pause unused stock services", "slider.horizontal.3", DesignTokens.Colors.amberCaution, DesignTokens.Colors.amberSoft, "settings.row.cleanup")
                linkRow(.networkTools, "Network Tools", "Speedtest, ping, traceroute & routing", "gauge.with.dots.needle.67percent", DesignTokens.Colors.violetUploadText, DesignTokens.Colors.violetUpload.opacity(0.14), "settings.row.tools")
                linkRow(.logsTelemetry, "Logs & Telemetry", "Diagnostics bundle & OpenTelemetry export", "doc.text.magnifyingglass", DesignTokens.Colors.crimsonDanger, DesignTokens.Colors.crimsonSoft, "settings.row.logs")
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.bottom, DesignTokens.Spacing.lg, for: .scrollContent)
        .background(DesignTokens.Colors.porcelainGround)
        .navigationDestination(for: SettingsDestination.self) { dest in
            switch dest {
            case .generalPower: GeneralPowerView(session: session)
            case .batteryThermals: BatteryThermalsView(session: session)
            case .lcdSettings: LcdSettingsView(session: session)
            case .controls: HardwareControlsView(session: session)
            case .security: SecurityView(session: session)
            case .updates: UpdatesView(session: session)
            case .cleanup: DebloatView(session: session)
            case .networkTools: NetworkToolsView(session: session)
            case .logsTelemetry: LogsTelemetryView(session: session)
            }
        }
    }

    private var batteryThermalsSubtitle: String {
        guard session.telemetryStore.hasLiveSnapshot else { return "Smart Charge & thermal zones" }
        let zoneCount = session.thermals.zones.count
        if zoneCount > 0 {
            return "Smart Charge \(session.status.scTuisoc)%, \(zoneCount) thermal zone\(zoneCount == 1 ? "" : "s")"
        }
        return "Smart Charge \(session.status.scTuisoc)%"
    }

    private func linkRow(_ dest: SettingsDestination, _ title: String, _ subtitle: String, _ icon: String, _ fg: Color, _ bg: Color, _ id: String) -> some View {
        NavigationLink(value: dest) { settingsRow(title, subtitle, icon, fg, bg) }.accessibilityIdentifier(id)
    }

    private func settingsRow(_ title: String, _ subtitle: String, _ icon: String, _ fg: Color, _ bg: Color) -> some View {
        HStack(spacing: DesignTokens.Spacing.sm) {
            CalmIconBadge(systemImage: icon, fg: fg, bg: bg)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(DesignTokens.Typography.body.weight(.semibold))
                Text(subtitle).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            }
        }
        .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
        .padding(.vertical, 2)
    }
}
