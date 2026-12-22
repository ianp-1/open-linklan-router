import type { ControlsRuntimeStatus, ControlTiming } from "@/api/types";
import { FormError, TextField } from "@/components/form-primitives";
import type { TimingDraft } from "@/components/settings/controlsCatalog";
import { KeyValueGrid } from "@/components/shared";
import { TechnicalDisclosure } from "@/components/ui/info-hint";
import { formatTimeShort } from "@/lib/sse";

const TIMING_FIELDS: ReadonlyArray<readonly [keyof TimingDraft, string, string, number, number, number]> = [
  ["holdMs", "timing-hold-ms", "Hold Threshold (500 to 2500 ms)", 500, 2500, 50],
  ["doubleTapMs", "timing-double-tap-ms", "Double-Tap Window (180 to 600 ms)", 180, 600, 10],
  ["chordWindowMs", "timing-chord-ms", "Chord Window (80 to 450 ms)", 80, 450, 10],
  ["poweroffHoldMs", "timing-poweroff-ms", "Hardware Power-Off (3000 to 6000 ms)", 3000, 6000, 250],
];

export function ControlsTimingDisclosure({
  timingDraft,
  onChange,
  validation,
  runtime,
}: {
  timingDraft: TimingDraft;
  onChange: (updater: (prev: TimingDraft) => TimingDraft) => void;
  validation: { ok: true; value: ControlTiming } | { ok: false; error: string };
  runtime?: ControlsRuntimeStatus;
}) {
  return (
    <TechnicalDisclosure
      title="Gesture Timing & Hardware Diagnostics"
      summary={
        validation.ok
          ? `Hold ${validation.value.hold_ms} ms · Chord ${validation.value.chord_window_ms} ms`
          : "Check bounds"
      }
    >
      <div className="space-y-4">
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
          {TIMING_FIELDS.map(([key, id, label, min, max, step]) => (
            <TextField
              key={key}
              id={id}
              label={label}
              type="number"
              min={min}
              max={max}
              step={step}
              value={timingDraft[key]}
              onChange={(e) => onChange((prev) => ({ ...prev, [key]: e.target.value }))}
              className="tabular-nums"
            />
          ))}
        </div>

        <FormError message={!validation.ok ? validation.error : null} className="font-medium" />

        {runtime && (
          <KeyValueGrid
            className="grid grid-cols-2 gap-x-4 gap-y-2.5 border-t border-border pt-3 text-[0.8125rem] sm:grid-cols-4"
            items={[
              { label: "evdev Input", value: runtime.evdev_available ? "Available" : "Unavailable" },
              { label: "uinput Forward", value: runtime.uinput_available ? "Available" : "Unavailable" },
              { label: "Input Device", value: runtime.input_device ?? "None", mono: true },
              {
                label: "Last Event",
                value: runtime.last_feedback
                  ? `${runtime.last_feedback}${runtime.last_event_at ? ` · ${formatTimeShort(runtime.last_event_at)}` : ""}`
                  : "None",
                nums: true,
              },
            ]}
          />
        )}
      </div>
    </TechnicalDisclosure>
  );
}
