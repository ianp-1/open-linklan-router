import SwiftUI

struct SchedulerSection: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?
    var refreshTrigger: Int = 0
    var manualRefreshNonce: Int = 0

    @State private var enabled = false
    @State private var rebootDate = Date()
    @State private var timezone = "UTC"
    @State private var lastRunAt: Date?
    @State private var nextRunAt: Date?
    @State private var rules: [ScheduleRule] = []
    @State private var editingRule: RuleEditorTarget?
    @State private var isSaving = false
    @State private var didHydrateDraft = false

    var body: some View {
        Group {
            if session.featureCache.scheduler != nil {
                CalmCard {
                    HStack {
                        HStack(spacing: 4) {
                            Text("Nightly Reboot Schedule").font(DesignTokens.Typography.sectionHeading)
                            CalmInfoHint(
                                "About Nightly Reboot",
                                text: "Schedules an automatic soft reboot at low-traffic hours to keep radio state fresh."
                            )
                        }
                        Spacer()
                        if isSaving { ProgressView().controlSize(.small) }
                    }
                    Toggle("Enable Nightly Reboot", isOn: $enabled).calmToggle()
                    if enabled {
                        DatePicker("Reboot Time", selection: $rebootDate, displayedComponents: .hourAndMinute)
                        CalmLabeledField("Timezone", placeholder: "UTC", text: $timezone, accessibilityLabel: "Scheduler timezone")
                    }
                    CalmActionButton("Save Schedule", role: .primary) { Task { await saveScheduler() } }.disabled(isSaving)
                    Divider()
                    KeyValueRow("Last Run", value: lastRunAt?.formatted(date: .abbreviated, time: .shortened) ?? "Never", style: .numeric)
                    KeyValueRow("Next Run", value: nextRunAt?.formatted(date: .abbreviated, time: .shortened) ?? "Disabled", style: .numeric)
                }

                CalmCard {
                    HStack {
                        HStack(spacing: 4) {
                            Text("Multi-Rule Automations (\(rules.count))").font(DesignTokens.Typography.sectionHeading)
                            CalmInfoHint(
                                "About Automations",
                                text: "Schedule router reboots, Wi-Fi AP/VPN toggles, modem resets, or charge caps."
                            )
                        }
                        Spacer()
                        CalmActionButton("Add", systemImage: "plus", role: .secondary, fullWidth: false) {
                            editingRule = RuleEditorTarget(rule: nil)
                        }
                        .disabled(isSaving)
                        .accessibilityIdentifier("scheduler.rules.add")
                    }

                    if rules.isEmpty {
                        CalmEmptyStateRow(icon: "calendar.badge.clock", message: "No custom schedule rules configured.")
                    } else {
                        ForEach(rules) { rule in
                            Divider()
                            ruleRow(rule)
                        }
                    }
                }
            } else {
                CalmLoadingCard(title: "Scheduler")
            }
        }
        .onAppear {
            if !didHydrateDraft, let cached = session.featureCache.scheduler {
                applyDraft(from: cached)
            }
        }
        .task(id: "\(refreshTrigger)-\(manualRefreshNonce)") { await loadScheduler() }
        .sheet(item: $editingRule) { target in
            ScheduleRuleEditorSheet(
                existing: target.rule,
                isWorking: isSaving
            ) { saved in
                await upsertRule(saved)
            } onDelete: { id in
                await deleteRule(id: id)
            }
            .presentationDetents([.medium, .large])
        }
    }

    private func ruleRow(_ rule: ScheduleRule) -> some View {
        HStack(alignment: .top, spacing: DesignTokens.Spacing.sm) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(rule.name).font(DesignTokens.Typography.body.weight(.semibold))
                    StatusPill(rule.formattedTime, tone: rule.enabled ? .accent : .neutral, showDot: false)
                }
                Text("\(rule.action.displayLabel)\(ruleDetail(rule)) · \(rule.daysSummary)")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }
            Spacer(minLength: 4)
            Toggle("", isOn: Binding(
                get: { rule.enabled },
                set: { next in
                    var updated = rule
                    updated.enabled = next
                    Task { _ = await upsertRule(updated) }
                }
            ))
            .labelsHidden()
            .calmToggle()
            .disabled(isSaving)

            Button("Edit") { editingRule = RuleEditorTarget(rule: rule) }
                .font(DesignTokens.Typography.label.weight(.semibold))
                .foregroundStyle(DesignTokens.Colors.cobaltText)
                .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                .contentShape(Rectangle())
                .disabled(isSaving)
        }
    }

    private func ruleDetail(_ rule: ScheduleRule) -> String {
        switch rule.action {
        case .toggleAp, .toggleVpn:
            return rule.enabledState.map { $0 ? " (On)" : " (Off)" } ?? ""
        case .deskCap:
            return rule.deskCapSoc.map { " (\($0)%)" } ?? ""
        default:
            return ""
        }
    }

    private func applyDraft(from cfg: SchedulerConfig) {
        didHydrateDraft = true
        enabled = cfg.nightlyRebootEnabled; timezone = cfg.timezone
        lastRunAt = cfg.lastRunAt; nextRunAt = cfg.nextRunAt
        rules = cfg.rules
        let parts = cfg.nightlyRebootTime.split(separator: ":").compactMap { Int($0) }
        var comps = Calendar.current.dateComponents([.year, .month, .day], from: Date())
        comps.hour = parts.first ?? 4; comps.minute = parts.count > 1 ? parts[1] : 0
        rebootDate = Calendar.current.date(from: comps) ?? Date()
    }

    private func loadScheduler() async {
        await performAction(onError: { errorMessage = $0 }) {
            let cfg = try await session.client.fetchScheduler()
            session.featureCache.scheduler = cfg
            applyDraft(from: cfg)
        }
    }

    private func currentTimeString() -> String {
        let comps = Calendar.current.dateComponents([.hour, .minute], from: rebootDate)
        return String(format: "%02d:%02d", comps.hour ?? 4, comps.minute ?? 0)
    }

    private func saveScheduler(customRules: [ScheduleRule]? = nil, banner: String? = nil) async {
        let timeString = currentTimeString()
        let nextRules = customRules ?? rules
        await performAction(busy: { isSaving = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateScheduler(
                SchedulerUpdateRequest(
                    nightlyRebootEnabled: enabled,
                    nightlyRebootTime: timeString,
                    timezone: timezone,
                    rules: nextRules
                )
            )
            session.featureCache.scheduler = updated
            lastRunAt = updated.lastRunAt
            nextRunAt = updated.nextRunAt
            rules = updated.rules
            statusBanner = banner ?? (enabled ? "Nightly reboot set for \(updated.nightlyRebootTime) \(updated.timezone)" : "Schedule saved.")
        }
    }

    private func upsertRule(_ rule: ScheduleRule) async -> String? {
        var next = rules
        if let idx = next.firstIndex(where: { $0.id == rule.id }) {
            next[idx] = rule
        } else {
            next.append(rule)
        }
        errorMessage = nil
        await saveScheduler(customRules: next, banner: "Saved rule \(rule.name).")
        return errorMessage
    }

    private func deleteRule(id: String) async {
        let next = rules.filter { $0.id != id }
        await saveScheduler(customRules: next, banner: "Removed schedule rule.")
    }
}

private struct RuleEditorTarget: Identifiable {
    let id = UUID()
    let rule: ScheduleRule?
}

private struct ScheduleRuleEditorSheet: View {
    @Environment(\.dismiss) private var dismiss
    let existing: ScheduleRule?
    let isWorking: Bool
    let onSave: (ScheduleRule) async -> String?
    let onDelete: (String) async -> Void

    @State private var name: String
    @State private var enabled: Bool
    @State private var timeDate: Date
    @State private var daysOfWeek: Set<Int>
    @State private var action: ScheduleRuleAction
    @State private var enabledState: Bool
    @State private var deskCapSoc: Int
    @State private var localError: String?

    private let dayLabels = [(0, "Sun"), (1, "Mon"), (2, "Tue"), (3, "Wed"), (4, "Thu"), (5, "Fri"), (6, "Sat")]

    init(
        existing: ScheduleRule?,
        isWorking: Bool,
        onSave: @escaping (ScheduleRule) async -> String?,
        onDelete: @escaping (String) async -> Void
    ) {
        self.existing = existing
        self.isWorking = isWorking
        self.onSave = onSave
        self.onDelete = onDelete
        _name = State(initialValue: existing?.name ?? "")
        _enabled = State(initialValue: existing?.enabled ?? true)
        var comps = Calendar.current.dateComponents([.year, .month, .day], from: Date())
        comps.hour = existing?.hour ?? 22
        comps.minute = existing?.minute ?? 0
        _timeDate = State(initialValue: Calendar.current.date(from: comps) ?? Date())
        _daysOfWeek = State(initialValue: Set(existing?.daysOfWeek ?? []))
        _action = State(initialValue: existing?.action ?? .deskCap)
        _enabledState = State(initialValue: existing?.enabledState ?? true)
        _deskCapSoc = State(initialValue: existing?.deskCapSoc ?? 60)
    }

    var body: some View {
        NavigationStack {
            Form {
                if let localError { Section { ErrorBanner(localError) { self.localError = nil } } }
                Section("Rule") {
                    TextField("Name (e.g. Overnight Desk Cap)", text: $name)
                    Toggle("Enabled", isOn: $enabled).calmToggle()
                    DatePicker("Run Time", selection: $timeDate, displayedComponents: .hourAndMinute)
                }
                Section("Days (leave all off for Every Day)") {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 48))], spacing: 6) {
                        ForEach(dayLabels, id: \.0) { day, label in
                            let on = daysOfWeek.contains(day)
                            Button(label) {
                                if on { daysOfWeek.remove(day) } else { daysOfWeek.insert(day) }
                            }
                            .font(DesignTokens.Typography.label.weight(on ? .semibold : .regular))
                            .frame(maxWidth: .infinity, minHeight: DesignTokens.Spacing.minTouchTarget)
                            .background(on ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.porcelainGround, in: RoundedRectangle(cornerRadius: 8))
                            .foregroundStyle(on ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkPrimary)
                            .buttonStyle(.plain)
                        }
                    }
                }
                Section("Action") {
                    Picker("Action", selection: $action) {
                        ForEach(ScheduleRuleAction.allKnown, id: \.self) { act in
                            Text(act.displayLabel).tag(act)
                        }
                    }
                    if action == .toggleAp || action == .toggleVpn {
                        Toggle("Target State: \(enabledState ? "On" : "Off")", isOn: $enabledState).calmToggle()
                    } else if action == .deskCap {
                        Stepper("Charge Cap: \(deskCapSoc)%", value: $deskCapSoc, in: 50...100, step: 5)
                    }
                }
                if let existing {
                    Section {
                        Button("Delete Rule", role: .destructive) {
                            Task {
                                await onDelete(existing.id)
                                dismiss()
                            }
                        }
                        .disabled(isWorking)
                    }
                }
            }
            .navigationTitle(existing == nil ? "New Rule" : "Edit Rule")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        Task {
                            let comps = Calendar.current.dateComponents([.hour, .minute], from: timeDate)
                            let rule = ScheduleRule(
                                id: existing?.id ?? "rule-\(UUID().uuidString.prefix(8).lowercased())",
                                name: name.trimmingCharacters(in: .whitespacesAndNewlines),
                                enabled: enabled,
                                daysOfWeek: Array(daysOfWeek).sorted(),
                                hour: comps.hour ?? 22,
                                minute: comps.minute ?? 0,
                                action: action,
                                enabledState: (action == .toggleAp || action == .toggleVpn) ? enabledState : nil,
                                deskCapSoc: action == .deskCap ? deskCapSoc : nil,
                                lastRunAt: existing?.lastRunAt
                            )
                            if let err = await onSave(rule) {
                                localError = err
                            } else {
                                dismiss()
                            }
                        }
                    }
                    .disabled(isWorking || name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
    }
}
