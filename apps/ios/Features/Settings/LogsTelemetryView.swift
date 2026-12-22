import SwiftUI

struct LogsTelemetryView: View {
    @Bindable var session: AppSession

    private var bundle: DiagnosticsBundle? {
        get { session.featureCache.diagnosticsBundle }
        nonmutating set { session.featureCache.diagnosticsBundle = newValue }
    }
    @State private var exportedJson = "{}"
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isWorking = false

    private static func formatBundleJson(_ bundle: DiagnosticsBundle) -> String {
        let encoder = ContractDateCodec.makeEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        return (try? encoder.encode(bundle)).flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
    }

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await refreshBundle() } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await refreshBundle() },
            dismissKeyboard: true
        ) {
            if let bundle {
                CalmCard {
                    HStack {
                        Text("Redacted Diagnostics Bundle").font(DesignTokens.Typography.sectionHeading)
                        Spacer()
                        if isWorking { ProgressView().controlSize(.small) }
                        StatusPill(bundle.health.status.rawValue.uppercased(), tone: bundle.health.status == .ok ? .good : .warn)
                    }

                    HStack(spacing: DesignTokens.Spacing.sm) {
                        CalmActionButton("Refresh", role: .secondary) { Task { await refreshBundle() } }
                            .disabled(isWorking)
                        CalmActionButton("Copy", role: .secondary) {
                            QrImageDecoder.copyToPasteboard(exportedJson)
                            statusBanner = "Copied redacted diagnostics bundle"
                        }
                        ShareLink(item: exportedJson, preview: SharePreview("\(bundle.routerModel.isEmpty ? "Router" : bundle.routerModel) Diagnostics Bundle")) {
                            CalmButtonLabel("Export", systemImage: "square.and.arrow.up", role: .primary)
                        }
                        .buttonStyle(CalmPressButtonStyle())
                    }

                    CalmDisclosureSection("View Logs & Error Counts") {
                        if bundle.rildErrorCounts.isEmpty {
                            CalmEmptyStateRow(icon: "checkmark.shield", message: "Zero rild errors recorded.")
                        } else {
                            ForEach(bundle.rildErrorCounts.keys.sorted(), id: \.self) { key in
                                KeyValueRow(key, value: "\(bundle.rildErrorCounts[key] ?? 0)", style: .numeric)
                            }
                        }
                        Divider()
                        if bundle.recentLogs.isEmpty {
                            CalmEmptyStateRow(icon: "doc.text", message: "No recent diagnostic log lines.")
                        } else {
                            ForEach(bundle.recentLogs, id: \.self) { line in
                                Text(line).font(DesignTokens.Typography.monoData).foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                        }
                    }
                }
            } else {
                CalmLoadingCard(title: "Redacted Diagnostics Bundle")
            }

            ObservabilitySection(session: session, statusBanner: $statusBanner, errorMessage: $errorMessage)
        }
        .navigationTitle("Logs & Telemetry")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear {
            if let bundle, exportedJson == "{}" {
                exportedJson = Self.formatBundleJson(bundle)
            }
        }
        .task(id: session.reloadGeneration) { await refreshBundle() }
    }

    private func refreshBundle() async {
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let fetched = try await session.client.fetchDiagnosticsBundle()
            bundle = fetched
            exportedJson = Self.formatBundleJson(fetched)
        }
    }
}
