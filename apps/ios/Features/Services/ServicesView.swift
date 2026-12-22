import SwiftUI

struct ServicesView: View {
    @Bindable var session: AppSession

    var body: some View {
        CalmSubTabShell(
            tabs: ServicesSubTab.allCases,
            selection: $session.servicesSubTab,
            title: \.shortTitle,
            accessibilityTitle: \.title,
            identifier: { "services.subtab.\($0.rawValue)" }
        ) {
            switch session.servicesSubTab {
            case .vpn: TailscaleView(session: session)
            case .dns: DohView(session: session)
            case .automation: AutomationView(session: session)
            case .plugins: PluginsView(session: session)
            }
        }
    }
}
