import { ShieldAlert, Terminal } from "lucide-react";
import { type FormEvent, useState } from "react";
import { routerApi } from "@/api/client";
import type { AtCommandResponse, ConfirmPrompt } from "@/api/types";
import { StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { InfoHint } from "@/components/ui/info-hint";
import { Input } from "@/components/ui/input";
import { useApiMutation } from "@/hooks/useApiMutation";
import { isAtCommandDenylisted } from "@/lib/qr";
import { cn } from "@/lib/utils";

const PRESET_AT_COMMANDS = ["AT+E5GOPT?", "AT+EPBSEH?", "AT+ECELL", "AT+ECSQ", "AT+CFUN?"];

export function AtConsoleTab({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const [command, setCommand] = useState("AT+E5GOPT?");
  const [history, setHistory] = useState<AtCommandResponse[]>([]);

  const atMut = useApiMutation({
    mutationFn: routerApi.sendAtCommand,
    onSuccess: (res) => {
      setHistory((prev) => [res, ...prev].slice(0, 25));
      if (res.blocked_by_denylist) onToast("Command blocked by rild-atci NVRAM/IMEI denylist.");
    },
    onToast,
    errorFallback: "AT command dispatch failed.",
  });

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = command.trim();
    if (trimmed.length < 2) return onToast("AT command must be at least 2 characters.");
    if (isAtCommandDenylisted(trimmed)) {
      onRequestConfirm({
        title: "Send Denylisted AT Command?",
        description: `${trimmed} matches the router NVRAM, IMEI, MAC, or USB host-mode denylist (rild-atci) and will be rejected (+CME ERROR: 4 / HTTP 403).`,
        confirmLabel: "Send Command",
        destructive: true,
        onConfirm: async () => {
          await atMut.mutateAsync(trimmed);
        },
      });
      return;
    }
    atMut.mutate(trimmed);
  };

  const flagged = isAtCommandDenylisted(command);

  return (
    <div className="space-y-5">
      <Card>
        <CardHeader>
          <div className="flex items-center gap-2">
            <Terminal className="size-4 text-primary-text" strokeWidth={1.75} aria-hidden="true" />
            <CardTitle>Direct rild-atci Console</CardTitle>
            <InfoHint
              label="AT safety denylist"
              text="Blocks NVRAM, IMEI, MAC, and USB host-mode commands before they reach the modem."
            />
          </div>
          <StatusBadge tone="neutral" dot={false} label="Safety Guard On" />
        </CardHeader>

        <CardContent className="space-y-4">
          <div className="flex flex-wrap gap-2">
            {PRESET_AT_COMMANDS.map((preset) => (
              <Button
                key={preset}
                type="button"
                variant="outline"
                aria-pressed={command.trim() === preset}
                onClick={() => setCommand(preset)}
                className={cn(
                  "font-mono",
                  command.trim() === preset && "border-primary bg-accent text-accent-foreground",
                )}
              >
                {preset}
              </Button>
            ))}
          </div>

          <form onSubmit={handleSubmit} className="flex flex-col gap-3 sm:flex-row">
            <Input
              value={command}
              onChange={(e) => setCommand(e.target.value)}
              placeholder="AT+E5GOPT?"
              aria-label="AT command"
              autoCapitalize="characters"
              autoCorrect="off"
              spellCheck={false}
              enterKeyHint="send"
              minLength={2}
              maxLength={8190}
              className="flex-1 tabular-mono"
            />
            <Button type="submit" disabled={atMut.isPending} className="px-5">
              {atMut.isPending ? "Sending…" : "Execute AT"}
            </Button>
          </form>

          {flagged && (
            <div
              role="alert"
              className="flex items-center gap-2.5 rounded-lg border border-status-bad/30 bg-status-bad-soft px-3.5 py-2.5 text-[0.8125rem] font-medium text-status-bad"
            >
              <ShieldAlert className="size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
              <span>
                Denylist match: AT+EGMR=1, AT+EMACW, AT+EIMEI, AT+EUSBMODE=1, and WIFIPA= are blocked to
                protect NVRAM.
              </span>
            </div>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Command Transcript</CardTitle>
        </CardHeader>
        <CardContent className="divide-y divide-border">
          {history.length === 0 ? (
            <p className="text-sm text-muted-foreground">
              Execute a diagnostic AT command above to view raw rild-atci output and timing.
            </p>
          ) : (
            history.map((entry, idx) => (
              <div key={`${entry.command}-${idx}`} className="space-y-1.5 py-3">
                <div className="flex flex-wrap items-center justify-between gap-2 text-[0.8125rem]">
                  <span className="min-w-0 break-all font-semibold text-foreground tabular-mono">
                    {entry.command}
                  </span>
                  <div className="flex shrink-0 items-center gap-2">
                    <span className="text-muted-foreground tabular-nums">{entry.duration_ms} ms</span>
                    <StatusBadge
                      dot={false}
                      tone={entry.blocked_by_denylist || !entry.ok ? "bad" : "good"}
                      label={
                        entry.blocked_by_denylist
                          ? "Blocked by Denylist"
                          : entry.ok
                            ? "OK"
                            : `CME ${entry.cme_error ?? "Error"}`
                      }
                    />
                  </div>
                </div>
                <pre className="overflow-x-auto pt-1 text-[0.8125rem] text-muted-foreground tabular-mono">
                  {entry.response}
                </pre>
              </div>
            ))
          )}
        </CardContent>
      </Card>
    </div>
  );
}
