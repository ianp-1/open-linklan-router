import Foundation

actor DemoStateStore {
    var status = DemoFixtures.status
    var simSlot = DemoFixtures.simSlot
    var euicc: EuiccInfo = {
        var info = DemoFixtures.euicc
        if info.euiccInfo2 == nil {
            info.euiccInfo2 = EuiccHardwareInfo(
                svn: "2.2.2",
                profileVersion: "2.3.1",
                firmwareVersion: "1.4.0",
                ppVersion: "2.1.0",
                sasAccreditation: "DEMO-SAS-UP-000",
                freeNvmBytes: 312_000,
                freeRamBytes: 64_000,
                ciKeyCount: 5,
                rawInfo1Hex: "BF20148203020202A9050102030405AA050102030405",
                rawInfo2Hex: "BF221E8103020301820302020284030104008503020100"
            )
        }
        return info
    }()
    var esimNotifications = DemoFixtures.esimNotifications
    var modemBands = DemoFixtures.modemBands
    var rfDiagnostics = DemoFixtures.rfDiagnostics
    var rfAuto = DemoFixtures.rfAuto
    var plmnScan = DemoFixtures.plmnScan
    var apns = DemoFixtures.apns
    var smsThreads = DemoFixtures.smsThreads
    var smsForwarding = DemoFixtures.smsForwarding
    var clients = DemoFixtures.clients
    var softAp = DemoFixtures.softAp
    var tailscale = DemoFixtures.tailscale
    var doh = DemoFixtures.doh
    var traffic = DemoFixtures.traffic
    var charging = DemoFixtures.charging
    var thermals = DemoFixtures.thermals
    var lcd = DemoFixtures.lcd
    var controls = DemoFixtures.controls
    var debloat = DemoFixtures.debloat
    var otaStatus = DemoFixtures.otaStatus
    var scheduler = DemoFixtures.scheduler
    var observability = DemoFixtures.observabilityStatus
    var wanStatus = DemoFixtures.wan
    var wanWifiScan = DemoFixtures.wanWifiScan
    var wanWifiProfiles = DemoFixtures.wanWifiProfiles
    var plugins = DemoFixtures.pluginsList
    var pluginLogs = DemoFixtures.pluginLogs
    var pluginRawConfigs = DemoFixtures.pluginRawConfigs
    var vpn = DemoFixtures.vpnList
    var wireGuard = DemoFixtures.wireGuardConfig
    var netDiagnostics = DemoFixtures.netDiagnostics
    var dataplane = DemoFixtures.dataplane
    var adblock = DemoFixtures.adblock
    var wireGuardProfiles = DemoFixtures.wireGuardProfiles
    var wifiAcs = DemoFixtures.wifiAcsResponse
    var powerHardware = DemoFixtures.powerHardware
    var thermalGovernor = DemoFixtures.thermalGovernor
    var autoSimPolicy = DemoFixtures.autoSimPolicy
    var esimMetadata = DemoFixtures.esimMetadata
    var configProfiles = DemoFixtures.configProfiles
    var routerAlerts = DemoFixtures.routerAlerts
    var webPushSubscriptions = DemoFixtures.webPushSubscriptions
    var netConfig = NetConfig(ipv6TetherEnabled: true, customDnsServers: ["1.1.1.1", "9.9.9.9"])
    var firewallConfig = UserFirewallConfig(
        firewallEnabled: true,
        ipBlocklist: ["198.51.100.42"],
        portForwards: [
            PortForwardRule(id: "pf-demo-1", name: "SSH Lab", proto: .tcp, externalPort: 2222, internalIp: "192.168.43.10", internalPort: 22, enabled: false)
        ],
        dmzHost: nil
    )
    var authTokens: [AuthTokenSummary] = DemoFixtures.authTokens.tokens

    static func apiError(_ statusCode: Int, _ code: String, _ message: String) -> AgentClientError {
        .api(statusCode: statusCode, error: ApiError(code: code, message: message, retryable: false, details: nil))
    }

    func setSimSlot(_ slot: Int) -> SimSlotStatus {
        simSlot = SimSlotStatus(slot: slot, activeSlotLabel: slot == 1 ? "euicc_1" : "physical_sim_0", physicalSimPresent: simSlot.physicalSimPresent, euiccPresent: true)
        return simSlot
    }

    func enableEsim(iccid: String) -> EsimActionResponse {
        for idx in euicc.profiles.indices {
            euicc.profiles[idx].state = euicc.profiles[idx].iccid == iccid ? .enabled : .disabled
        }
        euicc.singleFlightLocked = false
        return EsimActionResponse(ok: true, iccid: iccid, refreshRequired: true, message: "Profile enabled on Slot 1.")
    }

    func disableEsim(iccid: String) -> EsimActionResponse {
        for idx in euicc.profiles.indices where euicc.profiles[idx].iccid == iccid {
            euicc.profiles[idx].state = .disabled
        }
        euicc.singleFlightLocked = false
        return EsimActionResponse(ok: true, iccid: iccid, refreshRequired: true, message: "Profile disabled on Slot 1.")
    }

    func deleteEsim(iccid: String) -> EsimActionResponse {
        euicc.profiles.removeAll { $0.iccid == iccid }
        euicc.singleFlightLocked = false
        return EsimActionResponse(ok: true, iccid: iccid, refreshRequired: true, message: "Profile deleted from Slot 1.")
    }

    func setEsimNickname(iccid: String, nickname: String) -> EsimProfile {
        if let idx = euicc.profiles.firstIndex(where: { $0.iccid == iccid }) {
            euicc.profiles[idx].nickname = nickname.isEmpty ? nil : nickname
            return euicc.profiles[idx]
        }
        return euicc.profiles[0]
    }

    func downloadEsim(_ body: EsimDownloadRequest) -> EsimDownloadAcceptedResponse {
        let needsCc = ParsedLpaCode.parse(body.activationCode).ccRequired && (body.confirmationCode?.isEmpty ?? true)
        return EsimDownloadAcceptedResponse(phase: needsCc ? .ccRequired : .installing, iccidMasked: "8901...9901", confirmationCodeRequired: needsCc)
    }

    func cancelEsimDownload() -> EsimDownloadCancelResponse {
        euicc.singleFlightLocked = false
        return EsimDownloadCancelResponse(cancelled: true, message: "Demo eSIM download cancelled.")
    }

    func flushNotifications() -> EsimNotificationFlushResponse {
        let count = esimNotifications.notifications.count
        esimNotifications.notifications = []
        return EsimNotificationFlushResponse(flushed: count, remaining: 0, failed: 0)
    }

    func setModemBands(_ req: SetModemBandsRequest) -> ModemBandsState {
        for i in modemBands.lteBands.indices { modemBands.lteBands[i].enabled = req.lteBands.contains(modemBands.lteBands[i].band) }
        for i in modemBands.nrBands.indices { modemBands.nrBands[i].enabled = req.nrBands.contains(modemBands.nrBands[i].band) }
        return modemBands
    }

    func resetModemBands() -> ModemBandsState {
        for i in modemBands.lteBands.indices where modemBands.lteBands[i].supported { modemBands.lteBands[i].enabled = true }
        for i in modemBands.nrBands.indices where modemBands.nrBands[i].supported { modemBands.nrBands[i].enabled = true }
        return modemBands
    }

    func resetModemDefaults() -> ModemResetDefaultsResponse {
        status.airplaneMode = false
        status.mobileDataEnabled = true
        status.nrMode = .saNsa
        _ = clearCellLock()
        let bands = resetModemBands()
        return ModemResetDefaultsResponse(
            ok: true,
            airplaneMode: status.airplaneMode,
            mobileDataEnabled: status.mobileDataEnabled,
            nrMode: status.nrMode,
            cellLock: modemBands.cellLock,
            bands: bands
        )
    }

    func selectPlmn(_ req: PlmnSelectRequest) -> PlmnSelectResponse {
        if req.mode == .auto {
            status.carrierName = "TestCarrier 5G"
            return PlmnSelectResponse(ok: true, mode: .auto, operatorName: status.carrierName, mccMnc: nil)
        }
        let target = plmnScan.networks.first(where: { $0.mccMnc == req.mccMnc })
        let op = target?.operatorLong ?? req.mccMnc ?? "Unknown"
        status.carrierName = op
        return PlmnSelectResponse(ok: true, mode: .manual, operatorName: op, mccMnc: req.mccMnc)
    }

    func setCellLock(_ req: CellLockRequest) -> CellLockState {
        modemBands.cellLock = CellLockState(locked: true, rat: req.rat, arfcn: req.arfcn, pci: req.pci, lockMode: req.lockMode, gsm1900: req.gsm1900)
        return modemBands.cellLock
    }

    func clearCellLock() -> CellLockState {
        modemBands.cellLock = CellLockState(locked: false, rat: nil, arfcn: nil, pci: nil, lockMode: nil, gsm1900: nil)
        return modemBands.cellLock
    }

    func setNrMode(_ mode: NrMode) -> NrModeResponse {
        status.nrMode = mode
        return NrModeResponse(nrMode: mode)
    }

    func setAirplane(_ enabled: Bool) -> AirplaneModeResponse {
        status.airplaneMode = enabled
        return AirplaneModeResponse(enabled: enabled)
    }

    func setMobileData(_ req: MobileDataRequest) -> MobileDataRequest {
        status.mobileDataEnabled = req.mobileDataEnabled
        status.dataRoamingEnabled = req.dataRoamingEnabled
        return req
    }

    func saveApn(_ req: UpdateApnRequest) -> ApnListResponse {
        if let id = req.id, let idx = apns.apns.firstIndex(where: { $0.id == id }) {
            var item = apns.apns[idx]
            item.name = req.name; item.apn = req.apn; item.protocolName = req.protocolName
            item.roamingProtocol = req.roamingProtocol; item.type = req.type; item.mtu = req.mtu ?? item.mtu
            item.user = req.user ?? item.user
            if let pw = req.password { item.hasPassword = !pw.isEmpty }
            item.authType = req.authType ?? item.authType
            item.proxy = req.proxy ?? item.proxy
            item.port = req.port ?? item.port
            item.mcc = req.mcc ?? item.mcc
            item.mnc = req.mnc ?? item.mnc
            apns.apns[idx] = item
            for i in apns.apns.indices { apns.apns[i].active = (apns.apns[i].id == id) }
        } else {
            let nextId = (apns.apns.map(\.id).max() ?? 0) + 1
            apns.apns.append(ApnProfile(
                id: nextId,
                name: req.name,
                apn: req.apn,
                protocolName: req.protocolName,
                roamingProtocol: req.roamingProtocol,
                type: req.type,
                mtu: req.mtu ?? 1420,
                active: false,
                mcc: req.mcc,
                mnc: req.mnc,
                user: req.user,
                hasPassword: req.password.map { !$0.isEmpty },
                authType: req.authType,
                proxy: req.proxy,
                port: req.port
            ))
        }
        return apns
    }

    func deleteApn(id: Int) -> ApnListResponse {
        apns.apns.removeAll { $0.id == id }
        return apns
    }

    func sendAt(_ command: String) -> AtCommandResponse {
        let blocked = AtCommandGuard.isDenylisted(command)
        return AtCommandResponse(command: command, response: blocked ? "+CME ERROR: 4" : "+E5GOPT: 7\r\nOK", ok: !blocked, cmeError: blocked ? 4 : nil, blockedByDenylist: blocked, durationMs: 14)
    }

    func sendSms(_ req: SendSmsRequest) -> SmsMessage {
        let metrics = SmsSegmentMetrics.measure(req.body)
        let cleanId = req.recipient.filter(\.isNumber)
        let threadId = "thr_\(cleanId.isEmpty ? "custom" : cleanId)"
        let msg = SmsMessage(id: "sms_\(Int(Date().timeIntervalSince1970))", threadId: threadId, address: req.recipient, body: req.body, direction: "outbound", slot: req.slot ?? 1, timestamp: Date(), unread: false, otpCode: nil, deliveryStatus: .sent, segments: metrics.segmentCount, encoding: metrics.encoding)
        if let idx = smsThreads.threads.firstIndex(where: { $0.threadId == threadId || $0.address == req.recipient }) {
            smsThreads.threads[idx].lastMessageAt = msg.timestamp
            smsThreads.threads[idx].messages.append(msg)
        } else {
            smsThreads.threads.insert(SmsThread(threadId: threadId, address: req.recipient, lastMessageAt: msg.timestamp, unreadCount: 0, latestOtpCode: nil, messages: [msg]), at: 0)
        }
        return msg
    }

    func markSmsRead(threadId: String?, messageId: String?) -> SmsThreadsResponse {
        for idx in smsThreads.threads.indices {
            if messageId == nil, let threadId, smsThreads.threads[idx].threadId != threadId {
                continue
            }
            for mIdx in smsThreads.threads[idx].messages.indices {
                let match = messageId.map { smsThreads.threads[idx].messages[mIdx].id == $0 }
                    ?? (threadId == smsThreads.threads[idx].threadId)
                if match {
                    smsThreads.threads[idx].messages[mIdx].unread = false
                }
            }
            smsThreads.threads[idx].unreadCount = smsThreads.threads[idx].messages.filter(\.unread).count
        }
        smsThreads.totalUnread = smsThreads.threads.reduce(0) { $0 + $1.unreadCount }
        return smsThreads
    }

    func deleteSms(threadId: String?, messageId: String?) -> DeleteSmsResponse {
        var deleted = 0
        smsThreads.threads = smsThreads.threads.compactMap { thread in
            if let threadId, thread.threadId == threadId {
                deleted += thread.messages.count
                return nil
            }
            guard let messageId else { return thread }
            var next = thread
            next.messages.removeAll { $0.id == messageId }
            deleted += thread.messages.count - next.messages.count
            guard !next.messages.isEmpty else { return nil }
            next.lastMessageAt = next.messages.last?.timestamp ?? thread.lastMessageAt
            next.unreadCount = next.messages.filter(\.unread).count
            return next
        }
        smsThreads.totalUnread = smsThreads.threads.reduce(0) { $0 + $1.unreadCount }
        return DeleteSmsResponse(deletedCount: deleted)
    }

    func updateSmsForwarding(_ req: SmsForwardingUpdateRequest) -> SmsForwardingConfig {
        smsForwarding.enabled = req.enabled
        smsForwarding.extractOtp = req.extractOtp
        smsForwarding.sinks.bark.enabled = req.barkEnabled ?? smsForwarding.sinks.bark.enabled
        smsForwarding.sinks.bark.serverUrl = req.barkUrl ?? smsForwarding.sinks.bark.serverUrl
        if let key = req.barkKey { smsForwarding.sinks.bark.e2eConfigured = !key.isEmpty }
        smsForwarding.sinks.bark.timeSensitive = req.barkTimeSensitive ?? smsForwarding.sinks.bark.timeSensitive
        smsForwarding.sinks.ntfy.enabled = req.ntfyEnabled ?? smsForwarding.sinks.ntfy.enabled
        smsForwarding.sinks.ntfy.topicUrl = req.ntfyTopicUrl ?? smsForwarding.sinks.ntfy.topicUrl
        if let token = req.ntfyToken { smsForwarding.sinks.ntfy.authConfigured = !token.isEmpty }
        smsForwarding.sinks.webhook.enabled = req.webhookEnabled ?? smsForwarding.sinks.webhook.enabled
        smsForwarding.sinks.webhook.url = req.webhookUrl ?? smsForwarding.sinks.webhook.url
        if let secret = req.webhookHmacSecret { smsForwarding.sinks.webhook.hmacConfigured = !secret.isEmpty }
        smsForwarding.sinks.smtp.enabled = req.smtpEnabled ?? smsForwarding.sinks.smtp.enabled
        smsForwarding.sinks.smtp.host = req.smtpHost ?? smsForwarding.sinks.smtp.host
        smsForwarding.sinks.smtp.port = req.smtpPort ?? smsForwarding.sinks.smtp.port
        smsForwarding.sinks.smtp.recipient = req.smtpRecipient ?? smsForwarding.sinks.smtp.recipient
        if let pwd = req.smtpPassword { smsForwarding.sinks.smtp.authConfigured = !pwd.isEmpty }
        smsForwarding.sinks.smsToSms.enabled = req.smsToSmsEnabled ?? smsForwarding.sinks.smsToSms.enabled
        if let allowlist = req.smsToSmsAllowlist { smsForwarding.sinks.smsToSms.allowlist = allowlist }
        smsForwarding.sinks.apns.enabled = req.apnsEnabled ?? smsForwarding.sinks.apns.enabled
        smsForwarding.sinks.apns.paidTeamOptedIn = req.apnsPaidTeamOptedIn ?? smsForwarding.sinks.apns.paidTeamOptedIn
        smsForwarding.sinks.webPush.enabled = req.webPushEnabled ?? smsForwarding.sinks.webPush.enabled
        smsForwarding.sinks.webPush.subscriptionCount = webPushSubscriptions.subscriptions.count
        return smsForwarding
    }

    func updateClient(id: String, request: UpdateClientRequest) -> ConnectedClient {
        if let idx = clients.clients.firstIndex(where: { $0.id == id }) {
            if request.reset == true {
                if let orig = DemoFixtures.clients.clients.first(where: { $0.id == id }) {
                    clients.clients[idx] = orig
                }
            } else {
                if let name = request.name?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty {
                    clients.clients[idx].name = name
                    clients.clients[idx].customName = true
                }
                if let category = request.category {
                    clients.clients[idx].category = category
                }
                if let icon = request.icon {
                    clients.clients[idx].icon = icon
                }
                if let limit = request.rateLimitMbps {
                    clients.clients[idx].rateLimitMbps = limit > 0 ? limit : nil
                }
            }
            return clients.clients[idx]
        }
        return clients.clients[0]
    }

    func setClientBlocked(id: String, blocked: Bool) -> ConnectedClient {
        if let idx = clients.clients.firstIndex(where: { $0.id == id }) {
            clients.clients[idx].blocked = blocked
            clients.blockedCount = clients.clients.filter(\.blocked).count
            return clients.clients[idx]
        }
        return clients.clients[0]
    }

    func updateSoftAp(_ req: SoftApUpdateRequest) -> SoftApConfig {
        if let enabled = req.enabled { softAp.enabled = enabled }
        softAp.ssid = req.ssid
        if let securityType = req.securityType { softAp.securityType = securityType }
        if softAp.securityType == .open {
            softAp.passphrase = ""
            softAp.passphraseMasked = ""
        } else if let passphrase = req.passphrase, !passphrase.isEmpty {
            softAp.passphrase = passphrase
            softAp.passphraseMasked = passphrase.count > 6
                ? "\(passphrase.prefix(4))••••\(passphrase.suffix(2))"
                : String(repeating: "•", count: passphrase.count)
        }
        softAp.band = req.band
        softAp.channel = req.channel
        softAp.hidden = req.hidden
        softAp.maxClients = req.maxClients
        if let apIsolate = req.apIsolate { softAp.apIsolate = apIsolate }
        if let autoShutdown = req.autoShutdownMinutes { softAp.autoShutdownMinutes = autoShutdown }
        if let txPower = req.txPower, softAp.txPowerSupported {
            softAp.txPower = txPower
            switch txPower {
            case .low: softAp.txPowerDbm = 15
            case .normal: softAp.txPowerDbm = 18
            case .max: softAp.txPowerDbm = 20
            default: break
            }
        }
        if let channelWidth = req.channelWidth { softAp.channelWidth = channelWidth }
        if let hwMode = req.hwMode { softAp.hwMode = hwMode }
        softAp.countryCode = req.countryCode
        if let bandwidth80mhz = req.bandwidth80mhz { softAp.bandwidth80mhz = bandwidth80mhz }
        if let autoCountry = req.autoCountry { softAp.autoCountry = autoCountry }
        return softAp
    }

    private func cleanServer(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        return trimmed.isEmpty ? nil : trimmed
    }

    private func syncTailscalePeers() {
        for idx in tailscale.peers.indices {
            let peer = tailscale.peers[idx]
            tailscale.peers[idx].isExitNode = tailscale.running && tailscale.exitNodeEnabled
                && tailscale.exitNodeId.map { $0 == peer.id || $0.caseInsensitiveCompare(peer.hostname) == .orderedSame } == true
        }
        tailscale.peersOnline = tailscale.running ? tailscale.peers.filter(\.online).count : 0
    }

    func updateTailscale(_ req: TailscaleUpdateRequest) -> TailscaleStatus {
        tailscale.enabled = req.enabled
        tailscale.running = req.enabled
        tailscale.state = req.enabled ? .running : .stopped
        tailscale.exitNodeEnabled = req.exitNodeEnabled
        tailscale.exitNodeId = req.exitNodeEnabled ? req.exitNodeId : nil
        tailscale.advertiseRoutes = req.advertiseRoutes
        tailscale.ipv6LeakProtection = req.ipv6LeakProtection ?? tailscale.ipv6LeakProtection
        if let raw = req.loginServer { tailscale.loginServer = cleanServer(raw) }
        syncTailscalePeers()
        return tailscale
    }

    func setTailscaleRunning(_ running: Bool) -> TailscaleStatus {
        tailscale.enabled = running || tailscale.enabled
        tailscale.running = running
        tailscale.state = running ? .running : .stopped
        syncTailscalePeers()
        return tailscale
    }

    func tailscaleLogin(loginServer: String?) -> TailscaleLoginResponse {
        if let raw = loginServer { tailscale.loginServer = cleanServer(raw) }
        let base = (tailscale.loginServer ?? "https://login.tailscale.com").trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        return TailscaleLoginResponse(authUrl: "\(base)/a/example-demo-token")
    }

    func updateDoh(_ req: DohUpdateRequest) -> DohStatus {
        doh.enabled = req.enabled; doh.provider = req.provider
        doh.customUrl = req.customUrl; doh.nextdnsProfileId = req.nextdnsProfileId
        return doh
    }
}
