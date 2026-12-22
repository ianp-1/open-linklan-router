import { useQuery } from "@tanstack/react-query";
import { CalendarClock, Plus, Trash2 } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { ScheduleRule, ScheduleRuleAction } from "@/api/types";
import { SelectField, SwitchRow, TextField } from "@/components/form-primitives";
import { KeyValueGrid, SectionCard, StatusBadge } from "@/components/shared";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { Separator } from "@/components/ui/separator";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useApiMutation } from "@/hooks/useApiMutation";
import { formatTimeShort, safeEnumLabel } from "@/lib/sse";
import { cn } from "@/lib/utils";

const TIME_PATTERN = /^([01]\d|2[0-3]):[0-5]\d$/;
const DAY_LABELS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] as const;

const RULE_ACTIONS: ReadonlyArray<{ value: ScheduleRuleAction; label: string }> = [
  { value: "desk_cap", label: "Set Battery Desk Cap" },
  { value: "toggle_ap", label: "Toggle Wi-Fi AP" },
  { value: "toggle_vpn", label: "Toggle VPN" },
  { value: "modem_reset", label: "Reset Cellular Modem" },
  { value: "reboot", label: "Reboot Router" },
];

export function formatScheduleDays(days: readonly number[]): string {
  if (days.length === 0 || days.length === 7) return "Every day";
  const sorted = [...new Set(days)].sort((a, b) => a - b);
  if (sorted.join(",") === "1,2,3,4,5") return "Weekdays";
  if (sorted.join(",") === "0,6") return "Weekends";
  return sorted.map((d) => DAY_LABELS[d] ?? String(d)).join(", ");
}

function formatRuleTarget(rule: ScheduleRule): string {
  switch (rule.action) {
    case "toggle_ap":
      return `Wi-Fi AP ${rule.enabled_state === false ? "Off" : "On"}`;
    case "toggle_vpn":
      return `VPN ${rule.enabled_state === false ? "Off" : "On"}`;
    case "desk_cap":
      return rule.desk_cap_soc != null ? `Battery Cap ${rule.desk_cap_soc}%` : "Battery Cap --";
    case "reboot":
      return "Router Reboot";
    case "modem_reset":
      return "Modem Reset";
  }
}

export function SchedulerTab({ onToast }: { onToast: (msg: string) => void }) {
  const schedulerQuery = useQuery({ queryKey: ["services-scheduler"], queryFn: routerApi.getScheduler });

  const [enabled, setEnabled] = useState(true);
  const [rebootTime, setRebootTime] = useState("04:00");
  const [timezone, setTimezone] = useState("UTC");
  const [rules, setRules] = useState<ScheduleRule[]>([]);
  const [ruleName, setRuleName] = useState("");
  const [ruleTime, setRuleTime] = useState("23:00");
  const [ruleDays, setRuleDays] = useState<number[]>([0, 1, 2, 3, 4, 5, 6]);
  const [ruleAction, setRuleAction] = useState<ScheduleRuleAction>("desk_cap");
  const [ruleToggleState, setRuleToggleState] = useState<"on" | "off">("off");
  const [ruleDeskCapSoc, setRuleDeskCapSoc] = useState("60");
  const [deleteTarget, setDeleteTarget] = useState<ScheduleRule | null>(null);

  useEffect(() => {
    const s = schedulerQuery.data;
    if (!s) return;
    setEnabled(s.nightly_reboot_enabled);
    setRebootTime(s.nightly_reboot_time);
    setTimezone(s.timezone);
    setRules(s.rules ?? []);
  }, [schedulerQuery.data]);

  const saveMut = useApiMutation({
    mutationFn: routerApi.updateScheduler,
    cacheKey: ["services-scheduler"],
    onSuccess: () => onToast("Maintenance reboot schedule saved."),
    onToast,
    errorFallback: "Failed to save schedule.",
  });

  const persistSchedule = (nextRules: ScheduleRule[]) => {
    if (!TIME_PATTERN.test(rebootTime.trim())) return onToast("Enter a valid 24-hour time (HH:MM).");
    saveMut.mutate({
      nightly_reboot_enabled: enabled,
      nightly_reboot_time: rebootTime.trim(),
      timezone: timezone.trim() || "UTC",
      rules: nextRules,
    });
  };

  const commitRules = (nextRules: ScheduleRule[]) => {
    setRules(nextRules);
    persistSchedule(nextRules);
  };

  const handleAddRule = (e: FormEvent) => {
    e.preventDefault();
    if (!TIME_PATTERN.test(ruleTime.trim())) return onToast("Enter a valid 24-hour rule time (HH:MM).");
    let parsedDeskCap: number | null = null;
    if (ruleAction === "desk_cap") {
      const n = Number(ruleDeskCapSoc.trim());
      if (!Number.isFinite(n) || n < 50 || n > 100)
        return onToast("Battery cap must be between 50% and 100%.");
      parsedDeskCap = Math.round(n / 5) * 5;
    }
    const [hStr, mStr] = ruleTime.trim().split(":");
    const nextRule: ScheduleRule = {
      id: `rule_${Date.now().toString(36)}`,
      name: ruleName.trim() || `${safeEnumLabel(ruleAction)} (${ruleTime.trim()})`,
      enabled: true,
      days_of_week: ruleDays.length > 0 ? [...ruleDays].sort((a, b) => a - b) : [0, 1, 2, 3, 4, 5, 6],
      hour: Number.parseInt(hStr, 10),
      minute: Number.parseInt(mStr, 10),
      action: ruleAction,
      enabled_state:
        ruleAction === "toggle_ap" || ruleAction === "toggle_vpn" ? ruleToggleState === "on" : null,
      desk_cap_soc: parsedDeskCap,
      last_run_at: null,
    };
    setRuleName("");
    commitRules([...rules, nextRule]);
  };

  const data = schedulerQuery.data;
  const fmtRun = (iso?: string | null) => (iso ? `${iso.slice(0, 10)} ${formatTimeShort(iso)}` : "--");

  return (
    <div className="space-y-5">
      <SectionCard
        icon={CalendarClock}
        title="Nightly Maintenance Scheduler"
        headerRight={
          <StatusBadge
            tone={enabled ? "good" : "neutral"}
            label={enabled ? `Scheduled ${rebootTime}` : "Disabled"}
            className="tabular-nums"
          />
        }
        query={schedulerQuery}
        loadingLabel="Loading maintenance schedule..."
        errorLabel="Unable to load maintenance schedule."
      >
        <form
          onSubmit={(e) => {
            e.preventDefault();
            persistSchedule(rules);
          }}
          className="space-y-4"
        >
          <SwitchRow
            id="sched-enabled-switch"
            label="Enable Nightly Maintenance Reboot"
            hint="Schedules an unattended baseband and router refresh at the chosen daily window."
            checked={enabled}
            onCheckedChange={setEnabled}
            className="border-y border-border"
          />
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <TextField
              id="sched-time"
              label="Reboot Time (24h HH:MM)"
              type="time"
              value={rebootTime}
              onChange={(e) => setRebootTime(e.target.value)}
              required
              className="tabular-nums"
            />
            <TextField
              id="sched-tz"
              label="Timezone (IANA)"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              value={timezone}
              onChange={(e) => setTimezone(e.target.value)}
              placeholder="UTC"
            />
          </div>
          <Separator />
          <KeyValueGrid
            className="grid grid-cols-1 gap-4 text-[0.8125rem] sm:grid-cols-2"
            items={[
              { label: "Last Run", value: fmtRun(data?.last_run_at), nums: true },
              { label: "Next Scheduled Run", value: fmtRun(data?.next_run_at), nums: true },
            ]}
          />
          <div className="flex justify-end">
            <Button type="submit" disabled={saveMut.isPending} className="px-5">
              {saveMut.isPending ? "Saving..." : "Save Schedule"}
            </Button>
          </div>
        </form>
      </SectionCard>

      <SectionCard
        title="Multi-Rule Day-of-Week Schedule"
        hint="Automate Wi-Fi AP, VPN, battery desk cap, or reboots by day of week and time."
        headerRight={<StatusBadge tone="neutral" label={`${rules.length} rules`} className="tabular-nums" />}
      >
        {rules.length === 0 ? (
          <p className="text-sm text-muted-foreground">No custom schedule rules configured.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table className="text-[0.8125rem]">
              <TableHeader>
                <TableRow>
                  <TableHead>Rule</TableHead>
                  <TableHead>Days</TableHead>
                  <TableHead>Time</TableHead>
                  <TableHead>Action</TableHead>
                  <TableHead className="text-right">Controls</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {rules.map((rule) => (
                  <TableRow key={rule.id}>
                    <TableCell className="font-medium text-foreground">{rule.name}</TableCell>
                    <TableCell className="text-muted-foreground">
                      {formatScheduleDays(rule.days_of_week)}
                    </TableCell>
                    <TableCell className="tabular-nums">
                      {String(rule.hour).padStart(2, "0")}:{String(rule.minute).padStart(2, "0")}
                    </TableCell>
                    <TableCell className="text-muted-foreground">{formatRuleTarget(rule)}</TableCell>
                    <TableCell className="text-right">
                      <div className="inline-flex items-center justify-end gap-2">
                        <Switch
                          aria-label={`Enable rule ${rule.name}`}
                          checked={rule.enabled}
                          disabled={saveMut.isPending}
                          onCheckedChange={(checked) =>
                            commitRules(rules.map((r) => (r.id === rule.id ? { ...r, enabled: checked } : r)))
                          }
                        />
                        <Button
                          type="button"
                          variant="outline"
                          size="icon"
                          disabled={saveMut.isPending}
                          aria-label={`Delete rule ${rule.name}`}
                          onClick={() => setDeleteTarget(rule)}
                          className="border-status-bad/25 bg-status-bad-soft/55 text-status-bad hover:bg-status-bad-soft"
                        >
                          <Trash2 className="size-4" aria-hidden="true" />
                        </Button>
                      </div>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}

        <TechnicalDisclosure title="Add Schedule Rule">
          <form onSubmit={handleAddRule} className="space-y-3">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
              <TextField
                id="sched-rule-name"
                label="Rule Name"
                value={ruleName}
                onChange={(e) => setRuleName(e.target.value)}
                placeholder="Night Stealth"
              />
              <TextField
                id="sched-rule-time"
                label="Time (24h HH:MM)"
                type="time"
                value={ruleTime}
                onChange={(e) => setRuleTime(e.target.value)}
                className="tabular-nums"
              />
              <SelectField
                id="sched-rule-action"
                label="Action"
                value={ruleAction}
                onChange={(e) => setRuleAction(e.target.value as ScheduleRuleAction)}
              >
                {RULE_ACTIONS.map((a) => (
                  <option key={a.value} value={a.value}>
                    {a.label}
                  </option>
                ))}
              </SelectField>
              {(ruleAction === "toggle_ap" || ruleAction === "toggle_vpn") && (
                <SelectField
                  id="sched-rule-state"
                  label="Target State"
                  value={ruleToggleState}
                  onChange={(e) => setRuleToggleState(e.target.value === "on" ? "on" : "off")}
                >
                  <option value="on">Turn On</option>
                  <option value="off">Turn Off</option>
                </SelectField>
              )}
              {ruleAction === "desk_cap" && (
                <TextField
                  id="sched-rule-soc"
                  label="Battery Cap (50-100%)"
                  inputMode="numeric"
                  value={ruleDeskCapSoc}
                  onChange={(e) => setRuleDeskCapSoc(e.target.value)}
                  className="tabular-nums"
                />
              )}
            </div>

            <div className="space-y-1.5">
              <div className="text-[0.8125rem] font-medium text-foreground">Days of Week</div>
              <div className="flex flex-wrap gap-1.5">
                {DAY_LABELS.map((lbl, idx) => {
                  const active = ruleDays.includes(idx);
                  return (
                    <button
                      key={lbl}
                      type="button"
                      aria-pressed={active}
                      onClick={() =>
                        setRuleDays((prev) =>
                          prev.includes(idx) ? prev.filter((d) => d !== idx) : [...prev, idx],
                        )
                      }
                      className={cn(
                        "min-h-11 rounded-lg border px-3 text-[0.8125rem] font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8",
                        active
                          ? "border-primary bg-primary text-primary-foreground"
                          : "border-border bg-card text-foreground hover:bg-muted",
                      )}
                    >
                      {lbl}
                    </button>
                  );
                })}
              </div>
            </div>

            <div className="flex justify-end">
              <Button type="submit" variant="outline" disabled={saveMut.isPending} className="gap-1.5">
                <Plus className="size-4" aria-hidden="true" />
                <span>Add Schedule Rule</span>
              </Button>
            </div>
          </form>
        </TechnicalDisclosure>
      </SectionCard>

      <AlertDialog open={Boolean(deleteTarget)} onOpenChange={(open) => !open && setDeleteTarget(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete Schedule Rule?</AlertDialogTitle>
            <AlertDialogDescription>
              Remove scheduled rule &ldquo;{deleteTarget?.name}&rdquo;? This cannot be undone.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => {
                if (deleteTarget) commitRules(rules.filter((r) => r.id !== deleteTarget.id));
                setDeleteTarget(null);
              }}
            >
              Delete Rule
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
