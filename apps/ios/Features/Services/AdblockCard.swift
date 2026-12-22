import SwiftUI

struct AdblockCard: View {
    @Bindable var session: AppSession
    @Binding var statusBanner: String?
    @Binding var errorMessage: String?
    var refreshTrigger: Int = 0
    var manualRefreshNonce: Int = 0

    private var status: AdblockStatus? {
        get { session.featureCache.adblock }
        nonmutating set { session.featureCache.adblock = newValue }
    }
    @State private var enabled = false
    @State private var localLanDns = false
    @State private var customDeny: [String] = []
    @State private var customAllow: [String] = []
    @State private var newDenyDomain = ""
    @State private var newAllowDomain = ""
    @State private var isSaving = false
    @State private var didHydrateDraft = false

    private var memoryRatio: Double {
        guard let status, status.maxRssBytes > 0 else { return 0 }
        return min(1.0, Double(status.estimatedRssBytes) / Double(status.maxRssBytes))
    }

    var body: some View {
        Group {
            if let status {
                adblockCard(status)
            } else {
                CalmLoadingCard(title: "DNS Ad-Blocker & .lan")
            }
        }
        .accessibilityIdentifier("adblock.card")
        .onAppear {
            if !didHydrateDraft, let status {
                applyDraft(from: status)
            }
        }
        .calmRefreshTask(refreshTrigger: refreshTrigger, manualRefreshNonce: manualRefreshNonce) { force in
            await loadAdblock(forceRefresh: force)
        }
    }

    private func adblockCard(_ status: AdblockStatus) -> some View {
        CalmCard {
            HStack(spacing: DesignTokens.Spacing.sm) {
                CalmIconBadge(
                    systemImage: "hand.raised.shield.fill",
                    fg: enabled ? DesignTokens.Colors.emeraldHealthy : DesignTokens.Colors.inkMuted,
                    bg: enabled ? DesignTokens.Colors.emeraldSoft : DesignTokens.Colors.slateRail,
                    size: 34
                )
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 4) {
                        Text("DNS Ad-Blocker & .lan").font(DesignTokens.Typography.sectionHeading)
                        CalmInfoHint(
                            "About DNS Ad-Blocker",
                            text: "Filters tracker and ad domains in-memory inside the router's DNS resolver and resolves local DHCP clients under .lan."
                        )
                    }
                    Text("\(status.queriesBlocked) blocked · \(status.blocklistEntries) rules")
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Spacer(minLength: 8)
                if isSaving { ProgressView().controlSize(.small) }
                StatusPill(enabled ? "Filtering" : "Off", tone: enabled ? .good : .neutral)
            }

            Toggle("Enable DNS Ad-Blocker", isOn: $enabled)
                .calmToggle()
                .accessibilityIdentifier("adblock.enabled.toggle")

            CalmHintToggleRow(
                "Local .lan DNS Resolution",
                hint: "Answers local LAN hostname queries (<device>.lan) directly on the router without leaking them upstream.",
                isOn: $localLanDns
            )

            VStack(alignment: .leading, spacing: 4) {
                KeyValueRow("Queries Blocked", value: "\(status.queriesBlocked)", style: .numeric)
                KeyValueRow("Blocklist Rules", value: "\(status.blocklistEntries)", style: .numeric)
                KeyValueRow(
                    "Resolver Memory",
                    value: "\(Formatters.bytes(Int64(status.estimatedRssBytes))) / \(Formatters.bytes(Int64(status.maxRssBytes)))",
                    style: .numeric
                )
                ProgressView(value: memoryRatio)
                    .tint(memoryRatio > 0.85 ? DesignTokens.Colors.amberCaution : DesignTokens.Colors.cobaltAction)
            }

            CalmDisclosureSection(
                "Custom Deny & Allow Lists",
                summary: "\(customDeny.count) deny · \(customAllow.count) allow",
                defaultExpanded: false
            ) {
                domainListEditor(
                    title: "Always Block (Deny)",
                    domains: $customDeny,
                    input: $newDenyDomain,
                    placeholder: "ads.example.com",
                    identifierPrefix: "adblock.deny"
                )
                Divider()
                domainListEditor(
                    title: "Always Allow (Bypass)",
                    domains: $customAllow,
                    input: $newAllowDomain,
                    placeholder: "trusted.example.com",
                    identifierPrefix: "adblock.allow"
                )
            }

            CalmActionButton("Apply Ad-Blocker Settings", role: .primary) {
                Task { await saveAdblock() }
            }
            .disabled(isSaving)
            .accessibilityIdentifier("adblock.save")
        }
    }

    @ViewBuilder
    private func domainListEditor(
        title: String,
        domains: Binding<[String]>,
        input: Binding<String>,
        placeholder: String,
        identifierPrefix: String
    ) -> some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.xs) {
            Text(title)
                .font(DesignTokens.Typography.label.weight(.semibold))
                .foregroundStyle(DesignTokens.Colors.inkMuted)
            if domains.wrappedValue.isEmpty {
                Text("No custom domains configured.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            } else {
                ForEach(domains.wrappedValue, id: \.self) { domain in
                    HStack {
                        Text(domain)
                            .font(DesignTokens.Typography.monoData)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer()
                        Button {
                            domains.wrappedValue.removeAll { $0 == domain }
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                                .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Remove \(domain)")
                    }
                }
            }
            HStack(spacing: DesignTokens.Spacing.xs) {
                TextField(placeholder, text: input)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                    .font(DesignTokens.Typography.monoData)
                    .calmInputStyle()
                    .accessibilityIdentifier("\(identifierPrefix).input")
                CalmActionButton("Add", role: .secondary, fullWidth: false) {
                    let cleaned = input.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                    guard !cleaned.isEmpty, !cleaned.contains(" "), !domains.wrappedValue.contains(cleaned) else { return }
                    domains.wrappedValue.append(cleaned)
                    input.wrappedValue = ""
                }
                .disabled(input.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("\(identifierPrefix).add")
            }
        }
    }

    private func applyDraft(from next: AdblockStatus) {
        didHydrateDraft = true
        enabled = next.enabled
        localLanDns = next.localLanDns
        customDeny = next.customDeny
        customAllow = next.customAllow
    }

    private func apply(_ next: AdblockStatus) {
        status = next
        applyDraft(from: next)
    }

    private func loadAdblock(forceRefresh: Bool) async {
        await performAction(onError: { errorMessage = $0 }) {
            apply(try await session.client.fetchAdblock(forceRefresh: forceRefresh))
        }
    }

    private func saveAdblock() async {
        errorMessage = nil
        let req = AdblockUpdateRequest(
            enabled: enabled,
            localLanDns: localLanDns,
            customDeny: customDeny,
            customAllow: customAllow
        )
        await performAction(busy: { isSaving = $0 }, onError: { errorMessage = $0 }) {
            let updated = try await session.client.updateAdblock(req)
            apply(updated)
            statusBanner = enabled ? "DNS Ad-Blocker updated (\(updated.blocklistEntries) rules)." : "DNS Ad-Blocker disabled."
        }
    }
}
