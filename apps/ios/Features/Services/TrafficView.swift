import SwiftUI

struct TrafficView: View {
    @Bindable var session: AppSession

    private var summary: TrafficSummary? {
        get { session.featureCache.traffic }
        nonmutating set { session.featureCache.traffic = newValue }
    }
    @State private var dailyLimitGb = ""
    @State private var monthlyLimitGb = ""
    @State private var billingDay = 1
    @State private var enforceCap = false
    @State private var resetScopeToConfirm: TrafficResetScope?
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isWorking = false
    @State private var dataplaneRefreshNonce = 0
    @State private var didHydrateDraft = false

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { dataplaneRefreshNonce += 1; await loadTraffic() } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: {
                dataplaneRefreshNonce += 1
                await loadTraffic()
            },
            dismissKeyboard: true
        ) {
            if let summary {
                CalmCard {
                    HStack {
                        Text("Cellular Data Quotas").font(DesignTokens.Typography.sectionHeading)
                        Spacer()
                        if summary.cellularQuota.capEnforcedActive == true {
                            StatusPill("Cap Active", tone: .bad)
                        } else if summary.cellularQuota.enforceCap == true {
                            StatusPill("Enforced", tone: .warn)
                        }
                    }
                    quotaRow("Daily Usage", used: summary.cellularQuota.dailyUsedBytes, limit: summary.cellularQuota.dailyLimitBytes)
                    quotaRow("Monthly Usage", used: summary.cellularQuota.monthlyUsedBytes, limit: summary.cellularQuota.monthlyLimitBytes)
                    KeyValueRow("Billing Day", value: "Day \(summary.cellularQuota.billingDay)", style: .numeric)

                    CalmDisclosureSection("Edit Quota Limits & Enforcement") {
                        CalmLabeledField("Daily Limit (GB, 0 = unlimited)", placeholder: "0", text: $dailyLimitGb, keyboard: .decimalPad)
                        CalmLabeledField("Monthly Limit (GB, 0 = unlimited)", placeholder: "0", text: $monthlyLimitGb, keyboard: .decimalPad)
                        Stepper("Billing Day: \(billingDay)", value: $billingDay, in: 1...28)
                            .font(DesignTokens.Typography.body)
                        CalmHintToggleRow(
                            "Enforce Hard Data Cap",
                            hint: "When enabled, reaching the daily or monthly quota pauses cellular forwarding.",
                            isOn: $enforceCap
                        )
                        CalmActionButton("Save Quota Settings", role: .primary) {
                            Task { await saveQuota() }
                        }
                        .disabled(isWorking)
                        .accessibilityIdentifier("traffic.quota.save")
                    }

                    Divider()
                    Text("Reset Counters").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                    HStack(spacing: DesignTokens.Spacing.xs) {
                        ForEach(TrafficResetScope.allCases) { scope in
                            CalmActionButton(scope.displayLabel, role: scope == .all ? .destructive : .secondary) {
                                resetScopeToConfirm = scope
                            }
                            .disabled(isWorking)
                            .accessibilityIdentifier("traffic.reset.\(scope.rawValue)")
                        }
                    }
                }

                CalmCard {
                    Text("Interface Counters").font(DesignTokens.Typography.sectionHeading)
                    if summary.interfaces.isEmpty {
                        Divider()
                        CalmEmptyStateRow(icon: "chart.bar", message: "No active network interfaces reported.")
                    } else {
                        ForEach(summary.interfaces) { iface in
                            Divider()
                            VStack(alignment: .leading, spacing: 4) {
                                HStack {
                                    HStack(spacing: 4) {
                                        Text(iface.interfaceName).font(DesignTokens.Typography.monoData)
                                        Text("· \(iface.role)").font(DesignTokens.Typography.body.weight(.semibold))
                                    }
                                    Spacer()
                                    DualRateReadout(dlMbps: iface.rxMbps, ulMbps: iface.txMbps)
                                }
                                HStack {
                                    Text("RX \(Formatters.bytes(iface.rxBytes)) (\(iface.rxPackets) pkts)").foregroundStyle(DesignTokens.Colors.skyDownloadText)
                                    Spacer()
                                    Text("TX \(Formatters.bytes(iface.txBytes))").foregroundStyle(DesignTokens.Colors.violetUploadText)
                                }
                                .font(DesignTokens.Typography.numericLabel)
                            }
                        }
                    }
                }
            } else {
                CalmLoadingCard(title: "Traffic & Quotas")
            }

            DataplaneQoSSection(
                session: session,
                statusBanner: $statusBanner,
                errorMessage: $errorMessage,
                refreshTrigger: session.reloadGeneration,
                manualRefreshNonce: dataplaneRefreshNonce
            )
        }
        .onAppear {
            if !didHydrateDraft, let summary {
                syncDraft(from: summary.cellularQuota)
            }
        }
        .task(id: session.reloadGeneration) { await loadTraffic() }
        .alert(
            "Reset \(resetScopeToConfirm?.displayLabel ?? "") Traffic Counters?",
            isPresented: Binding(get: { resetScopeToConfirm != nil }, set: { if !$0 { resetScopeToConfirm = nil } })
        ) {
            Button("Reset", role: .destructive) {
                if let scope = resetScopeToConfirm {
                    resetScopeToConfirm = nil
                    Task { await resetTraffic(scope) }
                }
            }
            Button("Cancel", role: .cancel) { resetScopeToConfirm = nil }
        } message: {
            Text("Clears the selected router traffic counters and releases any active cap lock.")
        }
    }

    private func quotaRow(_ label: String, used: Int64, limit: Int64?) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(label).font(DesignTokens.Typography.body)
                Spacer()
                Text(limit.flatMap { $0 > 0 ? "\(Formatters.bytes(used)) / \(Formatters.bytes($0))" : nil } ?? Formatters.bytes(used))
                    .font(DesignTokens.Typography.numericLabel)
            }
            if let limit, limit > 0 {
                ProgressView(value: min(1.0, Double(used) / Double(limit))).tint(DesignTokens.Colors.cobaltAction)
            }
        }
    }

    private func syncDraft(from q: CellularQuota) {
        didHydrateDraft = true
        let bytesPerGb: Double = 1_073_741_824
        dailyLimitGb = q.dailyLimitBytes.flatMap { $0 > 0 ? String(format: "%.2f", Double($0) / bytesPerGb) : nil } ?? ""
        monthlyLimitGb = q.monthlyLimitBytes.flatMap { $0 > 0 ? String(format: "%.2f", Double($0) / bytesPerGb) : nil } ?? ""
        billingDay = min(28, max(1, q.billingDay))
        enforceCap = q.enforceCap ?? false
    }

    private func parseGbToBytes(_ raw: String) -> Int64? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let gb = Double(trimmed), gb >= 0 else { return nil }
        return Int64((gb * 1_073_741_824.0).rounded())
    }

    private func loadTraffic() async {
        await performAction(onError: { errorMessage = $0 }) {
            let fetched = try await session.client.fetchTraffic()
            summary = fetched
            syncDraft(from: fetched.cellularQuota)
        }
    }

    private func saveQuota() async {
        errorMessage = nil
        let dailyBytes = dailyLimitGb.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? 0 : parseGbToBytes(dailyLimitGb)
        let monthlyBytes = monthlyLimitGb.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? 0 : parseGbToBytes(monthlyLimitGb)
        guard let dBytes = dailyBytes, let mBytes = monthlyBytes else {
            errorMessage = "Enter valid non-negative numbers for quota limits (GB)."
            return
        }
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateTrafficQuota(
                TrafficQuotaUpdateRequest(
                    dailyLimitBytes: dBytes,
                    monthlyLimitBytes: mBytes,
                    billingDay: min(28, max(1, billingDay)),
                    enforceCap: enforceCap
                )
            )
            summary = updated
            syncDraft(from: updated.cellularQuota)
            statusBanner = "Quota settings saved"
        }
    }

    private func resetTraffic(_ scope: TrafficResetScope) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.resetTraffic(scope: scope)
            summary = updated
            syncDraft(from: updated.cellularQuota)
            statusBanner = "\(scope.displayLabel) counters reset"
        }
    }
}
