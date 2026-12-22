import Foundation

extension DemoStateStore {
    func syncRouterStatusWanFields() {
        status.activeWan = wanStatus.activeWan
        status.wanFailoverActive = wanStatus.failoverActive
        status.captivePortalActive = wanStatus.captivePortal.state != .clear
        status.ethernetRole = wanStatus.ethernet.role
        status.wifiWanSsid = wanStatus.wifi.connectedSsid
    }

    func updateWanPolicy(_ req: WanPolicyUpdateRequest) throws -> WanStatus {
        let validSet: Set<WanSource> = [.ethernet, .wifi, .cellular]
        guard req.priority.count == 3, Set(req.priority) == validSet else {
            throw Self.apiError(400, "bad_request", "priority must list ethernet, wifi, and cellular exactly once")
        }
        if req.mode == .ethernetOnly && wanStatus.ethernet.role == .lanTether {
            throw Self.apiError(409, "conflict", "cannot lock mode to ethernet_only while ethernet role is lan_tether")
        }
        if let probe = req.probe {
            if let message = probe.validationError() {
                throw Self.apiError(400, "bad_request", message)
            }
            wanStatus.probe = probe
        }
        wanStatus.mode = req.mode
        wanStatus.priority = req.priority
        if let autoJoin = req.autoJoinSavedWifi {
            wanStatus.autoJoinSavedWifi = autoJoin
        }
        reconcileDemoWan()
        return wanStatus
    }

    func scanWanWifi() -> WifiWanScanResponse {
        wanStatus.wifi.radioEnabled = true
        if wanStatus.sources.wifi.health == .disabled {
            wanStatus.sources.wifi.health = .linkDown
        }
        wanWifiScan.radioEnabled = true
        wanWifiScan.stale = false
        wanWifiScan.scannedAt = Date()
        wanStatus.updatedAt = Date()
        return wanWifiScan
    }

    func connectWanWifi(_ req: WifiWanConnectRequest) throws -> WanStatus {
        let targetProfile = req.profileId.flatMap { pid in wanWifiProfiles.profiles.first(where: { $0.id == pid }) }
        let rawSsid = req.ssid?.trimmingCharacters(in: .whitespacesAndNewlines)
        let ssid = targetProfile?.ssid ?? (rawSsid?.isEmpty == false ? rawSsid : nil)
        guard let ssid else {
            throw Self.apiError(400, "bad_request", "ssid or valid profile_id is required")
        }
        let scanMatch = wanWifiScan.networks.first(where: { $0.ssid == ssid })
        let security = targetProfile?.security ?? req.security ?? scanMatch?.security ?? .wpa2
        let preferOpposite = req.preferOppositeBand ?? targetProfile?.preferOppositeBand ?? true
        let band: WifiBand = scanMatch?.band ?? (preferOpposite ? .twoFourGhz : .fiveGhz)
        let freq = scanMatch?.freqMhz ?? (band == .twoFourGhz ? 2437 : 5180)
        let isOppositeFromAp = band == .twoFourGhz

        wanStatus.wifi.radioEnabled = true
        wanStatus.wifi.connectedSsid = ssid
        wanStatus.wifi.band = band
        wanStatus.wifi.freqMhz = freq
        wanStatus.wifi.rssiDbm = scanMatch?.rssiDbm ?? -58
        wanStatus.wifi.linkSpeedMbps = band == .twoFourGhz ? 286 : 1201
        wanStatus.wifi.concurrency = isOppositeFromAp ? .dbdc : .scc
        wanStatus.wifi.apChannel = isOppositeFromAp ? 149 : 36
        wanStatus.wifi.apDrifted = !isOppositeFromAp

        wanStatus.sources.wifi.enabled = true
        wanStatus.sources.wifi.linkUp = true
        wanStatus.sources.wifi.health = .healthy
        wanStatus.sources.wifi.ip = "198.51.100.24"
        wanStatus.sources.wifi.dnsCount = 1
        wanStatus.sources.wifi.consecutiveFails = 0
        wanStatus.sources.wifi.lastProbeAt = Date()
        wanStatus.sources.wifi.probeRttMs = 22

        // Never store or return raw passphrases; record pskSaved boolean only.
        let isHidden = req.hidden ?? false
        let autoRandMac = req.autoRandomizeMac ?? false
        if let idx = wanWifiProfiles.profiles.firstIndex(where: { $0.ssid == ssid }) {
            wanWifiProfiles.profiles[idx].lastConnectedAt = Date()
            if req.hidden != nil {
                wanWifiProfiles.profiles[idx].hidden = isHidden
            }
            if req.autoRandomizeMac != nil {
                wanWifiProfiles.profiles[idx].autoRandomizeMac = autoRandMac
            }
            if req.passphrase?.isEmpty == false {
                wanWifiProfiles.profiles[idx].pskSaved = true
            }
        } else if req.saveProfile ?? true {
            let nextId = String(format: "wp_%03d", wanWifiProfiles.profiles.count + 1)
            wanWifiProfiles.profiles.append(WifiWanProfile(
                id: nextId,
                ssid: ssid,
                security: security,
                autoJoin: true,
                priority: 50,
                preferOppositeBand: preferOpposite,
                pskSaved: security.requiresPassphrase,
                hidden: isHidden,
                autoRandomizeMac: autoRandMac,
                lastConnectedAt: Date()
            ))
        }
        for i in wanWifiScan.networks.indices where wanWifiScan.networks[i].ssid == ssid {
            wanWifiScan.networks[i].saved = true
        }
        reconcileDemoWan()
        return wanStatus
    }

    func disconnectWanWifi() -> WanStatus {
        wanStatus.wifi.connectedSsid = nil
        wanStatus.wifi.band = nil
        wanStatus.wifi.freqMhz = nil
        wanStatus.wifi.rssiDbm = nil
        wanStatus.wifi.linkSpeedMbps = nil
        wanStatus.wifi.score = nil
        wanStatus.wifi.concurrency = .idle

        wanStatus.sources.wifi.linkUp = false
        wanStatus.sources.wifi.ip = nil
        wanStatus.sources.wifi.dnsCount = 0
        wanStatus.sources.wifi.probeRttMs = nil
        wanStatus.sources.wifi.health = wanStatus.sources.cellular.health == .healthy && wanStatus.mode == .autoFailover ? .disabled : .linkDown
        reconcileDemoWan()
        return wanStatus
    }

    func deleteWanWifiProfile(id: String) -> WifiWanProfilesResponse {
        let removedSsid = wanWifiProfiles.profiles.first(where: { $0.id == id })?.ssid
        wanWifiProfiles.profiles.removeAll { $0.id == id }
        if let removedSsid, !wanWifiProfiles.profiles.contains(where: { $0.ssid == removedSsid }) {
            for i in wanWifiScan.networks.indices where wanWifiScan.networks[i].ssid == removedSsid {
                wanWifiScan.networks[i].saved = false
            }
        }
        return wanWifiProfiles
    }

    func updateEthernetRole(_ req: EthernetRoleUpdateRequest) throws -> WanStatus {
        if req.role == .lanTether && wanStatus.mode == .ethernetOnly {
            throw Self.apiError(409, "conflict", "cannot switch ethernet to lan_tether while mode is ethernet_only")
        }
        wanStatus.ethernet.role = req.role
        if req.role == .lanTether {
            wanStatus.sources.ethernet.linkUp = false
            wanStatus.sources.ethernet.health = .disabled
            wanStatus.sources.ethernet.ip = nil
            wanStatus.sources.ethernet.dnsCount = 0
            wanStatus.sources.ethernet.probeRttMs = nil
        } else if wanStatus.sources.ethernet.health == .disabled {
            wanStatus.sources.ethernet.health = .linkDown
        }
        if let quietAp = req.quietAp {
            wanStatus.ethernet.quietAp = quietAp
        }
        reconcileDemoWan()
        return wanStatus
    }

    func updateEthernetIp(_ req: EthernetIpConfig) throws -> WanStatus {
        if wanStatus.ethernet.role == .lanTether {
            throw Self.apiError(409, "conflict", "cannot configure Ethernet IP while role is lan_tether")
        }
        let normalized: EthernetIpConfig
        switch req.normalized() {
        case .success(let cfg):
            normalized = cfg
        case .failure(let err):
            throw Self.apiError(400, "bad_request", err.message)
        }
        wanStatus.ethernet.ipConfig = normalized
        if normalized.mode == .staticIp, let cidr = normalized.ipv4Cidr {
            wanStatus.sources.ethernet.ip = cidr.split(separator: "/").first.map(String.init)
            wanStatus.sources.ethernet.dnsCount = normalized.dnsServers.count
        } else if wanStatus.ethernet.carrier {
            wanStatus.sources.ethernet.ip = "192.0.2.40"
            wanStatus.sources.ethernet.dnsCount = 1
        }
        wanStatus.updatedAt = Date()
        return wanStatus
    }

    func updateWanMac(_ req: WanMacUpdateRequest) throws -> WanStatus {
        guard req.source == .wifi || req.source == .ethernet else {
            throw Self.apiError(400, "bad_request", "source must be wifi or ethernet")
        }
        let rawTrim = req.mac?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let nextMac: String?
        if rawTrim.isEmpty {
            nextMac = nil
        } else {
            switch WanMacValidator.normalizeUnicast(rawTrim) {
            case .success(let norm):
                nextMac = norm
            case .failure(let err):
                throw Self.apiError(400, "bad_request", err.message)
            }
        }
        if req.source == .wifi {
            wanStatus.wifi.macClone = nextMac
        } else {
            wanStatus.ethernet.macClone = nextMac
        }
        wanStatus.updatedAt = Date()
        return wanStatus
    }

    func setCaptivePortalAssist(_ req: CaptivePortalAssistRequest) -> WanStatus {
        let clampedTtl = min(600, max(30, req.ttlS ?? 180))
        if req.enabled && (wanStatus.captivePortal.state == .detected || wanStatus.captivePortal.state == .assistActive) {
            wanStatus.captivePortal.state = .assistActive
            wanStatus.captivePortal.assistRemainingS = clampedTtl
        } else {
            wanStatus.captivePortal.assistRemainingS = 0
            if wanStatus.captivePortal.state == .assistActive {
                wanStatus.captivePortal.state = .detected
            }
        }
        wanStatus.updatedAt = Date()
        syncRouterStatusWanFields()
        return wanStatus
    }

    private func reconcileDemoWan() {
        let candidates: [WanSource]
        switch wanStatus.mode {
        case .cellularOnly: candidates = [.cellular]
        case .wifiOnly: candidates = [.wifi]
        case .ethernetOnly: candidates = wanStatus.ethernet.role == .wan ? [.ethernet] : []
        default:
            candidates = wanStatus.priority.filter { $0 != .ethernet || wanStatus.ethernet.role == .wan }
        }
        let chosen = candidates.first(where: { wanStatus.sources[$0].linkUp && wanStatus.sources[$0].health == .healthy })
            ?? candidates.first(where: { wanStatus.sources[$0].linkUp && wanStatus.sources[$0].health == .captivePortal })
            ?? candidates.first(where: { wanStatus.sources[$0].linkUp })

        wanStatus.activeWan = .from(source: chosen)
        wanStatus.activeIface = chosen.flatMap { wanStatus.sources[$0].iface }
        wanStatus.failoverActive = wanStatus.mode == .autoFailover && chosen != nil && chosen != wanStatus.priority.first

        if wanStatus.wifi.connectedSsid != nil {
            wanStatus.wifi.score = chosen == .wifi ? 60 : 40
        } else if wanStatus.mode == .autoFailover && chosen == .cellular && wanStatus.sources.cellular.health == .healthy {
            wanStatus.wifi.radioEnabled = false
            wanStatus.wifi.concurrency = .idle
            wanStatus.sources.wifi.health = .disabled
        }
        wanStatus.updatedAt = Date()
        syncRouterStatusWanFields()
    }
}
