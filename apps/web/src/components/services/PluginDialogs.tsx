import { useQuery } from "@tanstack/react-query";
import { Copy, RefreshCw } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { routerApi } from "@/api/client";
import type { PluginConfigEntry, PluginDetail } from "@/api/types";
import { Field, FormError, SwitchRow } from "@/components/form-primitives";
import { copyWithToast, QueryState, StatusBadge } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Select } from "@/components/ui/select";
import { useApiMutation } from "@/hooks/useApiMutation";

const TEXTAREA_CLS =
  "min-h-40 w-full rounded-md border border-input bg-card px-3 py-2 text-[0.8125rem] leading-relaxed text-foreground outline-none transition-[color,border-color,box-shadow] placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 dark:bg-input/30 tabular-mono";

export function PluginInstallDialog({
  open,
  onOpenChange,
  onToast,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onToast: (msg: string) => void;
}) {
  const [manifestToml, setManifestToml] = useState("");
  const [error, setError] = useState<string | null>(null);

  const installMut = useApiMutation({
    mutationFn: (toml: string) => routerApi.installPlugin({ manifest_toml: toml }),
    invalidate: [["plugins"], ["bootstrap"], ["status"]],
    onSuccess: (detail) => {
      setManifestToml("");
      setError(null);
      onOpenChange(false);
      onToast(`Installed plugin ${detail.manifest.name}.`);
    },
    onToast,
    errorFallback: "Failed to install plugin manifest.",
  });

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = manifestToml.trim();
    if (!trimmed) return setError("Paste a valid plugin manifest TOML before installing.");
    setError(null);
    installMut.mutate(trimmed);
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) setError(null);
        onOpenChange(next);
      }}
    >
      <DialogContent className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>Install Plugin Manifest</DialogTitle>
          <DialogDescription>
            Paste a signed plugin manifest in TOML format. Binaries remain confined to the plugin runtime.
          </DialogDescription>
        </DialogHeader>
        <form onSubmit={handleSubmit} className="space-y-4">
          <Field id="plugin-manifest-toml" label="Manifest TOML">
            <textarea
              id="plugin-manifest-toml"
              value={manifestToml}
              onChange={(e) => {
                setManifestToml(e.target.value);
                if (error) setError(null);
              }}
              spellCheck={false}
              autoCapitalize="none"
              autoCorrect="off"
              placeholder={
                'id = "my-plugin"\nname = "My Plugin"\nversion = "0.1.0"\nbinary = "bin/my-plugin"'
              }
              aria-invalid={Boolean(error)}
              className={TEXTAREA_CLS}
            />
            <FormError message={error} />
          </Field>
          <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={installMut.isPending}>
              {installMut.isPending ? "Installing…" : "Install Plugin"}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function initFieldValue(entry: PluginConfigEntry): string | boolean {
  if (entry.field_type === "secret") return "";
  if (entry.field_type === "boolean") return Boolean(entry.value);
  if (entry.field_type === "integer") return entry.value == null ? "" : String(entry.value);
  if (entry.field_type === "select") {
    return typeof entry.value === "string" ? entry.value : (entry.options[0] ?? "");
  }
  return typeof entry.value === "string" ? entry.value : "";
}

export function PluginConfigDialog({
  plugin,
  onClose,
  onToast,
}: {
  plugin: PluginDetail | null;
  onClose: () => void;
  onToast: (msg: string) => void;
}) {
  const pluginId = plugin?.manifest.id ?? null;
  const configQuery = useQuery({
    queryKey: ["plugin-config", pluginId],
    queryFn: () => routerApi.getPluginConfig(pluginId ?? ""),
    enabled: Boolean(pluginId),
  });

  const [draft, setDraft] = useState<Record<string, string | boolean>>({});
  const [formError, setFormError] = useState<string | null>(null);

  useEffect(() => {
    const view = configQuery.data;
    if (!view) return setDraft({});
    setDraft(Object.fromEntries(view.entries.map((entry) => [entry.key, initFieldValue(entry)])));
    setFormError(null);
  }, [configQuery.data]);

  const saveMut = useApiMutation({
    mutationFn: (values: Record<string, unknown>) => routerApi.updatePluginConfig(pluginId ?? "", { values }),
    invalidate: [["plugin-config", pluginId], ["plugins"]],
    onSuccess: () => {
      setDraft((prev) => {
        const next = { ...prev };
        for (const entry of configQuery.data?.entries ?? []) {
          if (entry.field_type === "secret") next[entry.key] = "";
        }
        return next;
      });
      onToast("Plugin configuration saved.");
      onClose();
    },
    onToast,
    errorFallback: "Failed to save plugin configuration.",
  });

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    const view = configQuery.data;
    if (!view) return;
    const values: Record<string, unknown> = {};
    for (const entry of view.entries) {
      const raw = draft[entry.key];
      if (entry.field_type === "boolean") {
        values[entry.key] = Boolean(raw);
        continue;
      }
      const str = typeof raw === "string" ? raw.trim() : "";
      if (entry.field_type === "secret") {
        if (str.length > 0) values[entry.key] = str;
        else if (entry.required && !view.secret_present[entry.key])
          return setFormError(`${entry.label} is required.`);
      } else if (entry.field_type === "integer") {
        if (!str) {
          if (entry.required) return setFormError(`${entry.label} is required.`);
          continue;
        }
        const parsed = Number(str);
        if (!Number.isInteger(parsed)) return setFormError(`${entry.label} must be a whole number.`);
        values[entry.key] = parsed;
      } else {
        if (entry.required && !str) return setFormError(`${entry.label} is required.`);
        if (str) values[entry.key] = str;
      }
    }
    setFormError(null);
    saveMut.mutate(values);
  };

  const view = configQuery.data;

  return (
    <Dialog open={Boolean(plugin)} onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[85dvh] overflow-y-auto sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>Configure {plugin?.manifest.name ?? "Plugin"}</DialogTitle>
          <DialogDescription>
            Secret fields are write-only and never returned after saving. Leave blank to keep existing values.
          </DialogDescription>
        </DialogHeader>

        <QueryState
          isPending={configQuery.isPending}
          isError={configQuery.isError}
          hasData={Boolean(view)}
          loadingLabel="Loading plugin configuration…"
          errorLabel="Unable to load plugin configuration."
          onRetry={() => void configQuery.refetch()}
        >
          {view && view.entries.length === 0 ? (
            <p className="py-2 text-sm text-muted-foreground">This plugin defines no configurable fields.</p>
          ) : (
            <form onSubmit={handleSubmit} className="space-y-4">
              {view?.entries.map((entry) => {
                const inputId = `plugin-cfg-${entry.key}`;
                const strVal = typeof draft[entry.key] === "string" ? String(draft[entry.key]) : "";
                const setVal = (v: string | boolean) => setDraft((prev) => ({ ...prev, [entry.key]: v }));
                if (entry.field_type === "boolean") {
                  return (
                    <SwitchRow
                      key={entry.key}
                      id={inputId}
                      label={entry.label}
                      description={entry.description || undefined}
                      checked={Boolean(draft[entry.key])}
                      onCheckedChange={setVal}
                      className="border-b border-border py-2"
                    />
                  );
                }
                if (entry.field_type === "secret") {
                  const configured = Boolean(view.secret_present[entry.key]);
                  return (
                    <div key={entry.key} className="space-y-1.5">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <label htmlFor={inputId} className="text-[0.8125rem] font-medium text-foreground">
                          {entry.label}
                          {entry.required && <span className="ml-1 text-status-bad">*</span>}
                        </label>
                        {configured && <StatusBadge tone="good" label="Configured" />}
                      </div>
                      <Input
                        id={inputId}
                        type="password"
                        autoComplete="new-password"
                        value={strVal}
                        onChange={(e) => setVal(e.target.value)}
                        placeholder={
                          configured ? "Leave blank to keep existing secret" : "Enter secret value"
                        }
                      />
                      {entry.description && (
                        <p className="text-[0.8125rem] text-muted-foreground">{entry.description}</p>
                      )}
                    </div>
                  );
                }
                return (
                  <Field
                    key={entry.key}
                    id={inputId}
                    label={entry.required ? `${entry.label} *` : entry.label}
                  >
                    {entry.field_type === "select" ? (
                      <Select id={inputId} value={strVal} onChange={(e) => setVal(e.target.value)}>
                        {entry.options.map((opt) => (
                          <option key={opt} value={opt}>
                            {opt}
                          </option>
                        ))}
                      </Select>
                    ) : (
                      <Input
                        id={inputId}
                        type={entry.field_type === "integer" ? "number" : "text"}
                        inputMode={entry.field_type === "integer" ? "numeric" : "text"}
                        value={strVal}
                        onChange={(e) => setVal(e.target.value)}
                        className={entry.field_type === "integer" ? "tabular-nums" : undefined}
                      />
                    )}
                    {entry.description && (
                      <p className="text-[0.8125rem] text-muted-foreground">{entry.description}</p>
                    )}
                  </Field>
                );
              })}

              <FormError message={formError} />

              <div className="flex flex-col-reverse gap-2 pt-2 sm:flex-row sm:justify-end">
                <Button type="button" variant="outline" onClick={onClose}>
                  Cancel
                </Button>
                <Button type="submit" disabled={saveMut.isPending}>
                  {saveMut.isPending ? "Saving…" : "Save Config"}
                </Button>
              </div>
            </form>
          )}
        </QueryState>
      </DialogContent>
    </Dialog>
  );
}

export function PluginLogsDialog({
  plugin,
  onClose,
  onToast,
}: {
  plugin: PluginDetail | null;
  onClose: () => void;
  onToast: (msg: string) => void;
}) {
  const pluginId = plugin?.manifest.id ?? null;
  const logsQuery = useQuery({
    queryKey: ["plugin-logs", pluginId],
    queryFn: () => routerApi.getPluginLogs(pluginId ?? ""),
    enabled: Boolean(pluginId),
  });

  const lines = logsQuery.data?.lines ?? [];
  const joined = lines.join("\n");

  return (
    <Dialog open={Boolean(plugin)} onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[85dvh] sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{plugin?.manifest.name ?? "Plugin"} Logs</DialogTitle>
          <DialogDescription>Recent stdout and stderr captured from the plugin sandbox.</DialogDescription>
        </DialogHeader>

        <div className="flex flex-wrap justify-end gap-2">
          <Button type="button" variant="outline" size="sm" onClick={() => void logsQuery.refetch()}>
            <RefreshCw className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
            <span>Refresh</span>
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={lines.length === 0}
            onClick={() => void copyWithToast(joined, "Plugin logs copied.", onToast)}
          >
            <Copy className="size-3.5" strokeWidth={1.75} aria-hidden="true" />
            <span>Copy</span>
          </Button>
        </div>

        <QueryState
          isPending={logsQuery.isPending}
          isError={logsQuery.isError}
          hasData={Boolean(logsQuery.data)}
          loadingLabel="Loading plugin logs…"
          errorLabel="Unable to load plugin logs."
          onRetry={() => void logsQuery.refetch()}
        >
          {lines.length === 0 ? (
            <p className="py-4 text-sm text-muted-foreground">No log lines recorded yet.</p>
          ) : (
            <pre className="max-h-80 w-full overflow-x-auto overflow-y-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3.5 text-[0.8125rem] leading-relaxed text-foreground tabular-mono">
              {joined}
            </pre>
          )}
        </QueryState>
      </DialogContent>
    </Dialog>
  );
}
