import SwiftUI
import UIKit
import WidgetKit

enum WidgetPalette {
    static let skyDownload = adaptive(light: (0.012, 0.412, 0.631), dark: (0.490, 0.827, 0.988))
    static let violetUpload = adaptive(light: (0.427, 0.157, 0.851), dark: (0.769, 0.710, 0.992))
    static let emeraldHealthy = adaptive(light: (0.086, 0.396, 0.204), dark: (0.290, 0.871, 0.502))
    static let amberCaution = adaptive(light: (0.604, 0.204, 0.071), dark: (0.984, 0.749, 0.141))
    static let crimsonDanger = adaptive(light: (0.725, 0.110, 0.110), dark: (0.973, 0.443, 0.443))

    static func qualityColor(_ quality: String) -> Color {
        switch quality.lowercased() {
        case "strong", "good": emeraldHealthy
        case "fair": amberCaution
        case "weak": crimsonDanger
        default: .secondary
        }
    }

    private static func adaptive(light: (Double, Double, Double), dark: (Double, Double, Double)) -> Color {
        Color(UIColor { trait in
            let c = trait.userInterfaceStyle == .dark ? dark : light
            return UIColor(red: c.0, green: c.1, blue: c.2, alpha: 1.0)
        })
    }
}

@main
struct OpenLinklanWidgetsBundle: WidgetBundle {
    var body: some Widget {
        SignalSnapshotWidget()
        #if canImport(ActivityKit)
        RouterLiveActivityWidget()
        #endif
        RouterSpeedtestControlWidget()
    }
}

struct SignalSnapshotEntry: TimelineEntry {
    let date: Date
    let snapshot: AppGroupSnapshot?
}

struct SignalSnapshotProvider: TimelineProvider {
    func placeholder(in context: Context) -> SignalSnapshotEntry {
        SignalSnapshotEntry(
            date: Date(),
            snapshot: AppGroupSnapshot(
                updatedAt: Date(), carrierName: "Carrier", networkMode: "Cellular",
                primaryBand: "--", rsrp: -90, signalQuality: "--",
                dlMbps: 0, ulMbps: 0, batteryPct: 0, clientsCount: 0,
                activeWan: "cellular"
            )
        )
    }

    func getSnapshot(in context: Context, completion: @escaping (SignalSnapshotEntry) -> Void) {
        completion(SignalSnapshotEntry(date: Date(), snapshot: AppGroupSnapshotStore.load()))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<SignalSnapshotEntry>) -> Void) {
        let now = Date()
        let snapshot = AppGroupSnapshotStore.load()
        var entries = [SignalSnapshotEntry(date: now, snapshot: snapshot)]
        if let snapshot {
            let staleAt = snapshot.updatedAt.addingTimeInterval(AppGroupSnapshot.staleThresholdSeconds + 1)
            if staleAt > now {
                entries.append(SignalSnapshotEntry(date: staleAt, snapshot: snapshot))
            }
        }
        let refresh = Calendar.current.date(byAdding: .minute, value: 15, to: now) ?? now.addingTimeInterval(900)
        completion(Timeline(entries: entries, policy: .after(refresh)))
    }
}

struct SignalSnapshotWidget: Widget {
    let kind = "OpenLinklanSignalWidget"

    var body: some WidgetConfiguration {
        StaticConfiguration(kind: kind, provider: SignalSnapshotProvider()) { entry in
            SignalSnapshotWidgetView(entry: entry)
        }
        .configurationDisplayName("LA7-5G Signal")
        .description("Live cellular signal quality, active WAN, throughput, and battery status on Home Screen and Lock Screen.")
        .supportedFamilies([.systemSmall, .systemMedium, .accessoryCircular, .accessoryRectangular, .accessoryInline])
    }
}

private struct SignalSnapshotWidgetView: View {
    @Environment(\.widgetFamily) private var family
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    let entry: SignalSnapshotEntry

    var body: some View {
        Group {
            switch family {
            case .accessoryCircular:
                accessoryCircularView
            case .accessoryRectangular:
                accessoryRectangularView
            case .accessoryInline:
                accessoryInlineView
            default:
                homeScreenView
            }
        }
        .containerBackground(for: .widget) {
            if family == .systemSmall || family == .systemMedium {
                Color(reduceTransparency ? .systemBackground : .secondarySystemBackground)
            } else {
                Color.clear
            }
        }
    }

    @ViewBuilder
    private var accessoryCircularView: some View {
        if let snap = entry.snapshot {
            let normalized = min(1.0, max(0.0, (snap.rsrp + 120.0) / 50.0))
            Gauge(value: normalized) {
                Image(systemName: "antenna.radiowaves.left.and.right")
            } currentValueLabel: {
                Text(String(format: "%.0f", snap.rsrp))
                    .font(.caption.monospacedDigit().weight(.semibold))
            }
            .gaugeStyle(.accessoryCircular)
            .accessibilityLabel(String(format: "%@ signal %.0f dBm, %@", snap.networkMode.isEmpty ? "Cellular" : AppGroupSnapshot.compactCellularBadge(for: snap.networkMode), snap.rsrp, snap.signalQuality))
        } else {
            ZStack {
                AccessoryWidgetBackground()
                Image(systemName: "antenna.radiowaves.left.and.right")
            }
        }
    }

    @ViewBuilder
    private var accessoryRectangularView: some View {
        if let snap = entry.snapshot {
            let wan = activeWanBadge(snap.activeWan, networkMode: snap.networkMode) ?? (snap.networkMode.isEmpty ? "WAN" : AppGroupSnapshot.compactCellularBadge(for: snap.networkMode))
            let stale = snap.isStale(referenceDate: entry.date)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 4) {
                    Text(stale ? "Stale" : wan).font(.caption.weight(.bold))
                    Text("· \(snap.primaryBand)").font(.caption.monospacedDigit())
                    Spacer(minLength: 2)
                    Text("\(snap.batteryPct)%").font(.caption.monospacedDigit())
                }
                Text(String(format: "%.0f dBm · %@", snap.rsrp, snap.signalQuality.capitalized))
                    .font(.caption.monospacedDigit().weight(.semibold))
                    .lineLimit(1)
                Text(String(format: "↓%.1f ↑%.1f Mbps", snap.dlMbps, snap.ulMbps))
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .opacity(stale ? 0.72 : 1.0)
            .accessibilityElement(children: .combine)
            .accessibilityLabel(String(format: "LA7-5G %@, %.0f dBm %@, download %.1f, upload %.1f megabits per second, battery %d percent%@", wan, snap.rsrp, snap.signalQuality, snap.dlMbps, snap.ulMbps, snap.batteryPct, stale ? ", stale data" : ""))
        } else {
            VStack(alignment: .leading, spacing: 2) {
                Text("LA7-5G").font(.caption.weight(.semibold))
                Text("Open app to sync").font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder
    private var accessoryInlineView: some View {
        if let snap = entry.snapshot {
            let wan = activeWanBadge(snap.activeWan, networkMode: snap.networkMode) ?? (snap.networkMode.isEmpty ? "WAN" : AppGroupSnapshot.compactCellularBadge(for: snap.networkMode))
            let stale = snap.isStale(referenceDate: entry.date)
            Label(
                String(format: "%@%@ %.0fdBm ↓%.0fM %d%%", stale ? "Stale " : "", wan, snap.rsrp, snap.dlMbps, snap.batteryPct),
                systemImage: stale ? "clock.badge.exclamationmark" : "antenna.radiowaves.left.and.right"
            )
            .lineLimit(1)
        } else {
            Label("LA7-5G", systemImage: "antenna.radiowaves.left.and.right")
        }
    }

    @ViewBuilder
    private var homeScreenView: some View {
        if let snap = entry.snapshot {
            let stale = snap.isStale(referenceDate: entry.date)
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Text(snap.carrierName).font(.footnote.weight(.semibold)).lineLimit(1)
                    Spacer()
                    if stale {
                        Label("Stale", systemImage: "clock.badge.exclamationmark")
                            .font(.footnote.weight(.semibold)).foregroundStyle(WidgetPalette.amberCaution).lineLimit(1)
                    } else if let badge = activeWanBadge(snap.activeWan, networkMode: snap.networkMode) {
                        let isWarn = (snap.wanFailoverActive == true) || (snap.captivePortalActive == true)
                        Text(badge)
                            .font(.footnote.monospacedDigit().weight(.semibold))
                            .foregroundStyle(isWarn ? WidgetPalette.amberCaution : WidgetPalette.skyDownload)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 1)
                            .background((isWarn ? WidgetPalette.amberCaution : WidgetPalette.skyDownload).opacity(0.14), in: Capsule())
                            .lineLimit(1)
                    } else {
                        Text(snap.primaryBand).font(.footnote.monospacedDigit().weight(.medium)).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(String(format: "%.0f dBm", snap.rsrp)).font(.title3.monospacedDigit().weight(.semibold)).lineLimit(1)
                    Text(snap.signalQuality.capitalized).font(.footnote.weight(.semibold)).foregroundStyle(WidgetPalette.qualityColor(snap.signalQuality)).lineLimit(1)
                    if family == .systemMedium {
                        Spacer()
                        Text(snap.networkMode).font(.footnote.monospacedDigit()).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                .opacity(stale ? 0.68 : 1.0)
                Spacer(minLength: 2)
                HStack(spacing: 8) {
                    Text(String(format: "↓ %.1f", snap.dlMbps)).foregroundStyle(WidgetPalette.skyDownload)
                    Text(String(format: "↑ %.1f", snap.ulMbps)).foregroundStyle(WidgetPalette.violetUpload)
                    Spacer()
                    Text(family == .systemMedium ? "\(snap.clientsCount) clients · \(snap.batteryPct)%" : "\(snap.batteryPct)%").foregroundStyle(.secondary)
                }
                .font(.footnote.monospacedDigit().weight(.medium))
                .lineLimit(1)
                .opacity(stale ? 0.68 : 1.0)
            }
            .accessibilityElement(children: .combine)
            .accessibilityLabel(String(format: "%@, %@, %.0f dBm %@, download %.1f, upload %.1f megabits per second, battery %d percent%@%@", snap.carrierName, snap.primaryBand, snap.rsrp, snap.signalQuality, snap.dlMbps, snap.ulMbps, snap.batteryPct, activeWanBadge(snap.activeWan, networkMode: snap.networkMode).map { ", active WAN \($0)" } ?? "", stale ? ", stale data" : ""))
        } else {
            VStack(alignment: .leading, spacing: 6) {
                Image(systemName: "antenna.radiowaves.left.and.right").font(.title3).foregroundStyle(WidgetPalette.skyDownload).accessibilityHidden(true)
                Text("LA7-5G").font(.headline)
                Text("Open app to sync").font(.footnote).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        }
    }

    private func activeWanBadge(_ raw: String?, networkMode: String?) -> String? {
        AppGroupSnapshot.compactWanBadge(activeWan: raw, networkMode: networkMode)
    }
}
