import SwiftUI

@main
struct OpenLinklanApp: App {
    @Environment(\.scenePhase) private var scenePhase
    @State private var session = AppSession()

    var body: some Scene {
        WindowGroup {
            RootShellView(session: session)
                .task {
                    await session.bootstrap()
                }
                .onOpenURL { url in
                    session.handleDeepLink(url)
                }
                .onChange(of: scenePhase) { _, newPhase in
                    session.handleScenePhase(newPhase)
                }
        }
    }
}
