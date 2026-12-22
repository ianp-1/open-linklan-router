import SwiftUI

struct DebloatView: View {
    @Bindable var session: AppSession

    private var status: DebloatStatus? {
        get { session.featureCache.debloat }
        nonmutating set { session.featureCache.debloat = newValue }
    }
    @State private var pendingWarningTarget: DebloatTarget?
    @State private var pendingWarningDisabled = false
    @State private var confirmTier2 = false
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isWorking = false

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await loadDebloat() } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await loadDebloat() }
        ) {
            if let status {
                CalmCard {
                    HStack {
                        HStack(spacing: 4) {
                            Text("Background Services Cleanup").font(DesignTokens.Typography.sectionHeading)
                            CalmInfoHint("About Background Cleanup", text: "Pauses unused factory background apps to free memory and battery. Changes are fully reversible.")
                        }
                        Spacer()
                        if isWorking { ProgressView().controlSize(.small) }
                        StatusPill(String(format: "%.1f MB freed", status.reclaimedPssMb), tone: .good)
                    }

                    ForEach(status.presets) { preset in
                        Divider()
                        Toggle(isOn: Binding(
                            get: { preset.enabled },
                            set: { next in
                                if preset.tier == 2 && next { confirmTier2 = true }
                                else { Task { await setPreset(tier: preset.tier, enabled: next) } }
                            }
                        )) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("\(preset.name) (~\(Int(preset.estimatedPssMb)) MB RAM)").font(DesignTokens.Typography.body.weight(.semibold))
                                Text(preset.description).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                        }
                        .calmToggle().disabled(isWorking)
                    }

                    if !status.targets.isEmpty {
                        CalmDisclosureSection("Advanced: Individual Services (\(status.targets.count))") {
                            ForEach(status.targets) { target in
                                Toggle(isOn: Binding(
                                    get: { target.disabled },
                                    set: { next in
                                        if next, target.warning != nil { pendingWarningTarget = target; pendingWarningDisabled = next }
                                        else { Task { await toggleTarget(target.id, disabled: next) } }
                                    }
                                )) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text("\(target.title) · Tier \(target.tier)").font(DesignTokens.Typography.body.weight(.medium))
                                        HStack(spacing: 4) {
                                            Text(target.id).font(DesignTokens.Typography.monoData)
                                            Text(String(format: "· %.1f MB RAM", target.pssMb)).font(DesignTokens.Typography.numericLabel)
                                        }
                                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                                    }
                                }
                                .calmToggle().disabled(isWorking)
                            }
                        }
                    }
                }
            } else {
                CalmLoadingCard(title: "Background Services Cleanup")
            }
        }
        .navigationTitle("System Cleanup")
        .navigationBarTitleDisplayMode(.inline)
        .task(id: session.reloadGeneration) { await loadDebloat() }
        .alert("Pause Stock Screen & eSIM App?", isPresented: $confirmTier2) {
            Button("Enable Tier 2", role: .destructive) { Task { await setPreset(tier: 2, enabled: true) } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Pauses built-in factory display and carrier helper apps so open-linklan manages the screen and eSIM directly.")
        }
        .alert("Confirm Target Side Effect", isPresented: Binding(get: { pendingWarningTarget != nil }, set: { if !$0 { pendingWarningTarget = nil } })) {
            Button("Confirm", role: .destructive) {
                if let target = pendingWarningTarget {
                    let next = pendingWarningDisabled
                    pendingWarningTarget = nil
                    Task { await toggleTarget(target.id, disabled: next) }
                }
            }
            Button("Cancel", role: .cancel) { pendingWarningTarget = nil }
        } message: {
            Text(pendingWarningTarget?.warning ?? "")
        }
        .sensoryFeedback(.warning, trigger: confirmTier2 || pendingWarningTarget != nil)
    }

    private func loadDebloat() async {
        await performAction(onError: { errorMessage = $0 }) { status = try await session.client.fetchDebloat() }
    }

    private func setPreset(tier: Int, enabled: Bool) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            status = try await session.client.updateDebloat(DebloatUpdateRequest(tier1Enabled: tier == 1 ? enabled : nil, tier2Enabled: tier == 2 ? enabled : nil))
            statusBanner = "Tier \(tier) preset \(enabled ? "enabled" : "restored")"
        }
    }

    private func toggleTarget(_ id: String, disabled: Bool) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            status = try await session.client.updateDebloat(DebloatUpdateRequest(targetId: id, disabled: disabled))
            statusBanner = "\(id) \(disabled ? "suspended" : "restored")"
        }
    }
}
