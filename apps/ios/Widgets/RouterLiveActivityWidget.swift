import SwiftUI
import WidgetKit
#if canImport(ActivityKit)
import ActivityKit

struct RouterLiveActivityWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: RouterLiveActivityAttributes.self) { context in
            RouterLiveActivityBannerView(
                routerName: context.attributes.routerName,
                state: context.state,
                isStale: context.isStale
            )
            .activityBackgroundTint(Color(.secondarySystemBackground).opacity(0.92))
            .activitySystemActionForegroundColor(WidgetPalette.skyDownload)
        } dynamicIsland: { context in
            let stale = context.isStale
            let hasWarn = stale || context.state.alertBadge != nil
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    VStack(alignment: .leading, spacing: 2) {
                        wanPill(context.state, isStale: stale)
                        Text(context.state.primaryBand)
                            .font(.caption.monospacedDigit().weight(.medium))
                            .foregroundStyle(.secondary)
                    }
                }
                DynamicIslandExpandedRegion(.trailing) {
                    VStack(alignment: .trailing, spacing: 2) {
                        Text(String(format: "%.0f dBm", context.state.rsrp))
                            .font(.caption.monospacedDigit().weight(.semibold))
                            .foregroundStyle(stale ? Color.secondary : WidgetPalette.qualityColor(context.state.signalQuality))
                        Label("\(context.state.batteryPct)%", systemImage: batterySymbolName(for: context.state.batteryPct))
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
                DynamicIslandExpandedRegion(.center) {
                    if stale {
                        Label("Stale", systemImage: "clock.badge.exclamationmark")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(WidgetPalette.amberCaution)
                            .lineLimit(1)
                    } else if let alert = context.state.alertBadge {
                        Label(alert, systemImage: "exclamationmark.triangle.fill")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(WidgetPalette.amberCaution)
                            .lineLimit(1)
                    } else {
                        Text(context.state.carrierName)
                            .font(.caption.weight(.semibold))
                            .lineLimit(1)
                    }
                }
                DynamicIslandExpandedRegion(.bottom) {
                    HStack(spacing: 12) {
                        Label(String(format: "%.1f Mbps", context.state.dlMbps), systemImage: "arrow.down")
                            .foregroundStyle(WidgetPalette.skyDownload)
                        Label(String(format: "%.1f Mbps", context.state.ulMbps), systemImage: "arrow.up")
                            .foregroundStyle(WidgetPalette.violetUpload)
                        Spacer()
                        Text(stale ? "Open app" : context.state.signalQuality.capitalized)
                            .foregroundStyle(stale ? WidgetPalette.amberCaution : WidgetPalette.qualityColor(context.state.signalQuality))
                    }
                    .font(.caption.monospacedDigit().weight(.semibold))
                    .opacity(stale ? 0.7 : 1.0)
                    .padding(.horizontal, 4)
                }
            } compactLeading: {
                HStack(spacing: 3) {
                    Image(systemName: stale ? "clock.badge.exclamationmark" : (context.state.alertBadge != nil ? "exclamationmark.triangle.fill" : "antenna.radiowaves.left.and.right"))
                        .font(.caption)
                        .foregroundStyle(hasWarn ? WidgetPalette.amberCaution : WidgetPalette.skyDownload)
                    Text(stale ? "Stale" : context.state.activeWan)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(stale ? WidgetPalette.amberCaution : Color.primary)
                        .lineLimit(1)
                }
            } compactTrailing: {
                Text(String(format: "%.0fdB", context.state.rsrp))
                    .font(.caption.monospacedDigit().weight(.semibold))
                    .foregroundStyle(stale ? Color.secondary : WidgetPalette.qualityColor(context.state.signalQuality))
            } minimal: {
                Image(systemName: stale ? "clock.badge.exclamationmark" : (context.state.alertBadge != nil ? "exclamationmark.triangle.fill" : "antenna.radiowaves.left.and.right"))
                    .font(.caption)
                    .foregroundStyle(hasWarn ? WidgetPalette.amberCaution : WidgetPalette.qualityColor(context.state.signalQuality))
            }
            .keylineTint(stale ? WidgetPalette.amberCaution : WidgetPalette.skyDownload)
        }
    }

    private func wanPill(_ state: RouterLiveActivityAttributes.ContentState, isStale: Bool) -> some View {
        let isWarn = isStale || state.alertBadge != nil
        let color = isWarn ? WidgetPalette.amberCaution : WidgetPalette.skyDownload
        return Text(state.activeWan)
            .font(.caption.monospacedDigit().weight(.bold))
            .foregroundStyle(color)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(color.opacity(0.16), in: Capsule())
    }
}

private struct RouterLiveActivityBannerView: View {
    let routerName: String
    let state: RouterLiveActivityAttributes.ContentState
    let isStale: Bool

    var body: some View {
        let pillTint = (isStale || state.alertBadge != nil) ? WidgetPalette.amberCaution : WidgetPalette.skyDownload
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text(state.activeWan)
                    .font(.footnote.monospacedDigit().weight(.bold))
                    .foregroundStyle(pillTint)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 2)
                    .background(pillTint.opacity(0.16), in: Capsule())

                Text("\(routerName) · \(state.carrierName)")
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(1)

                Spacer()

                if isStale {
                    Label("Stale", systemImage: "clock.badge.exclamationmark")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(WidgetPalette.amberCaution)
                        .lineLimit(1)
                } else if let alert = state.alertBadge {
                    Label(alert, systemImage: "exclamationmark.triangle.fill")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(WidgetPalette.amberCaution)
                        .lineLimit(1)
                } else {
                    Text(state.primaryBand)
                        .font(.footnote.monospacedDigit().weight(.medium))
                        .foregroundStyle(.secondary)
                }
            }

            HStack(alignment: .firstTextBaseline, spacing: 12) {
                HStack(spacing: 4) {
                    Text(String(format: "%.0f dBm", state.rsrp))
                        .font(.title3.monospacedDigit().weight(.semibold))
                    Text(isStale ? "Open app to refresh" : state.signalQuality.capitalized)
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(isStale ? WidgetPalette.amberCaution : WidgetPalette.qualityColor(state.signalQuality))
                        .lineLimit(1)
                }

                Spacer()

                HStack(spacing: 10) {
                    Text(String(format: "↓ %.1f", state.dlMbps))
                        .foregroundStyle(WidgetPalette.skyDownload)
                    Text(String(format: "↑ %.1f", state.ulMbps))
                        .foregroundStyle(WidgetPalette.violetUpload)
                    Label("\(state.batteryPct)%", systemImage: batterySymbolName(for: state.batteryPct))
                        .foregroundStyle(.secondary)
                }
                .font(.footnote.monospacedDigit().weight(.semibold))
            }
            .opacity(isStale ? 0.68 : 1.0)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(String(format: "%@, %@, active WAN %@, %.0f dBm %@, download %.1f, upload %.1f megabits per second, battery %d percent%@%@", routerName, state.carrierName, state.activeWan, state.rsrp, state.signalQuality, state.dlMbps, state.ulMbps, state.batteryPct, state.alertBadge.map { ", alert \($0)" } ?? "", isStale ? ", stale reading, open app to refresh" : ""))
    }
}
private func batterySymbolName(for percent: Int) -> String {
    switch percent {
    case 90...: return "battery.100percent"
    case 65...: return "battery.75percent"
    case 40...: return "battery.50percent"
    case 15...: return "battery.25percent"
    default: return "battery.0percent"
    }
}
#endif
