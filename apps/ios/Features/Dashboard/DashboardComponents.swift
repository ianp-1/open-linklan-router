import Charts
import SwiftUI

enum DashboardChartMetric: String, CaseIterable, Identifiable {
    case throughput, signal
    var id: String { rawValue }
    var title: String { self == .throughput ? "Throughput" : "RF Signal" }
}

struct SignalSpectrumGauge: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let rsrp: Double
    let sinr: Double
    let rsrq: Double
    let quality: SignalQuality
    var networkMode: String? = nil

    private var spectrumTitle: String {
        let trimmed = networkMode?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? "Cellular" : trimmed
    }

    var body: some View {
        let progress = SignalQuality.normalizedProgress(rsrp: rsrp)
        let minDbm = Int(SignalQuality.scaleMinDbm)
        let maxDbm = Int(SignalQuality.scaleMaxDbm)
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("\(spectrumTitle) Spectrum (\(minDbm) to \(maxDbm) dBm)").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                Spacer()
                Text(String(format: "%.0f dBm · %@", rsrp, quality.displayLabel))
                    .font(DesignTokens.Typography.numericLabel).foregroundStyle(DesignTokens.Colors.color(for: quality).foreground)
            }
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule()
                        .fill(LinearGradient(colors: [DesignTokens.Colors.crimsonDanger, DesignTokens.Colors.amberCaution, DesignTokens.Colors.emeraldHealthy], startPoint: .leading, endPoint: .trailing))
                        .frame(height: 8)
                    Circle()
                        .fill(DesignTokens.Colors.cardSurface)
                        .frame(width: 14, height: 14)
                        .overlay(Circle().strokeBorder(DesignTokens.Colors.inkPrimary, lineWidth: 2))
                        .offset(x: max(0, min(geo.size.width - 14, (geo.size.width - 14) * progress)))
                        .calmAnimation(.spring(response: 0.34, dampingFraction: 0.86), value: progress, reduceMotion: reduceMotion)
                }
            }
            .frame(height: 14)
            HStack {
                Text(String(format: "SINR %.1f dB", sinr))
                Spacer()
                Text(String(format: "RSRQ %.1f dB", rsrq))
            }
            .font(DesignTokens.Typography.numericLabel).foregroundStyle(DesignTokens.Colors.inkMuted)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(String(format: "%@ signal spectrum: %.0f dBm, %@, SINR %.1f dB, RSRQ %.1f dB", spectrumTitle, rsrp, quality.displayLabel, sinr, rsrq))
    }
}

struct TelemetryEventMarker: Identifiable, Equatable, Sendable {
    let index: Int
    let timestamp: Date
    let label: String
    let lane: Int

    var id: String { "\(index)-\(timestamp.timeIntervalSince1970)-\(label)" }
}

enum TelemetryEventLayout {
    static let minBadgeSpacingFraction: Double = 0.10

    static func buildMarkers(from samples: [TelemetrySample]) -> [TelemetryEventMarker] {
        let annotated = samples.compactMap { sample -> (Date, String)? in
            guard let raw = sample.eventMarker?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !raw.isEmpty else { return nil }
            return (sample.timestamp, raw)
        }.sorted { $0.0 < $1.0 }
        guard !annotated.isEmpty else { return [] }

        let minTime = samples.map(\.timestamp).min() ?? annotated[0].0
        let maxTime = samples.map(\.timestamp).max() ?? annotated[annotated.count - 1].0
        let span = max(1.0, maxTime.timeIntervalSince(minTime))

        var lastPositionByLane: [Double] = []
        return annotated.enumerated().map { offset, item in
            let normX = item.0.timeIntervalSince(minTime) / span
            let lane: Int
            if let freeLane = lastPositionByLane.firstIndex(where: { normX - $0 >= minBadgeSpacingFraction }) {
                lane = freeLane
                lastPositionByLane[freeLane] = normX
            } else {
                lane = lastPositionByLane.count
                lastPositionByLane.append(normX)
            }
            return TelemetryEventMarker(index: offset + 1, timestamp: item.0, label: item.1, lane: lane)
        }
    }
}

private struct EventMarkerWrapLayout: Layout {
    var spacing: CGFloat = 12
    var lineSpacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxWidth = proposal.width ?? .infinity
        var x: CGFloat = 0
        var y: CGFloat = 0
        var rowHeight: CGFloat = 0
        var totalWidth: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0 && x + size.width > maxWidth {
                x = 0
                y += rowHeight + lineSpacing
                rowHeight = 0
            }
            totalWidth = max(totalWidth, x + size.width)
            rowHeight = max(rowHeight, size.height)
            x += size.width + spacing
        }
        return CGSize(width: min(maxWidth, totalWidth), height: y + rowHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        var y = bounds.minY
        var rowHeight: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > bounds.minX && x + size.width > bounds.maxX {
                x = bounds.minX
                y += rowHeight + lineSpacing
                rowHeight = 0
            }
            subview.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
            rowHeight = max(rowHeight, size.height)
            x += size.width + spacing
        }
    }
}

struct ThroughputSignalChart: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let samples: [TelemetrySample]
    let sseState: SseConnectionState

    @State private var metric: DashboardChartMetric = .throughput
    @State private var selectedTimestamp: Date?

    private var eventMarkers: [TelemetryEventMarker] {
        TelemetryEventLayout.buildMarkers(from: samples)
    }

    private var selectedSample: TelemetrySample? {
        guard let selectedTimestamp, !samples.isEmpty else { return nil }
        return samples.min { abs($0.timestamp.timeIntervalSince(selectedTimestamp)) < abs($1.timestamp.timeIntervalSince(selectedTimestamp)) }
    }

    var body: some View {
        let markers = eventMarkers
        let maxLane = markers.map(\.lane).max() ?? 0
        CalmCard {
            HStack(alignment: .top, spacing: DesignTokens.Spacing.sm) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Live Telemetry").font(DesignTokens.Typography.sectionHeading).foregroundStyle(DesignTokens.Colors.inkPrimary)
                    if sseState == .stale || sseState == .offline {
                        Text("Stream \(sseState == .stale ? "stale" : "offline") · gap markers active")
                            .font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.amberCaution)
                    }
                }
                Spacer()
                Picker("Chart Metric", selection: $metric) {
                    ForEach(DashboardChartMetric.allCases) { Text($0.title).tag($0) }
                }
                .pickerStyle(.segmented).frame(maxWidth: 190).accessibilityIdentifier("dashboard.chart.picker")
                .sensoryFeedback(.selection, trigger: metric)
            }

            if samples.isEmpty {
                CalmEmptyStateRow(icon: "waveform.path.ecg", message: "Waiting for telemetry samples...").frame(height: 150)
            } else {
                legendStrip
                chartBody(markers: markers)
                    .frame(height: 176)
                    .padding(.top, markers.isEmpty ? 4 : CGFloat(24 + maxLane * 24))
                    .chartXSelection(value: $selectedTimestamp)
                    .calmAnimation(.easeOut(duration: 0.16), value: metric, reduceMotion: reduceMotion)
                eventMarkerStrip(markers)
            }
        }
    }

    @ViewBuilder
    private var legendStrip: some View {
        if let active = selectedSample ?? samples.last {
            HStack(spacing: DesignTokens.Spacing.md) {
                if metric == .throughput {
                    legendChip(DesignTokens.Colors.skyDownload, String(format: "DL %.1f Mbps", active.dlMbps), DesignTokens.Colors.skyDownloadText)
                    legendChip(DesignTokens.Colors.violetUpload, String(format: "UL %.1f Mbps", active.ulMbps), DesignTokens.Colors.violetUploadText)
                } else {
                    legendChip(DesignTokens.Colors.cobaltAction, String(format: "RSRP %.0f dBm", active.rsrp), DesignTokens.Colors.inkPrimary)
                    Text(String(format: "SINR %.1f dB", active.sinr)).font(DesignTokens.Typography.numericLabel).foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Spacer()
                if selectedSample != nil {
                    Text(active.timestamp.formatted(date: .omitted, time: .shortened)).font(DesignTokens.Typography.numericLabel).foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            }
            .accessibilityElement(children: .combine)
        }
    }

    private func legendChip(_ color: Color, _ label: String, _ textColor: Color) -> some View {
        HStack(spacing: 6) {
            Circle().fill(color).frame(width: 8, height: 8).accessibilityHidden(true)
            Text(label).font(DesignTokens.Typography.numericLabel).foregroundStyle(textColor)
        }
    }

    private func eventBadge(number: Int) -> some View {
        Text("\(number)")
            .font(DesignTokens.Typography.numericLabel)
            .foregroundStyle(DesignTokens.Colors.cardSurface)
            .frame(minWidth: 20, minHeight: 20)
            .background(DesignTokens.Colors.inkMuted, in: Circle())
            .accessibilityHidden(true)
    }

    @ViewBuilder
    private func eventMarkerStrip(_ markers: [TelemetryEventMarker]) -> some View {
        if !markers.isEmpty {
            EventMarkerWrapLayout(spacing: 12, lineSpacing: 6) {
                ForEach(markers) { marker in
                    HStack(spacing: 6) {
                        eventBadge(number: marker.index)
                        Text(marker.label)
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                            .lineLimit(1)
                    }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("Event \(marker.index): \(marker.label)")
                }
            }
            .padding(.top, 2)
        }
    }

    private func chartBody(markers: [TelemetryEventMarker]) -> some View {
        Chart {
            ForEach(Array(samples.enumerated()), id: \.offset) { _, s in
                if metric == .throughput {
                    AreaMark(x: .value("Time", s.timestamp), y: .value("Mbps", s.dlMbps))
                        .foregroundStyle(LinearGradient(colors: [DesignTokens.Colors.skyDownload.opacity(0.22), DesignTokens.Colors.skyDownload.opacity(0.02)], startPoint: .top, endPoint: .bottom))
                        .interpolationMethod(.monotone)
                    LineMark(x: .value("Time", s.timestamp), y: .value("Mbps", s.dlMbps), series: .value("Stream", "Download"))
                        .foregroundStyle(DesignTokens.Colors.skyDownload).lineStyle(StrokeStyle(lineWidth: 2)).interpolationMethod(.monotone)
                    LineMark(x: .value("Time", s.timestamp), y: .value("Mbps", s.ulMbps), series: .value("Stream", "Upload"))
                        .foregroundStyle(DesignTokens.Colors.violetUpload).lineStyle(StrokeStyle(lineWidth: 2)).interpolationMethod(.monotone)
                } else {
                    LineMark(x: .value("Time", s.timestamp), y: .value("RSRP", s.rsrp))
                        .foregroundStyle(DesignTokens.Colors.cobaltAction).lineStyle(StrokeStyle(lineWidth: 2)).interpolationMethod(.monotone)
                }
            }
            ForEach(markers) { marker in
                RuleMark(x: .value("Event", marker.timestamp))
                    .foregroundStyle(DesignTokens.Colors.inkMuted.opacity(0.5))
                    .lineStyle(StrokeStyle(lineWidth: 1, dash: [4, 4]))
                    .annotation(
                        position: .top,
                        spacing: 4 + CGFloat(marker.lane) * 24,
                        overflowResolution: .init(x: .fit(to: .chart), y: .disabled)
                    ) {
                        eventBadge(number: marker.index)
                    }
            }
            if let sel = selectedSample {
                RuleMark(x: .value("Selected", sel.timestamp)).foregroundStyle(DesignTokens.Colors.inkMuted.opacity(0.6)).lineStyle(StrokeStyle(lineWidth: 1))
                if metric == .throughput {
                    PointMark(x: .value("Selected", sel.timestamp), y: .value("Download", sel.dlMbps)).foregroundStyle(DesignTokens.Colors.skyDownload).symbolSize(48)
                    PointMark(x: .value("Selected", sel.timestamp), y: .value("Upload", sel.ulMbps)).foregroundStyle(DesignTokens.Colors.violetUpload).symbolSize(48)
                } else {
                    PointMark(x: .value("Selected", sel.timestamp), y: .value("RSRP", sel.rsrp)).foregroundStyle(DesignTokens.Colors.cobaltAction).symbolSize(48)
                }
            }
        }
        .chartYScale(domain: metric == .signal ? (-125.0)...(-65.0) : 0.0...Double(max(10.0, (samples.map { max($0.dlMbps, $0.ulMbps) }.max() ?? 10.0) * 1.15)))
        .chartYAxis { AxisMarks(position: .leading) }
        .chartYAxisLabel(metric == .signal ? "dBm" : "")
    }
}
