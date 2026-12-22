import SwiftUI

struct RfLiveDiagnosticsCard: View {
    let status: RouterStatus
    let diagnostics: RfDiagnosticsResponse
    let rfAuto: RfAutoResponse?
    let onOpenSignalFinder: () -> Void

    @State private var remainingRollbackS: Int?

    private var qualityTone: PillTone {
        switch status.signalQuality {
        case .strong: .good
        case .good: .accent
        case .fair: .warn
        case .weak: .bad
        default: .neutral
        }
    }

    private func autoStateTone(_ state: RfAutoState) -> PillTone {
        switch state {
        case .monitoring: .good
        case .sweeping: .accent
        case .healing, .rollbackPending, .pausedMobile, .pausedEsim: .warn
        case .disabled: .neutral
        default: .neutral
        }
    }

    var body: some View {
        CalmCard {
            HStack(alignment: .center, spacing: DesignTokens.Spacing.sm) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Cellular Signal")
                        .font(DesignTokens.Typography.sectionHeading)
                    Text("\(diagnostics.networkMode) · \(diagnostics.primaryBand)")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Spacer(minLength: 4)
                StatusPill(status.signalQuality.displayLabel, tone: qualityTone)
                    .accessibilityIdentifier("rf.score.pill")
            }

            if diagnostics.thermalThrottle.isThrottled {
                StatusBanner(
                    "Router is warm. Cellular speed is temporarily reduced to cool down.",
                    tone: .bad
                )
                .accessibilityIdentifier("rf.thermal.throttle.pill")
            }

            if let rfAuto, rfAuto.status.rollbackArmed {
                let secs = remainingRollbackS ?? rfAuto.status.rollbackDeadlineS ?? rfAuto.config.deadManRollbackS
                StatusBanner(
                    "Testing new signal settings · Reverting in \(secs)s if connection drops.",
                    tone: .warn
                )
            }

            SignalSpectrumGauge(
                rsrp: status.rsrp,
                sinr: status.sinr,
                rsrq: status.rsrq,
                quality: status.signalQuality,
                networkMode: diagnostics.networkMode
            )

            if let rfAuto {
                Divider()
                HStack(alignment: .center, spacing: DesignTokens.Spacing.sm) {
                    HStack(spacing: 4) {
                        Text("Automatic Optimization")
                            .font(DesignTokens.Typography.body)
                            .foregroundStyle(DesignTokens.Colors.inkPrimary)
                        CalmInfoHint(
                            "About Automatic Optimization",
                            text: "Runs quietly in the background to keep the strongest connection, recover dropped links, and undo any change that hurts signal. Customize in Advanced Radio Tools below."
                        )
                    }
                    Spacer(minLength: 4)
                    StatusPill(rfAuto.status.state.displayLabel, tone: autoStateTone(rfAuto.status.state))
                        .accessibilityIdentifier("rf.autopilot.state.pill")
                }
                .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
            }

            CalmActionButton("Signal Finder", systemImage: "scope", role: .secondary, action: onOpenSignalFinder)
                .accessibilityIdentifier("bands.signalfinder.open")
        }
        .task(id: "\(rfAuto?.status.rollbackArmed == true)-\(rfAuto?.status.rollbackDeadlineS ?? -1)") {
            guard let rfAuto, rfAuto.status.rollbackArmed, let initial = rfAuto.status.rollbackDeadlineS else {
                remainingRollbackS = nil
                return
            }
            remainingRollbackS = initial
            while !Task.isCancelled, let current = remainingRollbackS, current > 0 {
                try? await Task.sleep(for: .seconds(1))
                if !Task.isCancelled {
                    remainingRollbackS = max(0, current - 1)
                }
            }
        }
    }
}

struct RfLiveDiagnosticsDetailsView: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    let status: RouterStatus
    let diagnostics: RfDiagnosticsResponse
    let liveLteRsrp: Double?
    let liveNrRsrp: Double?

    private var effectiveScore: Int {
        status.rfScore ?? diagnostics.rfScore
    }

    private var effectiveCaBandwidthMhz: Double {
        status.caBandwidthMhz ?? diagnostics.caBandwidthMhz
    }

    private var effectiveEndcDeactivated: Bool {
        status.endcDeactivated ?? diagnostics.endcDeactivated
    }

    private var caCarriersText: String {
        guard !diagnostics.caCarriersMhz.isEmpty else {
            return effectiveCaBandwidthMhz > 0 ? String(format: "%.0f MHz", effectiveCaBandwidthMhz) : "Single Carrier"
        }
        let parts = diagnostics.caCarriersMhz.map { bw in
            bw.rounded() == bw ? String(format: "%.0f MHz", bw) : String(format: "%.1f MHz", bw)
        }
        return parts.joined(separator: " + ")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            if diagnostics.thermalThrottle.isThrottled || effectiveEndcDeactivated || diagnostics.nrRestricted {
                alertPillsRow
            }

            HStack(spacing: DesignTokens.Spacing.sm) {
                rfMetricPill("RF Score", value: "\(effectiveScore)/100")
                rfMetricPill("CA Width", value: String(format: "%.0f MHz", effectiveCaBandwidthMhz))
                if let rtt = diagnostics.rttMs {
                    rfMetricPill("RTT", value: "\(rtt) ms")
                } else if let lce = diagnostics.lceKbps {
                    rfMetricPill("LCE", value: String(format: "%.1f Mbps", Double(lce) / 1000.0))
                } else {
                    rfMetricPill("RSSI", value: String(format: "%.0f dBm", status.rssi))
                }
            }

            VStack(alignment: .leading, spacing: 2) {
                Text(diagnostics.caSummary.isEmpty ? diagnostics.primaryBand : diagnostics.caSummary)
                    .font(DesignTokens.Typography.numericValue)
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                Text(diagnostics.caActive ? "CA Active · \(caCarriersText)" : "CA Standby · \(caCarriersText)")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }

            Divider()

            dualLegSection

            Divider()

            servingMetadataSection
        }
    }

    private var alertPillsRow: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                if diagnostics.thermalThrottle.isThrottled {
                    StatusPill("Thermal Throttle", tone: .bad)
                }
                if effectiveEndcDeactivated {
                    StatusPill("EN-DC Paused", tone: .warn)
                }
                if diagnostics.nrRestricted {
                    StatusPill("NR Restricted", tone: .warn)
                }
            }
            if diagnostics.thermalThrottle.isThrottled, !diagnostics.thermalThrottle.activeReasons.isEmpty {
                Text(diagnostics.thermalThrottle.activeReasons.joined(separator: " · "))
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.crimsonDanger)
            }
        }
    }

    private func rfMetricPill(_ label: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            Text(value).font(DesignTokens.Typography.numericValue).foregroundStyle(DesignTokens.Colors.inkPrimary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }

    private var dualLegSection: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
            Text("Dual-Leg Radio Readout")
                .font(DesignTokens.Typography.label)
                .foregroundStyle(DesignTokens.Colors.inkMuted)

            let lteTile = radioLegTile(
                title: "LTE Anchor",
                band: diagnostics.lteAnchor?.band,
                rsrp: liveLteRsrp ?? diagnostics.lteAnchor?.rsrp,
                sinr: diagnostics.lteAnchor?.sinr,
                rsrq: diagnostics.lteAnchor?.rsrq,
                rssi: diagnostics.lteAnchor?.rssi,
                inactiveText: "No LTE anchor"
            )
            let nrTile = radioLegTile(
                title: "5G NR SCG",
                band: diagnostics.nrLeg?.band,
                rsrp: liveNrRsrp ?? diagnostics.nrLeg?.rsrp,
                sinr: diagnostics.nrLeg?.sinr,
                rsrq: diagnostics.nrLeg?.rsrq,
                rssi: diagnostics.nrLeg?.rssi,
                inactiveText: diagnostics.thermalThrottle.scgOff ? "SCG off (thermal)" : (effectiveEndcDeactivated ? "EN-DC paused" : "No NR leg")
            )

            if dynamicTypeSize.isAccessibilitySize {
                VStack(spacing: DesignTokens.Spacing.sm) { lteTile; nrTile }
            } else {
                HStack(alignment: .top, spacing: DesignTokens.Spacing.sm) { lteTile; nrTile }
            }
        }
    }

    private func radioLegTile(
        title: String,
        band: String?,
        rsrp: Double?,
        sinr: Double?,
        rsrq: Double?,
        rssi: Double?,
        inactiveText: String
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(title).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                Spacer(minLength: 4)
                if let band, !band.isEmpty {
                    Text(band)
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.cobaltText)
                }
            }
            if let rsrp {
                let quality = SignalQuality.from(rsrp: rsrp)
                Text(String(format: "%.1f dBm", rsrp))
                    .font(DesignTokens.Typography.numericValue)
                    .foregroundStyle(DesignTokens.Colors.color(for: quality).foreground)
                HStack(spacing: 8) {
                    if let sinr { Text(String(format: "SINR %.1f", sinr)) }
                    if let rsrq { Text(String(format: "RSRQ %.1f", rsrq)) }
                }
                .font(DesignTokens.Typography.numericLabel)
                .foregroundStyle(DesignTokens.Colors.inkMuted)
                if let rssi {
                    Text(String(format: "RSSI %.1f dBm", rssi))
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            } else {
                Text(inactiveText)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }

    private var servingMetadataSection: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let pci = diagnostics.servingPci, let arfcn = diagnostics.servingArfcn {
                KeyValueRow("Serving Cell", value: "PCI \(pci) · ARFCN \(arfcn)", style: .numeric)
            }
            if let caSwitch = diagnostics.caSwitchEnabled {
                KeyValueRow("CA Switch", value: caSwitch ? "Enabled" : "Disabled")
            }
            if let lce = diagnostics.lceKbps {
                KeyValueRow("Link Capacity Est.", value: String(format: "%.1f Mbps", Double(lce) / 1000.0), style: .numeric)
            }
        }
    }
}
