import SwiftUI
import WidgetKit

struct RouterSpeedtestControlWidget: ControlWidget {
    static let kind = "OpenLinklanSpeedtestControl"

    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: Self.kind) {
            ControlWidgetButton(action: LaunchRouterQuickActionIntent(action: .runSpeedtest)) {
                Label("Speedtest", systemImage: "speedometer")
            }
        }
        .displayName("LA7-5G Speedtest")
        .description("Opens OpenLinklan to run a throughput and bufferbloat check.")
    }
}
