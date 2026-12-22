import SwiftUI

struct Es10bProxySheet: View {
    @Bindable var session: AppSession
    let initialLpa: String
    let onComplete: () -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var smdpHost = ""
    @State private var matchingId = ""
    @State private var confirmationCode = ""
    @State private var stepLabel = "Enter an LPA activation code to relay ES9+ / ES10b via iPhone data."
    @State private var transactionId = ""
    @State private var loadResp: Es10bLoadBppResponse?
    @State private var errorMessage: String?
    @State private var isWorking = false
    @State private var isCancelling = false
    @State private var relayTask: Task<Void, Never>?

    private let smdpClient = SmdpClient()

    var body: some View {
        NavigationStack {
            CalmScreenScroll(errorMessage: errorMessage, onDismissError: { errorMessage = nil }, dismissKeyboard: true) {
                CalmCard {
                    HStack(spacing: 4) {
                        Text("Phone-Proxy ES9+ / ES10b").font(DesignTokens.Typography.sectionHeading)
                        CalmInfoHint(
                            "About Phone-Proxy Relay",
                            text: "Relays SM-DP+ HTTPS over iPhone cellular while driving the router eUICC via stateless ES10b endpoints."
                        )
                    }
                    KeyValueRow("Status", value: stepLabel)

                    CalmLabeledField("SM-DP+ Host", placeholder: "smdp.example.com", text: $smdpHost)
                    CalmLabeledField("Matching ID (optional)", placeholder: "Leave blank for EID-bound", text: $matchingId)
                    if matchingId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        Text("EID-bound (no Matching ID)")
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                    CalmLabeledField("Confirmation Code (optional)", placeholder: "Confirmation Code", text: $confirmationCode)

                    if let loadResp {
                        KeyValueRow("Installed ICCID", value: loadResp.iccidMasked ?? "Pending", monospaced: true)
                    }
                }

                CalmCard {
                    CalmActionButton(session.isDemoMode ? "Run Demo ES10b Flow" : "Run Phone-Proxy ES9+ -> ES10b", role: .primary) {
                        relayTask?.cancel()
                        relayTask = Task { await runAutomaticRelay() }
                    }
                    .disabled(isWorking || isCancelling || (!session.isDemoMode && smdpHost.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty))

                    CalmActionButton(isCancelling ? "Cancelling..." : "Cancel Session (ES10b)", role: .destructive) {
                        relayTask?.cancel()
                        relayTask = nil
                        Task { await cancelSession() }
                    }
                    .disabled(isCancelling)
                }
            }
            .navigationTitle("ES10b Phone-Proxy")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { dismiss() }.frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                }
                if isWorking {
                    ToolbarItem(placement: .topBarTrailing) { ProgressView().accessibilityLabel("Running ES10b step") }
                }
            }
            .onAppear {
                let parsed = ParsedLpaCode.parse(initialLpa)
                if parsed.valid {
                    smdpHost = parsed.smdp
                    matchingId = parsed.matchingId
                }
            }
        }
    }

    private func runAutomaticRelay() async {
        defer { relayTask = nil }
        errorMessage = nil
        let host = smdpHost.trimmingCharacters(in: .whitespacesAndNewlines)
        let match = matchingId.trimmingCharacters(in: .whitespacesAndNewlines)
        let cc = confirmationCode.trimmingCharacters(in: .whitespacesAndNewlines)
        isWorking = true
        defer { isWorking = false }
        do {
            stepLabel = "1/4 Requesting eUICC challenge..."
            let chal = try await session.client.es10bChallenge(slot: session.euicc?.slot ?? 1)
            try Task.checkCancellation()

            if session.isDemoMode {
                _ = try await session.client.es10bAuthenticateServer(
                    Es10bAuthenticateServerRequest(serverSigned1: "demo", serverSignature1: "demo", euiccCiPkIdToBeUsed: "demo", serverCertificate: "demo", matchingId: match.isEmpty ? nil : match)
                )
                _ = try await session.client.es10bPrepareDownload(
                    Es10bPrepareDownloadRequest(smdpSigned2: "demo", smdpSignature2: "demo", smdpCertificate: "demo", hashCc: nil)
                )
                let loaded = try await session.client.es10bLoadBpp("demo")
                loadResp = loaded
                stepLabel = "Demo profile installed (\(loaded.iccidMasked ?? "8901...1234"))."
                onComplete()
                return
            }

            stepLabel = "2/4 Contacting SM-DP+ initiateAuthentication..."
            let initAuth = try await smdpClient.initiateAuthentication(
                smdpHost: host,
                req: SmdpInitiateAuthRequest(euiccChallenge: chal.euiccChallenge, euiccInfo1: chal.euiccInfo1, smdpAddress: host)
            )
            let tx = initAuth.transactionId.trimmingCharacters(in: .whitespacesAndNewlines)
            transactionId = tx
            try Task.checkCancellation()

            let loaded: Es10bLoadBppResponse
            do {
                let auth = try await session.client.es10bAuthenticateServer(
                    Es10bAuthenticateServerRequest(
                        serverSigned1: initAuth.serverSigned1,
                        serverSignature1: initAuth.serverSignature1,
                        euiccCiPkIdToBeUsed: initAuth.euiccCiPkIdToBeUsed,
                        serverCertificate: initAuth.serverCertificate,
                        matchingId: match.isEmpty ? nil : match
                    )
                )
                try Task.checkCancellation()

                stepLabel = "3/4 Contacting SM-DP+ authenticateClient..."
                let authClient = try await smdpClient.authenticateClient(
                    smdpHost: host,
                    req: SmdpAuthenticateClientRequest(transactionId: tx, authenticateServerResponse: auth.authenticateServerResponse)
                )
                try Task.checkCancellation()
                guard let signed2 = authClient.smdpSigned2, let sig2 = authClient.smdpSignature2, let cert = authClient.smdpCertificate else {
                    throw AgentClientError.invalidResponse
                }
                if SmdpClient.smdpSigned2RequiresConfirmationCode(signed2) && cc.isEmpty {
                    await postponeAndRelease(smdpHost: host, transactionId: tx)
                    stepLabel = "Confirmation code required. Enter the Confirmation Code above and retry. Your single-use activation code was preserved."
                    return
                }
                let hashCc = cc.isEmpty ? nil : SmdpClient.computeHashCc(confirmationCode: cc, transactionIdHex: tx)
                let prep = try await session.client.es10bPrepareDownload(
                    Es10bPrepareDownloadRequest(smdpSigned2: signed2, smdpSignature2: sig2, smdpCertificate: cert, hashCc: hashCc)
                )
                try Task.checkCancellation()

                stepLabel = "4/4 Downloading BoundProfilePackage..."
                let bppResp = try await smdpClient.getBoundProfilePackage(
                    smdpHost: host,
                    req: SmdpGetBppRequest(transactionId: tx, prepareDownloadResponse: prep.prepareDownloadResponse)
                )
                try Task.checkCancellation()
                guard let bpp = bppResp.boundProfilePackage, !bpp.isEmpty else { throw AgentClientError.invalidResponse }
                loaded = try await session.client.es10bLoadBpp(bpp)
            } catch {
                await postponeAndRelease(smdpHost: host, transactionId: tx)
                if error is CancellationError || Task.isCancelled {
                    stepLabel = "Session cancelled and released."
                    return
                }
                stepLabel = "Session paused and cancelled so your activation code can be retried."
                throw error
            }

            transactionId = ""
            loadResp = loaded
            var notificationWarning: String?
            do {
                try await smdpClient.handleNotification(
                    smdpHost: host,
                    pendingNotification: loaded.profileInstallationResult
                )
            } catch {
                notificationWarning = "Carrier install receipt could not be delivered yet (use Sync Now later)."
            }
            let iccid = loaded.iccidMasked ?? "ready"
            if let notificationWarning {
                stepLabel = "Profile installed (\(iccid)). Warning: \(notificationWarning)"
            } else {
                stepLabel = "Profile installed (\(iccid))."
            }
            onComplete()
        } catch is CancellationError {
            stepLabel = "Session cancelled."
        } catch {
            if !Task.isCancelled {
                errorMessage = Formatters.errorText(error)
            }
        }
    }

    private func postponeAndRelease(smdpHost: String, transactionId tx: String) async {
        guard !transactionId.isEmpty else { return }
        transactionId = ""
        let cancelResp = try? await session.client.es10bCancel(
            Es10bCancelRequest(transactionId: tx, reason: "postponed")
        )
        try? await smdpClient.cancelSession(
            smdpHost: smdpHost,
            req: SmdpCancelSessionRequest(transactionId: tx, cancelSessionResponse: cancelResp?.cancelSessionResponse)
        )
    }

    private func cancelSession() async {
        errorMessage = nil
        let host = smdpHost.trimmingCharacters(in: .whitespacesAndNewlines)
        let tx = transactionId.trimmingCharacters(in: .whitespacesAndNewlines)
        transactionId = ""
        await performAction(busy: { isCancelling = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.es10bCancel(Es10bCancelRequest(transactionId: tx, reason: "postponed"))
            if !session.isDemoMode, !host.isEmpty, !tx.isEmpty {
                try? await smdpClient.cancelSession(smdpHost: host, req: SmdpCancelSessionRequest(transactionId: tx, cancelSessionResponse: res.cancelSessionResponse))
            }
            stepLabel = res.channelClosed ? "Session cancelled & ISDR channel closed." : "Cancel requested."
        }
    }
}
