import SwiftUI

struct WifiAcsCard: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    @Bindable var session: AppSession
    let currentBand: SoftApBand
    let onChannelSwitched: (Int) -> Void
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?

    @State private var result: WifiAcsResponse?
    @State private var isScanning = false

    var body: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            HStack(spacing: DesignTokens.Spacing.xs) {
                Text("Switch to the clearest nearby Wi-Fi channel.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                CalmInfoHint(
                    "About Channel Optimization",
                    text: "Scans nearby Wi-Fi interference and switches to the clearest channel automatically."
                )
                Spacer(minLength: 4)
                if isScanning { ProgressView().controlSize(.small) }
            }

            actionButtonsSection

            if let result {
                if result.suppressed {
                    StatusBanner(
                        result.suppressionReason ?? "Channel switch paused by router safety policy.",
                        tone: .warn
                    )
                }

                HStack {
                    if let cur = result.currentChannel {
                        KeyValueRow("Current Channel", value: "Ch \(cur)", style: .numeric)
                    }
                    if let rec = result.recommendedChannel {
                        StatusPill(
                            result.switched ? "Switched to Ch \(rec)" : "Best: Ch \(rec)",
                            tone: result.switched ? .good : .accent
                        )
                    }
                }

                if !result.candidates.isEmpty {
                    CalmDisclosureSection(
                        "Channel Scores",
                        summary: "\(result.candidates.count) channels",
                        defaultExpanded: false
                    ) {
                        let sorted = result.candidates.sorted { $0.score > $1.score }
                        ForEach(sorted) { candidate in
                            HStack(spacing: DesignTokens.Spacing.sm) {
                                VStack(alignment: .leading, spacing: 2) {
                                    HStack(spacing: 6) {
                                        Text("Ch \(candidate.channel)")
                                            .font(DesignTokens.Typography.numericValue)
                                        Text("\(candidate.freqMhz) MHz · \(candidate.band.uppercased())")
                                            .font(DesignTokens.Typography.label)
                                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                                    }
                                    let rssiText = candidate.maxRssiDbm.map { "Peak \($0) dBm" } ?? "Clear"
                                    Text("\(candidate.bssCount) nearby networks · \(rssiText)")
                                        .font(DesignTokens.Typography.label)
                                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                                }
                                Spacer()
                                StatusPill(
                                    "Score \(candidate.score)",
                                    tone: scoreTone(candidate.score),
                                    showDot: candidate.channel == result.recommendedChannel
                                )
                            }
                        }
                    }
                }
            }
        }
        .accessibilityIdentifier("softap.acs.card")
    }

    @ViewBuilder
    private var actionButtonsSection: some View {
        let applyButton = CalmActionButton("Find Best Channel", systemImage: "wand.and.stars", role: .primary) {
            Task { await runAcs(apply: true) }
        }
        .disabled(isScanning)
        .accessibilityIdentifier("softap.acs.apply")

        let scanButton = CalmActionButton("Scan Only", role: .secondary, fullWidth: dynamicTypeSize.isAccessibilitySize) {
            Task { await runAcs(apply: false) }
        }
        .disabled(isScanning)
        .accessibilityIdentifier("softap.acs.scan")

        if dynamicTypeSize.isAccessibilitySize {
            VStack(spacing: DesignTokens.Spacing.sm) {
                applyButton
                scanButton
            }
        } else {
            HStack(spacing: DesignTokens.Spacing.sm) {
                applyButton
                scanButton
            }
        }
    }

    private func scoreTone(_ score: Int) -> PillTone {
        if score >= 80 { return .good }
        if score >= 60 { return .warn }
        return .bad
    }

    private func runAcs(apply: Bool) async {
        errorMessage = nil
        let req = WifiAcsRequest(apply: apply, band: currentBand, force: false)
        await performAction(busy: { isScanning = $0 }, onError: { errorMessage = $0 }) {
            let resp = try await session.client.triggerWifiAcs(req)
            result = resp
            if resp.switched, let ch = resp.recommendedChannel {
                onChannelSwitched(ch)
                statusBanner = "Switched Wi-Fi to Channel \(ch)."
            } else if resp.suppressed {
                statusBanner = resp.suppressionReason ?? "Channel scan complete (switch paused)."
            } else if let ch = resp.recommendedChannel {
                statusBanner = "Channel scan complete: Channel \(ch) is clearest."
            }
        }
    }
}
