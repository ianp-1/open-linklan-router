import SwiftUI

struct SignalFinderSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .largeTitle) private var heroRsrpSize: CGFloat = 46

    @Bindable var session: AppSession
    let initialDiagnostics: RfDiagnosticsResponse

    @State private var diagnostics: RfDiagnosticsResponse
    @State private var tracker = SignalFinderPeakTracker()
    @State private var cadenceHz = 2
    @State private var remainingS = 0
    @State private var isActive = false
    @State private var errorMessage: String?

    init(session: AppSession, initialDiagnostics: RfDiagnosticsResponse) {
        self.session = session
        self.initialDiagnostics = initialDiagnostics
        self._diagnostics = State(initialValue: initialDiagnostics)
    }

    private var liveRsrp: Double { session.status.rsrp }
    private var liveSinr: Double { session.status.sinr }
    private var liveRsrq: Double { session.status.rsrq }
    private var liveScore: Int { session.status.rfScore ?? diagnostics.rfScore }
    private var liveQuality: SignalQuality { SignalQuality.from(rsrp: liveRsrp) }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: DesignTokens.Spacing.md) {
                    if let errorMessage {
                        ErrorBanner(errorMessage, onDismiss: { self.errorMessage = nil })
                    }

                    heroGaugeCard
                    secondaryMetricsCard
                    dualLegMiniCard

                    HStack(spacing: DesignTokens.Spacing.sm) {
                        CalmActionButton("Reset Peak", systemImage: "arrow.counterclockwise", role: .secondary) {
                            tracker.reset()
                            tracker.record(rsrp: liveRsrp, sinr: liveSinr, rfScore: liveScore)
                        }
                        .accessibilityIdentifier("signalfinder.reset")

                        CalmActionButton("Extend Session", systemImage: "timer", role: .primary) {
                            Task { await activateSignalFinder() }
                        }
                        .accessibilityIdentifier("signalfinder.extend")
                    }
                }
                .padding(DesignTokens.Spacing.md)
            }
            .background(DesignTokens.Colors.porcelainGround)
            .navigationTitle("Signal Finder")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    StatusPill(
                        isActive ? "\(cadenceHz) Hz · \(remainingS)s" : "Paused",
                        tone: isActive ? .accent : .neutral
                    )
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { dismiss() }
                        .font(DesignTokens.Typography.body.weight(.semibold))
                }
            }
        }
        .task {
            tracker.record(rsrp: liveRsrp, sinr: liveSinr, rfScore: liveScore)
            await activateSignalFinder()
            await runRefreshLoop()
        }
        .onChange(of: session.status.timestamp) { _, _ in
            tracker.record(rsrp: liveRsrp, sinr: liveSinr, rfScore: liveScore)
        }
        .onDisappear {
            let client = session.client
            Task {
                _ = try? await client.setSignalFinder(enabled: false, durationS: nil)
            }
        }
    }

    private var heroGaugeCard: some View {
        let qualityColors = DesignTokens.Colors.color(for: liveQuality)
        let currentProgress = SignalQuality.normalizedProgress(rsrp: liveRsrp)
        let peakProgress = tracker.peakRsrp.map { SignalQuality.normalizedProgress(rsrp: $0) }
        let delta = tracker.rsrpDelta(current: liveRsrp)

        return CalmCard {
            HStack {
                Text("Live RSRP").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                Spacer()
                StatusPill(liveQuality.displayLabel, tone: toneForQuality(liveQuality))
            }

            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(String(format: "%.1f", liveRsrp))
                    .font(.system(size: heroRsrpSize, weight: .bold, design: .rounded).monospacedDigit())
                    .foregroundStyle(qualityColors.foreground)
                Text("dBm")
                    .font(DesignTokens.Typography.sectionHeading)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                Spacer()
                VStack(alignment: .trailing, spacing: 2) {
                    Text("RF Score").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                    Text("\(liveScore)/100")
                        .font(DesignTokens.Typography.metricHero)
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                }
            }
            .accessibilityElement(children: .combine)

            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule()
                        .fill(
                            LinearGradient(
                                colors: [
                                    DesignTokens.Colors.crimsonDanger,
                                    DesignTokens.Colors.amberCaution,
                                    DesignTokens.Colors.emeraldHealthy,
                                ],
                                startPoint: .leading,
                                endPoint: .trailing
                            )
                        )
                        .frame(height: 12)

                    if let peakProgress {
                        RoundedRectangle(cornerRadius: 2, style: .continuous)
                            .fill(DesignTokens.Colors.inkPrimary)
                            .frame(width: 3, height: 22)
                            .offset(x: max(0, min(geo.size.width - 3, (geo.size.width - 3) * peakProgress)))
                    }

                    Circle()
                        .fill(DesignTokens.Colors.cardSurface)
                        .frame(width: 20, height: 20)
                        .overlay(Circle().strokeBorder(DesignTokens.Colors.inkPrimary, lineWidth: 2.5))
                        .offset(x: max(0, min(geo.size.width - 20, (geo.size.width - 20) * currentProgress)))
                        .calmAnimation(.spring(response: 0.25, dampingFraction: 0.85), value: currentProgress, reduceMotion: reduceMotion)
                }
            }
            .frame(height: 24)

            HStack {
                if let peak = tracker.peakRsrp {
                    Text(String(format: "Peak-Hold %.1f dBm", peak))
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                }
                Spacer()
                Text(deltaLabel(delta))
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(deltaColor(delta))
            }
            .accessibilityElement(children: .combine)
        }
    }

    private var secondaryMetricsCard: some View {
        CalmCard {
            Text("Signal Quality Breakdown").font(DesignTokens.Typography.sectionHeading)
            HStack(spacing: DesignTokens.Spacing.sm) {
                metricBox(
                    title: "SINR",
                    value: String(format: "%.1f dB", liveSinr),
                    subtext: tracker.peakSinr.map { String(format: "Peak %.1f dB", $0) }
                )
                metricBox(
                    title: "RSRQ",
                    value: String(format: "%.1f dB", liveRsrq),
                    subtext: String(format: "RSSI %.0f dBm", session.status.rssi)
                )
                metricBox(
                    title: "RF Score",
                    value: "\(liveScore)",
                    subtext: tracker.peakScore.map { "Peak \($0)" }
                )
            }
            KeyValueRow("Active Band", value: diagnostics.caSummary.isEmpty ? session.status.primaryBand : diagnostics.caSummary, style: .numeric)
        }
    }

    private var dualLegMiniCard: some View {
        CalmCard {
            HStack(spacing: 4) {
                Text("Dual-Leg Positioning Guide").font(DesignTokens.Typography.sectionHeading)
                CalmInfoHint(
                    "Positioning Tips",
                    text: "Move the router slowly near windows or higher shelves. Watch the Peak-Hold tick to lock onto the strongest spot."
                )
            }
            KeyValueRow(
                "LTE Anchor",
                value: formattedLeg(
                    band: diagnostics.lteAnchor?.band,
                    rsrp: session.telemetryStore.latestLteRsrp ?? diagnostics.lteAnchor?.rsrp
                ),
                style: .numeric
            )
            KeyValueRow(
                "5G NR Leg",
                value: formattedLeg(
                    band: diagnostics.nrLeg?.band,
                    rsrp: session.telemetryStore.latestNrRsrp ?? diagnostics.nrLeg?.rsrp
                ),
                style: .numeric
            )
        }
    }

    private func metricBox(title: String, value: String, subtext: String?) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            Text(value).font(DesignTokens.Typography.numericValue).foregroundStyle(DesignTokens.Colors.inkPrimary)
            if let subtext {
                Text(subtext).font(DesignTokens.Typography.numericLabel).foregroundStyle(DesignTokens.Colors.inkMuted)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }

    private func formattedLeg(band: String?, rsrp: Double?) -> String {
        guard let rsrp else { return "Inactive" }
        if let band, !band.isEmpty {
            return String(format: "%@ · %.1f dBm", band, rsrp)
        }
        return String(format: "%.1f dBm", rsrp)
    }

    private func deltaLabel(_ delta: Double?) -> String {
        guard let delta else { return "Sampling..." }
        if delta >= -0.2 { return "At Peak" }
        return String(format: "%.1f dB vs Peak", delta)
    }

    private func deltaColor(_ delta: Double?) -> Color {
        guard let delta else { return DesignTokens.Colors.inkMuted }
        if delta >= -0.2 { return DesignTokens.Colors.emeraldHealthy }
        if delta >= -3.0 { return DesignTokens.Colors.amberCaution }
        return DesignTokens.Colors.crimsonDanger
    }

    private func toneForQuality(_ quality: SignalQuality) -> PillTone {
        switch quality {
        case .strong: .good
        case .good: .accent
        case .fair: .warn
        case .weak: .bad
        default: .neutral
        }
    }

    private func activateSignalFinder() async {
        do {
            let resp = try await session.client.setSignalFinder(enabled: true, durationS: nil)
            isActive = resp.active
            remainingS = resp.expiresS
            cadenceHz = max(1, resp.cadenceHz)
            errorMessage = nil
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }

    private func runRefreshLoop() async {
        while !Task.isCancelled {
            try? await Task.sleep(for: .seconds(1))
            guard !Task.isCancelled else { break }
            if remainingS > 0 {
                remainingS -= 1
            } else {
                isActive = false
            }
            if let latest = try? await session.client.fetchRfDiagnostics(forceRefresh: true) {
                diagnostics = latest
                tracker.record(rsrp: liveRsrp, sinr: liveSinr, rfScore: latest.rfScore)
            } else {
                tracker.record(rsrp: liveRsrp, sinr: liveSinr, rfScore: liveScore)
            }
        }
    }
}
