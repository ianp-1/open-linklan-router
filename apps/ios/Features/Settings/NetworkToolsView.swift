import SwiftUI

struct NetworkToolsView: View {
    @Bindable var session: AppSession

    private var netDiagnostics: NetDiagnosticsResponse? {
        get { session.featureCache.netDiagnostics }
        nonmutating set { session.featureCache.netDiagnostics = newValue }
    }
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isLoadingNet = false

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await refreshNetDiagnostics(forceRefresh: true) } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await refreshNetDiagnostics(forceRefresh: true) },
            dismissKeyboard: true
        ) {
            SpeedtestCard(session: session, statusBanner: $statusBanner, errorMessage: $errorMessage)

            ActiveNetToolsCard(session: session, statusBanner: $statusBanner, errorMessage: $errorMessage)

            if let netDiagnostics {
                NetDiagnosticsCard(snapshot: netDiagnostics, isLoading: isLoadingNet) {
                    Task { await refreshNetDiagnostics(forceRefresh: true) }
                }
            } else {
                CalmLoadingCard(title: "Network & Routing Plane")
            }
        }
        .navigationTitle("Network Tools")
        .navigationBarTitleDisplayMode(.inline)
        .task(id: session.reloadGeneration) { await refreshNetDiagnostics(forceRefresh: false) }
    }

    private func refreshNetDiagnostics(forceRefresh: Bool) async {
        await performAction(busy: { isLoadingNet = $0 }, onError: { errorMessage = $0 }) {
            netDiagnostics = try await session.client.fetchNetDiagnostics(forceRefresh: forceRefresh)
        }
    }
}
