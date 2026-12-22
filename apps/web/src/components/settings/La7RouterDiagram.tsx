import { useId } from "react";
import type { ControlBindings } from "@/api/types";
import {
  CONTROL_HOTSPOTS,
  type ControlHotspotId,
  summarizeHotspot,
} from "@/components/settings/controlsCatalog";
import { cn } from "@/lib/utils";

export type LcdPreviewPage = 0 | 1 | 2 | 3;

export interface LcdPreviewTelemetry {
  clockText?: string;
  networkBadge?: string;
  throughputText?: string;
  bandRsrpText?: string;
  rsrpText?: string;
  sinrText?: string;
  signalFillWidth?: number;
  chargeCapText?: string;
  thermalTempText?: string;
}

export interface La7RouterDiagramProps {
  selectedHotspot: ControlHotspotId;
  onSelectHotspot: (hotspot: ControlHotspotId) => void;
  bindings: ControlBindings;
  interceptPowerButton: boolean;
  pulsingHotspot?: ControlHotspotId | null;
  lcdPage?: LcdPreviewPage;
  lcdSleeping?: boolean;
  lcdFeedback?: string | null;
  preview?: LcdPreviewTelemetry;
}

const QR_SQUARES: ReadonlyArray<readonly [number, number, number, number]> = [
  [74, 99, 9, 9],
  [95, 99, 9, 9],
  [74, 120, 9, 9],
  [86, 102, 5, 5],
  [86, 111, 6, 6],
  [95, 113, 4, 4],
  [99, 120, 5, 9],
];

const LEADER_LINES: ReadonlyArray<{ id: ControlHotspotId; d: string; cx: number; cy: number }> = [
  { id: "power", d: "M 178 82 H 196 L 204 68 H 218", cx: 178, cy: 82 },
  { id: "chord", d: "M 188 117 H 196 L 204 160 H 218", cx: 188, cy: 117 },
  { id: "side", d: "M 178 152 H 196 L 204 252 H 218", cx: 178, cy: 152 },
];

const OVERLAY_BUTTONS: ReadonlyArray<{ id: ControlHotspotId; label: string; pos: string }> = [
  { id: "power", label: "Select Power Button (Top)", pos: "top-[46px] left-[118px] h-[44px] w-[24px]" },
  { id: "side", label: "Select Side Button (Bottom)", pos: "top-[90px] left-[118px] h-[44px] w-[24px]" },
  { id: "chord", label: "Select Both Buttons (Chord)", pos: "top-[60px] left-[140px] h-[58px] w-[22px]" },
];

function MiniLcdContent({
  page,
  sleeping,
  interceptPowerButton,
  feedback,
  preview,
}: {
  page: LcdPreviewPage;
  sleeping: boolean;
  interceptPowerButton: boolean;
  feedback?: string | null;
  preview?: LcdPreviewTelemetry;
}) {
  if (sleeping) {
    return (
      <g>
        <rect x="44" y="60" width="90" height="122" rx="6" fill="#07090d" stroke="#1e222b" strokeWidth="1" />
        <text
          x="89"
          y="124"
          textAnchor="middle"
          fill="#636366"
          fontSize="9"
          fontFamily="var(--font-sans)"
          fontWeight="500"
        >
          LCD SLEEP
        </text>
      </g>
    );
  }

  return (
    <g>
      <rect x="44" y="60" width="90" height="122" rx="6" fill="#0b0f17" stroke="#232938" strokeWidth="1" />
      <text x="51" y="72" fill="#e4e4e7" fontSize="8" fontFamily="var(--font-sans)" fontWeight="600">
        {preview?.clockText ?? "--:--"}
      </text>
      <g fill="#e4e4e7">
        {[0, 1, 2, 3].map((i) => (
          <rect key={i} x={103 + i * 3.5} y={69 - i * 1.5} width="2" height={3 + i * 1.5} rx="0.5" />
        ))}
        <rect x="119" y="65.5" width="10" height="6" rx="1.2" fill="none" stroke="#e4e4e7" strokeWidth="1" />
        <rect x="120.5" y="67" width="6.5" height="3" rx="0.5" fill="#30d158" />
      </g>

      {page === 0 && (
        <g>
          <rect x="64" y="83" width="50" height="14" rx="7" fill="#15273d" />
          <text x="89" y="92.5" textAnchor="middle" fill="#64d2ff" fontSize="8" fontWeight="600">
            {preview?.networkBadge ?? "Cellular"}
          </text>
          <text x="89" y="114" textAnchor="middle" fill="#f5f5f7" fontSize="14" fontWeight="600">
            {preview?.throughputText ?? "-- Mbps"}
          </text>
          <text x="89" y="128" textAnchor="middle" fill="#98989d" fontSize="8">
            {preview?.bandRsrpText ?? "--"}
          </text>
        </g>
      )}

      {page === 1 && (
        <g>
          <text x="89" y="88" textAnchor="middle" fill="#e4e4e7" fontSize="8.5" fontWeight="600">
            Wi-Fi QR
          </text>
          <rect x="70" y="95" width="38" height="38" rx="3" fill="#f5f5f7" />
          <g fill="#0b0f17">
            {QR_SQUARES.map(([x, y, width, height]) => (
              <rect key={`${x}-${y}`} x={x} y={y} width={width} height={height} />
            ))}
          </g>
        </g>
      )}

      {page === 2 && (
        <g>
          <text x="89" y="90" textAnchor="middle" fill="#64d2ff" fontSize="8.5" fontWeight="600">
            Signal Finder
          </text>
          <text x="89" y="111" textAnchor="middle" fill="#30d158" fontSize="14" fontWeight="600">
            {preview?.rsrpText ?? "-- dBm"}
          </text>
          <rect x="55" y="120" width="68" height="6" rx="3" fill="#1e2430" />
          <rect
            x="55"
            y="120"
            width={Math.max(0, Math.min(68, preview?.signalFillWidth ?? 0))}
            height="6"
            rx="3"
            fill="#30d158"
          />
          <text x="89" y="137" textAnchor="middle" fill="#98989d" fontSize="7.5">
            {preview?.sinrText ?? "SINR -- dB"}
          </text>
        </g>
      )}

      {page === 3 && (
        <g>
          <text x="89" y="90" textAnchor="middle" fill="#e4e4e7" fontSize="8.5" fontWeight="600">
            Power &amp; Thermal
          </text>
          <text x="89" y="113" textAnchor="middle" fill="#f5f5f7" fontSize="14" fontWeight="600">
            {preview?.chargeCapText ?? "-- Cap"}
          </text>
          <text x="89" y="128" textAnchor="middle" fill="#98989d" fontSize="8">
            {preview?.thermalTempText ?? "--"}
          </text>
        </g>
      )}

      {feedback ? (
        <g>
          <rect x="50" y="143" width="78" height="17" rx="4" fill="#0066cc" />
          <text x="89" y="154" textAnchor="middle" fill="#ffffff" fontSize="7.5" fontWeight="600">
            {feedback.length > 14 ? `${feedback.slice(0, 13)}…` : feedback}
          </text>
        </g>
      ) : (
        <g>
          {[0, 1, 2, 3].map((idx) => (
            <rect
              key={idx}
              x={72 + idx * 9}
              y="151"
              width={idx === page ? 8 : 5}
              height="3"
              rx="1.5"
              fill={idx === page ? "#0a84ff" : "#3f4656"}
            />
          ))}
        </g>
      )}

      <text x="89" y="175" textAnchor="middle" fill="#8e95a3" fontSize="6.8" fontWeight="500">
        {interceptPowerButton ? "PWR Prev · SIDE Next" : "SIDE Next · Hold OK"}
      </text>
    </g>
  );
}

function SideButtonPill({
  id,
  y,
  active,
  pulse,
  glyph,
}: {
  id: "power" | "side";
  y: number;
  active: boolean;
  pulse: boolean;
  glyph: "line" | "dot";
}) {
  return (
    <g data-hotspot={id}>
      {pulse && (
        <rect
          x="164"
          y={y - 5}
          width="16"
          height="46"
          rx="7"
          fill="none"
          stroke="var(--primary)"
          strokeWidth="2"
          className="motion-safe:animate-pulse"
        />
      )}
      <rect
        x="167"
        y={y}
        width="10"
        height="36"
        rx="4.5"
        fill={active ? "var(--primary)" : "#c4c8d0"}
        stroke={active ? "var(--primary)" : "#686e78"}
        strokeWidth="1.25"
      />
      {glyph === "line" ? (
        <line
          x1="172"
          y1={y + 13}
          x2="172"
          y2={y + 23}
          stroke={active ? "#ffffff" : "#4b5059"}
          strokeWidth="1.4"
          strokeLinecap="round"
        />
      ) : (
        <circle cx="172" cy={y + 18} r="1.8" fill={active ? "#ffffff" : "#4b5059"} />
      )}
    </g>
  );
}

export function La7RouterDiagram({
  selectedHotspot,
  onSelectHotspot,
  bindings,
  interceptPowerButton,
  pulsingHotspot = null,
  lcdPage = 0,
  lcdSleeping = false,
  lcdFeedback = null,
  preview,
}: La7RouterDiagramProps) {
  const radioGroupName = useId();
  const chordActive = selectedHotspot === "chord";

  return (
    <div className="grid grid-cols-1 items-center gap-3 sm:grid-cols-[164px_minmax(0,1fr)]">
      <div className="flex justify-center">
        <div className="relative h-[242px] w-[164px] shrink-0 select-none">
          <svg
            viewBox="0 0 218 320"
            className="h-full w-full"
            role="img"
            aria-label="Linklan LA7-5G hardware diagram showing Power button, Side button, and Dual-button chord"
          >
            <defs>
              <linearGradient id="la7-chassis-metal" x1="0%" y1="0%" x2="100%" y2="100%">
                <stop offset="0%" stopColor="#eceef2" />
                <stop offset="48%" stopColor="#d4d7de" />
                <stop offset="100%" stopColor="#aeb4be" />
              </linearGradient>
              <linearGradient id="la7-bevel-inner" x1="0%" y1="0%" x2="100%" y2="0%">
                <stop offset="0%" stopColor="#b9bec8" />
                <stop offset="50%" stopColor="#f4f5f7" />
                <stop offset="100%" stopColor="#9aa0ab" />
              </linearGradient>
              <linearGradient id="la7-side-edge" x1="0%" y1="0%" x2="0%" y2="100%">
                <stop offset="0%" stopColor="#a0a6b0" />
                <stop offset="50%" stopColor="#7a808b" />
                <stop offset="100%" stopColor="#8d939e" />
              </linearGradient>
            </defs>

            <rect
              x="16"
              y="10"
              width="154"
              height="300"
              rx="50"
              fill="url(#la7-side-edge)"
              stroke="#717680"
              strokeWidth="1"
            />
            <rect
              x="12"
              y="10"
              width="154"
              height="300"
              rx="50"
              fill="url(#la7-chassis-metal)"
              stroke="#949aa4"
              strokeWidth="1"
            />
            <rect
              x="20"
              y="19"
              width="138"
              height="282"
              rx="42"
              fill="url(#la7-bevel-inner)"
              opacity="0.72"
            />
            <rect
              x="27"
              y="27"
              width="124"
              height="266"
              rx="35"
              fill="#0b0d11"
              stroke="#252830"
              strokeWidth="1"
            />

            <MiniLcdContent
              page={lcdPage}
              sleeping={lcdSleeping}
              interceptPowerButton={interceptPowerButton}
              feedback={lcdFeedback}
              preview={preview}
            />

            <text
              x="89"
              y="236"
              textAnchor="middle"
              fill="#d4d7de"
              fontSize="24"
              fontWeight="700"
              letterSpacing="-0.04em"
              opacity="0.88"
            >
              5G
            </text>
            <text x="89" y="254" textAnchor="middle" fill="#8e95a3" fontSize="8" fontWeight="500">
              LA7-5G Pocket Router
            </text>

            <SideButtonPill
              id="power"
              y={72}
              active={selectedHotspot === "power" || chordActive}
              pulse={pulsingHotspot === "power" || pulsingHotspot === "chord"}
              glyph="line"
            />
            <SideButtonPill
              id="side"
              y={126}
              active={selectedHotspot === "side" || chordActive}
              pulse={pulsingHotspot === "side" || pulsingHotspot === "chord"}
              glyph="dot"
            />

            <g data-hotspot="chord">
              <path
                d="M 181 94 H 188 V 140 H 181"
                fill="none"
                stroke={chordActive ? "var(--primary)" : "var(--border)"}
                strokeWidth={chordActive ? "2" : "1.25"}
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            </g>

            <g>
              {LEADER_LINES.map((l) => {
                const active = selectedHotspot === l.id;
                return (
                  <g key={l.id}>
                    <path
                      d={l.d}
                      fill="none"
                      stroke={active ? "var(--primary)" : "var(--border)"}
                      strokeWidth={active ? "2" : "1.25"}
                    />
                    <circle
                      cx={l.cx}
                      cy={l.cy}
                      r="2.5"
                      fill={active ? "var(--primary)" : "var(--muted-foreground)"}
                    />
                  </g>
                );
              })}
            </g>
          </svg>
          {OVERLAY_BUTTONS.map((btn) => (
            <button
              key={btn.id}
              type="button"
              aria-label={btn.label}
              onClick={() => onSelectHotspot(btn.id)}
              className={cn(
                "absolute cursor-pointer rounded-md outline-none focus-visible:ring-2 focus-visible:ring-ring",
                btn.pos,
              )}
            />
          ))}
        </div>
      </div>

      <div role="radiogroup" aria-label="LA7-5G hardware buttons" className="flex flex-col gap-3">
        {CONTROL_HOTSPOTS.map((hotspot) => {
          const isSelected = selectedHotspot === hotspot.id;
          const isStockInactive = hotspot.requiresPowerIntercept && !interceptPowerButton;
          const summary = summarizeHotspot(hotspot.id, bindings, interceptPowerButton);
          return (
            <label
              key={hotspot.id}
              data-hotspot-pill={hotspot.id}
              className={cn(
                "flex min-h-[72px] w-full cursor-pointer flex-col justify-center rounded-lg border px-3.5 py-2.5 text-left transition-[color,background-color,border-color,transform] duration-150 focus-within:ring-2 focus-within:ring-ring active:scale-[0.99]",
                isSelected
                  ? "border-primary bg-accent text-accent-foreground"
                  : "border-border bg-background/60 text-foreground hover:bg-muted/60",
                pulsingHotspot === hotspot.id && "ring-2 ring-primary/50",
              )}
            >
              <input
                type="radio"
                name={radioGroupName}
                value={hotspot.id}
                checked={isSelected}
                onChange={() => onSelectHotspot(hotspot.id)}
                className="sr-only"
              />
              <span className="text-sm font-semibold leading-snug">
                {hotspot.id === "power" ? "Power" : hotspot.id === "side" ? "Side" : "Both (Chord)"}
              </span>
              <span
                className={cn(
                  "mt-1 text-[0.8125rem] leading-snug",
                  isStockInactive
                    ? "text-muted-foreground"
                    : isSelected
                      ? "text-accent-foreground/90"
                      : "text-muted-foreground",
                )}
              >
                {summary}
              </span>
            </label>
          );
        })}
      </div>
    </div>
  );
}
