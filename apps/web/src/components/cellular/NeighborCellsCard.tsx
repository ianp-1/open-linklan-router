import { Lock, RefreshCw } from "lucide-react";
import type { CellLockRat, CellLockState, NeighborCell } from "@/api/types";
import { QueryState, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { normalizeCellLockRat } from "@/lib/rf";

export function NeighborCellsSection({
  cells,
  cellLock,
  isPending,
  isError,
  isFetching,
  onRetry,
  onLockCell,
}: {
  cells?: NeighborCell[];
  cellLock?: CellLockState;
  isPending: boolean;
  isError: boolean;
  isFetching: boolean;
  onRetry: () => void;
  onLockCell: (target: { rat: CellLockRat; arfcn: number; pci: number; band: string | null }) => void;
}) {
  const list = cells ?? [];

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-[0.8125rem] text-muted-foreground tabular-nums">
          {list.length} {list.length === 1 ? "tower visible" : "towers visible"}
        </span>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={isFetching}
          onClick={onRetry}
          aria-label="Refresh nearby cell towers"
        >
          <RefreshCw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
          <span>Refresh</span>
        </Button>
      </div>

      <QueryState
        isPending={isPending}
        isError={isError}
        hasData={Boolean(cells)}
        loadingLabel="Loading nearby cell towers…"
        errorLabel="Unable to load nearby cell towers."
        onRetry={onRetry}
      >
        {list.length === 0 ? (
          <p className="py-2 text-sm text-muted-foreground">No nearby cell towers reported by the modem.</p>
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Role</TableHead>
                <TableHead>RAT</TableHead>
                <TableHead>Band</TableHead>
                <TableHead>PCI</TableHead>
                <TableHead>ARFCN</TableHead>
                <TableHead>RSRP</TableHead>
                <TableHead>RSRQ</TableHead>
                <TableHead>SINR</TableHead>
                <TableHead className="text-right">Action</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody className="tabular-nums">
              {list.map((cell) => {
                const lockRat = normalizeCellLockRat(cell.rat);
                const isLocked = Boolean(
                  cellLock?.locked &&
                    lockRat &&
                    cellLock.rat === lockRat &&
                    cellLock.pci === cell.pci &&
                    cellLock.arfcn === cell.arfcn,
                );
                return (
                  <TableRow key={`${cell.rat}-${cell.arfcn}-${cell.pci}-${cell.serving ? "s" : "n"}`}>
                    <TableCell>
                      {cell.serving ? (
                        <StatusBadge tone="good" label="Serving" />
                      ) : (
                        <span className="text-[0.8125rem] text-muted-foreground">Neighbor</span>
                      )}
                    </TableCell>
                    <TableCell className="font-medium text-foreground">{cell.rat}</TableCell>
                    <TableCell className="text-foreground">{cell.band ?? "--"}</TableCell>
                    <TableCell className="text-foreground">{cell.pci}</TableCell>
                    <TableCell className="text-foreground">{cell.arfcn}</TableCell>
                    <TableCell className="font-medium text-foreground">{cell.rsrp.toFixed(1)} dBm</TableCell>
                    <TableCell className="text-muted-foreground">{cell.rsrq.toFixed(1)} dB</TableCell>
                    <TableCell className="text-muted-foreground">{cell.sinr.toFixed(1)} dB</TableCell>
                    <TableCell className="text-right">
                      {isLocked ? (
                        <StatusBadge tone="accent" label="Locked" />
                      ) : (
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={!lockRat}
                          aria-label={`Lock cell ${cell.rat} ${cell.band ?? ""} PCI ${cell.pci}`}
                          onClick={() => {
                            if (!lockRat) return;
                            onLockCell({
                              rat: lockRat,
                              arfcn: cell.arfcn,
                              pci: cell.pci,
                              band: cell.band,
                            });
                          }}
                        >
                          <Lock className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                          <span>Lock</span>
                        </Button>
                      )}
                    </TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        )}
      </QueryState>
    </div>
  );
}
