import SwiftUI

struct DohView: View {
    @Bindable var session: AppSession

    private var doh: DohStatus? {
        get { session.featureCache.doh }
        nonmutating set { session.featureCache.doh = newValue }
    }
    @State private var enabled = false
    @State private var provider: DohProvider = .cloudflare
    @State private var customUrl = ""
    @State private var nextdnsId = ""
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isSaving = false
    @State private var sectionRefreshNonce = 0
    @State private var didHydrateDraft = false

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { sectionRefreshNonce += 1; await loadDoh() } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: {
                sectionRefreshNonce += 1
                await loadDoh()
            },
            dismissKeyboard: true
        ) {
            if let doh {
                CalmCard {
                    HStack {
                        HStack(spacing: 4) {
                            Text("Encrypted DNS").font(DesignTokens.Typography.sectionHeading)
                            CalmInfoHint("About Encrypted DNS", text: "Sends website lookups over encrypted HTTPS (DNS-over-HTTPS) so mobile networks cannot inspect browsing hostnames.")
                        }
                        Spacer()
                        if isSaving { ProgressView().controlSize(.small) }
                        StatusPill(enabled ? "Active" : "Bypassed", tone: enabled ? .good : .neutral)
                    }

                    Toggle("Enable Encrypted DNS", isOn: $enabled).calmToggle()

                    if enabled {
                        Picker("Upstream Provider", selection: $provider) {
                            Text("Cloudflare").tag(DohProvider.cloudflare)
                            Text("Quad9").tag(DohProvider.quad9)
                            Text("NextDNS").tag(DohProvider.nextdns)
                            Text("Custom").tag(DohProvider.custom)
                        }
                        .pickerStyle(.segmented)

                        if provider == .nextdns {
                            CalmLabeledField("NextDNS Profile ID", placeholder: "NextDNS Profile ID", text: $nextdnsId, accessibilityLabel: "NextDNS profile ID")
                        } else if provider == .custom {
                            CalmLabeledField("Custom DoH Endpoint URL", placeholder: "https://dns.example/dns-query", text: $customUrl, keyboard: .URL, accessibilityLabel: "Custom DoH endpoint URL")
                        }
                    }

                    CalmActionButton("Apply DNS Settings", role: .primary) { Task { await saveDoh() } }.disabled(isSaving)

                    CalmDisclosureSection("Resolver Telemetry") {
                        KeyValueRow("Listen Address", value: doh.listenAddr, style: .monospaced)
                        KeyValueRow("Bootstrap IPs", value: doh.bootstrapIps.joined(separator: ", "), style: .monospaced)
                        KeyValueRow("Total Queries", value: "\(doh.queriesTotal)", style: .numeric)
                        KeyValueRow("Cache Hits / Misses", value: "\(doh.cacheHits) / \(doh.cacheMisses)", style: .numeric)
                        KeyValueRow("Cache Occupancy", value: "\(doh.cacheSize) / \(doh.cacheCapacity)", style: .numeric)
                        KeyValueRow("Upstream Errors", value: "\(doh.upstreamErrors)", style: .numeric)
                    }
                }
            } else {
                CalmLoadingCard(title: "Encrypted DNS")
            }

            AdblockCard(
                session: session,
                statusBanner: $statusBanner,
                errorMessage: $errorMessage,
                refreshTrigger: session.reloadGeneration,
                manualRefreshNonce: sectionRefreshNonce
            )

            NetFirewallSection(
                session: session,
                statusBanner: $statusBanner,
                errorMessage: $errorMessage,
                refreshTrigger: session.reloadGeneration,
                manualRefreshNonce: sectionRefreshNonce
            )
        }
        .onAppear {
            if !didHydrateDraft, let doh {
                syncDraft(from: doh)
            }
        }
        .task(id: session.reloadGeneration) { await loadDoh() }
    }

    private func syncDraft(from fetched: DohStatus) {
        didHydrateDraft = true
        enabled = fetched.enabled
        provider = fetched.provider
        customUrl = fetched.customUrl ?? ""
        nextdnsId = fetched.nextdnsProfileId ?? ""
    }

    private func loadDoh() async {
        await performAction(onError: { errorMessage = $0 }) {
            let fetched = try await session.client.fetchDoh()
            doh = fetched
            syncDraft(from: fetched)
        }
    }

    private func saveDoh() async {
        errorMessage = nil
        await performAction(busy: { isSaving = $0 }, onError: { errorMessage = $0 }) {
            doh = try await session.client.updateDoh(DohUpdateRequest(
                enabled: enabled,
                provider: provider,
                customUrl: provider == .custom && !customUrl.isEmpty ? customUrl : nil,
                nextdnsProfileId: provider == .nextdns && !nextdnsId.isEmpty ? nextdnsId : nil
            ))
            statusBanner = "DoH updated (\(provider.rawValue))"
        }
    }
}
