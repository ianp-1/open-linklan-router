import Foundation
import Observation

@MainActor
@Observable
final class CellularStore {
    var simSlot: SimSlotStatus?
    var euicc: EuiccInfo?
    var esimNotifications: [EsimNotification]?
    private(set) var cellularStateVersion: UInt64 = 0
    private var cellularPrefetchTask: Task<Void, Never>?

    init(isDemoMode: Bool) {
        self.simSlot = isDemoMode ? DemoFixtures.simSlot : nil
        self.euicc = isDemoMode ? DemoFixtures.euicc : nil
        self.esimNotifications = isDemoMode ? DemoFixtures.esimNotifications.notifications : nil
    }

    func bumpCellularStateVersion() {
        cellularStateVersion &+= 1
        cellularPrefetchTask?.cancel()
        cellularPrefetchTask = nil
    }

    func clearCellularCache() {
        bumpCellularStateVersion()
        simSlot = nil
        euicc = nil
        esimNotifications = nil
    }

    func prefetchCellular(using client: AgentClient) {
        cellularPrefetchTask?.cancel()
        let version = cellularStateVersion
        cellularPrefetchTask = Task { [weak self] in
            enum FetchResult: Sendable {
                case euicc(EuiccInfo)
                case simSlot(SimSlotStatus)
                case notifications([EsimNotification])
            }
            await withTaskGroup(of: FetchResult?.self) { group in
                group.addTask { (try? await client.fetchEuicc()).map(FetchResult.euicc) }
                group.addTask { (try? await client.fetchSimSlot()).map(FetchResult.simSlot) }
                group.addTask { (try? await client.fetchEsimNotifications()).map { .notifications($0.notifications) } }
                for await result in group {
                    guard !Task.isCancelled, let result, let self, self.cellularStateVersion == version else { continue }
                    switch result {
                    case .euicc(let value): self.euicc = value
                    case .simSlot(let value): self.simSlot = value
                    case .notifications(let value): self.esimNotifications = value
                    }
                }
            }
        }
    }
}
