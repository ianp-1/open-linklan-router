import SwiftUI

struct WanView: View {
    @Bindable var session: AppSession

    private var wanStatus: WanStatus? {
        get { session.wanStatus }
        nonmutating set { session.wanStatus = newValue }
    }
    @State private var scanResponse: WifiWanScanResponse?
    @State private var profilesResponse: WifiWanProfilesResponse?
    @State private var draftMode: WanMode = .autoFailover
    @State private var draftPriority: [WanSource] = []
    @State private var draftAutoJoin = true
    @State private var draftProbeTargets = ""
    @State private var draftProbeIntervalS = ""
    @State private var draftProbeTimeoutMs = ""
    @State private var draftProbeFailThreshold = ""
    @State private var draftProbeRecoverThreshold = ""
    @State private var draftProbeMaxRttMs = ""
    @State private var draftProbeMaxLossPct = ""
    @State private var draftQualityDegradeEnabled = false
    @State private var didHydrateDraft = false
    @State private var connectTarget: WifiConnectTarget?
    @State private var pendingForgetProfile: WifiWanProfile?
    @State private var pendingQuietApEnable = false
    @State private var statusBanner: String?
    @State private var errorMessage: String?
    @State private var isWorking = false
    @State private var isScanning = false

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: statusBanner,
            onRetry: { Task { await loadAll(forceRefresh: true) } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { statusBanner = nil },
            onRefresh: { await loadAll(forceRefresh: true) },
            dismissKeyboard: true
        ) {
            if let wanStatus {
                if wanStatus.captivePortal.state != .clear {
                    CaptivePortalBanner(
                        captive: wanStatus.captivePortal,
                        isWorking: isWorking,
                        onToggleAssist: { enabled in Task { await toggleCaptiveAssist(enabled: enabled) } }
                    )
                }

                WanStatusSummaryCard(status: wanStatus, networkMode: session.status.networkMode)

                WanPolicyCard(
                    currentRole: wanStatus.ethernet.role,
                    draftMode: $draftMode,
                    draftPriority: $draftPriority,
                    draftAutoJoin: $draftAutoJoin,
                    draftProbeTargets: $draftProbeTargets,
                    draftProbeIntervalS: $draftProbeIntervalS,
                    draftProbeTimeoutMs: $draftProbeTimeoutMs,
                    draftProbeFailThreshold: $draftProbeFailThreshold,
                    draftProbeRecoverThreshold: $draftProbeRecoverThreshold,
                    draftProbeMaxRttMs: $draftProbeMaxRttMs,
                    draftProbeMaxLossPct: $draftProbeMaxLossPct,
                    draftQualityDegradeEnabled: $draftQualityDegradeEnabled,
                    probeValidationError: parsedProbe.error,
                    hasChanges: hasPolicyChanges,
                    isWorking: isWorking,
                    onSave: { Task { await savePolicy() } }
                )

                WanWifiRepeaterSection(
                    wifi: wanStatus.wifi,
                    scan: scanResponse,
                    profiles: profilesResponse?.profiles ?? [],
                    clients: session.clientsResponse.clients,
                    isScanning: isScanning,
                    isWorking: isWorking,
                    onScan: { Task { await triggerScan() } },
                    onDisconnect: { Task { await disconnectWifi() } },
                    onSelectNetwork: { net in
                        let matched = profilesResponse?.profiles.first(where: { $0.ssid == net.ssid })
                        connectTarget = WifiConnectTarget(
                            profileId: matched?.id,
                            ssid: net.ssid,
                            security: net.security,
                            bssid: nil,
                            preferOppositeBand: net.dbdcPreferred,
                            isSaved: net.saved || matched != nil,
                            isHiddenEntry: false
                        )
                    },
                    onAddHidden: {
                        connectTarget = WifiConnectTarget(
                            profileId: nil,
                            ssid: "",
                            security: .wpa2Wpa3,
                            bssid: nil,
                            preferOppositeBand: true,
                            isSaved: false,
                            isHiddenEntry: true
                        )
                    },
                    onConnectProfile: { prof in Task { await connectSavedProfile(prof) } },
                    onRequestForget: { prof in pendingForgetProfile = prof },
                    onUpdateMac: { req in Task { await updateMac(req) } },
                    onCloneClientMac: { clientId in Task { await cloneClientMac(clientId: clientId) } }
                )

                WanEthernetCard(
                    ethernet: wanStatus.ethernet,
                    mode: wanStatus.mode,
                    isWorking: isWorking,
                    onSelectRole: { role in Task { await changeEthernetRole(role) } },
                    onToggleQuietAp: { nextQuiet in
                        if nextQuiet {
                            pendingQuietApEnable = true
                        } else {
                            Task { await setQuietAp(false) }
                        }
                    },
                    onSaveIpConfig: { cfg in Task { await saveEthernetIp(cfg) } },
                    onUpdateMac: { req in Task { await updateMac(req) } }
                )
            } else {
                CalmLoadingCard(title: "Internet & Multi-WAN")
            }
        }
        .onAppear {
            if !didHydrateDraft, let wanStatus {
                syncDraft(from: wanStatus)
            }
        }
        .task(id: session.reloadGeneration) { await loadAll(forceRefresh: false) }
        .onChange(of: session.lastWanState) { _, next in
            guard let next else { return }
            applySseSnapshot(next)
        }
        .sheet(item: $connectTarget) { target in
            WanWifiConnectSheet(target: target, isWorking: isWorking) { request in
                Task { await connectWifi(request) }
            }
            .presentationDetents([.height(540), .large])
        }
        .alert(
            "Turn Off Router Wi-Fi (ap0)?",
            isPresented: $pendingQuietApEnable
        ) {
            Button("Turn Off ap0", role: .destructive) {
                Task { await setQuietAp(true) }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Quiet AP disables the LA7-5G local Wi-Fi network. Only enable this while connected over USB RNDIS or Ethernet LAN Out so you do not lose access to the router.")
        }
        .alert(
            "Forget Wi-Fi Profile?",
            isPresented: Binding(
                get: { pendingForgetProfile != nil },
                set: { if !$0 { pendingForgetProfile = nil } }
            ),
            presenting: pendingForgetProfile
        ) { profile in
            Button("Forget", role: .destructive) {
                Task { await forgetProfile(profile) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { profile in
            Text("Removes \(profile.ssid) from saved Wi-Fi repeater profiles and clears stored credentials on the router.")
        }
    }

    private var parsedProbe: (config: WanProbeConfig?, error: String?) {
        let targets = WanProbeConfig.parseTargets(draftProbeTargets)
        guard let intervalS = Int(draftProbeIntervalS.trimmingCharacters(in: .whitespacesAndNewlines)),
              let timeoutMs = Int(draftProbeTimeoutMs.trimmingCharacters(in: .whitespacesAndNewlines)),
              let failThreshold = Int(draftProbeFailThreshold.trimmingCharacters(in: .whitespacesAndNewlines)),
              let recoverThreshold = Int(draftProbeRecoverThreshold.trimmingCharacters(in: .whitespacesAndNewlines)),
              let maxRttMs = Int(draftProbeMaxRttMs.trimmingCharacters(in: .whitespacesAndNewlines)),
              let maxLossPct = Int(draftProbeMaxLossPct.trimmingCharacters(in: .whitespacesAndNewlines)) else {
            return (nil, "Probe interval, timeout, RTT, loss, and thresholds must be whole numbers.")
        }
        let cfg = WanProbeConfig(
            targets: targets,
            intervalS: intervalS,
            timeoutMs: timeoutMs,
            failThreshold: failThreshold,
            recoverThreshold: recoverThreshold,
            maxRttMs: maxRttMs,
            maxLossPct: maxLossPct,
            qualityDegradeEnabled: draftQualityDegradeEnabled
        )
        if let err = cfg.validationError() {
            return (nil, err)
        }
        return (cfg, nil)
    }

    private var hasPolicyChanges: Bool {
        guard let wanStatus else { return false }
        let probeChanged = parsedProbe.config.map { $0 != wanStatus.probe } ?? true
        return draftMode != wanStatus.mode
            || draftPriority != wanStatus.priority
            || draftAutoJoin != wanStatus.autoJoinSavedWifi
            || probeChanged
    }

    private func syncDraft(from next: WanStatus) {
        didHydrateDraft = true
        draftMode = next.mode
        draftPriority = next.priority
        draftAutoJoin = next.autoJoinSavedWifi
        draftProbeTargets = next.probe.targets.joined(separator: ", ")
        draftProbeIntervalS = String(next.probe.intervalS)
        draftProbeTimeoutMs = String(next.probe.timeoutMs)
        draftProbeFailThreshold = String(next.probe.failThreshold)
        draftProbeRecoverThreshold = String(next.probe.recoverThreshold)
        draftProbeMaxRttMs = String(next.probe.maxRttMs)
        draftProbeMaxLossPct = String(next.probe.maxLossPct)
        draftQualityDegradeEnabled = next.probe.qualityDegradeEnabled
    }

    private func applyWanStatus(_ next: WanStatus, syncDraft shouldSync: Bool = true) {
        wanStatus = next
        session.syncStatus(from: next)
        if shouldSync {
            syncDraft(from: next)
        }
    }

    private func applySseSnapshot(_ sse: SseWanStateData) {
        guard var next = wanStatus else { return }
        next.activeWan = sse.activeWan
        next.activeIface = sse.activeIface
        next.mode = sse.mode
        next.failoverActive = sse.failoverActive
        next.ethernet.role = sse.ethernetRole
        next.ethernet.quietAp = sse.quietAp
        next.captivePortal.state = sse.captiveState
        next.captivePortal.assistRemainingS = sse.assistRemainingS
        next.wifi.radioEnabled = sse.wifiRadioEnabled
        next.wifi.connectedSsid = sse.wifiWanSsid
        next.wifi.concurrency = sse.wifiConcurrency
        next.updatedAt = sse.timestamp
        wanStatus = next
        if !hasPolicyChanges {
            draftMode = sse.mode
        }
    }

    private func loadAll(forceRefresh: Bool) async {
        await performAction(onError: { errorMessage = $0 }) {
            async let statusReq = session.client.fetchWanStatus(forceRefresh: forceRefresh)
            async let scanReq = session.client.fetchWanWifiScan(forceRefresh: forceRefresh)
            async let profilesReq = session.client.fetchWanWifiProfiles(forceRefresh: forceRefresh)
            let (nextStatus, nextScan, nextProfiles) = try await (statusReq, scanReq, profilesReq)
            applyWanStatus(nextStatus)
            scanResponse = nextScan
            profilesResponse = nextProfiles
        }
    }

    private func savePolicy() async {
        guard let wanStatus, let probeCfg = parsedProbe.config else { return }
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let next = try await session.client.updateWanPolicy(
                WanPolicyUpdateRequest(
                    mode: draftMode,
                    priority: draftPriority,
                    autoJoinSavedWifi: draftAutoJoin,
                    probe: probeCfg == wanStatus.probe ? nil : probeCfg
                )
            )
            applyWanStatus(next)
            statusBanner = "WAN policy updated (\(next.mode.displayLabel))."
        }
    }

    private func triggerScan() async {
        errorMessage = nil
        await performAction(busy: { isScanning = $0 }, onError: { errorMessage = $0 }) {
            let nextScan = try await session.client.scanWanWifi()
            scanResponse = nextScan
            let nextStatus = try await session.client.fetchWanStatus(forceRefresh: true)
            applyWanStatus(nextStatus, syncDraft: false)
            let count = nextScan.networks.count
            statusBanner = "Found \(count) nearby Wi-Fi network\(count == 1 ? "" : "s")."
        }
    }

    private func connectSavedProfile(_ profile: WifiWanProfile) async {
        await connectWifi(WifiWanConnectRequest(profileId: profile.id, preferOppositeBand: profile.preferOppositeBand))
    }

    private func connectWifi(_ request: WifiWanConnectRequest) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let next = try await session.client.connectWanWifi(request)
            connectTarget = nil
            applyWanStatus(next, syncDraft: false)
            profilesResponse = try? await session.client.fetchWanWifiProfiles(forceRefresh: true)
            scanResponse = try? await session.client.fetchWanWifiScan(forceRefresh: true)
            statusBanner = next.wifi.connectedSsid.map { "Connected to \($0)." } ?? "Wi-Fi WAN updated."
        }
    }

    private func disconnectWifi() async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let next = try await session.client.disconnectWanWifi()
            applyWanStatus(next, syncDraft: false)
            statusBanner = "Disconnected Wi-Fi repeater."
        }
    }

    private func forgetProfile(_ profile: WifiWanProfile) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            profilesResponse = try await session.client.deleteWanWifiProfile(id: profile.id)
            scanResponse = try? await session.client.fetchWanWifiScan(forceRefresh: true)
            statusBanner = "Forgot \(profile.ssid)."
        }
    }

    private func changeEthernetRole(_ role: EthernetRole) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let next = try await session.client.updateEthernetRole(EthernetRoleUpdateRequest(role: role))
            applyWanStatus(next, syncDraft: false)
            statusBanner = "Ethernet role set to \(role.displayLabel)."
        }
    }

    private func setQuietAp(_ enabled: Bool) async {
        guard let wanStatus else { return }
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let next = try await session.client.updateEthernetRole(
                EthernetRoleUpdateRequest(role: wanStatus.ethernet.role, quietAp: enabled)
            )
            applyWanStatus(next, syncDraft: false)
            statusBanner = enabled ? "Quiet AP enabled. Router Wi-Fi (ap0) turned off." : "Router Wi-Fi (ap0) restored."
        }
    }

    private func saveEthernetIp(_ cfg: EthernetIpConfig) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let next = try await session.client.updateEthernetIp(cfg)
            applyWanStatus(next, syncDraft: false)
            statusBanner = next.ethernet.ipConfig.mode == .staticIp
                ? "Ethernet static IP saved (\(next.ethernet.ipConfig.ipv4Cidr ?? ""))."
                : "Ethernet reset to DHCP."
        }
    }

    private func updateMac(_ req: WanMacUpdateRequest) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let next = try await session.client.updateWanMac(req)
            applyWanStatus(next, syncDraft: false)
            let applied = req.source == .wifi ? next.wifi.macClone : next.ethernet.macClone
            let label = req.source == .wifi ? "Wi-Fi" : "Ethernet"
            statusBanner = applied.map { "\(label) MAC cloned to \($0)." } ?? "\(label) MAC restored to factory."
        }
    }

    private func cloneClientMac(clientId: String) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let next = try await session.client.cloneWifiClientMac(clientId: clientId)
            applyWanStatus(next, syncDraft: false)
            statusBanner = "Cloned connected client MAC onto Wi-Fi WAN."
        }
    }

    private func toggleCaptiveAssist(enabled: Bool) async {
        errorMessage = nil
        await performAction(busy: { isWorking = $0 }, onError: { errorMessage = $0 }) {
            let next = try await session.client.setCaptivePortalAssist(
                CaptivePortalAssistRequest(enabled: enabled, ttlS: nil)
            )
            applyWanStatus(next, syncDraft: false)
            statusBanner = next.captivePortal.state == .assistActive
                ? "Captive Portal Assist active (DoH paused temporarily)."
                : "Captive Portal Assist stopped (DoH restored)."
        }
    }
}
