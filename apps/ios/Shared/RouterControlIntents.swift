import AppIntents
import Foundation

enum RouterControlActionKind: String, Codable, Sendable, AppEnum {
    case openSignalFinder = "signal_finder"
    case runSpeedtest = "speedtest"

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Router Quick Action"
    static let caseDisplayRepresentations: [RouterControlActionKind: DisplayRepresentation] = [
        .openSignalFinder: "Signal Finder",
        .runSpeedtest: "Speedtest",
    ]
}

enum RouterControlActionStore {
    private static let key = "pending_control_center_action"

    static func enqueue(_ action: RouterControlActionKind, suiteName: String = AppGroupSnapshot.appGroupSuite) {
        UserDefaults(suiteName: suiteName)?.set(action.rawValue, forKey: key)
    }

    static func consume(suiteName: String = AppGroupSnapshot.appGroupSuite) -> RouterControlActionKind? {
        guard let defaults = UserDefaults(suiteName: suiteName),
              let raw = defaults.string(forKey: key),
              let action = RouterControlActionKind(rawValue: raw) else {
            return nil
        }
        defaults.removeObject(forKey: key)
        return action
    }
}

struct LaunchRouterQuickActionIntent: AppIntent {
    static let title: LocalizedStringResource = "Run Router Quick Action"
    static let description = IntentDescription("Opens OpenLinklan to run a LA7-5G quick action from Control Center.")
    static let openAppWhenRun = true

    @Parameter(title: "Action") var action: RouterControlActionKind

    init() {
        self.action = .runSpeedtest
    }

    init(action: RouterControlActionKind) {
        self.action = action
    }

    func perform() async throws -> some IntentResult {
        RouterControlActionStore.enqueue(action)
        return .result()
    }
}
