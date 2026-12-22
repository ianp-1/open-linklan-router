import SwiftUI

struct DashboardView: View {
    @Bindable var session: AppSession

    @State private var errorMessage: String?

    private var paZone: ThermalZone? {
        session.thermals.zones.first(where: { $0.key == "mtktsbtsnrpa" }) ?? session.thermals.zones.first
    }

    private var paZoneLabel: String {
        let trimmed = paZone?.label.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? "Modem PA" : trimmed
    }

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            onRetry: { Task { await refreshDashboard() } },
            onDismissError: { errorMessage = nil },
            onRefresh: { await refreshDashboard() }
        ) {
            RouterHealthCard(
                status: session.status,
                wanStatus: session.wanStatus,
                sseState: session.sseClient?.state ?? .idle,
                isLiveActivityRunning: session.liveActivity.isLiveActivityRunning,
                onOpenWan: { session.openWanServices() },
                onToggleLiveActivity: {
                    if session.liveActivity.isLiveActivityRunning {
                        session.liveActivity.endLiveActivity()
                    } else {
                        session.liveActivity.startLiveActivity(status: session.status)
                    }
                }
            )
            ThroughputSignalChart(samples: session.telemetryStore.combinedTelemetrySamples, sseState: session.sseClient?.state ?? .idle)
            TelemetryHistoryCard(session: session)
            PowerThermalSummaryCard(
                batteryPct: session.lastPowerEvent?.batteryPct ?? session.charging.batteryPct,
                scTuisoc: session.lastPowerEvent?.scTuisoc ?? session.charging.scTuisoc,
                enableSc: session.charging.enableSc,
                chargingState: session.lastPowerEvent?.chargingState ?? session.charging.chargingState,
                chargingWatts: session.lastPowerEvent?.chargingWatts ?? session.charging.chargingWatts,
                routerWatts: session.lastPowerEvent?.routerWatts ?? session.charging.routerWatts ?? session.status.routerWatts,
                paTempC: paZone?.tempC ?? session.thermals.highestTempC,
                paSeverity: paZone?.severity ?? session.thermals.overallSeverity,
                paLabel: paZoneLabel,
                onOpen: { session.openSettings(.batteryThermals) }
            )
            TopClientsCard(clients: session.lastClientsEvent?.clients ?? session.clientsResponse.clients) {
                session.networkSubTab = .clients
                session.selectedTab = .network
            }
        }
    }

    private func refreshDashboard() async {
        await session.refreshStatus(forceRefresh: true)
        errorMessage = (session.connectionPhase == .needsAuth || session.isAuthSheetPresented) ? Formatters.errorText(AgentClientError.unauthorized) : nil
    }
}

private struct RouterHealthCard: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let status: RouterStatus
    let wanStatus: WanStatus?
    let sseState: SseConnectionState
    let isLiveActivityRunning: Bool
    let onOpenWan: () -> Void
    let onToggleLiveActivity: () -> Void

    private var activeWanSource: WanActiveSource {
        wanStatus?.activeWan ?? status.activeWan ?? .cellular
    }

    private var failoverActive: Bool {
        wanStatus?.failoverActive ?? status.wanFailoverActive ?? false
    }

    private var captivePortalActive: Bool {
        if let wanStatus { return wanStatus.captivePortal.state != .clear }
        return status.captivePortalActive ?? false
    }

    private var wanPillTone: PillTone {
        if activeWanSource == .none { return .bad }
        if captivePortalActive || failoverActive { return .warn }
        return .accent
    }

    private var wanDetailLabel: String {
        if let ssid = wanStatus?.wifi.connectedSsid ?? status.wifiWanSsid, activeWanSource == .wifi {
            return ssid
        }
        return wanStatus?.activeIface ?? activeWanSource.fullLabel
    }

    private var statusBadge: (String, PillTone) {
        if status.airplaneMode { return ("Radio Off", .warn) }
        if sseState == .offline { return ("Offline", .bad) }
        return switch status.signalQuality {
        case .strong, .good: (status.signalQuality.displayLabel, .good)
        case .fair: (status.signalQuality.displayLabel, .warn)
        case .weak: (status.signalQuality.displayLabel, .bad)
        default: (status.signalQuality.displayLabel, .neutral)
        }
    }

    var body: some View {
        let dlValue = status.airplaneMode ? 0 : status.dlMbps
        let ulValue = status.airplaneMode ? 0 : status.ulMbps
        let badge = statusBadge
        CalmCard {
            HStack {
                Text("Router & Carrier Health").font(DesignTokens.Typography.sectionHeading).foregroundStyle(DesignTokens.Colors.inkPrimary)
                Spacer()
                StatusPill(badge.0, tone: badge.1).accessibilityIdentifier("dashboard.status.badge")
            }
            Text(status.airplaneMode ? "Cellular Radio Suspended · \(status.carrierName)" : "\(status.networkMode) · \(status.carrierName) · \(status.caSummary)")
                .font(DesignTokens.Typography.body.weight(.medium)).foregroundStyle(DesignTokens.Colors.inkPrimary)
            Button(action: onOpenWan) {
                HStack(spacing: DesignTokens.Spacing.sm) {
                    Image(systemName: activeWanSource.symbolName)
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(wanPillTone.colors.fg)
                        .accessibilityHidden(true)
                    Text("WAN: \(activeWanSource.displayLabel)")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(wanPillTone.colors.fg)
                    if failoverActive {
                        Text("Failover")
                            .font(DesignTokens.Typography.label.weight(.semibold))
                            .foregroundStyle(DesignTokens.Colors.amberCaution)
                    } else if captivePortalActive {
                        Text("Captive Portal")
                            .font(DesignTokens.Typography.label.weight(.semibold))
                            .foregroundStyle(DesignTokens.Colors.amberCaution)
                    }
                    Spacer(minLength: 4)
                    Text(wanDetailLabel)
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .lineLimit(1)
                    Image(systemName: "chevron.right")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .accessibilityHidden(true)
                }
                .padding(.horizontal, 12)
                .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                .background(wanPillTone.colors.bg, in: RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("dashboard.wan.pill")
            .accessibilityLabel("Active WAN: \(activeWanSource.fullLabel)\(failoverActive ? ", failover active" : "")\(captivePortalActive ? ", captive portal detected" : "")")
            .accessibilityHint("Opens Internet and Multi-WAN settings")
            HStack(spacing: DesignTokens.Spacing.lg) {
                rateColumn("Download", icon: "arrow.down.circle.fill", value: dlValue, color: DesignTokens.Colors.skyDownloadText, align: .leading, id: "dashboard.dl.metric")
                Spacer()
                rateColumn("Upload", icon: "arrow.up.circle.fill", value: ulValue, color: DesignTokens.Colors.violetUploadText, align: .trailing, id: "dashboard.ul.metric")
            }
            .padding(.top, 2)
            Divider()
            SignalSpectrumGauge(rsrp: status.rsrp, sinr: status.sinr, rsrq: status.rsrq, quality: status.signalQuality, networkMode: status.networkMode)
            Divider()
            HStack {
                Label(
                    isLiveActivityRunning ? "Live Activity Running" : "Dynamic Island & Lock Screen",
                    systemImage: isLiveActivityRunning ? "waveform.circle.fill" : "platter.filled.top.iphone"
                )
                .font(DesignTokens.Typography.label)
                .foregroundStyle(isLiveActivityRunning ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkMuted)
                Spacer()
                CalmActionButton(
                    isLiveActivityRunning ? "Stop" : "Start Live",
                    role: isLiveActivityRunning ? .secondary : .primary,
                    fullWidth: false,
                    action: onToggleLiveActivity
                )
                .accessibilityIdentifier("dashboard.liveactivity.toggle")
            }
        }
    }

    private func rateColumn(_ title: String, icon: String, value: Double, color: Color, align: HorizontalAlignment, id: String) -> some View {
        VStack(alignment: align, spacing: 3) {
            Label(title, systemImage: icon).font(DesignTokens.Typography.label).foregroundStyle(color)
            Text(String(format: "%.1f Mbps", value))
                .font(DesignTokens.Typography.metricHero)
                .contentTransition(reduceMotion ? .identity : .numericText())
                .calmAnimation(.easeOut(duration: 0.18), value: value, reduceMotion: reduceMotion)
                .lineLimit(1).minimumScaleFactor(0.8).foregroundStyle(DesignTokens.Colors.inkPrimary)
                .accessibilityIdentifier(id)
        }
    }
}

private struct PowerThermalSummaryCard: View {
    let batteryPct: Int; let scTuisoc: Int; let enableSc: Bool
    let chargingState: ChargingState; let chargingWatts: Double; let routerWatts: Double?
    let paTempC: Double; let paSeverity: ThermalSeverity; let paLabel: String; let onOpen: () -> Void

    private var severityTone: PillTone {
        switch paSeverity {
        case .normal: .good
        case .elevated: .warn
        case .hot: .bad
        default: .neutral
        }
    }

    private var chargeBadge: (String, PillTone) {
        switch chargingState {
        case .charging: ("Charging", .good)
        case .capped: ("Capped", .accent)
        case .full: ("Full", .good)
        default: enableSc ? ("Battery Care", .neutral) : ("On Battery", .neutral)
        }
    }

    private var batteryFraction: Double {
        Double(min(max(batteryPct, 0), 100)) / 100.0
    }

    private var capFraction: Double {
        Double(min(max(scTuisoc, 50), 100)) / 100.0
    }

    private var batteryBarColor: Color {
        if chargingState == .charging || batteryPct >= 40 {
            return DesignTokens.Colors.emeraldHealthy
        }
        return batteryPct >= 20 ? DesignTokens.Colors.amberCaution : DesignTokens.Colors.crimsonDanger
    }

    var body: some View {
        let badge = chargeBadge
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                Label("Battery & Thermal Health", systemImage: chargingState == .charging ? "battery.100percent.bolt" : "battery.75percent")
                    .font(DesignTokens.Typography.sectionHeading)
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                Spacer()
                StatusPill(badge.0, tone: badge.1, showDot: true)
            }

            VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
                HStack(alignment: .firstTextBaseline) {
                    Text("\(min(max(batteryPct, 0), 100))%")
                        .font(DesignTokens.Typography.metricHero)
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    Spacer()
                    Text(enableSc ? "Desk Cap \(scTuisoc)%" : "Uncapped Charge")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }

                GeometryReader { geo in
                    let width = max(geo.size.width, 1)
                    ZStack(alignment: .leading) {
                        Capsule()
                            .fill(DesignTokens.Colors.slateRail)
                            .frame(height: 8)
                        Capsule()
                            .fill(batteryBarColor)
                            .frame(width: max(8, width * batteryFraction), height: 8)
                        if enableSc && scTuisoc < 100 {
                            Capsule()
                                .fill(DesignTokens.Colors.inkPrimary.opacity(0.65))
                                .frame(width: 2, height: 12)
                                .offset(x: max(0, min(width - 2, width * capFraction - 1)))
                        }
                    }
                    .frame(height: 12, alignment: .center)
                }
                .frame(height: 12)
                .accessibilityHidden(true)

                HStack(spacing: DesignTokens.Spacing.md) {
                    statColumn("Draw", value: routerWatts.map { String(format: "%.1f W", $0) } ?? "--")
                    Spacer()
                    statColumn("Charge", value: chargingState == .charging ? String(format: "+%.1f W", chargingWatts) : "0.0 W")
                    Spacer()
                    statColumn("Smart Cap", value: enableSc ? "\(scTuisoc)%" : "Off")
                }
            }

            Divider()

            Button(action: onOpen) {
                HStack(spacing: DesignTokens.Spacing.sm) {
                    Label(paLabel, systemImage: "flame")
                        .font(DesignTokens.Typography.body.weight(.medium))
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    Spacer()
                    Text(String(format: "%.1f°C", paTempC))
                        .font(DesignTokens.Typography.numericValue.weight(.semibold))
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    StatusPill(paSeverity.rawValue.capitalized, tone: severityTone, showDot: true)
                    Image(systemName: "chevron.right")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .accessibilityHidden(true)
                }
                .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Battery and Thermals, \(batteryPct) percent, \(paLabel) \(String(format: "%.1f", paTempC)) degrees")
        }
    }

    private func statColumn(_ label: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label)
                .font(DesignTokens.Typography.label)
                .foregroundStyle(DesignTokens.Colors.inkMuted)
            Text(value)
                .font(DesignTokens.Typography.numericValue.weight(.semibold))
                .foregroundStyle(DesignTokens.Colors.inkPrimary)
        }
    }
}

private struct TopClientsCard: View {
    let clients: [ConnectedClient]
    let onSeeAll: () -> Void

    var body: some View {
        CalmCard {
            HStack {
                Text("Connected Clients (\(clients.count))").font(DesignTokens.Typography.sectionHeading).foregroundStyle(DesignTokens.Colors.inkPrimary)
                Spacer()
                Button("See All", action: onSeeAll)
                    .font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.cobaltText)
                    .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget).contentShape(Rectangle())
            }
            if clients.isEmpty {
                Divider()
                CalmEmptyStateRow(icon: "laptopcomputer.and.iphone", message: "No connected clients detected.")
            } else {
                ForEach(Array(clients.prefix(3))) { client in
                    Divider()
                    HStack(spacing: DesignTokens.Spacing.sm) {
                        Image(systemName: ClientDeviceIcon.symbolName(category: client.category, icon: client.icon))
                            .foregroundStyle(DesignTokens.Colors.inkMuted).frame(width: 24).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(client.name).font(DesignTokens.Typography.body.weight(.medium)).foregroundStyle(DesignTokens.Colors.inkPrimary)
                            HStack(spacing: 4) {
                                Text(client.ip).font(DesignTokens.Typography.monoData)
                                Text("· \(connectionLabel(client.connection))").font(DesignTokens.Typography.label)
                            }
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                        }
                        Spacer()
                        if let rx = client.rxMbps, let tx = client.txMbps {
                            DualRateReadout(dlMbps: rx, ulMbps: tx)
                        } else if let rx = client.rxMbps {
                            Text(String(format: "↓ %.1f Mbps", rx)).font(DesignTokens.Typography.numericLabel).foregroundStyle(DesignTokens.Colors.skyDownloadText)
                        } else {
                            Text(client.connection == .usbRndis ? "USB Link" : "--").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                        }
                    }
                    .padding(.vertical, 2)
                }
            }
        }
    }

    private func connectionLabel(_ connection: ClientConnection) -> String {
        switch connection {
        case .wifi5g: "5 GHz Wi-Fi"
        case .wifi2g4: "2.4 GHz Wi-Fi"
        case .usbRndis: "USB RNDIS"
        default: connection.rawValue
        }
    }
}
