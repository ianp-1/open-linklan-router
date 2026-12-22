import SwiftUI

struct SpeedtestCard: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?

    @State private var result: SpeedtestResponse?
    @State private var durationS = 5
    @State private var targetUrl = ""
    @State private var isRunning = false

    private func gradeTone(_ grade: BufferbloatGrade) -> PillTone {
        switch grade {
        case .aPlus, .a: .good
        case .b, .c: .warn
        default: .bad
        }
    }

    var body: some View {
        CalmCard {
            HStack {
                HStack(spacing: 4) {
                    Text("Speedtest & Bufferbloat").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About Speedtest",
                        text: "Measures download/upload throughput directly on the router while sampling idle and loaded latency to grade bufferbloat (A+ through F)."
                    )
                }
                Spacer()
                if isRunning { ProgressView().controlSize(.small) }
                if let result, result.ok {
                    StatusPill("Grade \(result.grade.displayLabel)", tone: gradeTone(result.grade))
                        .accessibilityIdentifier("speedtest.grade.pill")
                }
            }

            if let result {
                if let err = result.error, !err.isEmpty, !result.ok {
                    StatusBanner(err, tone: .bad)
                } else {
                    HStack(spacing: DesignTokens.Spacing.lg) {
                        VStack(alignment: .leading, spacing: 2) {
                            Label("Download", systemImage: "arrow.down.circle.fill")
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.skyDownloadText)
                            Text(String(format: "%.1f Mbps", result.dlMbps))
                                .font(DesignTokens.Typography.metricHero)
                                .foregroundStyle(DesignTokens.Colors.inkPrimary)
                        }
                        Spacer()
                        VStack(alignment: .trailing, spacing: 2) {
                            Label("Upload", systemImage: "arrow.up.circle.fill")
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.violetUploadText)
                            Text(String(format: "%.1f Mbps", result.ulMbps))
                                .font(DesignTokens.Typography.metricHero)
                                .foregroundStyle(DesignTokens.Colors.inkPrimary)
                        }
                    }

                    Divider()

                    KeyValueRow("Bufferbloat", value: String(format: "%@ (+%.1f ms)", result.grade.displayLabel, result.bloatMs), style: .numeric, valueColor: gradeTone(result.grade).colors.fg)
                    KeyValueRow("Idle / Loaded RTT", value: String(format: "%.1f ms / %.1f ms", result.idleRttMs, result.loadedRttMs), style: .numeric)
                    KeyValueRow("Transferred", value: "↓ \(Formatters.bytes(result.bytesDownloaded)) · ↑ \(Formatters.bytes(result.bytesUploaded))", style: .numeric)
                    KeyValueRow("Duration", value: String(format: "%.1f s", Double(result.durationMs) / 1000.0), style: .numeric)
                }
            } else {
                CalmEmptyStateRow(icon: "speedometer", message: "No speedtest results yet.")
            }

            CalmDisclosureSection("Test Options") {
                Stepper("Duration: \(durationS)s", value: $durationS, in: 2...15)
                    .font(DesignTokens.Typography.body)
                CalmLabeledField("Custom Target URL (optional)", placeholder: "Default router target", text: $targetUrl, keyboard: .URL)
            }

            CalmActionButton(isRunning ? "Running Speedtest…" : "Run Speedtest", systemImage: "speedometer", role: .primary) {
                Task { await runTest() }
            }
            .disabled(isRunning)
            .accessibilityIdentifier("speedtest.run.button")
        }
    }

    private func runTest() async {
        errorMessage = nil
        let cleanTarget = targetUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let req = SpeedtestRequest(
            targetUrl: cleanTarget.isEmpty ? nil : cleanTarget,
            durationS: durationS
        )
        await performAction(busy: { isRunning = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.runSpeedtest(req)
            result = res
            if res.ok {
                statusBanner = String(format: "Speedtest complete: ↓ %.1f / ↑ %.1f Mbps (Grade %@)", res.dlMbps, res.ulMbps, res.grade.displayLabel)
            } else {
                errorMessage = res.error ?? "Speedtest failed."
            }
        }
    }
}
