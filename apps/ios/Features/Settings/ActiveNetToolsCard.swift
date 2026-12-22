import SwiftUI

struct ActiveNetToolsCard: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?

    private enum ToolTab: String, CaseIterable, Identifiable {
        case ping, traceroute, dns
        var id: String { rawValue }
        var title: String {
            switch self {
            case .ping: "Ping"
            case .traceroute: "Traceroute"
            case .dns: "DNS"
            }
        }
    }

    @State private var selectedTool: ToolTab = .ping
    @State private var target = "1.1.1.1"
    @State private var pingCount = 4
    @State private var maxHops = 15
    @State private var dnsServer = ""
    @State private var dnsRecordType: DnsRecordType = .a
    @State private var isRunning = false
    @State private var pingResult: PingResponse?
    @State private var tracerouteResult: TracerouteResponse?
    @State private var dnsResult: DnsLookupResponse?

    private var copyableOutput: String? {
        switch selectedTool {
        case .ping:
            pingResult?.output
        case .traceroute:
            tracerouteResult?.output
        case .dns:
            dnsResult.map { res in
                let header = "\(res.hostname) (\(res.recordType)) via \(res.server) [\(res.durationMs) ms]"
                if let err = res.error, !err.isEmpty { return "\(header)\nError: \(err)" }
                return ([header] + res.records).joined(separator: "\n")
            }
        }
    }

    var body: some View {
        CalmCard {
            HStack {
                Text("Active Network Diagnostics").font(DesignTokens.Typography.sectionHeading)
                Spacer()
                if isRunning { ProgressView().controlSize(.small) }
            }

            SegmentedPillBar(
                tabs: ToolTab.allCases,
                selection: $selectedTool,
                title: \.title,
                identifier: { "diagnostics.tool.\($0.rawValue)" }
            )

            CalmLabeledField(
                selectedTool == .dns ? "Hostname" : "Target Host or IP",
                placeholder: selectedTool == .dns ? "example.com" : "1.1.1.1",
                text: $target,
                accessibilityLabel: "Diagnostic target"
            )

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: DesignTokens.Spacing.xs) {
                    ForEach(quickTargets, id: \.self) { preset in
                        Button {
                            target = preset
                        } label: {
                            StatusPill(preset, tone: target == preset ? .accent : .neutral, showDot: false)
                                .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
            }

            switch selectedTool {
            case .ping:
                Stepper("Count: \(pingCount) packets", value: $pingCount, in: 1...10)
                    .font(DesignTokens.Typography.body)
            case .traceroute:
                Stepper("Max hops: \(maxHops)", value: $maxHops, in: 1...30)
                    .font(DesignTokens.Typography.body)
            case .dns:
                HStack(spacing: DesignTokens.Spacing.sm) {
                    Text("Record Type").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                    Spacer()
                    Picker("Record Type", selection: $dnsRecordType) {
                        ForEach(DnsRecordType.allCases) { rtype in
                            Text(rtype.rawValue).tag(rtype)
                        }
                    }
                    .pickerStyle(.segmented)
                    .frame(maxWidth: 210)
                }
                CalmLabeledField("DNS Server (Optional)", placeholder: "1.1.1.1", text: $dnsServer, accessibilityLabel: "Optional DNS server")
            }

            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmActionButton(isRunning ? "Running..." : "Run \(selectedTool.title)", systemImage: "play.fill", role: .primary) {
                    Task { await runSelectedTool() }
                }
                .disabled(isRunning || target.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("diagnostics.tool.run")

                if let out = copyableOutput, !out.isEmpty {
                    CalmActionButton("Copy", systemImage: "doc.on.doc", role: .secondary, fullWidth: false) {
                        QrImageDecoder.copyToPasteboard(out)
                        statusBanner = "Copied \(selectedTool.title) output"
                    }
                    .accessibilityIdentifier("diagnostics.tool.copy")
                }
            }

            resultView
        }
        .accessibilityIdentifier("diagnostics.tools.card")
    }

    private var quickTargets: [String] {
        if selectedTool == .dns {
            return ["example.com", "cloudflare.com", "apple.com"]
        }
        var targets = ["1.1.1.1", "8.8.8.8", "9.9.9.9"]
        let lanIp = session.status.lanIp.trimmingCharacters(in: .whitespacesAndNewlines)
        if !lanIp.isEmpty {
            targets.append(lanIp)
        }
        return targets
    }

    @ViewBuilder
    private var resultView: some View {
        switch selectedTool {
        case .ping:
            if let res = pingResult {
                Divider()
                HStack {
                    StatusPill(res.ok ? "Reachable" : "Failed", tone: res.ok ? .good : .bad)
                    Spacer()
                    Text("\(res.received)/\(res.transmitted) rx · \(String(format: "%.0f%%", res.packetLossPct)) loss")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                if let avg = res.avgRttMs {
                    KeyValueRow("Average RTT", value: String(format: "%.1f ms", avg), style: .numeric)
                }
                Text(res.output)
                    .font(DesignTokens.Typography.codeMono)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                    .textSelection(.enabled)
            }
        case .traceroute:
            if let res = tracerouteResult {
                Divider()
                HStack {
                    StatusPill(res.ok ? "Complete" : "Partial", tone: res.ok ? .good : .warn)
                    Spacer()
                    Text("\(res.hops.count) hops · \(res.durationMs) ms")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                ForEach(res.hops) { hop in
                    KeyValueRow(
                        "Hop \(hop.hop)",
                        value: hop.timedOut ? "* * *" : "\(hop.address ?? "--") (\(hop.rttMs.map { String(format: "%.1f ms", $0) } ?? "--"))",
                        style: .monospaced
                    )
                }
            }
        case .dns:
            if let res = dnsResult {
                Divider()
                HStack {
                    StatusPill(res.ok ? "Resolved" : "Error", tone: res.ok ? .good : .bad)
                    Spacer()
                    Text("\(res.server) · \(res.durationMs) ms")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                if let err = res.error, !err.isEmpty {
                    Text(err)
                        .font(DesignTokens.Typography.monoData)
                        .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                }
                if res.records.isEmpty {
                    CalmEmptyStateRow(icon: "magnifyingglass", message: "No \(res.recordType) records returned.")
                } else {
                    ForEach(res.records, id: \.self) { record in
                        Text(record)
                            .font(DesignTokens.Typography.codeMono)
                            .foregroundStyle(DesignTokens.Colors.inkPrimary)
                            .textSelection(.enabled)
                    }
                }
            }
        }
    }

    private func runSelectedTool() async {
        let trimmed = target.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        errorMessage = nil
        await performAction(busy: { isRunning = $0 }, onError: { errorMessage = $0 }) {
            switch selectedTool {
            case .ping:
                pingResult = try await session.client.runPing(PingRequest(target: trimmed, count: pingCount, timeoutS: nil))
            case .traceroute:
                tracerouteResult = try await session.client.runTraceroute(TracerouteRequest(target: trimmed, maxHops: maxHops, timeoutS: nil))
            case .dns:
                let srv = dnsServer.trimmingCharacters(in: .whitespacesAndNewlines)
                dnsResult = try await session.client.runDnsLookup(
                    DnsLookupRequest(hostname: trimmed, server: srv.isEmpty ? nil : srv, recordType: dnsRecordType)
                )
            }
        }
    }
}
