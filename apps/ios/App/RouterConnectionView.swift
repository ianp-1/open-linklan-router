import PhotosUI
import SwiftUI

struct RouterConnectionView: View {
    @Bindable var session: AppSession
    let isSheet: Bool
    @Environment(\.dismiss) private var dismiss

    @State private var endpointText = ""
    @State private var password = ""
    @State private var confirmPassword = ""
    @State private var revealPassword = false
    @State private var pairingPayloadText = ""
    @State private var pairingDisclosureToken = 0
    @State private var pairingDefaultExpanded = false
    @State private var selectedPhoto: PhotosPickerItem?
    @State private var errorMessage: String?
    @State private var statusMessage: String?
    @State private var isWorking = false
    @State private var confirmSignOut = false

    private var headerStatusText: String {
        switch session.connectionPhase {
        case .connecting: "Connecting..."
        case .needsAuth: "Sign in to your router"
        case .unreachable: "Router unreachable"
        case .connected:
            "Connected via \(session.endpoint.transport.shortBadgeLabel)"
        }
    }

    private var headerTone: PillTone {
        switch session.connectionPhase {
        case .connecting: .neutral
        case .needsAuth: .warn
        case .unreachable: .bad
        case .connected: session.endpoint.transport.isDirect ? .good : .accent
        }
    }

    var body: some View {
        NavigationStack {
            CalmScreenScroll(
                errorMessage: errorMessage,
                statusMessage: statusMessage,
                onDismissError: { errorMessage = nil },
                onDismissStatus: { statusMessage = nil },
                dismissKeyboard: true
            ) {
                headerSection

                CalmCard {
                    HStack(spacing: DesignTokens.Spacing.xs) {
                        Text("Connection")
                            .font(DesignTokens.Typography.sectionHeading)
                        CalmInfoHint(
                            "About Connection Modes",
                            text: "Prefers direct Linklan Wi-Fi or USB (\(EndpointPolicy.directLanRangeHint)) when connected, falling back to Tailscale."
                        )
                        Spacer()
                        StatusPill(
                            session.endpoint.transport.shortBadgeLabel,
                            tone: session.endpoint.transport.isDirect ? .good : .accent
                        )
                        .accessibilityIdentifier("auth.transport.pill")
                    }

                    HStack(spacing: DesignTokens.Spacing.sm) {
                        CalmActionButton("Direct LAN", role: .secondary) {
                            endpointText = session.discovery.preferredDirectURL().absoluteString
                            Task { await applyEndpoint() }
                        }
                        .disabled(isWorking)
                        .accessibilityIdentifier("auth.quick.direct")

                        CalmActionButton("Tailscale", role: .secondary) {
                            guard let tsURL = session.discovery.tailscaleEndpoint else { return }
                            endpointText = tsURL.absoluteString
                            Task { await applyEndpoint() }
                        }
                        .disabled(isWorking || session.discovery.tailscaleEndpoint == nil)
                        .accessibilityIdentifier("auth.quick.tailscale")
                    }

                    VStack(alignment: .leading, spacing: 4) {
                        HStack(alignment: .bottom, spacing: DesignTokens.Spacing.sm) {
                            Text("Router URL")
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                                .padding(.bottom, 6)
                            Spacer(minLength: DesignTokens.Spacing.xs)
                            Button {
                                Task { await reconnectNow() }
                            } label: {
                                Label("Auto-Detect", systemImage: "dot.radiowaves.left.and.right")
                                    .font(DesignTokens.Typography.label.weight(.semibold))
                                    .foregroundStyle(DesignTokens.Colors.cobaltText)
                                    .padding(.bottom, 6)
                                    .frame(minHeight: DesignTokens.Spacing.minTouchTarget, alignment: .bottom)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(isWorking)
                            .accessibilityIdentifier("auth.autodetect")
                        }
                        TextField(EndpointPolicy.wifiURL.absoluteString, text: $endpointText)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .keyboardType(.URL)
                            .submitLabel(.done)
                            .font(DesignTokens.Typography.monoData)
                            .calmInputStyle()
                            .accessibilityLabel("Router endpoint URL")
                            .accessibilityIdentifier("auth.endpoint.input")
                            .onSubmit {
                                if !isWorking { Task { await applyEndpoint() } }
                            }
                    }

                    VStack(alignment: .leading, spacing: 4) {
                        Text("Admin Password")
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                        HStack(spacing: DesignTokens.Spacing.xs) {
                            Group {
                                if revealPassword {
                                    TextField("Router admin password", text: $password)
                                        .textInputAutocapitalization(.never)
                                        .autocorrectionDisabled()
                                } else {
                                    SecureField("Router admin password", text: $password)
                                }
                            }
                            .textContentType(.password)
                            .submitLabel(.go)
                            .calmInputStyle()
                            .accessibilityLabel("Router admin password")
                            .onSubmit {
                                if !isWorking && !password.isEmpty {
                                    Task { await signInWithPassword() }
                                }
                            }

                            Button {
                                revealPassword.toggle()
                            } label: {
                                Image(systemName: revealPassword ? "eye.slash" : "eye")
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                                    .frame(width: DesignTokens.Spacing.minTouchTarget, height: DesignTokens.Spacing.minTouchTarget)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(revealPassword ? "Hide password" : "Show password")
                            .accessibilityIdentifier("auth.password.reveal")
                        }
                    }

                    CalmActionButton("Connect", role: .primary) {
                        Task { await signInWithPassword() }
                    }
                    .padding(.top, 2)
                    .disabled(isWorking || password.isEmpty)
                    .accessibilityIdentifier("auth.connect.submit")

                    CalmDisclosureSection(
                        "Pair with QR Code or Link",
                        defaultExpanded: pairingDefaultExpanded
                    ) {
                        CalmLabeledField(
                            "Pairing URI",
                            placeholder: "openlinklan://pair?url=...&token=...",
                            text: $pairingPayloadText,
                            axis: .vertical,
                            accessibilityLabel: "Pairing URI payload"
                        )
                        .lineLimit(2...4)
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            CalmActionButton("Pair", role: .primary) {
                                Task { await pairWithPayload() }
                            }
                            .disabled(isWorking || pairingPayloadText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                            PhotosPicker(selection: $selectedPhoto, matching: .images) {
                                CalmButtonLabel("QR Photo", systemImage: "qrcode.viewfinder", role: .secondary)
                            }
                            .buttonStyle(CalmPressButtonStyle())
                            .disabled(isWorking)
                        }
                    }
                    .id("pairing-\(pairingDisclosureToken)")

                    CalmDisclosureSection("First-Boot Setup") {
                        HStack(spacing: 4) {
                            Text("Confirm Password")
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                            CalmInfoHint(
                                "About First-Boot Setup",
                                text: "Sets the initial admin password on an unconfigured router, signs in, and saves a Keychain token."
                            )
                        }

                        Group {
                            if revealPassword {
                                TextField("Re-enter admin password", text: $confirmPassword)
                                    .textInputAutocapitalization(.never)
                                    .autocorrectionDisabled()
                            } else {
                                SecureField("Re-enter admin password", text: $confirmPassword)
                            }
                        }
                        .textContentType(.newPassword)
                        .calmInputStyle()
                        .accessibilityLabel("Confirm admin password")

                        Text("At least 8 characters.")
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)

                        CalmActionButton("Create Admin Password", role: .primary) {
                            Task { await runFirstBootSetup() }
                        }
                        .disabled(isWorking || password.count < 8 || password != confirmPassword)
                        .accessibilityIdentifier("auth.setup.submit")
                    }

                    if isSheet {
                        Divider()
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            CalmActionButton("Reset Default", role: .secondary) {
                                Task { await resetEndpointToDefault() }
                            }
                            .disabled(isWorking)
                            .accessibilityIdentifier("auth.endpoint.reset")

                            CalmActionButton("Sign Out", systemImage: "rectangle.portrait.and.arrow.right", role: .destructive) {
                                confirmSignOut = true
                            }
                            .disabled(isWorking)
                            .accessibilityIdentifier("auth.signout")
                        }
                    }
                }
            }
            .navigationTitle(isSheet ? "Router Connection" : "")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if isSheet {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Done") { dismiss() }
                            .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                    }
                }
                if isWorking {
                    ToolbarItem(placement: .topBarTrailing) {
                        ProgressView().accessibilityLabel("Connecting")
                    }
                }
            }
            .onAppear {
                endpointText = session.endpoint.url.absoluteString
                ingestPendingDeepLinkPairing()
            }
            .onChange(of: session.navigation.pendingPairingPayload) { _, _ in
                ingestPendingDeepLinkPairing()
            }
            .onChange(of: session.navigation.pendingPairingError) { _, _ in
                ingestPendingDeepLinkPairing()
            }
            .onChange(of: selectedPhoto) { _, item in
                guard let item else { return }
                Task { await decodeQrPhoto(item) }
            }
            .alert("Sign Out & Clear Token?", isPresented: $confirmSignOut) {
                Button("Sign Out", role: .destructive) { Task { await signOut() } }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Removes the saved bearer token from Keychain on this device.")
            }
        }
    }

    @ViewBuilder
    private var headerSection: some View {
        if isSheet {
            VStack(spacing: DesignTokens.Spacing.xs) {
                HStack(spacing: DesignTokens.Spacing.sm) {
                    CalmIconBadge(
                        systemImage: "wifi.router",
                        fg: DesignTokens.Colors.cobaltText,
                        bg: DesignTokens.Colors.navActiveBg,
                        size: 40
                    )
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: DesignTokens.Spacing.xs) {
                            if case .connecting = session.connectionPhase {
                                ProgressView().controlSize(.small)
                            }
                            StatusPill(headerStatusText, tone: headerTone, showDot: session.connectionPhase != .connecting)
                        }
                        .accessibilityIdentifier("auth.status.pill")
                        Text(session.endpoint.url.host ?? session.endpoint.url.absoluteString)
                            .font(DesignTokens.Typography.monoData)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    Spacer(minLength: 0)
                    if case .unreachable = session.connectionPhase {
                        CalmActionButton("Retry", systemImage: "arrow.clockwise", role: .secondary, fullWidth: false) {
                            Task { await reconnectNow() }
                        }
                        .disabled(isWorking)
                        .accessibilityIdentifier("auth.retry")
                    }
                }
                if case .unreachable(let detail) = session.connectionPhase {
                    Text(detail)
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(.top, 2)
        } else {
            VStack(spacing: DesignTokens.Spacing.xs) {
                CalmIconBadge(
                    systemImage: "wifi.router",
                    fg: DesignTokens.Colors.cobaltText,
                    bg: DesignTokens.Colors.navActiveBg,
                    size: 52
                )
                .padding(.bottom, 2)
                Text("Connect to Linklan")
                    .font(DesignTokens.Typography.metricHero)
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    .multilineTextAlignment(.center)

                HStack(spacing: DesignTokens.Spacing.xs) {
                    if case .connecting = session.connectionPhase {
                        ProgressView().controlSize(.small)
                    }
                    StatusPill(headerStatusText, tone: headerTone, showDot: session.connectionPhase != .connecting)
                }
                .accessibilityIdentifier("auth.status.pill")

                if case .unreachable(let detail) = session.connectionPhase {
                    Text(detail)
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                        .multilineTextAlignment(.center)
                        .padding(.top, 2)
                    CalmActionButton("Retry", systemImage: "arrow.clockwise", role: .secondary, fullWidth: false) {
                        Task { await reconnectNow() }
                    }
                    .disabled(isWorking)
                    .accessibilityIdentifier("auth.retry")
                }
            }
            .frame(maxWidth: .infinity)
            .padding(.top, DesignTokens.Spacing.xs)
            .padding(.bottom, DesignTokens.Spacing.xs)
        }
    }

    private func ingestPendingDeepLinkPairing() {
        if let err = session.navigation.pendingPairingError {
            pairingDefaultExpanded = true
            pairingDisclosureToken += 1
            errorMessage = err
            session.navigation.consumePendingPairing()
            return
        }
        guard let payload = session.navigation.pendingPairingPayload else { return }
        pairingDefaultExpanded = true
        pairingDisclosureToken += 1
        endpointText = payload.endpoint.absoluteString
        if let rawURI = session.navigation.pendingPairingURI {
            pairingPayloadText = rawURI
        }
        statusMessage = "Pairing link loaded for \(payload.endpoint.host ?? "router"). Tap Pair to save."
        session.navigation.consumePendingPairing()
    }

    private func decodeQrPhoto(_ item: PhotosPickerItem) async {
        if let data = try? await item.loadTransferable(type: Data.self),
           let decoded = QrImageDecoder.decodeString(fromImageData: data) {
            pairingPayloadText = decoded
            await pairWithPayload()
        } else {
            errorMessage = "Could not detect a pairing QR code in the selected image."
        }
    }

    private func reconnectNow() async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            await session.rediscoverAndRefresh()
            endpointText = session.endpoint.url.absoluteString
            if session.connectionPhase == .connected {
                statusMessage = "Connected via \(session.endpoint.transport.shortBadgeLabel) (\(session.endpoint.url.host ?? "router"))"
            }
        }
    }

    private func applyEndpoint() async {
        errorMessage = nil
        guard let url = URL(string: endpointText.trimmingCharacters(in: .whitespacesAndNewlines)) else {
            errorMessage = "Enter a valid URL."
            return
        }
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            try await session.applyManualEndpoint(url)
            if session.connectionPhase == .connected {
                statusMessage = "Connected via \(url.host ?? "router")"
            }
        }
    }

    private func resetEndpointToDefault() async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let defaultDirect = session.discovery.preferredDirectURL()
            session.discovery.tailscaleEndpoint = nil
            session.discovery.directEndpoint = nil
            try await session.tokenStore.saveEndpoint(defaultDirect)
            await session.rediscoverAndRefresh()
            endpointText = session.endpoint.url.absoluteString
            statusMessage = "Endpoint reset to default discovery (\(session.endpoint.url.host ?? "router"))"
        }
    }

    private func runFirstBootSetup() async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let trimmed = endpointText.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty, let url = URL(string: trimmed) {
                try await session.prepareEndpointForSignIn(url)
            }
            _ = try await session.client.setupAuth(password: password)
            _ = try await session.client.login(password: password)
            _ = try await session.client.createToken(label: "OpenLinklan iOS", expiresInDays: 365, saveToKeychain: true)
            password = ""
            confirmPassword = ""
            await session.completeReauth()
            statusMessage = "Admin password created and token saved in Keychain"
            if isSheet { dismiss() }
        }
    }

    private func signInWithPassword() async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let trimmed = endpointText.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty, let url = URL(string: trimmed) {
                try await session.prepareEndpointForSignIn(url)
            }
            _ = try await session.client.login(password: password)
            _ = try await session.client.createToken(label: "OpenLinklan iOS", expiresInDays: 365, saveToKeychain: true)
            password = ""
            await session.completeReauth()
            statusMessage = "Token saved in Keychain"
            if isSheet { dismiss() }
        }
    }

    private func pairWithPayload() async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let parsed = try PairingPayload.parse(pairingPayloadText, defaultEndpoint: session.endpoint.url)
            try await session.tokenStore.saveToken(parsed.token, account: KeychainTokenStore.defaultAccount)
            try await session.applyManualEndpoint(parsed.endpoint)
            statusMessage = "Paired to \(parsed.endpoint.host ?? "router")"
            if isSheet { dismiss() }
        }
    }

    private func signOut() async {
        errorMessage = nil
        isWorking = true
        defer { isWorking = false }
        await session.signOut()
        statusMessage = "Signed out and cleared saved Keychain token."
        if isSheet { dismiss() }
    }
}
