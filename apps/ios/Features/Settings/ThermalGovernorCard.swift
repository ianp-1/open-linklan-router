import SwiftUI

struct ThermalMitigationBadge: Equatable, Sendable {
    let label: String
    let tone: PillTone
}

struct ThermalGovernorCard: View {
    let governor: ThermalGovernorResponse
    var charging: PowerChargingStatus? = nil
    let isWorking: Bool
    let onSelectProfile: (PowerProfile) -> Void

    private var stageTone: PillTone {
        switch governor.stage {
        case .normal: .good
        case .stage1: .warn
        case .stage2, .stage3: .bad
        default: .neutral
        }
    }

    static func mitigationBadges(
        governor: ThermalGovernorResponse,
        charging: PowerChargingStatus?
    ) -> [ThermalMitigationBadge] {
        var list: [ThermalMitigationBadge] = []
        let showChargingPaused = governor.chargingPaused
            && charging?.chargingState != .charging
            && charging?.chargingState != .discharging
        let showThermalChargeCap = !showChargingPaused
            && governor.stage != .normal
            && charging?.chargingState == .charging
            && (charging?.thermalCapActive ?? (charging?.enableSc == true && (charging?.scTuisoc ?? 100) <= 50))

        if showChargingPaused {
            list.append(ThermalMitigationBadge(label: "Charging Paused", tone: .warn))
        } else if showThermalChargeCap {
            list.append(ThermalMitigationBadge(label: "Charge Cap 50%", tone: .warn))
        }
        if governor.nrScgShed { list.append(ThermalMitigationBadge(label: "5G NR Shed", tone: .bad)) }
        if governor.lcdDimmed { list.append(ThermalMitigationBadge(label: "LCD Dimmed", tone: .warn)) }
        return list
    }

    private var activeMitigations: [ThermalMitigationBadge] {
        Self.mitigationBadges(governor: governor, charging: charging)
    }

    var body: some View {
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmIconBadge(
                    systemImage: "thermometer.snowflake",
                    fg: stageTone.colors.fg,
                    bg: stageTone.colors.bg,
                    size: 34
                )
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 4) {
                        Text("Thermal Governor").font(DesignTokens.Typography.sectionHeading)
                        CalmInfoHint(
                            "About Thermal Governor",
                            text: "\(governor.configuredProfile.shortDescription) Dynamically scales CPU ceilings, pauses charging, and sheds 5G NR under high chassis temperature while respecting eSIM operations."
                        )
                    }
                    Text("Configured: \(governor.configuredProfile.displayLabel) · Active: \(governor.effectiveProfile.displayLabel)")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Spacer(minLength: 8)
                if isWorking { ProgressView().controlSize(.small) }
                StatusPill(governor.stage.shortLabel, tone: stageTone)
            }

            if let reason = governor.triggerReason, !reason.isEmpty {
                StatusBanner(reason, tone: stageTone == .good ? .neutral : stageTone)
            }

            VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
                Text("Power & Cooling Profile")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                Picker("Power Profile", selection: Binding(
                    get: { governor.configuredProfile },
                    set: { next in
                        if next != governor.configuredProfile {
                            onSelectProfile(next)
                        }
                    }
                )) {
                    ForEach(PowerProfile.allKnown, id: \.self) { profile in
                        Text(profile.displayLabel).tag(profile)
                    }
                }
                .pickerStyle(.segmented)
                .disabled(isWorking)
                .accessibilityIdentifier("thermal.governor.profilePicker")
            }

            if !activeMitigations.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: DesignTokens.Spacing.xs) {
                        ForEach(activeMitigations, id: \.label) { item in
                            StatusPill(item.label, tone: item.tone)
                        }
                    }
                }
            }

            KeyValueRow("Cooldown Stage", value: governor.stage.displayLabel)
            KeyValueRow("CPU Cap (LITTLE / BIG)", value: cpuCapsSummary, style: .numeric)
            KeyValueRow("5G NR SCG Shed", value: governor.nrScgShed ? "Active (LTE Fallback)" : "Normal")

            if governor.stage != .normal && governor.cooldownDwellRequiredS > 0 {
                let progress = min(1.0, Double(governor.cooldownDwellElapsedS) / Double(governor.cooldownDwellRequiredS))
                VStack(alignment: .leading, spacing: 4) {
                    KeyValueRow(
                        "Cooldown Dwell",
                        value: "\(governor.cooldownDwellElapsedS)s / \(governor.cooldownDwellRequiredS)s",
                        style: .numeric
                    )
                    ProgressView(value: progress)
                        .tint(DesignTokens.Colors.cobaltAction)
                }
            }

            CalmDisclosureSection("CPU Clusters & Modem Thermal Telemetry") {
                KeyValueRow("LITTLE Cluster (cur / max)", value: governor.littleCluster.summaryMhz, style: .numeric)
                KeyValueRow("BIG Cluster (cur / max)", value: governor.bigCluster.summaryMhz, style: .numeric)
                if let ppm = governor.ppmThermalCurPowerMw {
                    KeyValueRow("PPM Power Budget", value: "\(ppm) mW", style: .numeric)
                }
                KeyValueRow(
                    "Modem Thermal Throttle",
                    value: governor.clmutt.isThrottled ? governor.clmutt.activeReasons.joined(separator: ", ") : "Clear"
                )
            }
        }
        .accessibilityIdentifier("thermal.governor.card")
    }

    private var cpuCapsSummary: String {
        let little = governor.cpuCaps.littleMaxKhz.map { "\($0 / 1000) MHz" } ?? "Uncapped"
        let big = governor.cpuCaps.bigMaxKhz.map { "\($0 / 1000) MHz" } ?? "Uncapped"
        return "\(little) / \(big)"
    }
}
