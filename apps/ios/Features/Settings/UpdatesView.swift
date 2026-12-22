import SwiftUI

struct UpdatesView: View {
    @Bindable var session: AppSession

    private var ota: OtaStatus {
        get { session.otaStatus }
        nonmutating set { session.otaStatus = newValue }
    }
    @State private var selectedChannel: OtaChannel = .stable
    @State private var programmaticChannel: OtaChannel?
    @State private var didHydrateChannel = false
    @State private var checkResult: OtaCheckResponse?
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isChecking = false
    @State private var isInstalling = false
    @State private var confirmRollback = false
    @State private var installingTargetVersion: String?
    @State private var awaitingRestartVersion: String?
    @State private var completedVersion: String?
    @State private var lastTrialActive = false

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await refreshAndCheck(forceRefresh: true) } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await refreshAndCheck(forceRefresh: true) }
        ) {
            if ota.bootStubUpdateRequired {
                ErrorBanner("Router updater helper (v\(ota.bootStubVersion)) is below minimum v\(ota.minBootStubVersion). Update the helper before installing firmware.")
            }
            if let reason = ota.lastRollbackReason, !reason.isEmpty {
                CalmCard {
                    StatusPill("Last Rollback Reason", tone: .warn)
                    Text(reason).font(DesignTokens.Typography.monoData).foregroundStyle(DesignTokens.Colors.amberCaution)
                }
            }
            CalmCard {
                if let progView = activeProgressView {
                    HStack {
                        Text(progView.heading)
                            .font(DesignTokens.Typography.sectionHeading)
                            .lineLimit(2)
                        Spacer(minLength: 8)
                        if progView.phase == .complete {
                            StatusPill("Updated", tone: .good)
                        } else {
                            Text("\(progView.percent)%")
                                .font(DesignTokens.Typography.monoData)
                                .monospacedDigit()
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                        }
                    }
                    Text(progView.detail)
                        .font(DesignTokens.Typography.body)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                    ProgressView(value: Double(progView.percent), total: 100)
                        .progressViewStyle(.linear)
                        .tint(progView.phase == .complete ? DesignTokens.Colors.emeraldHealthy : DesignTokens.Colors.cobaltAction)
                        .accessibilityLabel(progView.heading)
                        .accessibilityValue("\(progView.percent) percent")
                    if let bytesText = progView.bytesText {
                        Text(bytesText)
                            .font(DesignTokens.Typography.label)
                            .monospacedDigit()
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                    if progView.phase == .complete {
                        CalmActionButton("Check for Updates", role: .secondary) {
                            completedVersion = nil
                            Task { await refreshAndCheck(forceRefresh: true) }
                        }
                        .disabled(isChecking)
                    }
                } else if isChecking && checkResult == nil {
                    Text("OpenLinklan v\(ota.currentVersion)").font(DesignTokens.Typography.sectionHeading)
                    HStack(spacing: DesignTokens.Spacing.sm) {
                        ProgressView().controlSize(.small)
                        Text("Checking for Update…").font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                } else if let checkResult, checkResult.updateAvailable, let manifest = checkResult.latestManifest {
                    HStack {
                        Text("OpenLinklan v\(manifest.version)").font(DesignTokens.Typography.sectionHeading)
                        Spacer()
                        StatusPill(Formatters.bytes(Int64(manifest.binarySize)), tone: .neutral)
                    }
                    Text("Currently installed: v\(ota.currentVersion). Your router will restart briefly during installation.")
                        .font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkMuted)
                    CalmActionButton(isInstalling ? "Installing…" : "Download and Install", role: .primary) {
                        Task { await applyUpdate(manifest) }
                    }
                    .disabled(isInstalling || ota.bootStubUpdateRequired || !checkResult.bootStubCompatible)
                } else {
                    Text("OpenLinklan v\(ota.currentVersion)").font(DesignTokens.Typography.sectionHeading)
                    if checkResult != nil {
                        Text("Your router is up to date.").font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                    CalmActionButton("Check for Updates", role: .secondary) { Task { await refreshAndCheck(forceRefresh: true) } }.disabled(isChecking)
                }
            }

            CalmCard {
                HStack {
                    HStack(spacing: 4) {
                        Text("Release Channel").font(DesignTokens.Typography.sectionHeading)
                        CalmInfoHint(
                            "About Release Channels",
                            text: "Stable receives vetted builds; Beta and Nightly preview upcoming features with A/B rollback safety."
                        )
                    }
                    Spacer()
                    StatusPill(selectedChannel.displayLabel, tone: selectedChannel == .stable ? .good : .warn, showDot: false)
                }
                Picker("Release Channel", selection: $selectedChannel) {
                    ForEach(OtaChannel.allKnown, id: \.self) { ch in
                        Text(ch.displayLabel).tag(ch)
                    }
                }
                .pickerStyle(.segmented)
                .disabled(isChecking || isInstalling)
                .accessibilityIdentifier("updates.channel.picker")
                .onChange(of: selectedChannel) { _, next in
                    if programmaticChannel == next {
                        programmaticChannel = nil
                        return
                    }
                    Task { await checkChannel(next) }
                }
            }

            CalmCard {
                HStack(spacing: 4) {
                    Text("A/B Slot Rollback").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About A/B Rollback",
                        text: "Reverts to the inactive agent slot if the current release behaves unexpectedly. The router restarts briefly."
                    )
                }
                KeyValueRow("Active Slot", value: ota.activeSlot.isEmpty ? "--" : "Slot \(ota.activeSlot.uppercased())", style: .monospaced)
                CalmActionButton("Manual Rollback", systemImage: "arrow.uturn.backward", role: .destructive) {
                    confirmRollback = true
                }
                .disabled(isInstalling || isChecking)
                .accessibilityIdentifier("updates.rollback")
            }
        }
        .navigationTitle("Software Update")
        .navigationBarTitleDisplayMode(.inline)
        .alert("Rollback to Previous Slot?", isPresented: $confirmRollback) {
            Button("Rollback", role: .destructive) { Task { await triggerRollback() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Switches back to the inactive A/B slot and restarts open-linklan-agent.")
        }
        .onAppear {
            if !didHydrateChannel {
                didHydrateChannel = true
                if selectedChannel != ota.channel {
                    programmaticChannel = ota.channel
                    selectedChannel = ota.channel
                }
            }
        }
        .task(id: session.reloadGeneration) { await refreshAndCheck(forceRefresh: false) }
        .task(id: awaitingRestartVersion) {
            guard let target = awaitingRestartVersion else { return }
            await pollForRestartCompletion(targetVersion: target)
        }
        .onChange(of: session.lastOtaState) { _, next in
            guard let next else { return }
            let wasTrial = lastTrialActive
            lastTrialActive = next.trialActive
            ota.trialActive = next.trialActive
            ota.trialStatus = next.trialStatus
            if let rem = next.trialSecondsRemaining { ota.trialSecondsRemaining = rem }
            if let pend = next.pendingVersion { ota.pendingVersion = pend }
            ota.progress = next.progress
            if (wasTrial && !next.trialActive) || next.progress?.phase == .complete {
                Task { await refreshAndCheck(forceRefresh: true) }
            }
        }
    }

    private struct ProgressPresentation {
        let phase: OtaProgressPhase
        let heading: String
        let detail: String
        let percent: Int
        let bytesText: String?
    }

    private var activeProgressView: ProgressPresentation? {
        if let done = completedVersion {
            return ProgressPresentation(
                phase: .complete,
                heading: "Updated to OpenLinklan v\(done)",
                detail: "Restart complete. Your router is running the new version.",
                percent: 100,
                bytesText: nil
            )
        }
        if let prog = ota.progress, prog.phase != .failed, prog.phase != .complete {
            let target = prog.targetVersion ?? installingTargetVersion ?? ota.pendingVersion ?? ota.currentVersion
            let pct = min(max(prog.percent, 0), 100)
            let showBytes = prog.totalBytes > 0 && (prog.phase == .downloading || prog.phase == .verifying)
            return ProgressPresentation(
                phase: prog.phase,
                heading: "Installing OpenLinklan v\(target)",
                detail: prog.detail ?? defaultDetail(for: prog.phase, remainingS: ota.trialSecondsRemaining),
                percent: pct,
                bytesText: showBytes ? "\(Formatters.bytes(Int64(prog.bytesDownloaded))) / \(Formatters.bytes(Int64(prog.totalBytes)))" : nil
            )
        }
        if let target = installingTargetVersion {
            let restarting = awaitingRestartVersion != nil
            return ProgressPresentation(
                phase: restarting ? .restarting : .checking,
                heading: "Installing OpenLinklan v\(target)",
                detail: restarting ? "Restarting into new slot…" : "Verifying signed manifest…",
                percent: restarting ? 94 : 3,
                bytesText: nil
            )
        }
        if ota.trialActive {
            let rem = min(max(ota.trialSecondsRemaining, 0), 60)
            let pct = min(max(94 + Int(((Double(60 - rem) / 60.0) * 5.0).rounded()), 94), 99)
            return ProgressPresentation(
                phase: .verifyingBoot,
                heading: "Installing OpenLinklan v\(ota.pendingVersion ?? ota.currentVersion)",
                detail: "Verifying update (\(ota.trialSecondsRemaining)s remaining). Your router will automatically revert if anything goes wrong.",
                percent: pct,
                bytesText: nil
            )
        }
        return nil
    }

    private func defaultDetail(for phase: OtaProgressPhase, remainingS: Int) -> String {
        switch phase {
        case .checking: "Verifying signed manifest…"
        case .downloading: "Downloading firmware…"
        case .verifying: "Verifying SHA-256 and staging slot…"
        case .restarting: "Restarting into new slot…"
        case .verifyingBoot: "Verifying update (\(remainingS)s remaining). Your router will automatically revert if anything goes wrong."
        case .complete: "Restart complete. Your router is running the new version."
        default: "Installing update…"
        }
    }

    private func refreshAndCheck(forceRefresh: Bool) async {
        await performAction(busy: { isChecking = $0 }, onError: { errorMessage = $0 }) {
            let fetched = try await session.client.fetchOtaStatus(forceRefresh: forceRefresh)
            ota = fetched
            if selectedChannel != fetched.channel {
                programmaticChannel = fetched.channel
                selectedChannel = fetched.channel
            }
            didHydrateChannel = true
            lastTrialActive = fetched.trialActive
            if fetched.trialActive, let pending = fetched.pendingVersion {
                awaitingRestartVersion = pending
                return
            }
            guard !fetched.trialActive else { return }
            checkResult = try await session.client.checkOta(channel: selectedChannel)
            errorMessage = nil
        }
    }

    private func checkChannel(_ channel: OtaChannel) async {
        await performAction(busy: { isChecking = $0 }, onError: { errorMessage = $0 }) {
            checkResult = try await session.client.checkOta(channel: channel)
            errorMessage = nil
        }
    }

    private func applyUpdate(_ manifest: OtaManifest) async {
        completedVersion = nil
        installingTargetVersion = manifest.version
        isInstalling = true
        defer { isInstalling = false }
        do {
            let updated = try await session.client.applyOta(OtaApplyRequest(channel: selectedChannel, version: manifest.version, buildSeq: manifest.buildSeq))
            ota = updated
            lastTrialActive = updated.trialActive
            let target = updated.pendingVersion ?? manifest.version
            installingTargetVersion = target
            awaitingRestartVersion = target
            statusBanner = "Update staged. Restarting into v\(target)."
        } catch AgentClientError.transport {
            awaitingRestartVersion = manifest.version
        } catch {
            installingTargetVersion = nil
            errorMessage = error.localizedDescription
        }
    }

    private func triggerRollback() async {
        errorMessage = nil
        await performAction(busy: { isInstalling = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.rollbackOta()
            ota = updated
            lastTrialActive = updated.trialActive
            installingTargetVersion = nil
            awaitingRestartVersion = nil
            completedVersion = nil
            statusBanner = "Manual rollback requested. Active slot: \(updated.activeSlot.uppercased())."
        }
    }

    private func pollForRestartCompletion(targetVersion: String) async {
        if session.client.demoMode { return }
        while !Task.isCancelled {
            try? await Task.sleep(for: .milliseconds(1500))
            if Task.isCancelled { return }
            guard let fetched = try? await session.client.fetchOtaStatus(forceRefresh: true) else { continue }
            ota = fetched
            lastTrialActive = fetched.trialActive
            if !fetched.trialActive && fetched.currentVersion == targetVersion {
                installingTargetVersion = nil
                awaitingRestartVersion = nil
                completedVersion = fetched.currentVersion
                statusBanner = "Updated to OpenLinklan v\(fetched.currentVersion)."
                checkResult = try? await session.client.checkOta(channel: nil)
                return
            }
            if !fetched.trialActive, let reason = fetched.lastRollbackReason, !reason.isEmpty {
                installingTargetVersion = nil
                awaitingRestartVersion = nil
                errorMessage = "Update rolled back: \(reason)"
                return
            }
        }
    }
}
