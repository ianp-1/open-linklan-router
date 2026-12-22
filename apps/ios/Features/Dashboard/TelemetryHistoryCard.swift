import Charts
import SwiftUI

enum HistoryMetricMode: String, CaseIterable, Identifiable {
    case rf, latency, throughput
    var id: String { rawValue }
    var title: String {
        switch self {
        case .rf: "RF Signal"
        case .latency: "WAN RTT"
        case .throughput: "Throughput"
        }
    }
}

struct TelemetryHistoryCard: View {
    @Bindable var session: AppSession

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var window: TelemetryHistoryWindow = .hours24
    @State private var metric: HistoryMetricMode = .rf
    @State private var buckets: [TelemetryHistoryBucket] = []
    @State private var isLoading = false
    @State private var errorMessage: String?

    private var avgRsrp: Double? {
        guard !buckets.isEmpty else { return nil }
        return buckets.reduce(0.0) { $0 + $1.rsrp } / Double(buckets.count)
    }

    private var avgRtt: Double? {
        let vals = buckets.compactMap(\.rttMs)
        guard !vals.isEmpty else { return nil }
        return vals.reduce(0.0, +) / Double(vals.count)
    }

    private var maxLoss: Double? {
        buckets.compactMap(\.lossPct).max()
    }

    var body: some View {
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                HStack(spacing: 4) {
                    Text("RF & WAN History").font(DesignTokens.Typography.sectionHeading)
                    CalmInfoHint(
                        "About RF & WAN History",
                        text: window == .hours24
                            ? "5-minute buckets over the last 24 hours."
                            : "1-hour buckets over the last 7 days."
                    )
                }
                Spacer(minLength: DesignTokens.Spacing.xs)
                if isLoading { ProgressView().controlSize(.small) }
                Picker("Window", selection: $window) {
                    ForEach([TelemetryHistoryWindow.hours24, .days7]) { option in
                        Text(option.title).tag(option)
                    }
                }
                .pickerStyle(.segmented)
                .frame(maxWidth: 104)
                .accessibilityIdentifier("history.window.picker")
                .sensoryFeedback(.selection, trigger: window)
            }

            Picker("Metric", selection: $metric) {
                ForEach(HistoryMetricMode.allCases) { m in
                    Text(m.title).tag(m)
                }
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("history.metric.picker")
            .sensoryFeedback(.selection, trigger: metric)

            if let errorMessage {
                ErrorBanner(errorMessage, onRetry: { Task { await loadHistory(forceRefresh: true) } }) {
                    self.errorMessage = nil
                }
            }

            if buckets.isEmpty {
                CalmEmptyStateRow(
                    icon: "chart.xyaxis.line",
                    message: isLoading ? "Loading historical RF buckets…" : "No \(window.title) history buckets recorded yet."
                )
            } else {
                summaryRow
                historyChart
                    .frame(height: 164)
                    .calmAnimation(.easeOut(duration: 0.16), value: metric, reduceMotion: reduceMotion)
            }
        }
        .task(id: "\(session.reloadGeneration)-\(window.rawValue)") {
            await loadHistory(forceRefresh: false)
        }
    }

    private var summaryRow: some View {
        HStack(spacing: DesignTokens.Spacing.md) {
            if let rsrp = avgRsrp {
                Text(String(format: "Avg RSRP %.0f dBm", rsrp))
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
            }
            if let rtt = avgRtt {
                Text(String(format: "RTT %.0f ms", rtt))
                    .foregroundStyle(DesignTokens.Colors.skyDownloadText)
            }
            Spacer()
            if let loss = maxLoss, loss > 0 {
                Text(String(format: "Peak Loss %.1f%%", loss))
                    .foregroundStyle(loss >= 5 ? DesignTokens.Colors.amberCaution : DesignTokens.Colors.inkMuted)
            } else {
                Text("\(buckets.count) buckets")
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }
        }
        .font(DesignTokens.Typography.numericLabel)
    }

    private var historyChart: some View {
        Chart(buckets) { bucket in
            switch metric {
            case .rf:
                LineMark(
                    x: .value("Time", bucket.timestamp),
                    y: .value("RSRP", bucket.rsrp)
                )
                .foregroundStyle(DesignTokens.Colors.cobaltAction)
                .lineStyle(StrokeStyle(lineWidth: 2))
                .interpolationMethod(.monotone)
            case .latency:
                if let rtt = bucket.rttMs {
                    AreaMark(
                        x: .value("Time", bucket.timestamp),
                        y: .value("RTT", rtt)
                    )
                    .foregroundStyle(DesignTokens.Colors.amberCaution.opacity(0.18))
                    .interpolationMethod(.monotone)
                    LineMark(
                        x: .value("Time", bucket.timestamp),
                        y: .value("RTT", rtt)
                    )
                    .foregroundStyle(DesignTokens.Colors.amberCaution)
                    .lineStyle(StrokeStyle(lineWidth: 2))
                    .interpolationMethod(.monotone)
                }
            case .throughput:
                LineMark(
                    x: .value("Time", bucket.timestamp),
                    y: .value("Mbps", bucket.dlMbps),
                    series: .value("Direction", "Download")
                )
                .foregroundStyle(DesignTokens.Colors.skyDownload)
                .lineStyle(StrokeStyle(lineWidth: 2))
                .interpolationMethod(.monotone)
                LineMark(
                    x: .value("Time", bucket.timestamp),
                    y: .value("Mbps", bucket.ulMbps),
                    series: .value("Direction", "Upload")
                )
                .foregroundStyle(DesignTokens.Colors.violetUpload)
                .lineStyle(StrokeStyle(lineWidth: 2))
                .interpolationMethod(.monotone)
            }
        }
        .chartYAxis { AxisMarks(position: .leading) }
        .chartYAxisLabel(metric == .rf ? "dBm" : (metric == .latency ? "ms" : "Mbps"))
    }

    private func loadHistory(forceRefresh: Bool) async {
        isLoading = true
        defer { isLoading = false }
        do {
            let res = try await session.client.fetchTelemetryHistory(window: window, forceRefresh: forceRefresh)
            buckets = res.buckets ?? []
            errorMessage = nil
        } catch {
            if !(error is CancellationError) {
                errorMessage = Formatters.errorText(error)
            }
        }
    }
}
