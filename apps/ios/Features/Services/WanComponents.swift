import SwiftUI

struct CaptivePortalBanner: View {
    let captive: CaptivePortalStatus
    let isWorking: Bool
    let onToggleAssist: (Bool) -> Void

    @State private var remainingS: Int = 0

    var body: some View {
        let isAssist = captive.state == .assistActive
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            HStack(alignment: .top, spacing: DesignTokens.Spacing.sm) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(DesignTokens.Colors.amberCaution)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(isAssist ? "Captive Portal Assist Active" : "Captive Portal Detected")
                        .font(DesignTokens.Typography.sectionHeading)
                        .foregroundStyle(DesignTokens.Colors.amberCaution)
                    Text(isAssist
                        ? "Encrypted DNS redirect is paused for \(Formatters.duration(remainingS)) so you can complete hotel or airport sign-in."
                        : "Upstream Wi-Fi requires web sign-in before internet access validates.")
                        .font(DesignTokens.Typography.body)
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    if let url = captive.portalUrl, !url.isEmpty {
                        Text(url)
                            .font(DesignTokens.Typography.codeMono)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                            .lineLimit(1)
                    }
                }
            }
            CalmActionButton(
                isAssist ? "Restore Encrypted DNS" : "Start Assist",
                systemImage: isAssist ? "checkmark.shield" : "lock.open",
                role: isAssist ? .secondary : .primary
            ) {
                onToggleAssist(!isAssist)
            }
            .disabled(isWorking)
            .accessibilityIdentifier("wan.captive.assist.toggle")
        }
        .padding(DesignTokens.Spacing.md)
        .background(DesignTokens.Colors.amberSoft, in: shape)
        .overlay(shape.strokeBorder(DesignTokens.Colors.amberCaution.opacity(0.35), lineWidth: 1))
        .onAppear { remainingS = captive.assistRemainingS }
        .onChange(of: captive.assistRemainingS) { _, next in remainingS = next }
        .task(id: "\(captive.state.rawValue)-\(captive.assistRemainingS)") {
            remainingS = captive.assistRemainingS
            guard captive.state == .assistActive, remainingS > 0 else { return }
            while !Task.isCancelled && remainingS > 0 {
                try? await Task.sleep(for: .seconds(1))
                if !Task.isCancelled && remainingS > 0 {
                    remainingS -= 1
                }
            }
        }
    }
}

struct WanStatusSummaryCard: View {
    let status: WanStatus
    var networkMode: String? = nil

    private var activeTone: PillTone {
        if status.activeWan == .none { return .bad }
        if status.captivePortal.state != .clear || status.failoverActive { return .warn }
        return .good
    }

    private var activeWanBadge: String {
        if status.activeWan == .cellular,
           let mode = networkMode?.trimmingCharacters(in: .whitespacesAndNewlines),
           !mode.isEmpty {
            return AppGroupSnapshot.compactCellularBadge(for: mode)
        }
        return status.activeWan.displayLabel
    }

    var body: some View {
        CalmCard {
            HStack(alignment: .center) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Active Internet Uplink").font(DesignTokens.Typography.sectionHeading)
                    Text(status.activeIface.map { "\(status.activeWan.fullLabel) · \($0)" } ?? status.activeWan.fullLabel)
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                Spacer()
                StatusPill(activeWanBadge, tone: activeTone, showDot: true)
                    .accessibilityIdentifier("wan.active.pill")
            }

            if status.failoverActive {
                StatusBanner("Failover active: primary uplink is unavailable or unvalidated.", tone: .warn)
            }

            ForEach(status.priority, id: \.self) { src in
                Divider()
                WanSourceHealthRow(source: status.sources[src], isActive: status.activeWan.rawValue == src.rawValue)
            }
        }
    }
}

private struct WanSourceHealthRow: View {
    let source: WanSourceStatus
    let isActive: Bool

    private var healthTone: PillTone {
        switch source.health {
        case .healthy: .good
        case .captivePortal: .warn
        case .noInternet: .bad
        default: .neutral
        }
    }

    private var primaryDetail: String {
        var parts: [String] = []
        if let iface = source.iface { parts.append(iface) }
        if let ip = source.ip { parts.append(ip) }
        return parts.isEmpty ? "Standby" : parts.joined(separator: " · ")
    }

    private var secondaryDetail: String? {
        var parts: [String] = []
        if let rolling = source.rollingRttMs {
            parts.append("avg \(rolling)\u{00A0}ms")
        } else if let rtt = source.probeRttMs {
            parts.append("\(rtt)\u{00A0}ms")
        }
        if let loss = source.probeLossPct, loss > 0 {
            parts.append(String(format: "%.0f%% loss", loss))
        }
        if source.dnsCount > 0 { parts.append("\(source.dnsCount)\u{00A0}DNS") }
        if source.hasHttpProxy { parts.append("Proxy") }
        if source.consecutiveFails > 0 { parts.append("\(source.consecutiveFails)\u{00A0}fail") }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    var body: some View {
        HStack(spacing: DesignTokens.Spacing.sm) {
            CalmIconBadge(
                systemImage: source.source.symbolName,
                fg: isActive ? DesignTokens.Colors.cobaltText : DesignTokens.Colors.inkMuted,
                bg: isActive ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.slateRail
            )
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(source.source.displayLabel)
                        .font(DesignTokens.Typography.body.weight(isActive ? .semibold : .medium))
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    if isActive {
                        Text("Active")
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.cobaltText)
                    }
                }
                Text(primaryDetail)
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                if let secondaryDetail {
                    Text(secondaryDetail)
                        .font(DesignTokens.Typography.numericLabel)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            }
            Spacer(minLength: 4)
            HStack(spacing: 4) {
                if source.qualityDegraded == true {
                    StatusPill("Degraded", tone: .warn, showDot: false)
                }
                StatusPill(source.health.displayLabel, tone: healthTone, showDot: false)
            }
        }
        .padding(.vertical, 2)
    }
}

struct WanPolicyCard: View {
    let currentRole: EthernetRole
    @Binding var draftMode: WanMode
    @Binding var draftPriority: [WanSource]
    @Binding var draftAutoJoin: Bool
    @Binding var draftProbeTargets: String
    @Binding var draftProbeIntervalS: String
    @Binding var draftProbeTimeoutMs: String
    @Binding var draftProbeFailThreshold: String
    @Binding var draftProbeRecoverThreshold: String
    @Binding var draftProbeMaxRttMs: String
    @Binding var draftProbeMaxLossPct: String
    @Binding var draftQualityDegradeEnabled: Bool
    let probeValidationError: String?
    let hasChanges: Bool
    let isWorking: Bool
    let onSave: () -> Void

    private var ethernetConflict: Bool {
        draftMode == .ethernetOnly && currentRole == .lanTether
    }

    var body: some View {
        CalmCard {
            HStack {
                Text("Failover Policy").font(DesignTokens.Typography.sectionHeading)
                Spacer()
                CalmInfoHint("About Failover Policy", text: "\(draftMode.shortDescription) Auto Failover chooses the highest-priority healthy uplink and keeps idle Wi-Fi asleep when cellular or Ethernet leads.")
            }

            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: DesignTokens.Spacing.sm) {
                ForEach(WanMode.allKnown, id: \.self) { mode in
                    WanSelectChip(mode.displayLabel, selected: draftMode == mode, id: "wan.mode.\(mode.rawValue)") {
                        draftMode = mode
                    }
                }
            }

            if ethernetConflict {
                StatusBanner("Ethernet is currently set to LAN Out. Switch Ethernet role to WAN In before locking Ethernet Only mode.", tone: .warn)
            }

            if draftMode == .autoFailover {
                Divider()
                Text("Priority Order").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                ForEach(Array(draftPriority.enumerated()), id: \.element) { idx, source in
                    HStack(spacing: DesignTokens.Spacing.sm) {
                        Text("\(idx + 1)")
                            .font(DesignTokens.Typography.numericLabel.weight(.semibold))
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                            .frame(width: 22)
                        Text(source.displayLabel).font(DesignTokens.Typography.body).foregroundStyle(DesignTokens.Colors.inkPrimary)
                        Spacer()
                        priorityArrow(icon: "arrow.up", label: "Move \(source.displayLabel) up", id: "wan.priority.up.\(source.rawValue)", disabled: idx == 0) {
                            move(from: idx, to: idx - 1)
                        }
                        priorityArrow(icon: "arrow.down", label: "Move \(source.displayLabel) down", id: "wan.priority.down.\(source.rawValue)", disabled: idx == draftPriority.count - 1) {
                            move(from: idx, to: idx + 1)
                        }
                    }
                }
            }

            Divider()
            CalmHintToggleRow(
                "Auto-Join Saved Wi-Fi",
                hint: "Connects to saved repeater networks when higher-priority uplinks lose internet.",
                isOn: $draftAutoJoin
            )

            CalmDisclosureSection("Health Check Probes") {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Targets (IPv4:port, comma-separated)")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                    TextField("1.1.1.1:443, 9.9.9.9:443", text: $draftProbeTargets)
                        .font(DesignTokens.Typography.codeMono)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .calmInputStyle()
                        .accessibilityIdentifier("wan.probe.targets")
                }

                LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: DesignTokens.Spacing.sm) {
                    probeNumberField("Interval (s)", text: $draftProbeIntervalS, id: "wan.probe.interval")
                    probeNumberField("Timeout (ms)", text: $draftProbeTimeoutMs, id: "wan.probe.timeout")
                    probeNumberField("Fail threshold", text: $draftProbeFailThreshold, id: "wan.probe.fail")
                    probeNumberField("Recover threshold", text: $draftProbeRecoverThreshold, id: "wan.probe.recover")
                    probeNumberField("Max RTT (ms)", text: $draftProbeMaxRttMs, id: "wan.probe.maxrtt")
                    probeNumberField("Max Loss (%)", text: $draftProbeMaxLossPct, id: "wan.probe.maxloss")
                }

                Toggle("Failover on Quality Degradation", isOn: $draftQualityDegradeEnabled)
                    .calmToggle()
                    .accessibilityIdentifier("wan.probe.quality_degrade")

                if let probeValidationError {
                    Text(probeValidationError)
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                }
            }

            CalmActionButton("Save Policy", role: .primary, action: onSave)
                .disabled(isWorking || !hasChanges || ethernetConflict || probeValidationError != nil)
                .accessibilityIdentifier("wan.policy.save")
        }
    }

    private func priorityArrow(icon: String, label: String, id: String, disabled: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(DesignTokens.Typography.label.weight(.semibold))
                .frame(width: DesignTokens.Spacing.minTouchTarget, height: DesignTokens.Spacing.minTouchTarget)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(disabled)
        .foregroundStyle(disabled ? DesignTokens.Colors.inkMuted.opacity(0.4) : DesignTokens.Colors.inkPrimary)
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }

    private func probeNumberField(_ label: String, text: Binding<String>, id: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(DesignTokens.Typography.label)
                .foregroundStyle(DesignTokens.Colors.inkMuted)
            TextField(label, text: text)
                .keyboardType(.numberPad)
                .font(DesignTokens.Typography.numericLabel)
                .calmInputStyle()
                .accessibilityIdentifier(id)
        }
    }

    private func move(from: Int, to: Int) {
        guard draftPriority.indices.contains(from), draftPriority.indices.contains(to) else { return }
        draftPriority.swapAt(from, to)
    }
}

struct WanEthernetCard: View {
    let ethernet: EthernetWanStatus
    let mode: WanMode
    let isWorking: Bool
    let onSelectRole: (EthernetRole) -> Void
    let onToggleQuietAp: (Bool) -> Void
    let onSaveIpConfig: (EthernetIpConfig) -> Void
    let onUpdateMac: (WanMacUpdateRequest) -> Void

    @State private var draftIpMode: EthernetIpMode = .dhcp
    @State private var draftCidr = ""
    @State private var draftGateway = ""
    @State private var draftDns = ""
    @State private var draftDomains = ""
    @State private var ipTouched = false

    private var lanOutBlocked: Bool {
        mode == .ethernetOnly
    }

    private var ipLocked: Bool {
        ethernet.role == .lanTether
    }

    private var parsedIpConfig: Result<EthernetIpConfig, WanValidationError> {
        EthernetIpConfig(
            mode: draftIpMode,
            ipv4Cidr: draftCidr,
            gateway: draftGateway,
            dnsServers: EthernetIpConfig.parseDnsServers(draftDns),
            domains: draftDomains
        ).normalized()
    }

    private var ipDirty: Bool {
        switch parsedIpConfig {
        case .success(let cfg): cfg != ethernet.ipConfig
        case .failure: true
        }
    }

    var body: some View {
        CalmCard {
            HStack {
                Text("USB-C Ethernet & Quiet AP").font(DesignTokens.Typography.sectionHeading)
                Spacer()
                StatusPill(ethernet.usbRole.displayLabel, tone: ethernet.usbRole == .none ? .neutral : .accent, showDot: false)
            }

            Text("USB-C Role").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            HStack(spacing: DesignTokens.Spacing.sm) {
                ForEach(EthernetRole.allKnown, id: \.self) { role in
                    let selected = ethernet.role == role
                    let blocked = role == .lanTether && lanOutBlocked
                    WanSelectChip(role.displayLabel, selected: selected, disabled: isWorking || blocked, faded: blocked, id: "wan.ethernet.role.\(role.rawValue)") {
                        if !selected { onSelectRole(role) }
                    }
                }
            }

            if lanOutBlocked {
                Text("LAN Out is disabled while WAN mode is locked to Ethernet Only.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.amberCaution)
            }

            Divider()
            KeyValueRow("Ethernet Carrier", value: ethernet.carrier ? (ethernet.speedMbps.map { "\($0) Mbps \(ethernet.duplex ?? "")".trimmingCharacters(in: .whitespaces) } ?? "Connected") : "Unplugged", style: .numeric)
            KeyValueRow("USB Tethering (rndis0)", value: ethernet.rndisUp ? "Connected (rndis0)" : "Idle", valueColor: ethernet.rndisUp ? DesignTokens.Colors.emeraldHealthy : DesignTokens.Colors.inkMuted)

            Divider()
            CalmHintToggleRow(
                "Quiet AP (Turn Off ap0)",
                hint: "Disables the LA7-5G Wi-Fi hotspot while tethering to a travel router over USB RNDIS or Ethernet LAN Out.",
                isOn: Binding(
                    get: { ethernet.quietAp },
                    set: { next in
                        if next != ethernet.quietAp { onToggleQuietAp(next) }
                    }
                ),
                disabled: isWorking
            )
            .accessibilityIdentifier("wan.ethernet.quiet_ap")

            CalmDisclosureSection("IPv4 Addressing (DHCP / Static)") {
                Text("Static IP requires boot-stub v2.")
                    .font(DesignTokens.Typography.label)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)

                HStack(spacing: DesignTokens.Spacing.sm) {
                    ForEach(EthernetIpMode.allKnown, id: \.self) { ipMode in
                        WanSelectChip(ipMode.displayLabel, selected: draftIpMode == ipMode, disabled: isWorking || ipLocked) {
                            draftIpMode = ipMode
                            ipTouched = true
                        }
                    }
                }

                if draftIpMode == .staticIp {
                    staticIpField("IPv4 CIDR", placeholder: "192.168.10.2/24", text: $draftCidr, mono: true)
                    staticIpField("Gateway", placeholder: "192.168.10.1", text: $draftGateway, mono: true)
                    staticIpField("DNS Servers (comma-separated)", placeholder: "1.1.1.1, 9.9.9.9", text: $draftDns, mono: true)
                    staticIpField("Search Domains (optional)", placeholder: "home.arpa", text: $draftDomains, mono: false)
                }

                if ipLocked {
                    Text("IPv4 addressing applies only when eth0 is in WAN In role.")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.amberCaution)
                }
                if ipTouched, case .failure(let err) = parsedIpConfig {
                    Text(err.message)
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                }

                CalmActionButton("Save IP Config", role: .secondary) {
                    ipTouched = true
                    if case .success(let cfg) = parsedIpConfig {
                        onSaveIpConfig(cfg)
                    }
                }
                .disabled(isWorking || ipLocked || !ipDirty || (try? parsedIpConfig.get()) == nil)
            }

            WanMacCloneSection(
                source: .ethernet,
                currentMac: ethernet.macClone,
                defaultLabel: "Factory default",
                note: "Re-applied once when eth0 is re-plugged.",
                isWorking: isWorking,
                onUpdate: onUpdateMac
            )
        }
        .onAppear { syncIpDraft(from: ethernet.ipConfig) }
        .onChange(of: ethernet.ipConfig) { _, next in syncIpDraft(from: next) }
    }

    private func staticIpField(_ label: String, placeholder: String, text: Binding<String>, mono: Bool) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
            TextField(placeholder, text: text)
                .font(mono ? DesignTokens.Typography.codeMono : DesignTokens.Typography.body)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .calmInputStyle()
                .onChange(of: text.wrappedValue) { _, _ in ipTouched = true }
                .disabled(isWorking || ipLocked)
        }
    }

    private func syncIpDraft(from cfg: EthernetIpConfig) {
        draftIpMode = cfg.mode
        draftCidr = cfg.ipv4Cidr ?? ""
        draftGateway = cfg.gateway ?? ""
        draftDns = cfg.dnsServers.joined(separator: ", ")
        draftDomains = cfg.domains ?? ""
        ipTouched = false
    }
}
