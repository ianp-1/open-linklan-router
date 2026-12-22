import SwiftUI

struct InternetView: View {
    @Bindable var session: AppSession

    var body: some View {
        CalmSubTabShell(
            tabs: InternetSubTab.allCases,
            selection: $session.internetSubTab,
            title: \.shortTitle,
            accessibilityTitle: \.title,
            identifier: { "internet.subtab.\($0.rawValue)" }
        ) {
            switch session.internetSubTab {
            case .esim: EsimView(session: session)
            case .bandsRf: BandsRfView(session: session)
            case .wan: WanView(session: session)
            case .smsInbox: SmsInboxView(session: session)
            case .atConsole: AtConsoleView(session: session)
            }
        }
    }
}
