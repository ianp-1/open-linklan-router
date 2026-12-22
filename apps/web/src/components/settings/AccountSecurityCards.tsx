import { skipToken, useQuery } from "@tanstack/react-query";
import { KeyRound, Router } from "lucide-react";
import { type FormEvent, useEffect, useRef, useState } from "react";
import { routerApi } from "@/api/client";
import type { BootstrapSnapshot, RouterStatus } from "@/api/types";
import { FormError, TextField } from "@/components/form-primitives";
import {
  utf8ByteLength,
  validateDeviceName,
  validatePasswordChange,
} from "@/components/settings/diagnosticsHelpers";
import { SectionCard } from "@/components/shared";
import { Button } from "@/components/ui/button";
import { useApiMutation } from "@/hooks/useApiMutation";

export function ChangePasswordCard({ onToast }: { onToast: (msg: string) => void }) {
  const [pw, setPw] = useState({ currentPassword: "", newPassword: "", confirmPassword: "" });
  const [error, setError] = useState<string | null>(null);

  const changeMut = useApiMutation({
    mutationFn: routerApi.changeAuthPassword,
    onSuccess: () => {
      setPw({ currentPassword: "", newPassword: "", confirmPassword: "" });
      setError(null);
      onToast("Admin password updated.");
    },
    onToast,
    errorFallback: "Failed to change admin password.",
  });

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const checked = validatePasswordChange(pw);
    return checked.ok ? changeMut.mutate(checked.value) : setError(checked.error);
  };

  return (
    <SectionCard
      className="h-full"
      icon={KeyRound}
      title="Change Admin Password"
      contentClassName="flex-1"
      footerClassName="justify-end"
      footer={
        <Button type="submit" form="change-password-form" disabled={changeMut.isPending}>
          {changeMut.isPending ? "Updating..." : "Update Password"}
        </Button>
      }
    >
      <form id="change-password-form" onSubmit={handleSubmit} className="space-y-3">
        {(
          [
            ["pw-current", "Current Password", "currentPassword", "current-password"],
            ["pw-new", "New Password", "newPassword", "new-password"],
            ["pw-confirm", "Confirm New Password", "confirmPassword", "new-password"],
          ] as const
        ).map(([id, label, key, ac]) => (
          <TextField
            key={id}
            id={id}
            label={label}
            type="password"
            autoComplete={ac}
            value={pw[key]}
            onChange={(e) => setPw((p) => ({ ...p, [key]: e.target.value }))}
          />
        ))}
        <FormError message={error} className="font-medium" />
      </form>
    </SectionCard>
  );
}

export function DeviceIdentityCard({ onToast }: { onToast: (msg: string) => void }) {
  const statusQuery = useQuery<RouterStatus>({ queryKey: ["status"], queryFn: skipToken });
  const bootstrapQuery = useQuery<BootstrapSnapshot>({ queryKey: ["bootstrap"], queryFn: skipToken });
  const liveStatus = statusQuery.data ?? bootstrapQuery.data?.status;
  const dirtyRef = useRef(false);
  const [deviceName, setDeviceName] = useState(liveStatus?.device_name ?? "");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (liveStatus?.device_name && !dirtyRef.current) setDeviceName(liveStatus.device_name);
  }, [liveStatus?.device_name]);

  const renameMut = useApiMutation({
    mutationFn: (name: string) => routerApi.updateDeviceSettings({ device_name: name }),
    invalidate: [["status"], ["bootstrap"]],
    onSuccess: (res) => {
      dirtyRef.current = false;
      setDeviceName(res.device_name);
      setError(null);
      onToast(`Device renamed to ${res.device_name}.`);
    },
    onToast,
    errorFallback: "Failed to rename device.",
  });

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const checked = validateDeviceName(deviceName);
    return checked.ok ? renameMut.mutate(checked.value) : setError(checked.error);
  };

  return (
    <SectionCard
      icon={Router}
      title="Device Identity"
      contentClassName=""
      footerClassName="text-[0.8125rem]"
      footer={
        <>
          <span className="text-muted-foreground tabular-nums">
            {utf8ByteLength(deviceName.trim())} / 32 bytes
          </span>
          <Button type="submit" form="device-identity-form" disabled={renameMut.isPending}>
            {renameMut.isPending ? "Saving..." : "Save Name"}
          </Button>
        </>
      }
    >
      <form id="device-identity-form" onSubmit={handleSubmit} className="space-y-3">
        <TextField
          id="device-name-input"
          label="Router Device Name"
          hint="Displayed in the header, companion app, and router metadata. Max 32 UTF-8 bytes."
          value={deviceName}
          onChange={(e) => {
            dirtyRef.current = true;
            setDeviceName(e.target.value);
          }}
          maxLength={32}
          placeholder={liveStatus?.device_name || "Router"}
        />
        <FormError message={error} className="font-medium" />
      </form>
    </SectionCard>
  );
}
