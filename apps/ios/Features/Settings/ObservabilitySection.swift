import SwiftUI

struct ObservabilitySection: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?

    private var status: ObservabilityStatus? {
        get { session.featureCache.observability }
        nonmutating set { session.featureCache.observability = newValue }
    }
    @State private var enabled = false
    @State private var endpoint = ""
    @State private var serviceName = ""
    @State private var tracesEnabled = true
    @State private var logsEnabled = true
    @State private var metricsEnabled = true
    @State private var logLevel: ObservabilityLogLevel = .debug
    @State private var metricsIntervalS = 60
    @State private var lastTestResult: ObservabilityTestResponse?
    @State private var isBusy = false
    @State private var isTesting = false
    @State private var didHydrateDraft = false

    var body: some View {
        Group {
            if let status {
                observabilityCard(status)
            } else {
                CalmLoadingCard(title: "OTLP Telemetry")
            }
        }
        .onAppear {
            if !didHydrateDraft, let status {
                applyDraft(from: status)
            }
        }
        .task(id: session.reloadGeneration) { await loadState() }
    }

    private func observabilityCard(_ status: ObservabilityStatus) -> some View {
        CalmCard {
            HStack {
                Text("OTLP Telemetry").font(DesignTokens.Typography.sectionHeading)
                Spacer()
                if isBusy || isTesting { ProgressView().controlSize(.small) }
                StatusPill(enabled ? "ON" : "OFF", tone: enabled ? .good : .neutral)
            }
            if status.envOverride {
                StatusPill("Environment override active (read-only)", tone: .warn, showDot: false)
            }
            CalmHintToggleRow(
                "Enable OTLP Telemetry",
                hint: "Automatically streams redacted OpenTelemetry traces, logs, and metrics to your configured OTLP collector. Turn off for strictly local use.",
                isOn: $enabled,
                disabled: isBusy || status.envOverride
            )

            CalmDisclosureSection("Collector & Signal Settings") {
                CalmLabeledField("OTLP Endpoint", placeholder: "https://otel.example.test", text: $endpoint, keyboard: .URL)
                    .disabled(isBusy || status.envOverride)
                CalmLabeledField("Service Name", placeholder: "Service name", text: $serviceName)
                    .disabled(isBusy || status.envOverride)

                Toggle("Export Traces", isOn: $tracesEnabled).calmToggle().disabled(isBusy || status.envOverride)
                Toggle("Export Logs", isOn: $logsEnabled).calmToggle().disabled(isBusy || status.envOverride)
                Toggle("Export Metrics", isOn: $metricsEnabled).calmToggle().disabled(isBusy || status.envOverride)

                HStack {
                    Text("Log Level").font(DesignTokens.Typography.body)
                    Spacer()
                    Picker("Log Level", selection: $logLevel) {
                        ForEach(ObservabilityLogLevel.allCases, id: \.self) { level in
                            Text(level.severityText).tag(level)
                        }
                    }
                    .pickerStyle(.segmented)
                    .frame(maxWidth: 230)
                    .disabled(isBusy || status.envOverride)
                }

                Stepper("Metrics Interval: \(metricsIntervalS)s", value: $metricsIntervalS, in: 15...3600, step: 15)
                    .font(DesignTokens.Typography.body)
                    .disabled(isBusy || status.envOverride)

                CalmActionButton("Save Telemetry Settings", role: .primary) {
                    Task { await saveSettings() }
                }
                .disabled(isBusy || status.envOverride)
                .accessibilityIdentifier("observability.save")
            }

            CalmDisclosureSection("Export Counters", summary: "\(status.exportedSpans) spans") {
                KeyValueRow("Exported Spans / Logs", value: "\(status.exportedSpans) / \(status.exportedLogs ?? 0)", style: .numeric)
                KeyValueRow("Exported Metrics / Dropped", value: "\(status.exportedMetrics ?? 0) / \(status.droppedItems ?? 0)", style: .numeric)
                if let lastOk = status.lastExportOkAt, !lastOk.isEmpty {
                    KeyValueRow("Last Export OK", value: lastOk, style: .monospaced)
                }
                if !status.headerKeys.isEmpty {
                    KeyValueRow("Configured Headers", value: status.headerKeys.joined(separator: ", "), style: .monospaced)
                }
                if enabled, let lastErr = status.lastError, !lastErr.isEmpty {
                    Text("Last export error: \(lastErr)").font(DesignTokens.Typography.monoData).foregroundStyle(DesignTokens.Colors.crimsonDanger)
                }
            }

            CalmActionButton(isTesting ? "Sending Test..." : "Send Test Telemetry", systemImage: "paperplane", role: .secondary) {
                Task { await sendTestTelemetry() }
            }
            .disabled(isBusy || isTesting)
            .accessibilityIdentifier("observability.test")

            if let res = lastTestResult {
                HStack {
                    StatusPill(res.ok ? "Test OK" : "Test Failed", tone: res.ok ? .good : .bad)
                    Spacer()
                    Text("\(res.durationMs) ms").font(DesignTokens.Typography.numericLabel).foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                if !res.traceId.isEmpty {
                    Text("trace_id: \(res.traceId)").font(DesignTokens.Typography.codeMono).foregroundStyle(DesignTokens.Colors.inkMuted).textSelection(.enabled)
                }
                if let err = res.error, !err.isEmpty {
                    Text(err).font(DesignTokens.Typography.monoData).foregroundStyle(DesignTokens.Colors.crimsonDanger)
                }
            }
        }
    }

    private func applyDraft(from fetched: ObservabilityStatus) {
        didHydrateDraft = true
        enabled = fetched.enabled
        endpoint = fetched.endpoint
        serviceName = fetched.serviceName
        tracesEnabled = fetched.tracesEnabled
        logsEnabled = fetched.logsEnabled
        metricsEnabled = fetched.metricsEnabled
        logLevel = fetched.logLevel
        metricsIntervalS = min(3600, max(15, fetched.metricsIntervalS))
    }

    private func apply(_ fetched: ObservabilityStatus) {
        status = fetched
        applyDraft(from: fetched)
    }

    private func loadState() async {
        if let fetched = try? await session.client.fetchObservabilitySettings() {
            apply(fetched)
            await session.telemetry.setServerEndpoint(fetched.endpoint)
            await session.telemetry.setRouterEnabled(fetched.enabled, persist: !fetched.envOverride)
        }
    }

    private func saveSettings() async {
        let trimmedEndpoint = endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedService = serviceName.trimmingCharacters(in: .whitespacesAndNewlines)
        await performAction(busy: { isBusy = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateObservabilitySettings(ObservabilityUpdateRequest(
                enabled: enabled,
                endpoint: trimmedEndpoint,
                serviceName: trimmedService.isEmpty ? nil : trimmedService,
                tracesEnabled: tracesEnabled,
                logsEnabled: logsEnabled,
                metricsEnabled: metricsEnabled,
                logLevel: logLevel,
                metricsIntervalS: metricsIntervalS,
                headers: nil
            ))
            apply(updated)
            await session.telemetry.setServerEndpoint(updated.endpoint)
            await session.telemetry.setRouterEnabled(updated.enabled, persist: !updated.envOverride)
            statusBanner = updated.enabled ? "OTLP telemetry settings saved" : "OTLP telemetry disabled"
        }
    }

    private func sendTestTelemetry() async {
        errorMessage = nil
        await performAction(busy: { isTesting = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.testObservability()
            lastTestResult = res
            if res.ok {
                statusBanner = "Test telemetry exported in \(res.durationMs) ms"
            } else {
                errorMessage = res.error ?? "Test telemetry export failed."
            }
            await loadState()
        }
    }
}
