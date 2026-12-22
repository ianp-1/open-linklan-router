import { Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import type { components } from "@/api/schema";
import { SelectField, TextField } from "@/components/form-primitives";
import {
  deriveIpv4HostPlaceholder,
  validatePortForwardDraft,
} from "@/components/services/netFirewallHelpers";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";

type PortForwardProto = components["schemas"]["PortForwardProto"];
type PortForwardRule = components["schemas"]["PortForwardRule"];

export function PortForwardsDisclosure({
  portForwards,
  lanIp,
  onChange,
  onError,
}: {
  portForwards: PortForwardRule[];
  lanIp?: string | null;
  onChange: (next: PortForwardRule[]) => void;
  onError: (error: string | null) => void;
}) {
  const internalIpPlaceholder = deriveIpv4HostPlaceholder(lanIp, 20, "198.51.100.20");
  const [draft, setDraft] = useState({
    name: "",
    proto: "tcp" as PortForwardProto,
    externalPort: "",
    internalIp: "",
    internalPort: "",
  });

  const handleAdd = () => {
    onError(null);
    const checked = validatePortForwardDraft({ ...draft, enabled: true });
    if (!checked.ok) return onError(checked.error);
    onChange([...portForwards, checked.value]);
    setDraft((prev) => ({ ...prev, name: "", externalPort: "", internalIp: "", internalPort: "" }));
  };

  const toggleRule = (id: string, enabled: boolean) =>
    onChange(portForwards.map((item) => (item.id === id ? { ...item, enabled } : item)));
  const deleteRule = (id: string) => onChange(portForwards.filter((item) => item.id !== id));

  const summary =
    portForwards.length === 0
      ? "None"
      : `${portForwards.length} ${portForwards.length === 1 ? "rule" : "rules"}`;

  return (
    <TechnicalDisclosure title="Port Forwards" summary={summary}>
      <div className="space-y-3">
        {portForwards.length === 0 ? (
          <p className="text-[0.8125rem] text-muted-foreground">No port forwarding rules added.</p>
        ) : (
          <>
            <div className="divide-y divide-border border-y border-border sm:hidden">
              {portForwards.map((rule) => (
                <div key={rule.id} className="space-y-2 py-3 text-[0.8125rem]">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex min-w-0 items-center gap-2">
                      <span className="truncate font-medium text-foreground">{rule.name}</span>
                      <Badge className="uppercase tabular-mono">{rule.proto}</Badge>
                    </div>
                    <div className="flex shrink-0 items-center gap-2">
                      <Switch
                        checked={rule.enabled}
                        aria-label={`Toggle port forward ${rule.name}`}
                        onCheckedChange={(checked) => toggleRule(rule.id, checked)}
                      />
                      <Button
                        type="button"
                        variant="outline"
                        size="icon"
                        aria-label={`Delete port forward ${rule.name}`}
                        onClick={() => deleteRule(rule.id)}
                        className="min-h-11 min-w-11 text-status-bad hover:bg-status-bad-soft"
                      >
                        <Trash2 className="size-4" strokeWidth={1.75} aria-hidden="true" />
                      </Button>
                    </div>
                  </div>
                  <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-muted-foreground tabular-mono">
                    <span>Ext :{rule.external_port}</span>
                    <span>
                      -&gt; {rule.internal_ip}:{rule.internal_port}
                    </span>
                  </div>
                </div>
              ))}
            </div>

            <div className="hidden overflow-x-auto sm:block">
              <Table className="text-[0.8125rem]">
                <TableHeader>
                  <TableRow>
                    <TableHead>Name</TableHead>
                    <TableHead>Proto</TableHead>
                    <TableHead>External</TableHead>
                    <TableHead>Internal</TableHead>
                    <TableHead>Enabled</TableHead>
                    <TableHead className="text-right">Action</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {portForwards.map((rule) => (
                    <TableRow key={rule.id}>
                      <TableCell className="font-medium">{rule.name}</TableCell>
                      <TableCell className="uppercase tabular-mono">{rule.proto}</TableCell>
                      <TableCell className="tabular-nums">{rule.external_port}</TableCell>
                      <TableCell className="tabular-mono">
                        {rule.internal_ip}:{rule.internal_port}
                      </TableCell>
                      <TableCell>
                        <Switch
                          checked={rule.enabled}
                          aria-label={`Toggle port forward ${rule.name}`}
                          onCheckedChange={(checked) => toggleRule(rule.id, checked)}
                        />
                      </TableCell>
                      <TableCell className="text-right">
                        <Button
                          type="button"
                          variant="outline"
                          size="icon"
                          aria-label={`Delete port forward ${rule.name}`}
                          onClick={() => deleteRule(rule.id)}
                          className="min-h-11 min-w-11 text-status-bad hover:bg-status-bad-soft sm:size-8 sm:min-h-7 sm:min-w-7"
                        >
                          <Trash2 className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
                        </Button>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </div>
          </>
        )}

        <div className="grid grid-cols-1 gap-2.5 border-t border-border pt-3 sm:grid-cols-6 sm:items-end">
          <TextField
            id="pf-name"
            label="Rule Name"
            fieldClassName="sm:col-span-2"
            value={draft.name}
            onChange={(e) => setDraft((p) => ({ ...p, name: e.target.value }))}
            placeholder="SSH"
            maxLength={48}
          />
          <SelectField
            id="pf-proto"
            label="Proto"
            value={draft.proto}
            onChange={(e) => setDraft((p) => ({ ...p, proto: e.target.value as PortForwardProto }))}
          >
            <option value="tcp">TCP</option>
            <option value="udp">UDP</option>
            <option value="both">Both</option>
          </SelectField>
          <TextField
            id="pf-ext-port"
            label="Ext Port"
            inputMode="numeric"
            value={draft.externalPort}
            onChange={(e) => setDraft((p) => ({ ...p, externalPort: e.target.value }))}
            placeholder="2222"
            className="tabular-nums"
          />
          <TextField
            id="pf-int-ip"
            label="Internal IP"
            value={draft.internalIp}
            onChange={(e) => setDraft((p) => ({ ...p, internalIp: e.target.value }))}
            placeholder={internalIpPlaceholder}
            className="tabular-mono"
          />
          <TextField
            id="pf-int-port"
            label="Int Port"
            inputMode="numeric"
            value={draft.internalPort}
            onChange={(e) => setDraft((p) => ({ ...p, internalPort: e.target.value }))}
            placeholder="22"
            className="tabular-nums"
          />
          <div className="flex justify-end sm:col-span-6">
            <Button type="button" variant="outline" onClick={handleAdd} className="gap-1.5">
              <Plus className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
              <span>Add Rule</span>
            </Button>
          </div>
        </div>
      </div>
    </TechnicalDisclosure>
  );
}
