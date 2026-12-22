import { skipToken, useQuery } from "@tanstack/react-query";
import { Copy, Play, Terminal } from "lucide-react";
import { type FormEvent, type ReactNode, useState } from "react";
import { routerApi } from "@/api/client";
import type { components } from "@/api/schema";
import type { WanStatus } from "@/api/types";
import { Field, FormError } from "@/components/form-primitives";
import {
  DNS_RECORD_TYPES,
  QUICK_DIAGNOSTIC_TARGETS,
  validateDnsLookupInput,
  validatePingInput,
  validateTracerouteInput,
} from "@/components/settings/diagnosticsHelpers";
import {
  copyWithToast,
  SectionCard,
  SegmentedControl,
  StatusBadge,
  type StatusTone,
} from "@/components/shared";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Input } from "@/components/ui/input";
import { Select } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useApiMutation } from "@/hooks/useApiMutation";

type DnsRecordType = components["schemas"]["DnsRecordType"];
type DiagnosticTool = "ping" | "traceroute" | "dns";

function ResultShell({
  tone,
  badge,
  meta,
  rawOutput,
  copyToast,
  onToast,
  children,
  preClass = "max-h-56",
}: {
  tone: StatusTone;
  badge: string;
  meta: ReactNode;
  rawOutput: string;
  copyToast: string;
  onToast: (msg: string) => void;
  children?: ReactNode;
  preClass?: string;
}) {
  return (
    <div className="space-y-3 border-t border-border pt-4 text-[0.8125rem]">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <StatusBadge tone={tone} label={badge} />
          {meta}
        </div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={() => void copyWithToast(rawOutput, copyToast, onToast)}
          className="gap-1.5"
        >
          <Copy className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
          <span>Copy</span>
        </Button>
      </div>
      {children}
      <pre
        className={`${preClass} overflow-x-auto overflow-y-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-[0.8125rem] leading-relaxed text-foreground tabular-mono`}
      >
        {rawOutput}
      </pre>
    </div>
  );
}

export function ActiveDiagnosticsCard({ onToast }: { onToast: (msg: string) => void }) {
  const wanQuery = useQuery<WanStatus>({ queryKey: ["wan"], queryFn: skipToken });
  const ifacePlaceholder = wanQuery.data?.active_iface || "Optional interface name";
  const [tool, setTool] = useState<DiagnosticTool>("ping");
  const [form, setForm] = useState({
    target: "1.1.1.1",
    iface: "",
    pingCount: "4",
    pingTimeout: "5",
    maxHops: "20",
    traceTimeout: "3",
    dnsServer: "",
    recordType: "A" as DnsRecordType,
  });
  const [formError, setFormError] = useState<string | null>(null);
  const patch = (next: Partial<typeof form>) => setForm((p) => ({ ...p, ...next }));

  const pingMut = useApiMutation({
    mutationFn: routerApi.runPingDiagnostic,
    onSuccess: () => setFormError(null),
    onToast,
    errorFallback: "Ping diagnostic failed.",
  });
  const traceMut = useApiMutation({
    mutationFn: routerApi.runTracerouteDiagnostic,
    onSuccess: () => setFormError(null),
    onToast,
    errorFallback: "Traceroute diagnostic failed.",
  });
  const dnsMut = useApiMutation({
    mutationFn: routerApi.runDnsDiagnostic,
    onSuccess: () => setFormError(null),
    onToast,
    errorFallback: "DNS lookup failed.",
  });
  const isRunning = pingMut.isPending || traceMut.isPending || dnsMut.isPending;

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    setFormError(null);
    if (tool === "ping") {
      const checked = validatePingInput({
        target: form.target,
        count: form.pingCount,
        timeoutS: form.pingTimeout,
        iface: form.iface,
      });
      return checked.ok ? pingMut.mutate(checked.value) : setFormError(checked.error);
    }
    if (tool === "traceroute") {
      const checked = validateTracerouteInput({
        target: form.target,
        maxHops: form.maxHops,
        timeoutS: form.traceTimeout,
        iface: form.iface,
      });
      return checked.ok ? traceMut.mutate(checked.value) : setFormError(checked.error);
    }
    const checked = validateDnsLookupInput({
      hostname: form.target,
      server: form.dnsServer,
      recordType: form.recordType,
    });
    return checked.ok ? dnsMut.mutate(checked.value) : setFormError(checked.error);
  };

  const { data: pingRes } = pingMut;
  const { data: traceRes } = traceMut;
  const { data: dnsRes } = dnsMut;
  const dnsOutput = dnsRes
    ? [
        `Server: ${dnsRes.server} (${dnsRes.record_type})`,
        `Hostname: ${dnsRes.hostname}`,
        `Duration: ${dnsRes.duration_ms} ms`,
        ...(dnsRes.error ? [`Error: ${dnsRes.error}`] : []),
        ...dnsRes.records,
      ].join("\n")
    : "";

  return (
    <SectionCard
      icon={Terminal}
      title="Active Network Diagnostics"
      headerRight={
        <SegmentedControl<DiagnosticTool>
          mode="tablist"
          ariaLabel="Diagnostic tool"
          value={tool}
          onChange={(next) => {
            setTool(next);
            setFormError(null);
          }}
          options={[
            { id: "ping", label: "Ping" },
            { id: "traceroute", label: "Traceroute" },
            { id: "dns", label: "DNS Lookup" },
          ]}
        />
      }
    >
      <form onSubmit={handleSubmit} className="space-y-4">
        <div className="flex flex-wrap items-end gap-3">
          <Field
            id="diag-target"
            label={tool === "dns" ? "Hostname" : "Target Host or IP"}
            className="min-w-[200px] flex-1"
          >
            <Input
              id="diag-target"
              value={form.target}
              onChange={(e) => patch({ target: e.target.value })}
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              placeholder={tool === "dns" ? "google.com" : "1.1.1.1"}
              className="tabular-mono"
            />
          </Field>
          <Button type="submit" disabled={isRunning} className="gap-1.5 px-4">
            <Play className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
            <span>
              {isRunning
                ? "Running..."
                : `Run ${tool === "dns" ? "Lookup" : tool === "traceroute" ? "Traceroute" : "Ping"}`}
            </span>
          </Button>
        </div>

        <div className="flex flex-wrap items-center gap-2 text-[0.8125rem]">
          <span className="text-muted-foreground">Quick targets:</span>
          {QUICK_DIAGNOSTIC_TARGETS.map((preset) => (
            <Button
              key={preset}
              type="button"
              variant={form.target.trim() === preset ? "secondary" : "outline"}
              size="sm"
              onClick={() => {
                patch({ target: preset });
                setFormError(null);
              }}
              className="min-h-11 px-3 tabular-mono sm:h-7 sm:min-h-7 sm:px-2.5"
            >
              {preset}
            </Button>
          ))}
        </div>

        <TechnicalDisclosure
          title="Options"
          summary={
            tool === "ping"
              ? `${form.pingCount} pings · ${form.pingTimeout}s`
              : tool === "traceroute"
                ? `Max ${form.maxHops} hops · ${form.traceTimeout}s`
                : `${form.recordType}${form.dnsServer.trim() ? ` · ${form.dnsServer.trim()}` : ""}`
          }
        >
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            {tool !== "dns" ? (
              <>
                <Field
                  id={tool === "ping" ? "diag-ping-count" : "diag-trace-hops"}
                  label={tool === "ping" ? "Count (1..10)" : "Max Hops (1..30)"}
                >
                  <Input
                    id={tool === "ping" ? "diag-ping-count" : "diag-trace-hops"}
                    inputMode="numeric"
                    value={tool === "ping" ? form.pingCount : form.maxHops}
                    onChange={(e) =>
                      patch(tool === "ping" ? { pingCount: e.target.value } : { maxHops: e.target.value })
                    }
                    placeholder={tool === "ping" ? "4" : "20"}
                    className="tabular-nums"
                  />
                </Field>
                <Field
                  id={tool === "ping" ? "diag-ping-timeout" : "diag-trace-timeout"}
                  label={tool === "ping" ? "Timeout (s, 1..15)" : "Timeout (s, 1..10)"}
                >
                  <Input
                    id={tool === "ping" ? "diag-ping-timeout" : "diag-trace-timeout"}
                    inputMode="numeric"
                    value={tool === "ping" ? form.pingTimeout : form.traceTimeout}
                    onChange={(e) =>
                      patch(
                        tool === "ping" ? { pingTimeout: e.target.value } : { traceTimeout: e.target.value },
                      )
                    }
                    placeholder={tool === "ping" ? "5" : "3"}
                    className="tabular-nums"
                  />
                </Field>
                <Field id={tool === "ping" ? "diag-iface" : "diag-trace-iface"} label="Interface (optional)">
                  <Input
                    id={tool === "ping" ? "diag-iface" : "diag-trace-iface"}
                    value={form.iface}
                    onChange={(e) => patch({ iface: e.target.value })}
                    autoCapitalize="none"
                    autoCorrect="off"
                    spellCheck={false}
                    placeholder={ifacePlaceholder}
                    className="tabular-mono"
                  />
                </Field>
              </>
            ) : (
              <>
                <Field id="diag-dns-type" label="Record Type">
                  <Select
                    id="diag-dns-type"
                    value={form.recordType}
                    onChange={(e) => patch({ recordType: e.target.value as DnsRecordType })}
                  >
                    {DNS_RECORD_TYPES.map((t) => (
                      <option key={t} value={t}>
                        {t}
                      </option>
                    ))}
                  </Select>
                </Field>
                <Field id="diag-dns-server" label="DNS Server IP (optional)" className="sm:col-span-2">
                  <Input
                    id="diag-dns-server"
                    value={form.dnsServer}
                    onChange={(e) => patch({ dnsServer: e.target.value })}
                    autoCapitalize="none"
                    autoCorrect="off"
                    spellCheck={false}
                    placeholder="1.1.1.1 (default resolver if blank)"
                    className="tabular-mono"
                  />
                </Field>
              </>
            )}
          </div>
        </TechnicalDisclosure>
      </form>

      <FormError message={formError} className="font-medium" />

      {tool === "ping" && pingRes && (
        <ResultShell
          tone={pingRes.ok ? "good" : "bad"}
          badge={pingRes.ok ? "Reachable" : "Failed"}
          meta={<span className="font-medium text-foreground tabular-mono">{pingRes.target}</span>}
          rawOutput={pingRes.output}
          copyToast="Ping output copied."
          onToast={onToast}
        >
          <dl className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            {[
              ["Packets", `${pingRes.received} / ${pingRes.transmitted}`],
              ["Packet Loss", `${pingRes.packet_loss_pct.toFixed(1)}%`],
              ["Avg RTT", pingRes.avg_rtt_ms !== null ? `${pingRes.avg_rtt_ms.toFixed(1)} ms` : "--"],
              ["Duration", `${pingRes.duration_ms} ms`],
            ].map(([label, val]) => (
              <div key={label}>
                <dt className="text-muted-foreground">{label}</dt>
                <dd className="font-medium text-foreground tabular-nums">{val}</dd>
              </div>
            ))}
          </dl>
        </ResultShell>
      )}

      {tool === "traceroute" && traceRes && (
        <ResultShell
          tone={traceRes.ok ? "good" : "warn"}
          badge={traceRes.ok ? `${traceRes.hops.length} Hops` : "Incomplete"}
          meta={
            <>
              <span className="font-medium text-foreground tabular-mono">{traceRes.target}</span>
              <span className="text-muted-foreground tabular-nums">{traceRes.duration_ms} ms</span>
            </>
          }
          rawOutput={traceRes.output}
          copyToast="Traceroute output copied."
          onToast={onToast}
        >
          {traceRes.hops.length > 0 && (
            <Table className="text-[0.8125rem]">
              <TableHeader>
                <TableRow>
                  <TableHead className="w-16">Hop</TableHead>
                  <TableHead>Address</TableHead>
                  <TableHead className="text-right">RTT</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {traceRes.hops.map((hop) => (
                  <TableRow key={hop.hop}>
                    <TableCell className="tabular-nums">{hop.hop}</TableCell>
                    <TableCell className="tabular-mono">
                      {hop.timed_out ? "*" : (hop.address ?? "--")}
                    </TableCell>
                    <TableCell className="text-right tabular-nums">
                      {hop.timed_out || hop.rtt_ms === null ? "--" : `${hop.rtt_ms.toFixed(1)} ms`}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </ResultShell>
      )}

      {tool === "dns" && dnsRes && (
        <ResultShell
          tone={dnsRes.ok ? "good" : "bad"}
          badge={dnsRes.ok ? `${dnsRes.records.length} Records` : "Failed"}
          meta={
            <>
              <span className="font-medium text-foreground tabular-mono">
                {dnsRes.hostname} ({dnsRes.record_type})
              </span>
              <span className="text-muted-foreground tabular-nums">
                via {dnsRes.server} · {dnsRes.duration_ms} ms
              </span>
            </>
          }
          rawOutput={dnsOutput}
          copyToast="DNS result copied."
          onToast={onToast}
          preClass="max-h-40"
        >
          {dnsRes.error && (
            <p
              role="alert"
              className="rounded-lg border border-status-bad/30 bg-status-bad-soft px-3 py-2 font-medium text-status-bad"
            >
              {dnsRes.error}
            </p>
          )}
          {dnsRes.records.length > 0 && (
            <ul className="divide-y divide-border border-y border-border">
              {dnsRes.records.map((rec, idx) => (
                <li key={`${idx}-${rec}`} className="break-all py-2 tabular-mono">
                  {rec}
                </li>
              ))}
            </ul>
          )}
        </ResultShell>
      )}
    </SectionCard>
  );
}
