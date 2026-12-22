import SwiftUI

struct HardwareControlsView: View {
    @Bindable var session: AppSession
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @State private var selectedHotspot: ControlHotspot = .power
    @State private var interceptPowerButton = false
    @State private var bindings = ControlBindings.forPreset(.stock)
    @State private var timing = ControlTiming.defaults
    @State private var runtime = ControlsRuntimeStatus(
        evdevAvailable: false,
        uinputAvailable: false,
        grabActive: false,
        inputDevice: nil,
        lastTrigger: nil,
        lastAction: nil,
        lastFeedback: nil,
        lastEventAt: nil
    )
    @State private var lastSelectedPreset: ControlsPreset = .twoButtonNav
    @State private var didHydrateDraft = false

    @State private var activeToast: String?
    @State private var toastResetTask: Task<Void, Never>?
    @State private var pendingDestructiveTrigger: ControlTrigger?
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isSaving = false
    @State private var isSimulating = false

    private var compactNetworkBadge: String {
        if session.status.airplaneMode { return "OFF" }
        let mode = session.status.networkMode.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        if mode.isEmpty { return "--" }
        if mode.contains("5G") || mode.contains("NR") { return "5G" }
        if mode.contains("LTE") || mode.contains("4G") { return "LTE" }
        if mode.contains("3G") || mode.contains("UMTS") || mode.contains("HSPA") { return "3G" }
        return String(mode.prefix(4))
    }

    private var effectivePreset: ControlsPreset {
        bindings.inferPreset(interceptPowerButton: interceptPowerButton)
    }

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await loadControls(forceRefresh: true) } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await loadControls(forceRefresh: true) }
        ) {
            if session.featureCache.controls != nil {
                presetCard
                diagramCard
                hotspotBindingsCard
                timingAndActionsCard
            } else {
                CalmLoadingCard(title: "Hardware Controls")
            }
        }
        .navigationTitle("Hardware Buttons")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear {
            if !didHydrateDraft, let cached = session.featureCache.controls {
                applyState(cached)
            }
        }
        .task(id: session.reloadGeneration) { await loadControls(forceRefresh: false) }
        .onChange(of: session.lastControlsEvent) { _, event in
            guard let event else { return }
            if let feedback = event.feedback, !feedback.isEmpty {
                showLcdToast(feedback)
                runtime.lastFeedback = feedback
                runtime.lastEventAt = event.timestamp
            }
            if let trigger = event.trigger { runtime.lastTrigger = trigger }
            if let action = event.action { runtime.lastAction = action }
        }
        .onDisappear { toastResetTask?.cancel() }
        .alert(
            "Preview Destructive Binding?",
            isPresented: Binding(
                get: { pendingDestructiveTrigger != nil },
                set: { if !$0 { pendingDestructiveTrigger = nil } }
            )
        ) {
            Button("Dry-Run Preview") {
                if let trigger = pendingDestructiveTrigger {
                    pendingDestructiveTrigger = nil
                    Task { await simulate(trigger: trigger, dryRun: true) }
                }
            }
            Button("Cancel", role: .cancel) { pendingDestructiveTrigger = nil }
        } message: {
            if let trigger = pendingDestructiveTrigger {
                Text("\(bindings.action(for: trigger).title) is a disruptive hardware action. Dry-run previews the LCD feedback without restarting the modem or router.")
            }
        }
        .sensoryFeedback(.warning, trigger: pendingDestructiveTrigger != nil)
    }

    private var presetCard: some View {
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.xs) {
                HStack(spacing: 4) {
                    Text("Button Profile").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About Button Profile",
                        text: "Choose a ready-made physical button layout or customize any single-tap, double-tap, hold, or two-button chord gesture."
                    )
                }
                Spacer()
                if isSaving { ProgressView().controlSize(.small) }
                grabStatusPill
            }

            presetSelectorBar

            HStack(spacing: DesignTokens.Spacing.xs) {
                Text(effectivePreset.summary)
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 4)
                if effectivePreset == .custom {
                    StatusPill("Custom", tone: .accent, showDot: false)
                        .accessibilityIdentifier("controls.preset.customBadge")
                }
            }
        }
    }

    private var grabStatusPill: some View {
        if runtime.grabActive {
            StatusPill("Grab Active", tone: .good)
        } else if runtime.evdevAvailable {
            StatusPill("Passthrough", tone: .neutral)
        } else {
            StatusPill("No evdev", tone: .warn)
        }
    }

    private var presetSelectorBar: some View {
        let trackShape = RoundedRectangle(cornerRadius: DesignTokens.Radius.md, style: .continuous)
        let pillShape = RoundedRectangle(cornerRadius: DesignTokens.Radius.sm, style: .continuous)

        return HStack(spacing: 3) {
            ForEach(ControlsPreset.selectablePresets) { preset in
                let isSelected = effectivePreset == preset
                Button {
                    applyPresetLocally(preset)
                } label: {
                    Text(preset.displayName)
                        .font(DesignTokens.Typography.label.weight(isSelected ? .semibold : .medium))
                        .foregroundStyle(isSelected ? DesignTokens.Colors.inkPrimary : DesignTokens.Colors.inkMuted)
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                        .padding(.horizontal, 8)
                        .frame(maxWidth: .infinity, minHeight: DesignTokens.Spacing.minTouchTarget)
                        .background {
                            if isSelected {
                                pillShape.fill(DesignTokens.Colors.segmentedPillActive)
                                    .overlay(pillShape.strokeBorder(DesignTokens.Colors.hairlineBorder.opacity(0.7), lineWidth: 1))
                            }
                        }
                        .contentShape(pillShape)
                }
                .buttonStyle(CalmPressButtonStyle())
                .accessibilityIdentifier("controls.preset.\(preset.rawValue)")
                .accessibilityAddTraits(isSelected ? [.isSelected] : [])
            }
        }
        .padding(3)
        .background(DesignTokens.Colors.slateRail, in: trackShape)
        .overlay(trackShape.strokeBorder(DesignTokens.Colors.hairlineBorder.opacity(0.75), lineWidth: 1))
        .calmAnimation(.easeOut(duration: 0.18), value: effectivePreset, reduceMotion: reduceMotion)
    }

    private var diagramCard: some View {
        CalmCard {
            HStack {
                Text("LA7-5G Hardware Map").font(DesignTokens.Typography.sectionHeading)
                Spacer()
                Text("Tap a control").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            }

            La7RouterDiagramView(
                selectedHotspot: $selectedHotspot,
                bindings: bindings,
                interceptPowerButton: interceptPowerButton,
                activeToast: activeToast,
                primaryBand: session.status.primaryBand,
                rsrp: session.status.rsrp,
                batteryPct: session.status.batteryPct,
                networkBadge: compactNetworkBadge
            )

            Divider()

            CalmHintToggleRow(
                "Intercept Power Button",
                subtitle: interceptPowerButton
                    ? "Power & chord gestures active"
                    : "Stock Power button; Side remaps",
                hint: "Exclusively grabs the physical keypad so Power tap, double-tap, hold, and chords control OpenLinklan while keeping hardware shutdown protected.",
                isOn: $interceptPowerButton
            )
            .accessibilityIdentifier("controls.toggle.interceptPower")

            Divider()

            HStack(spacing: DesignTokens.Spacing.sm) {
                Image(systemName: "lock.shield.fill")
                    .font(DesignTokens.Typography.body)
                    .foregroundStyle(DesignTokens.Colors.amberCaution)
                    .accessibilityHidden(true)
                Text(String(format: "%.1fs Power Hold -> Hardware Shutdown", Double(timing.poweroffHoldMs) / 1000.0))
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 4)
                StatusPill("Protected", tone: .warn, showDot: false)
            }
            .padding(.vertical, 2)
            .accessibilityElement(children: .combine)
        }
    }

    private var hotspotBindingsCard: some View {
        let isHotspotDisabled = selectedHotspot.requiresPowerIntercept && !interceptPowerButton

        return CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmIconBadge(
                    systemImage: selectedHotspot.symbolName,
                    fg: isHotspotDisabled ? DesignTokens.Colors.inkMuted : DesignTokens.Colors.cobaltText,
                    bg: isHotspotDisabled ? DesignTokens.Colors.slateRail : DesignTokens.Colors.navActiveBg
                )
                VStack(alignment: .leading, spacing: 2) {
                    Text(selectedHotspot.title).font(DesignTokens.Typography.sectionHeading)
                    Text(
                        isHotspotDisabled
                            ? "Enable Intercept Power Button above to remap this control."
                            : "Assign actions and preview feedback on the router display."
                    )
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            }

            ForEach(selectedHotspot.triggers) { trigger in
                Divider()
                triggerBindingRow(trigger, disabled: isHotspotDisabled)
            }

            if selectedHotspot == .power {
                Divider()
                HStack(spacing: DesignTokens.Spacing.sm) {
                    Image(systemName: "lock.fill")
                        .font(DesignTokens.Typography.label.weight(.semibold))
                        .foregroundStyle(DesignTokens.Colors.amberCaution)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(String(format: "%.1fs Hold", Double(timing.poweroffHoldMs) / 1000.0))
                            .font(DesignTokens.Typography.body.weight(.medium))
                        Text("Hardware Power Off (Non-Remappable)")
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                    Spacer()
                    StatusPill("Locked", tone: .warn, showDot: false)
                }
                .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                .accessibilityElement(children: .combine)
            }
        }
    }

    private func triggerBindingRow(_ trigger: ControlTrigger, disabled: Bool) -> some View {
        let currentAction = bindings.action(for: trigger)

        return VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
            HStack(spacing: DesignTokens.Spacing.xs) {
                Text(trigger.gestureTitle)
                    .font(DesignTokens.Typography.body.weight(.semibold))
                    .foregroundStyle(disabled ? DesignTokens.Colors.inkMuted : DesignTokens.Colors.inkPrimary)
                if currentAction.isDestructive && !disabled {
                    StatusPill("Destructive", tone: .bad, showDot: false)
                }
                Spacer()
                Button {
                    handleTestTap(trigger: trigger, action: currentAction)
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "play.fill")
                            .font(DesignTokens.Typography.label.weight(.semibold))
                            .accessibilityHidden(true)
                        Text("Test")
                            .font(DesignTokens.Typography.label.weight(.semibold))
                    }
                    .foregroundStyle(disabled ? DesignTokens.Colors.inkMuted : DesignTokens.Colors.cobaltText)
                    .padding(.horizontal, 12)
                    .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                    .background(
                        disabled ? DesignTokens.Colors.slateRail : DesignTokens.Colors.navActiveBg,
                        in: Capsule()
                    )
                }
                .buttonStyle(CalmPressButtonStyle())
                .disabled(disabled || isSimulating)
                .accessibilityIdentifier("controls.test.\(trigger.rawValue)")
                .accessibilityLabel("Test \(trigger.displayName)")
            }

            HStack {
                Image(systemName: currentAction.symbolName)
                    .font(DesignTokens.Typography.body)
                    .foregroundStyle(
                        disabled
                            ? DesignTokens.Colors.inkMuted
                            : (currentAction.isDestructive ? DesignTokens.Colors.crimsonDanger : DesignTokens.Colors.cobaltText)
                    )
                    .frame(width: 22)
                    .accessibilityHidden(true)

                Picker(trigger.displayName, selection: binding(for: trigger)) {
                    Label(ControlAction.none.title, systemImage: ControlAction.none.symbolName)
                        .tag(ControlAction.none)
                    ForEach(ControlActionCategory.allCases) { category in
                        Section(category.rawValue) {
                            ForEach(category.actions) { action in
                                Label(action.title, systemImage: action.symbolName)
                                    .tag(action)
                            }
                        }
                    }
                }
                .pickerStyle(.menu)
                .tint(DesignTokens.Colors.inkPrimary)
                .disabled(disabled)
                .accessibilityIdentifier("controls.picker.\(trigger.rawValue)")
                Spacer(minLength: 0)
            }
            .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
        }
        .opacity(disabled ? 0.6 : 1.0)
    }

    private var timingAndActionsCard: some View {
        CalmCard {
            CalmDisclosureSection(
                "Gesture Timing & Input Engine",
                summary: "\(timing.holdMs)ms hold · \(timing.doubleTapMs)ms 2x"
            ) {
                timingSlider(
                    "Hold Threshold",
                    value: Binding(get: { Double(timing.holdMs) }, set: { timing.holdMs = Int($0) }),
                    range: 500...2500,
                    step: 50
                )
                timingSlider(
                    "Double-Tap Window",
                    value: Binding(get: { Double(timing.doubleTapMs) }, set: { timing.doubleTapMs = Int($0) }),
                    range: 180...600,
                    step: 20
                )
                timingSlider(
                    "Chord Sync Window",
                    value: Binding(get: { Double(timing.chordWindowMs) }, set: { timing.chordWindowMs = Int($0) }),
                    range: 80...450,
                    step: 10
                )
                timingSlider(
                    "Power-Off Safety Hold",
                    value: Binding(get: { Double(timing.poweroffHoldMs) }, set: { timing.poweroffHoldMs = Int($0) }),
                    range: 3000...6000,
                    step: 250
                )

                Divider()

                KeyValueRow("evdev Input", value: runtime.evdevAvailable ? "Available" : "Unavailable")
                KeyValueRow("uinput Virtual Key", value: runtime.uinputAvailable ? "Available" : "Unavailable")
                KeyValueRow("Exclusive Grab", value: runtime.grabActive ? "Active" : "Inactive")
                KeyValueRow("Input Device", value: runtime.inputDevice ?? "Not detected", style: .monospaced)
                if let feedback = runtime.lastFeedback {
                    let triggerText = runtime.lastTrigger?.displayName ?? "Event"
                    KeyValueRow("Last Trigger", value: "\(triggerText) · \(feedback)")
                }
            }

            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmActionButton("Reset Preset", role: .secondary) {
                    resetToActivePreset()
                }
                .disabled(isSaving)
                .accessibilityIdentifier("controls.button.reset")

                CalmActionButton("Apply Controls", role: .primary) {
                    Task { await saveControls() }
                }
                .disabled(isSaving)
                .accessibilityIdentifier("controls.button.apply")
            }
            .padding(.top, DesignTokens.Spacing.xs)
        }
    }

    private func timingSlider(_ title: String, value: Binding<Double>, range: ClosedRange<Double>, step: Double) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(title).font(DesignTokens.Typography.body)
                Spacer()
                Text("\(Int(value.wrappedValue)) ms")
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.cobaltText)
            }
            Slider(value: value, in: range, step: step)
                .tint(DesignTokens.Colors.cobaltAction)
                .accessibilityValue("\(Int(value.wrappedValue)) milliseconds")
        }
    }

    private func binding(for trigger: ControlTrigger) -> Binding<ControlAction> {
        Binding(
            get: { bindings.action(for: trigger) },
            set: { bindings.setAction($0, for: trigger) }
        )
    }

    private func applyPresetLocally(_ preset: ControlsPreset) {
        lastSelectedPreset = preset == .custom ? .twoButtonNav : preset
        bindings = ControlBindings.forPreset(preset)
        interceptPowerButton = preset.defaultInterceptPowerButton
        statusBanner = nil
        showLcdToast(preset.compactTitle.uppercased())
    }

    private func resetToActivePreset() {
        let target = effectivePreset == .custom ? lastSelectedPreset : effectivePreset
        bindings = ControlBindings.forPreset(target)
        interceptPowerButton = target.defaultInterceptPowerButton
        timing = .defaults
        statusBanner = "Reset draft to \(target.displayName) defaults"
        showLcdToast("RESET: \(target.compactTitle.uppercased())")
    }

    private func handleTestTap(trigger: ControlTrigger, action: ControlAction) {
        if action.isDestructive {
            pendingDestructiveTrigger = trigger
        } else {
            Task { await simulate(trigger: trigger, dryRun: true) }
        }
    }

    private func showLcdToast(_ text: String) {
        activeToast = text
        toastResetTask?.cancel()
        toastResetTask = Task {
            try? await Task.sleep(for: .seconds(2.8))
            guard !Task.isCancelled else { return }
            activeToast = nil
        }
    }

    private func applyState(_ state: ControlsState) {
        didHydrateDraft = true
        interceptPowerButton = state.interceptPowerButton
        bindings = state.bindings
        timing = state.timing
        runtime = state.runtime
        if state.preset != .custom {
            lastSelectedPreset = state.preset
        }
    }

    private func loadControls(forceRefresh: Bool) async {
        await performAction(onError: { errorMessage = $0 }) {
            let state = try await session.client.fetchControls(forceRefresh: forceRefresh)
            session.featureCache.controls = state
            applyState(state)
        }
    }

    private func saveControls() async {
        let request = ControlsUpdateRequest(
            preset: effectivePreset,
            interceptPowerButton: interceptPowerButton,
            bindings: bindings,
            timing: timing.clamped()
        )
        await performAction(busy: { isSaving = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateControls(request)
            session.featureCache.controls = updated
            applyState(updated)
            statusBanner = "Hardware controls applied (\(updated.preset.displayName))"
            showLcdToast("SAVED")
        }
    }

    private func simulate(trigger: ControlTrigger, dryRun: Bool) async {
        await performAction(busy: { isSimulating = $0 }, onError: { errorMessage = $0 }) {
            let response = try await session.client.simulateControl(
                ControlSimulateRequest(trigger: trigger, dryRun: dryRun)
            )
            runtime.lastTrigger = response.trigger
            runtime.lastAction = response.action
            runtime.lastFeedback = response.feedback
            runtime.lastEventAt = Date()
            showLcdToast(response.feedback)
            statusBanner = "\(trigger.displayName): \(response.feedback)"
        }
    }
}
