import SwiftUI

struct NeighborCellsCard: View {
    let cells: [NeighborCell]
    let cellLock: CellLockState
    let isWorking: Bool
    let onLockCell: (NeighborCell) -> Void

    @State private var pendingLockCell: NeighborCell?

    private var sortedCells: [NeighborCell] {
        cells.sorted { lhs, rhs in
            if lhs.serving != rhs.serving { return lhs.serving }
            return lhs.rsrp > rhs.rsrp
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            HStack(spacing: DesignTokens.Spacing.xs) {
                HStack(spacing: 4) {
                    Text("Visible Cell Towers")
                        .font(DesignTokens.Typography.label)
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                    CalmInfoHint(
                        "About Tower Lock",
                        text: "Pin the modem to a specific cell tower. Automatic signal optimization reverts the lock if your connection drops."
                    )
                }
                Spacer()
                StatusPill(cellLock.locked ? "Locked" : "\(cells.count) visible", tone: cellLock.locked ? .warn : .neutral)
            }

            if sortedCells.isEmpty {
                CalmEmptyStateRow(icon: "antenna.radiowaves.left.and.right", message: "No nearby cell towers reported.")
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(sortedCells.enumerated()), id: \.element.id) { idx, cell in
                        if idx > 0 { Divider() }
                        cellRow(cell)
                    }
                }
            }
        }
        .alert(
            "Lock to Tower?",
            isPresented: Binding(
                get: { pendingLockCell != nil },
                set: { if !$0 { pendingLockCell = nil } }
            ),
            presenting: pendingLockCell
        ) { cell in
            Button("Lock Tower", role: .destructive) {
                pendingLockCell = nil
                onLockCell(cell)
            }
            Button("Cancel", role: .cancel) {
                pendingLockCell = nil
            }
        } message: { cell in
            Text("Pin modem to \(cell.bandLabel) (PCI \(cell.pci), ARFCN \(cell.arfcn)). Signal may briefly interrupt during re-registration.")
        }
    }

    private func isLocked(_ cell: NeighborCell) -> Bool {
        cellLock.locked
            && cellLock.pci == cell.pci
            && cellLock.arfcn == cell.arfcn
            && (cellLock.rat?.rawValue.caseInsensitiveCompare(cell.rat) == .orderedSame)
    }

    private func cellRow(_ cell: NeighborCell) -> some View {
        let locked = isLocked(cell)
        let qualityColors = DesignTokens.Colors.color(for: cell.signalQuality)

        return HStack(alignment: .center, spacing: DesignTokens.Spacing.sm) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(cell.bandLabel)
                        .font(DesignTokens.Typography.numericValue)
                        .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    if cell.serving {
                        StatusPill("Serving", tone: .good, showDot: false)
                    }
                    if locked {
                        StatusPill("Locked", tone: .warn, showDot: false)
                    }
                }
                Text("PCI \(cell.pci) · ARFCN \(cell.arfcn)")
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
                HStack(spacing: 10) {
                    Text(String(format: "RSRP %.1f dBm", cell.rsrp))
                        .foregroundStyle(qualityColors.foreground)
                    Text(String(format: "SINR %.1f", cell.sinr))
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                    Text(String(format: "RSRQ %.1f", cell.rsrq))
                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                }
                .font(DesignTokens.Typography.numericLabel)
            }

            Spacer(minLength: 4)

            CalmActionButton(locked ? "Locked" : "Lock", systemImage: locked ? "lock.fill" : "lock", role: .secondary, fullWidth: false) {
                pendingLockCell = cell
            }
            .disabled(isWorking || locked)
            .accessibilityIdentifier("rf.cell.lock.\(cell.pci)")
        }
        .padding(.vertical, 8)
    }
}
