import SwiftUI

struct EsimAutoFailoverCard: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?

    private var policyResponse: AutoSimPolicyResponse? {
        get { session.featureCache.esimAutoPolicy }
        nonmutating set { session.featureCache.esimAutoPolicy = newValue }
    }
    private var metadataProfiles: [EsimProfileMetadata] {
        session.featureCache.esimMetadata?.profiles ?? []
    }

    @State private var draftConfig: AutoSimPolicyConfig?
    @State private var quotaPctText = ""
    @State private var rsrpText = ""
    @State private var sinrText = ""
    @State private var dwellText = ""
    @State private var editorTarget: EsimMetadataEditorTarget?
    @State private var isWorking = false

    private var statusTone: PillTone {
        guard let policyResponse else { return .neutral }
        if policyResponse.status.pausedByEsimLock { return .warn }
        return policyResponse.config.enabled ? .good : .neutral
    }

    var body: some View {
        Group {
            if let policyResponse, draftConfig != nil {
                policyCard(policyResponse)
            } else {
                CalmLoadingCard(title: "Autonomous SIM Failover")
            }
        }
        .onAppear {
            if draftConfig == nil, let policyResponse {
                syncDraftFields(from: policyResponse.config)
            }
        }
        .task(id: session.reloadGeneration) { await loadAll(forceRefresh: false) }
        .sheet(item: $editorTarget) { target in
            EsimMetadataEditorSheet(
                existing: target.existing,
                defaultSlot: session.simSlot?.slot ?? session.status.simSlot,
                isWorking: isWorking
            ) { key, req in
                await saveMetadata(profileKey: key, request: req)
            } onDelete: { key in
                await deleteMetadata(profileKey: key)
            }
            .presentationDetents([.medium, .large])
        }
    }

    private func policyCard(_ policyResponse: AutoSimPolicyResponse) -> some View {
        let draftBinding = Binding<AutoSimPolicyConfig>(
            get: { draftConfig ?? policyResponse.config },
            set: { draftConfig = $0 }
        )
        return CalmCard {
            HStack(alignment: .center) {
                HStack(spacing: 4) {
                    Text("Autonomous SIM Failover").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About Auto-SIM",
                        text: "Automatically fails over between physical SIM and eSIM profiles after L0-L3 self-heal exhaustion, quota cap, or sustained poor RF, bounded by 2 switches/hour and dwell timers."
                    )
                }
                Spacer()
                if isWorking { ProgressView().controlSize(.small) }
                StatusPill(
                    policyResponse.status.pausedByEsimLock
                        ? "eSIM Lock"
                        : (policyResponse.config.enabled ? "Active" : "Off"),
                    tone: statusTone
                )
            }

            KeyValueRow("Active Slot", value: "Slot \(policyResponse.status.activeSlot)\(policyResponse.status.activeProfileKey.map { " · \($0)" } ?? "")", style: .monospaced)
            if let mcc = policyResponse.status.servingMcc, !mcc.isEmpty {
                KeyValueRow("Serving MCC", value: mcc, style: .monospaced)
            }
            KeyValueRow("Switches (1h) / Dwell", value: "\(policyResponse.status.switchesLastHour)/\(policyResponse.config.maxSwitchesPerHour) · \(Formatters.duration(policyResponse.status.dwellRemainingS))", style: .numeric)
            if let reason = policyResponse.status.lastSwitchReason, !reason.isEmpty {
                KeyValueRow("Last Switch", value: reason)
            }
            if policyResponse.status.selfHealExhausted {
                StatusBanner("RF self-heal L0-L3 exhausted on active SIM; eligible for failover.", tone: .warn)
            }

            Divider()

            Toggle("Enable Auto-SIM Failover", isOn: draftBinding.enabled)
                .calmToggle()
                .accessibilityIdentifier("esim.autosim.enabled")

            CalmDisclosureSection("Failover Triggers & Guards") {
                Toggle("Failover on Dead WAN", isOn: draftBinding.failoverOnDeadWan).calmToggle()
                Toggle("Failover on Poor RF", isOn: draftBinding.failoverOnPoorRf).calmToggle()
                Toggle("Country MCC Auto-Switch", isOn: draftBinding.countryMccAutoSwitch).calmToggle()
                Toggle("Roaming Guard", isOn: draftBinding.roamingGuardEnabled).calmToggle()

                LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: DesignTokens.Spacing.sm) {
                    CalmLabeledField("Quota Threshold (%)", placeholder: AutoSimPolicyConfig.defaultConfig.failoverOnQuotaPct.map(String.init) ?? "Off", text: $quotaPctText, keyboard: .numberPad)
                    CalmLabeledField("Dwell (s)", placeholder: String(AutoSimPolicyConfig.defaultConfig.dwellS), text: $dwellText, keyboard: .numberPad)
                    CalmLabeledField("Poor RSRP (dBm)", placeholder: String(format: "%.0f", AutoSimPolicyConfig.defaultConfig.poorRfRsrpDbm), text: $rsrpText, keyboard: .numbersAndPunctuation)
                    CalmLabeledField("Poor SINR (dB)", placeholder: String(format: "%.0f", AutoSimPolicyConfig.defaultConfig.poorRfSinrDb), text: $sinrText, keyboard: .numbersAndPunctuation)
                }

                Stepper(
                    "Max Switches / Hour: \(draftBinding.wrappedValue.maxSwitchesPerHour)",
                    value: draftBinding.maxSwitchesPerHour,
                    in: 1...2
                )
                .font(DesignTokens.Typography.body)
            }

            CalmActionButton("Save Auto-SIM Policy", role: .primary) {
                Task { await savePolicy() }
            }
            .disabled(isWorking)
            .accessibilityIdentifier("esim.autosim.save")

            CalmDisclosureSection("Profile Metadata", summary: "\(metadataProfiles.count) saved") {
                HStack {
                    Spacer()
                    CalmActionButton("Add", systemImage: "plus", role: .secondary, fullWidth: false) {
                        editorTarget = EsimMetadataEditorTarget(existing: nil)
                    }
                    .disabled(isWorking)
                    .accessibilityIdentifier("esim.metadata.add")
                }

                if metadataProfiles.isEmpty {
                    CalmEmptyStateRow(icon: "tag", message: "No profile metadata configured yet.")
                } else {
                    ForEach(metadataProfiles) { item in
                        Divider()
                        metadataRow(item, warningPct: policyResponse.config.failoverOnQuotaPct)
                    }
                }
            }
        }
    }

    private func metadataRow(_ item: EsimProfileMetadata, warningPct: Int?) -> some View {
        HStack(alignment: .top, spacing: DesignTokens.Spacing.sm) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(item.label).font(DesignTokens.Typography.body.weight(.semibold))
                    StatusPill("P\(item.priority)", tone: .accent, showDot: false)
                    StatusPill("Slot \(item.slot)", tone: .neutral, showDot: false)
                }
                Text(metadataSubtitle(item))
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                if let quota = item.monthlyQuotaMb, quota > 0 {
                    let pct = min(100, Int((Double(item.usedMb) / Double(quota) * 100.0).rounded()))
                    let isWarning = warningPct.map { pct >= $0 } ?? false
                    Text("Usage: \(item.usedMb) / \(quota) MB (\(pct)%) · \(item.roamingAllowed ? "Roaming OK" : "No Roaming")")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(isWarning ? DesignTokens.Colors.amberCaution : DesignTokens.Colors.inkMuted)
                }
            }
            Spacer(minLength: 4)
            Button("Edit") {
                editorTarget = EsimMetadataEditorTarget(existing: item)
            }
            .font(DesignTokens.Typography.label.weight(.semibold))
            .foregroundStyle(DesignTokens.Colors.cobaltText)
            .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
            .contentShape(Rectangle())
            .disabled(isWorking)
        }
    }

    private func metadataSubtitle(_ item: EsimProfileMetadata) -> String {
        var parts = [item.profileKey]
        if let carrier = item.carrier, !carrier.isEmpty { parts.append(carrier) }
        if let mcc = item.countryMcc, !mcc.isEmpty { parts.append("MCC \(mcc)") }
        if let apn = item.boundApn, !apn.isEmpty { parts.append("APN \(apn)") }
        return parts.joined(separator: " · ")
    }

    private func syncDraftFields(from config: AutoSimPolicyConfig) {
        draftConfig = config
        quotaPctText = config.failoverOnQuotaPct.map(String.init) ?? ""
        rsrpText = String(format: "%.0f", config.poorRfRsrpDbm)
        sinrText = String(format: "%.0f", config.poorRfSinrDb)
        dwellText = String(config.dwellS)
    }

    private func loadAll(forceRefresh: Bool) async {
        await performAction(onError: { errorMessage = $0 }) {
            async let policyReq = session.client.fetchAutoSimPolicy(forceRefresh: forceRefresh)
            async let metaReq = session.client.fetchEsimMetadata(forceRefresh: forceRefresh)
            let (policy, meta) = try await (policyReq, metaReq)
            policyResponse = policy
            syncDraftFields(from: policy.config)
            session.featureCache.esimMetadata = meta
        }
    }

    private func savePolicy() async {
        guard var next = draftConfig else { return }
        let qTrim = quotaPctText.trimmingCharacters(in: .whitespacesAndNewlines)
        next.failoverOnQuotaPct = qTrim.isEmpty ? nil : Int(qTrim)
        if let rsrp = Double(rsrpText.trimmingCharacters(in: .whitespacesAndNewlines)) { next.poorRfRsrpDbm = rsrp }
        if let sinr = Double(sinrText.trimmingCharacters(in: .whitespacesAndNewlines)) { next.poorRfSinrDb = sinr }
        if let dwell = Int(dwellText.trimmingCharacters(in: .whitespacesAndNewlines)) { next.dwellS = dwell }
        next = next.sanitized()
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateAutoSimPolicy(next)
            policyResponse = updated
            syncDraftFields(from: updated.config)
            statusBanner = updated.config.enabled ? "Auto-SIM failover policy saved." : "Auto-SIM failover disabled."
        }
    }

    private func saveMetadata(profileKey: String, request: EsimProfileMetadataUpdateRequest) async -> String? {
        isWorking = true
        defer { isWorking = false }
        do {
            _ = try await session.client.upsertEsimMetadata(profileKey: profileKey, request: request)
            session.featureCache.esimMetadata = try await session.client.fetchEsimMetadata(forceRefresh: true)
            statusBanner = "Saved profile metadata for \(request.label)."
            return nil
        } catch {
            return Formatters.errorText(error)
        }
    }

    private func deleteMetadata(profileKey: String) async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            session.featureCache.esimMetadata = try await session.client.deleteEsimMetadata(profileKey: profileKey)
            statusBanner = "Deleted metadata for \(profileKey)."
        }
    }
}

private struct EsimMetadataEditorTarget: Identifiable {
    let id = UUID()
    let existing: EsimProfileMetadata?
}

private struct EsimMetadataEditorSheet: View {
    @Environment(\.dismiss) private var dismiss
    let existing: EsimProfileMetadata?
    let isWorking: Bool
    let onSave: (String, EsimProfileMetadataUpdateRequest) async -> String?
    let onDelete: (String) async -> Void

    @State private var profileKey: String
    @State private var label: String
    @State private var carrier: String
    @State private var countryMcc: String
    @State private var boundApn: String
    @State private var monthlyQuotaMb: String
    @State private var billingDay: String
    @State private var priority: String
    @State private var slot: Int
    @State private var roamingAllowed: Bool
    @State private var localError: String?

    init(
        existing: EsimProfileMetadata?,
        defaultSlot: Int,
        isWorking: Bool,
        onSave: @escaping (String, EsimProfileMetadataUpdateRequest) async -> String?,
        onDelete: @escaping (String) async -> Void
    ) {
        self.existing = existing
        self.isWorking = isWorking
        self.onSave = onSave
        self.onDelete = onDelete
        _profileKey = State(initialValue: existing?.profileKey ?? "")
        _label = State(initialValue: existing?.label ?? "")
        _carrier = State(initialValue: existing?.carrier ?? "")
        _countryMcc = State(initialValue: existing?.countryMcc ?? "")
        _boundApn = State(initialValue: existing?.boundApn ?? "")
        _monthlyQuotaMb = State(initialValue: existing?.monthlyQuotaMb.map(String.init) ?? "")
        _billingDay = State(initialValue: existing?.billingDay.map(String.init) ?? "")
        _priority = State(initialValue: String(existing?.priority ?? 100))
        _slot = State(initialValue: existing?.slot ?? defaultSlot)
        _roamingAllowed = State(initialValue: existing?.roamingAllowed ?? false)
    }

    private var keyError: String? {
        let trimmed = profileKey.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { return "Profile key is required." }
        if EsimProfileMetadata.isRawIdentifierKey(trimmed) {
            return "Use a short opaque alias (e.g. p_home_01), never raw 15+ digit ICCID/EID values."
        }
        return nil
    }

    var body: some View {
        NavigationStack {
            Form {
                if let localError { Section { ErrorBanner(localError) { self.localError = nil } } }
                Section("Profile Key & Identity") {
                    TextField("Opaque key (e.g. p_home_01)", text: $profileKey)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .disabled(existing != nil)
                    if let keyError {
                        Text(keyError).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.crimsonDanger)
                    }
                    TextField("Display label", text: $label)
                    TextField("Carrier (optional)", text: $carrier)
                    Picker("Slot", selection: $slot) {
                        Text("Slot 1 (eSIM)").tag(1)
                        Text("Slot 0 (Physical)").tag(0)
                    }
                }
                Section("Routing & Quota") {
                    TextField("Home MCC (e.g. 310)", text: $countryMcc).keyboardType(.numberPad)
                    TextField("Bound APN (optional)", text: $boundApn).textInputAutocapitalization(.never).autocorrectionDisabled()
                    TextField("Monthly Quota (MB)", text: $monthlyQuotaMb).keyboardType(.numberPad)
                    TextField("Billing Day (1-28)", text: $billingDay).keyboardType(.numberPad)
                    TextField("Priority (lower = preferred)", text: $priority).keyboardType(.numberPad)
                    Toggle("Allow Roaming", isOn: $roamingAllowed).calmToggle()
                }
                if let existing {
                    Section {
                        Button("Delete Profile Metadata", role: .destructive) {
                            Task {
                                await onDelete(existing.profileKey)
                                dismiss()
                            }
                        }
                        .disabled(isWorking)
                    }
                }
            }
            .navigationTitle(existing == nil ? "Add SIM Metadata" : "Edit SIM Metadata")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        Task {
                            let req = EsimProfileMetadataUpdateRequest(
                                label: label.trimmingCharacters(in: .whitespacesAndNewlines),
                                carrier: carrier.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
                                countryMcc: countryMcc.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
                                roamingAllowed: roamingAllowed,
                                monthlyQuotaMb: Int64(monthlyQuotaMb.trimmingCharacters(in: .whitespacesAndNewlines)),
                                billingDay: Int(billingDay.trimmingCharacters(in: .whitespacesAndNewlines)),
                                priority: Int(priority.trimmingCharacters(in: .whitespacesAndNewlines)),
                                boundApn: boundApn.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty,
                                slot: slot
                            )
                            if let err = await onSave(profileKey.trimmingCharacters(in: .whitespacesAndNewlines), req) {
                                localError = err
                            } else {
                                dismiss()
                            }
                        }
                    }
                    .disabled(isWorking || keyError != nil || label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
    }
}

private extension String {
    var nilIfEmpty: String? { isEmpty ? nil : self }
}
