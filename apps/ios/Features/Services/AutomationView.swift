import SwiftUI

struct AutomationView: View {
    @Bindable var session: AppSession

    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var refreshNonce = 0

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { refreshNonce += 1 },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { refreshNonce += 1 },
            dismissKeyboard: true
        ) {
            SchedulerSection(
                session: session,
                statusBanner: $statusBanner,
                errorMessage: $errorMessage,
                refreshTrigger: session.reloadGeneration,
                manualRefreshNonce: refreshNonce
            )

            RouterAlertsCard(
                session: session,
                statusBanner: $statusBanner,
                errorMessage: $errorMessage,
                refreshTrigger: session.reloadGeneration,
                manualRefreshNonce: refreshNonce
            )
        }
        .accessibilityIdentifier("automation.view")
    }
}
