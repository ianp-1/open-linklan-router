import type { ComponentProps, ReactNode } from "react";
import { InfoHint } from "@/components/ui/info-hint";
import { Input } from "@/components/ui/input";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";

export function FormError({
  message,
  banner = false,
  className,
}: {
  message: string | null | undefined;
  banner?: boolean;
  className?: string;
}) {
  if (!message) return null;
  return (
    <p
      role="alert"
      className={cn(
        "text-[0.8125rem] text-status-bad",
        banner && "rounded-lg border border-status-bad/30 bg-status-bad-soft px-3 py-2.5",
        className,
      )}
    >
      {message}
    </p>
  );
}

export function RadioPills<T extends string>({
  name,
  legend,
  options,
  value,
  disabled,
  onChange,
  className = "grid-cols-2",
}: {
  name: string;
  legend: string;
  options: ReadonlyArray<{ value: T; label: string; disabled?: boolean }>;
  value: T;
  disabled?: boolean;
  onChange: (next: T) => void;
  className?: string;
}) {
  return (
    <fieldset className={cn("grid gap-1 rounded-[10px] bg-muted p-1", className)}>
      <legend className="sr-only">{legend}</legend>
      {options.map((opt) => {
        const selected = value === opt.value;
        const isDisabled = Boolean(disabled || opt.disabled);
        return (
          <label
            key={opt.value}
            className={cn(
              "flex min-h-11 cursor-pointer items-center justify-center rounded-[8px] px-3 py-1.5 text-center text-[0.8125rem] font-medium transition-[background-color,color,box-shadow,opacity] duration-150 focus-within:ring-2 focus-within:ring-ring sm:min-h-8",
              selected ? "bg-card text-foreground shadow-xs" : "text-muted-foreground hover:text-foreground",
              isDisabled && "cursor-not-allowed opacity-50",
            )}
          >
            <input
              type="radio"
              name={name}
              value={opt.value}
              checked={selected}
              disabled={isDisabled}
              onChange={() => onChange(opt.value)}
              className="sr-only"
            />
            {opt.label}
          </label>
        );
      })}
    </fieldset>
  );
}

export function SwitchRow({
  id,
  label,
  description,
  hint,
  hintLabel,
  checked,
  disabled,
  onCheckedChange,
  className,
}: {
  id: string;
  label: ReactNode;
  description?: ReactNode;
  hint?: string;
  hintLabel?: string;
  checked: boolean;
  disabled?: boolean;
  onCheckedChange: (checked: boolean) => void;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "flex min-h-11 items-center justify-between gap-4 py-3",
        disabled && "opacity-70",
        className,
      )}
    >
      <div className="min-w-0">
        <div className="flex items-center gap-1.5 text-sm font-medium text-foreground">
          <label htmlFor={id} className={cn("cursor-pointer", disabled && "cursor-not-allowed")}>
            {label}
          </label>
          {hint && <InfoHint label={hintLabel ?? (typeof label === "string" ? label : id)} text={hint} />}
        </div>
        {description && (
          <label
            htmlFor={id}
            className={cn(
              "block cursor-pointer text-[0.8125rem] text-muted-foreground",
              disabled && "cursor-not-allowed",
            )}
          >
            {description}
          </label>
        )}
      </div>
      <Switch id={id} checked={checked} disabled={disabled} onCheckedChange={onCheckedChange} />
    </div>
  );
}

export function Field({
  id,
  label,
  hint,
  className,
  children,
}: {
  id: string;
  label: string;
  hint?: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <div className={cn("space-y-1.5", className)}>
      <div className="flex items-center gap-1.5 text-[0.8125rem] font-medium text-foreground">
        <label htmlFor={id}>{label}</label>
        {hint && <InfoHint label={label} text={hint} />}
      </div>
      {children}
    </div>
  );
}

export function TextField({
  id,
  label,
  hint,
  fieldClassName,
  ...inputProps
}: Omit<ComponentProps<typeof Input>, "id"> & {
  id: string;
  label: string;
  hint?: string;
  fieldClassName?: string;
}) {
  return (
    <Field id={id} label={label} hint={hint} className={fieldClassName}>
      <Input id={id} {...inputProps} />
    </Field>
  );
}

export function SelectField({
  id,
  label,
  hint,
  fieldClassName,
  children,
  ...selectProps
}: Omit<ComponentProps<typeof Select>, "id"> & {
  id: string;
  label: string;
  hint?: string;
  fieldClassName?: string;
}) {
  return (
    <Field id={id} label={label} hint={hint} className={fieldClassName}>
      <Select id={id} {...selectProps}>
        {children}
      </Select>
    </Field>
  );
}
