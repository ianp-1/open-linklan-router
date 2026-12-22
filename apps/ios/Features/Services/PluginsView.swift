import SafariServices
import SwiftUI

struct PluginsView: View {
    @Bindable var session: AppSession

    private var response: PluginsListResponse? {
        get { session.featureCache.plugins }
        nonmutating set { session.featureCache.plugins = newValue }
    }
    @State private var configTarget: PluginDetail?
    @State private var logsTarget: PluginDetail?
    @State private var webUiURL: IdentifiablePluginURL?
    @State private var showInstallSheet = false
    @State private var pendingUninstall: PluginDetail?
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isWorking = false

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await loadPlugins(forceRefresh: true) } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await loadPlugins(forceRefresh: true) },
            dismissKeyboard: true
        ) {
            if let response {
                headerCard(response)
                if response.plugins.isEmpty {
                    CalmCard {
                        CalmEmptyStateRow(
                            icon: "puzzlepiece.extension",
                            message: "No plugins installed. Install a TOML manifest to add local sidecar services."
                        )
                    }
                } else {
                    ForEach(response.plugins) { plugin in
                        pluginCard(plugin)
                    }
                }
            } else {
                CalmLoadingCard(title: "Installed Plugins")
            }
        }
        .task(id: session.reloadGeneration) { await loadPlugins(forceRefresh: false) }
        .sheet(item: $configTarget) { plugin in
            PluginConfigSheet(plugin: plugin, session: session) { message in
                statusBanner = message
                Task { await loadPlugins(forceRefresh: true) }
            }
            .presentationDetents([.medium, .large])
        }
        .sheet(item: $logsTarget) { plugin in
            PluginLogsSheet(plugin: plugin, session: session)
                .presentationDetents([.medium, .large])
        }
        .sheet(item: $webUiURL) { item in
            PluginSafariView(url: item.url)
                .ignoresSafeArea()
        }
        .sheet(isPresented: $showInstallSheet) {
            PluginInstallSheet(isWorking: isWorking) { manifestToml in
                await installPlugin(manifestToml: manifestToml)
            }
            .presentationDetents([.medium, .large])
        }
        .alert(
            "Uninstall Plugin?",
            isPresented: Binding(
                get: { pendingUninstall != nil },
                set: { if !$0 { pendingUninstall = nil } }
            ),
            presenting: pendingUninstall
        ) { plugin in
            Button("Uninstall", role: .destructive) {
                Task { await uninstallPlugin(plugin) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { plugin in
            Text("Removes \(plugin.manifest.name) (\(plugin.manifest.id)) and deletes its stored logs and configuration.")
        }
    }

    private func headerCard(_ response: PluginsListResponse) -> some View {
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Installed Plugins")
                        .font(DesignTokens.Typography.sectionHeading)
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    Text("\(response.plugins.count) installed · \(Formatters.bytes(Int64(clamping: response.totalRssBytes))) total RSS")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Spacer()
                if isWorking { ProgressView().controlSize(.small) }
            }
            CalmActionButton("Install Manifest", systemImage: "plus.square.on.square", role: .primary) {
                showInstallSheet = true
            }
            .disabled(isWorking)
            .accessibilityIdentifier("plugins.install.button")
        }
    }

    private func pluginCard(_ plugin: PluginDetail) -> some View {
        let id = plugin.manifest.id
        let state = plugin.status.state
        let canStop = state == .running || state == .starting || state == .stopping || state == .backoff

        return CalmCard {
            HStack(alignment: .top, spacing: DesignTokens.Spacing.sm) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(plugin.manifest.name)
                        .font(DesignTokens.Typography.sectionHeading)
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    Text("\(id) · v\(plugin.manifest.version)")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Spacer(minLength: 8)
                StatusPill(state.displayLabel, tone: state.pillTone)
            }

            if !plugin.manifest.description.isEmpty {
                Text(plugin.manifest.description)
                    .font(DesignTokens.Typography.body)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: DesignTokens.Spacing.xs) {
                    ForEach(plugin.manifest.capabilities, id: \.self) { cap in
                        StatusPill(cap.displayLabel, tone: .accent, showDot: false)
                    }
                    if plugin.manifest.autostart {
                        StatusPill("Autostart", tone: .neutral, showDot: false)
                    }
                    if plugin.status.overRssLimit {
                        StatusPill("Over RSS Limit", tone: .warn)
                    }
                }
            }

            Divider()

            KeyValueRow("Memory (RSS)", value: rssSummary(plugin.status), style: .numeric)
            if let err = plugin.status.lastError, !err.isEmpty {
                StatusBanner(err, tone: .bad)
            }

            CalmDisclosureSection("Runtime Details", summary: runtimeSummary(plugin)) {
                if let pid = plugin.status.pid {
                    KeyValueRow("PID", value: "\(pid)", style: .numeric)
                }
                KeyValueRow("Restarts", value: "\(plugin.status.restartCount)", style: .numeric)
                if let uiPort = plugin.manifest.uiPort, plugin.manifest.capabilities.contains(.uiProxy) {
                    KeyValueRow("UI Proxy Port", value: ":\(uiPort)", style: .monospaced)
                }
            }

            if canStop {
                HStack(spacing: DesignTokens.Spacing.sm) {
                    CalmActionButton("Stop", role: .destructive) {
                        Task { await runLifecycle(id: id, action: "stopped") { try await session.client.stopPlugin(id: id) } }
                    }
                    .disabled(isWorking)
                    .accessibilityIdentifier("plugins.stop.\(id)")

                    CalmActionButton("Restart", role: .secondary) {
                        Task { await runLifecycle(id: id, action: "restarted") { try await session.client.restartPlugin(id: id) } }
                    }
                    .disabled(isWorking)
                    .accessibilityIdentifier("plugins.restart.\(id)")
                }
            } else {
                CalmActionButton("Start", role: .primary) {
                    Task { await runLifecycle(id: id, action: "started") { try await session.client.startPlugin(id: id) } }
                }
                .disabled(isWorking)
                .accessibilityIdentifier("plugins.start.\(id)")
            }

            if plugin.manifest.capabilities.contains(.uiProxy), plugin.manifest.uiPort != nil {
                CalmActionButton("Open Web UI", systemImage: "safari", role: .secondary) {
                    let safeId = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? id
                    let url = session.endpoint.url.appending(path: "plugins/\(safeId)/")
                    webUiURL = IdentifiablePluginURL(url: url)
                }
                .disabled(isWorking || state != .running)
                .accessibilityIdentifier("plugins.webui.\(id)")
            }

            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmActionButton("Config", systemImage: "slider.horizontal.3", role: .secondary) {
                    configTarget = plugin
                }
                .disabled(isWorking)
                .accessibilityIdentifier("plugins.config.\(id)")

                CalmActionButton("Logs", systemImage: "doc.text", role: .secondary) {
                    logsTarget = plugin
                }
                .disabled(isWorking)
                .accessibilityIdentifier("plugins.logs.\(id)")

                Button {
                    pendingUninstall = plugin
                } label: {
                    Image(systemName: "trash")
                        .font(DesignTokens.Typography.body.weight(.medium))
                        .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                        .frame(width: DesignTokens.Spacing.minTouchTarget, height: DesignTokens.Spacing.minTouchTarget)
                        .background(DesignTokens.Colors.crimsonSoft, in: RoundedRectangle(cornerRadius: DesignTokens.Radius.lg, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: DesignTokens.Radius.lg, style: .continuous)
                                .strokeBorder(DesignTokens.Colors.crimsonDanger.opacity(0.25), lineWidth: 1)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(CalmPressButtonStyle())
                .disabled(isWorking)
                .accessibilityLabel("Uninstall \(plugin.manifest.name)")
                .accessibilityIdentifier("plugins.uninstall.\(id)")
            }
        }
        .accessibilityIdentifier("plugins.card.\(id)")
    }

    private func runtimeSummary(_ plugin: PluginDetail) -> String {
        if let pid = plugin.status.pid { return "PID \(pid)" }
        if plugin.status.restartCount > 0 { return "\(plugin.status.restartCount) restarts" }
        return "Idle"
    }

    private func rssSummary(_ status: PluginRuntimeStatus) -> String {
        let current = status.rssBytes.map { Formatters.bytes(Int64(clamping: $0)) } ?? "0 B"
        if let maxMb = status.maxRssMb {
            return "\(current) / \(maxMb) MB"
        }
        return current
    }

    private func syncSummary(_ next: PluginsListResponse) {
        response = next
        session.servicesStore.pluginsSummary = next.plugins.map { detail in
            PluginSummary(
                id: detail.manifest.id,
                name: detail.manifest.name,
                version: detail.manifest.version,
                capabilities: detail.manifest.capabilities,
                state: detail.status.state,
                uiEnabled: detail.manifest.capabilities.contains(.uiProxy) && detail.manifest.uiPort != nil,
                uiPort: detail.manifest.uiPort,
                autostart: detail.manifest.autostart,
                overRssLimit: detail.status.overRssLimit
            )
        }
    }

    private func loadPlugins(forceRefresh: Bool) async {
        await performAction(onError: { errorMessage = $0 }) {
            syncSummary(try await session.client.fetchPlugins(forceRefresh: forceRefresh))
        }
    }

    private func runLifecycle(id: String, action: String, _ op: () async throws -> PluginDetail) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await op()
            let list = try await session.client.fetchPlugins(forceRefresh: true)
            syncSummary(list)
            statusBanner = "Plugin \(updated.manifest.name) \(action)."
        }
    }

    private func installPlugin(manifestToml: String) async -> String? {
        errorMessage = nil
        isWorking = true
        defer { isWorking = false }
        do {
            let installed = try await session.client.installPlugin(PluginInstallRequest(manifestToml: manifestToml))
            let list = try await session.client.fetchPlugins(forceRefresh: true)
            syncSummary(list)
            statusBanner = "Installed \(installed.manifest.name) v\(installed.manifest.version)."
            return nil
        } catch {
            return Formatters.errorText(error)
        }
    }

    private func uninstallPlugin(_ plugin: PluginDetail) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            try await session.client.uninstallPlugin(id: plugin.manifest.id)
            let list = try await session.client.fetchPlugins(forceRefresh: true)
            syncSummary(list)
            statusBanner = "Uninstalled \(plugin.manifest.name)."
        }
    }
}

extension PluginState {
    var displayLabel: String {
        switch self {
        case .running: "Running"
        case .starting: "Starting"
        case .stopping: "Stopping"
        case .backoff: "Backoff"
        case .failed: "Failed"
        case .stopped: "Stopped"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    var pillTone: PillTone {
        switch self {
        case .running: .good
        case .starting, .stopping, .backoff: .warn
        case .failed: .bad
        default: .neutral
        }
    }
}

extension PluginCapability {
    var displayLabel: String {
        switch self {
        case .uiProxy: "UI Proxy"
        case .dns: "DNS"
        case .tun: "TUN"
        case .vpn: "VPN"
        case .background: "Background"
        default: rawValue.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}

private struct IdentifiablePluginURL: Identifiable {
    let id = UUID()
    let url: URL
}

private struct PluginSafariView: UIViewControllerRepresentable {
    let url: URL

    func makeUIViewController(context: Context) -> SFSafariViewController {
        let vc = SFSafariViewController(url: url)
        vc.dismissButtonStyle = .close
        return vc
    }

    func updateUIViewController(_ uiViewController: SFSafariViewController, context: Context) {}
}
