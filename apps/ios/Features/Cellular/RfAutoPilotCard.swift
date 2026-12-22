import SwiftUI

struct RfAutoPilotCard: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    let rfAuto: RfAutoResponse
    let isWorking: Bool
    let onUpdateConfig: (RfAutoConfig) -> Void
    let onSelectPreset: (RfPreset) -> Void
    let onTriggerSweep: () -> Void
    let onClearRfMap: () -> Void

    @State private var confirmClearMap = false

    private var config: RfAutoConfig { rfAuto.config }
    private var status: RfAutoStatus { rfAuto.status }

    var body: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            CalmHintToggleRow(
                "Automatic Signal Optimization",
                hint: "Recommended on. Automatically tunes bands, recovers stalls, and reverts unsafe changes.",
                isOn: Binding(
                    get: { config.enabled },
                    set: { enabled in
                        var next = config
                        next.enabled = enabled
                        onUpdateConfig(next)
                    }
                ),
                disabled: isWorking
            )
            .accessibilityIdentifier("rf.autopilot.toggle")

            presetPickerSection

            actionButtonsSection

            Divider()

            subTogglesSection

            Divider()

            statusSummarySection

            if !status.recentEvents.isEmpty {
                Divider()
                recentActivitySection
            }
        }
        .alert("Reset Learned Towers?", isPresented: $confirmClearMap) {
            Button("Reset", role: .destructive) { onClearRfMap() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Removes all \(status.rfMapEntries) saved tower profiles. The router will re-learn the best bands automatically.")
        }
    }

    private var presetPickerSection: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
            HStack(spacing: 4) {
                Text("Signal Priority")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                CalmInfoHint("About Signal Priority", text: status.activePreset.shortDescription)
            }
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 8), GridItem(.flexible(), spacing: 8)], spacing: 8) {
                ForEach(RfPreset.allKnown, id: \.rawValue) { preset in
                    let isSelected = status.activePreset == preset
                    let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)
                    Button {
                        if !isSelected { onSelectPreset(preset) }
                    } label: {
                        Text(preset.displayLabel)
                            .font(DesignTokens.Typography.label.weight(isSelected ? .semibold : .medium))
                            .foregroundStyle(isSelected ? Color.white : DesignTokens.Colors.inkPrimary)
                            .lineLimit(1)
                            .minimumScaleFactor(0.85)
                            .frame(maxWidth: .infinity, minHeight: DesignTokens.Spacing.minTouchTarget)
                            .padding(.horizontal, 8)
                            .background(isSelected ? DesignTokens.Colors.cobaltAction : DesignTokens.Colors.porcelainGround, in: shape)
                            .overlay(shape.strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: isSelected ? 0 : 1))
                            .contentShape(shape)
                    }
                    .buttonStyle(CalmPressButtonStyle())
                    .disabled(isWorking)
                    .accessibilityIdentifier("rf.preset.\(preset.rawValue)")
                    .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                }
            }
        }
    }

    @ViewBuilder
    private var actionButtonsSection: some View {
        let reoptimizeButton = CalmActionButton("Re-optimize Now", role: .primary) {
            onTriggerSweep()
        }
        .disabled(isWorking || !config.enabled)
        .accessibilityIdentifier("rf.sweep.button")

        let resetButton = CalmActionButton("Reset Learned Towers", role: .secondary) {
            confirmClearMap = true
        }
        .disabled(isWorking || status.rfMapEntries == 0)
        .accessibilityIdentifier("rf.map.clear")

        if dynamicTypeSize.isAccessibilitySize {
            VStack(spacing: DesignTokens.Spacing.sm) {
                reoptimizeButton
                resetButton
            }
        } else {
            HStack(spacing: DesignTokens.Spacing.sm) {
                reoptimizeButton
                resetButton
            }
        }
    }

    private var subTogglesSection: some View {
        VStack(alignment: .leading, spacing: 2) {
            CalmHintToggleRow(
                "Background Band Tuning",
                hint: "Tests alternate bands while traffic is quiet and keeps changes only when signal clearly improves.",
                isOn: subToggleBinding(\.autoBandSweep),
                disabled: isWorking || !config.enabled
            )
            CalmHintToggleRow(
                "Automatic Drop Recovery",
                hint: "Detects stalled cellular links and recovers them automatically, starting with light resets first.",
                isOn: subToggleBinding(\.autoSelfHeal),
                disabled: isWorking || !config.enabled
            )
            CalmHintToggleRow(
                "Multi-Band Speed Boost",
                hint: "Checks carrier aggregation health in the background and re-enables multi-band speeds if turned off.",
                isOn: subToggleBinding(\.autoCaVerify),
                disabled: isWorking || !config.enabled
            )
            CalmHintToggleRow(
                "Remember Best Towers",
                hint: "Saves the best band settings for up to 64 nearby towers locally on the router for 14 days.",
                isOn: subToggleBinding(\.rfMapEnabled),
                disabled: isWorking || !config.enabled
            )
        }
    }

    private func subToggleBinding(_ keyPath: WritableKeyPath<RfAutoConfig, Bool>) -> Binding<Bool> {
        Binding(
            get: { config[keyPath: keyPath] },
            set: { value in
                var next = config
                next[keyPath: keyPath] = value
                onUpdateConfig(next)
            }
        )
    }

    private var statusSummarySection: some View {
        VStack(alignment: .leading, spacing: 2) {
            KeyValueRow("Movement", value: status.mobilityState.displayLabel)
            KeyValueRow(
                "Recovery",
                value: "Stage \(status.selfHealStage) · \(status.cfunResets1h)/3 resets (1h)",
                style: .numeric
            )
            KeyValueRow(
                "Learned Towers",
                value: learnedTowersSummary,
                style: .numeric
            )
            if let lastAction = status.lastAction, !lastAction.isEmpty {
                KeyValueRow("Last Action", value: lastAction)
            }
            if let owner = status.arbitratorOwner, !owner.isEmpty {
                KeyValueRow("Control Lock", value: owner)
            }
        }
    }

    private var recentActivitySection: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("Recent Activity")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                Spacer()
                Text("\(status.recentEvents.count) event\(status.recentEvents.count == 1 ? "" : "s")")
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }
            ForEach(status.recentEvents.prefix(8)) { event in
                VStack(alignment: .leading, spacing: 2) {
                    HStack {
                        Text(event.kind.replacingOccurrences(of: "_", with: " ").capitalized)
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.inkPrimary)
                        Spacer()
                        Text(event.timestamp.formatted(date: .omitted, time: .shortened))
                            .font(DesignTokens.Typography.numericLabel)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                    Text(event.detail)
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                .padding(.vertical, 2)
            }
        }
    }

    private var learnedTowersSummary: String {
        let countText = "\(status.rfMapEntries) tower\(status.rfMapEntries == 1 ? "" : "s")"
        if let prefix = status.currentTowerHashPrefix, !prefix.isEmpty {
            return "\(countText) · #\(prefix)"
        }
        return countText
    }
}
