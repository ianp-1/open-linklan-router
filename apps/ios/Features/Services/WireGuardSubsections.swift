import SwiftUI

struct WireGuardProfilesDisclosure: View {
    let profiles: [WireGuardProfileSummary]
    let activeLabel: String
    let isWorking: Bool
    let onActivate: (WireGuardProfileSummary) -> Void
    let onDelete: (WireGuardProfileSummary) -> Void
    let onImport: () -> Void

    var body: some View {
        CalmDisclosureSection("Saved WireGuard Profiles", summary: activeLabel, defaultExpanded: false) {
            if profiles.isEmpty {
                CalmEmptyStateRow(icon: "doc.text", message: "No saved WireGuard profiles yet.")
            } else {
                VStack(spacing: DesignTokens.Spacing.xs) {
                    ForEach(profiles) { profile in
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    Text(profile.name).font(DesignTokens.Typography.body.weight(.semibold))
                                    if profile.active { StatusPill("Active", tone: .good, showDot: false) }
                                }
                                Text("\(profile.endpoint) · MTU \(profile.mtu)")
                                    .font(DesignTokens.Typography.monoData)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                            Spacer(minLength: 8)
                            if !profile.active {
                                CalmActionButton("Use", role: .secondary, fullWidth: false) { onActivate(profile) }
                                    .disabled(isWorking)
                                    .accessibilityIdentifier("wireguard.profile.activate.\(profile.id)")
                            }
                            CalmActionButton("Delete", role: .destructive, fullWidth: false) { onDelete(profile) }
                                .disabled(isWorking)
                                .accessibilityIdentifier("wireguard.profile.delete.\(profile.id)")
                        }
                    }
                }
            }
            CalmActionButton("Import .conf Profile", systemImage: "square.and.arrow.down", role: .secondary, action: onImport)
                .disabled(isWorking)
                .accessibilityIdentifier("wireguard.profile.import")
        }
    }
}

struct WireGuardClientPoliciesDisclosure: View {
    let clients: [ConnectedClient]
    let clientPolicies: [ClientVpnPolicyEntry]
    let isWorking: Bool
    let onSelect: (ConnectedClient, VpnPolicyTarget) -> Void

    var body: some View {
        CalmDisclosureSection(
            "Per-Client VPN Policies",
            summary: clientPolicies.isEmpty ? "All Default" : "\(clientPolicies.count) custom",
            defaultExpanded: false
        ) {
            if clients.isEmpty && clientPolicies.isEmpty {
                CalmEmptyStateRow(icon: "arrow.triangle.branch", message: "No connected clients available for VPN policy routing.")
            } else {
                VStack(spacing: DesignTokens.Spacing.xs) {
                    ForEach(clients) { client in
                        let current = clientPolicies.first(where: { $0.clientId == client.id || $0.ip == client.ip })?.policy ?? .defaultPolicy
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(client.name).font(DesignTokens.Typography.body.weight(.medium))
                                Text(client.ip).font(DesignTokens.Typography.monoData).foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                            Spacer()
                            Picker("VPN Policy for \(client.name)", selection: Binding(
                                get: { current },
                                set: { next in onSelect(client, next) }
                            )) {
                                ForEach(VpnPolicyTarget.allKnown, id: \.self) { target in
                                    Text(target.displayLabel).tag(target)
                                }
                            }
                            .labelsHidden()
                            .pickerStyle(.menu)
                            .disabled(isWorking)
                            .accessibilityIdentifier("wireguard.clientPolicy.\(client.id)")
                        }
                    }
                }
            }
        }
    }
}

struct WireGuardRoutesDisclosure: View {
    let clientRoutes: [ClientRouteEntry]
    var clientIpPlaceholder: String = "Client LAN IP"
    var tablePlaceholder: String = "Table"
    @Binding var newRouteIp: String
    @Binding var newRouteTable: String
    let isWorking: Bool
    let onRemove: (String) -> Void
    let onAdd: () -> Void

    var body: some View {
        CalmDisclosureSection(
            "Advanced Policy Routes",
            summary: clientRoutes.isEmpty ? "None" : "\(clientRoutes.count)",
            defaultExpanded: false
        ) {
            if clientRoutes.isEmpty {
                CalmEmptyStateRow(icon: "arrow.triangle.branch", message: "No per-client VPN policy routes configured.")
            } else {
                VStack(spacing: DesignTokens.Spacing.xs) {
                    ForEach(clientRoutes) { route in
                        HStack(spacing: DesignTokens.Spacing.sm) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(route.ip).font(DesignTokens.Typography.monoData).foregroundStyle(DesignTokens.Colors.inkPrimary)
                                Text("Table \(route.table) · pref \(route.pref)")
                                    .font(DesignTokens.Typography.numericLabel)
                                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                            }
                            Spacer()
                            CalmActionButton("Remove", role: .destructive, fullWidth: false) { onRemove(route.ip) }
                                .disabled(isWorking)
                                .accessibilityLabel("Remove route for \(route.ip)")
                                .accessibilityIdentifier("wireguard.route.remove.\(route.ip)")
                        }
                    }
                }
            }

            HStack(alignment: .bottom, spacing: DesignTokens.Spacing.sm) {
                CalmLabeledField("Client IP", placeholder: clientIpPlaceholder, text: $newRouteIp, keyboard: .numbersAndPunctuation)
                CalmLabeledField("Table", placeholder: tablePlaceholder, text: $newRouteTable).frame(maxWidth: 108)
            }
            CalmActionButton("Add Route", systemImage: "plus", role: .secondary, action: onAdd)
                .disabled(isWorking || newRouteIp.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || newRouteTable.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("wireguard.route.add")
        }
    }
}
