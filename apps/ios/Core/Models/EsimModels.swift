import Foundation

struct SimSlotStatus: Codable, Sendable, Equatable {
    var slot: Int
    var activeSlotLabel: String
    var physicalSimPresent: Bool
    var euiccPresent: Bool
}

struct EsimProfile: Codable, Sendable, Equatable, Identifiable {
    var id: String { iccid }
    var iccid: String
    var iccidMasked: String
    var slot: Int
    var state: EsimProfileState
    var serviceProviderName: String
    var nickname: String?
}

struct EuiccHardwareInfo: Codable, Sendable, Equatable {
    var svn: String? = nil
    var profileVersion: String? = nil
    var firmwareVersion: String? = nil
    var ppVersion: String? = nil
    var sasAccreditation: String? = nil
    var freeNvmBytes: UInt64? = nil
    var freeRamBytes: UInt64? = nil
    var ciKeyCount: Int? = nil
    var rawInfo1Hex: String? = nil
    var rawInfo2Hex: String? = nil
}

struct EuiccInfo: Codable, Sendable, Equatable {
    var slot: Int
    var eid: String
    var eidMasked: String
    var singleFlightLocked: Bool
    var pendingNotificationsCount: Int? = nil
    var profiles: [EsimProfile]
    var euiccInfo2: EuiccHardwareInfo? = nil
}

struct EsimActionResponse: Codable, Sendable, Equatable {
    var ok: Bool
    var iccid: String
    var refreshRequired: Bool
    var message: String
}

struct EsimDownloadRequest: Codable, Sendable, Equatable {
    var activationCode: String
    var confirmationCode: String?
    var pprConfirmed: Bool?
}

struct EsimDownloadAcceptedResponse: Codable, Sendable, Equatable {
    var phase: EsimDownloadPhase
    var iccidMasked: String?
    var confirmationCodeRequired: Bool
}

struct EsimDownloadCancelResponse: Codable, Sendable, Equatable {
    var cancelled: Bool
    var message: String
}

struct EsimNotification: Codable, Sendable, Equatable, Identifiable {
    var id: Int { seqNumber }
    var seqNumber: Int
    var profileManagementOperation: EsimNotificationOp
    var notificationAddress: String? = nil
    var iccidMasked: String
    var eventTag: String
    var pending: Bool
    var attempts: Int? = nil
    var lastError: String?
}

struct EsimNotificationsResponse: Codable, Sendable, Equatable {
    var slot: Int
    var notifications: [EsimNotification]
}

struct EsimNotificationFlushResponse: Codable, Sendable, Equatable {
    var flushed: Int
    var remaining: Int
    var failed: Int
}

struct Es10bChallengeResponse: Codable, Sendable, Equatable {
    var slot: Int
    var euiccChallenge: String
    var euiccInfo1: String
}

struct Es10bAuthenticateServerRequest: Codable, Sendable, Equatable {
    var serverSigned1: String
    var serverSignature1: String
    var euiccCiPkIdToBeUsed: String
    var serverCertificate: String
    var matchingId: String?
}

struct Es10bAuthenticateServerResponse: Codable, Sendable, Equatable {
    var authenticateServerResponse: String
}

struct Es10bPrepareDownloadRequest: Codable, Sendable, Equatable {
    var smdpSigned2: String
    var smdpSignature2: String
    var smdpCertificate: String
    var hashCc: String?
}

struct Es10bPrepareDownloadResponse: Codable, Sendable, Equatable {
    var prepareDownloadResponse: String
}

struct Es10bLoadBppResponse: Codable, Sendable, Equatable {
    var profileInstallationResult: String
    var iccidMasked: String?
    var refreshRequired: Bool
}

struct Es10bCancelRequest: Codable, Sendable, Equatable {
    var transactionId: String
    var reason: String
}

struct Es10bCancelResponse: Codable, Sendable, Equatable {
    var cancelSessionResponse: String
    var channelClosed: Bool
}
