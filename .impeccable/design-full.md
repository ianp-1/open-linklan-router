---
name: open-linklan
description: Calm local 5G router console uniting Ubiquiti UniFi telemetry clarity, GL.iNet hardware simplicity, and iOS 27 Liquid Glass.
colors:
  porcelain-ground: "oklch(0.976 0.005 255)"
  slate-rail: "oklch(0.958 0.009 253)"
  card-surface: "oklch(1 0 0)"
  hairline-border: "oklch(0.910 0.013 254)"
  ink-primary: "oklch(0.208 0.042 265.755)"
  ink-muted: "oklch(0.446 0.043 257.281)"
  cobalt-action: "oklch(0.493 0.205 258.5)"
  cobalt-bright: "oklch(0.578 0.228 258.5)"
  sky-download: "#0284c7"
  sky-download-text: "#0369a1"
  violet-upload: "#7c3aed"
  violet-upload-text: "#6d28d9"
  emerald-healthy: "#166534"
  emerald-soft: "#e8f7ed"
  amber-caution: "#9a3412"
  amber-soft: "#fef3c7"
  crimson-danger: "#b91c1c"
  crimson-soft: "#fee2e2"
  dark-ground: "oklch(0.168 0.019 258)"
  dark-rail: "oklch(0.186 0.022 258)"
  dark-surface: "oklch(0.210 0.025 258)"
  dark-border: "oklch(0.290 0.028 258)"
  dark-ink: "oklch(0.968 0.007 247.896)"
  dark-muted: "oklch(0.704 0.040 256.788)"
  dark-cobalt: "oklch(0.546 0.215 262.881)"
  dark-sky: "#38bdf8"
  dark-violet: "#a78bfa"
typography:
  page-title:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI\", system-ui, sans-serif"
    fontSize: "1.5rem"
    fontWeight: 600
    lineHeight: 1.25
    letterSpacing: "-0.02em"
  section-heading:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI\", system-ui, sans-serif"
    fontSize: "1rem"
    fontWeight: 600
    lineHeight: 1.35
    letterSpacing: "-0.01em"
  metric-hero:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI\", system-ui, sans-serif"
    fontSize: "1.75rem"
    fontWeight: 600
    lineHeight: 1.15
    letterSpacing: "-0.02em"
    fontFeature: "\"tnum\""
  body:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI\", system-ui, sans-serif"
    fontSize: "0.875rem"
    fontWeight: 400
    lineHeight: 1.5
  label:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI\", system-ui, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 500
    lineHeight: 1.35
  mono-data:
    fontFamily: "ui-monospace, \"SF Mono\", \"Cascadia Mono\", \"Consolas\", monospace"
    fontSize: "0.8125rem"
    fontWeight: 500
    lineHeight: 1.4
    fontFeature: "\"tnum\""
rounded:
  sm: "8px"
  md: "10px"
  lg: "12px"
  xl: "16px"
  pill: "9999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "16px"
  lg: "24px"
  rail: "236px"
components:
  button-primary:
    backgroundColor: "{colors.cobalt-action}"
    textColor: "{colors.card-surface}"
    typography: "{typography.label}"
    rounded: "{rounded.sm}"
    padding: "8px 16px"
    height: "36px"
  button-outline:
    backgroundColor: "{colors.card-surface}"
    textColor: "{colors.ink-primary}"
    typography: "{typography.label}"
    rounded: "{rounded.sm}"
    padding: "8px 14px"
    height: "36px"
  nav-item-active:
    backgroundColor: "oklch(0.946 0.022 256)"
    textColor: "{colors.cobalt-action}"
    typography: "{typography.label}"
    rounded: "{rounded.md}"
    padding: "10px 12px"
    height: "40px"
  card-panel:
    backgroundColor: "{colors.card-surface}"
    textColor: "{colors.ink-primary}"
    rounded: "{rounded.lg}"
    padding: "20px"
  shortcut-tile:
    backgroundColor: "{colors.porcelain-ground}"
    textColor: "{colors.ink-primary}"
    typography: "{typography.label}"
    rounded: "{rounded.lg}"
    padding: "12px 8px"
  status-pill-good:
    backgroundColor: "{colors.emerald-soft}"
    textColor: "{colors.emerald-healthy}"
    typography: "{typography.label}"
    rounded: "{rounded.pill}"
    padding: "4px 10px"
  ios-glass-tab-capsule:
    backgroundColor: "oklch(1 0 0 / 0.90)"
    textColor: "{colors.cobalt-action}"
    rounded: "{rounded.pill}"
    padding: "6px"
    height: "56px"
---

# Design System: open-linklan

## Overview
**Creative North Star: "The Calm Field Console"**

open-linklan pairs Ubiquiti UniFi signal clarity with GL.iNet portable router simplicity and native iOS 27 Liquid Glass materials. Rather than overwhelming travelers with a cockpit of raw AT registers or oversized home-screen toggle buttons, the interface opens directly into live hardware truth: sculpted router visuals, dual-color throughput waveforms, a continuous 5G signal spectrum gauge, a 24-segment carrier health bar, and compact shortcuts that jump directly to deeper controls.

Both platforms share one quiet five-section packet-flow architecture across Web and iOS (`Dashboard`, `Internet`, `Network`, `Services`, `Settings`), with `Settings` organized into three labeled groups (`Device`, `Access`, `System`). Destructive or hardware-suspending options (such as Airplane Mode, Reboot, eSIM deletion, LinksField BLE, or Front LCD suspension) stay inside dedicated menus behind explicit confirmations rather than crowding the landing screen.

Rejected directions intentionally excluded from this system: oversized square button walls on Home, treating `Power` as a top-level destination instead of a focused `Settings` sub-menu, nested bordered boxes inside cards, eyebrow kickers above section titles, sub-13px labels, external network font/icon calls, and dark-mode neon radial glows.

**Key Characteristics:**
- Shared 5-section packet-flow IA (`Dashboard`, `Internet`, `Network`, `Services`, `Settings`) with segmented sub-menus, three-group `Settings` (`Device`, `Access`, `System`), and push detail views.
- Calm porcelain light surfaces paired with an obsidian-slate dark theme at full WCAG AA contrast (`>= 4.5:1`).
- Purposeful multi-hue telemetry distinguishing Sky Blue download streams from Electric Violet upload streams and Emerald health indicators.
- Native offline-first system typography with `tabular-nums` alignment on every live rate, temperature, dBm reading, and identifier.
- Restraint in chrome: flat hairline card separation on desktop and translucent floating iOS 27 Liquid Glass pills and 5-icon capsule on mobile.

## Colors
The color system pairs cool neutral daylight porcelain and dark obsidian-slate structural layers with disciplined Ubiquiti cobalt accents and strict directional telemetry hues.

### Primary
- **Cobalt Action** (`oklch(0.493 0.205 258.5)` light / `oklch(0.546 0.215 262.881)` dark): Primary CTA buttons, active rail selections, active switches, and charge-cap sliders.
- **Cobalt Bright** (`oklch(0.578 0.228 258.5)` light / `oklch(0.623 0.214 259.815)` dark): Focus rings, switch active accents, and high-visibility interactive strokes.

### Secondary
- **Sky Download** (`#0284c7` / text `#0369a1` light; `#38bdf8` / text `#7dd3fc` dark): Reserved exclusively for downstream throughput curves, download arrows, and protocol download totals.
- **Violet Upload** (`#7c3aed` / text `#6d28d9` light; `#a78bfa` / text `#c4b5fd` dark): Reserved exclusively for upstream throughput curves, upload arrows, and protocol upload totals.
- **Emerald Healthy / Amber Caution / Crimson Danger** (`#166534` on `#e8f7ed`, `#9a3412` on `#fef3c7`, `#b91c1c` on `#fee2e2` in light; `#4ade80` on `#0d2b1d`, `#fbbf24` on `#2e2108`, `#f87171` on `#331414` in dark): Used strictly for genuine RF state, 24-segment Carrier Health, thermal zones, and destructive confirmation actions.

### Neutral
- **Porcelain Ground** (`oklch(0.976 0.005 255)`): Primary light canvas providing daylight legibility without glare.
- **Slate Rail** (`oklch(0.958 0.009 253)`): Calm desktop sidebar surface distinguishing navigation from elevated cards (`oklch(1 0 0)`).
- **Ink Primary & Ink Muted** (`oklch(0.208 0.042 265.755)` primary ink and `oklch(0.446 0.043 257.281)` secondary labels over `#ffffff` / `oklch(0.976 0.005 255)` with `1px` `oklch(0.910 0.013 254)` hairlines).

### Dark Mode Palette
- **Obsidian Slate Surfaces** (`oklch(0.168 0.019 258)` ground, `oklch(0.186 0.022 258)` rail, `oklch(0.210 0.025 258)` elevated cards, `oklch(0.290 0.028 258)` borders, `oklch(0.968 0.007 247.896)` ink, `oklch(0.704 0.040 256.788)` muted text).

### Named Rules
**The Dual-Direction Telemetry Rule.** Always encode Download rates and curves in Sky Blue and Upload rates and curves in Electric Violet across both Web and iOS charts, client rows, and traffic breakdowns so operators parse direction at a glance without reading units twice.

**The Restrained Status Rule.** Reserve Emerald, Amber, and Crimson strictly for real link, thermal, and safety states paired with text labels; never paint decorative badges or dark-mode neon backdrops in status hues.

## Typography
**Display / Body / Label-Mono Fonts:** Native system sans (`-apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", "Segoe UI", system-ui, sans-serif`) paired with system monospace (`ui-monospace, "SF Mono", "Cascadia Mono", "Consolas", monospace`) for AT commands, LAN/Tailscale IPs, synthetic EIDs, and kernel sysfs thermal paths. Zero remote font fetches occur at runtime.

### Hierarchy
- **Page Title** (600 weight, `1.5rem` / `24px`, `1.25` line-height, `-0.02em` tracking): Single-line section `<h1>` in `TopHeader` and large iOS title.
- **Section Heading** (600 weight, `1rem` / `16px`, `1.35` line-height, `-0.01em` tracking): Card titles (`Router & Carrier Health`, `Live Throughput & Signal`, `Connected Clients`).
- **Metric Hero** (600 weight, `1.75rem` / `28px`, `1.15` line-height, `tnum`): Primary live Down/Up throughput callouts (`148.4 Mbps`, `32.1 Mbps`).
- **Body** (400 weight, `0.875rem` / `14px`, `1.5` line-height): Standard descriptions, settings copy, and table cells (`html` base locked to `16px`).
- **Label** (500 weight, `0.8125rem` / `13px`, `1.35` line-height): Compact captions, axis ticks, and sub-control labels.
- **Mono Data** (500 weight, `0.8125rem` / `13px`, `1.4` line-height, `tnum`): IPv4/Tailscale addresses, EIDs, sysfs nodes (`mtktsbtsnrpa`), and AT payloads.

### Named Rules
**The 13px Floor Rule.** Root `html` stays `16px` and `body` stays `14px`; no rendered label, table caption, badge, or mobile tab glyph text may drop below `0.8125rem` (`13px`).

## Layout
Desktop Web pairs a fixed `236px` left navigation rail (collapsing into an accessible slide-over drawer below `1024px`) with a single-line production utility bar (`LA7-5G` status, Light/Dark toggle, and `Ctrl+K` / `Cmd+K` Command Palette) and responsive content cards spaced at `16px` (`1rem`) and `24px` (`1.5rem`). `Settings` adopts a dedicated two-column master-detail layout (`240px` menu list grouped under `Device`, `Access`, and `System` alongside a single focused pane).

Mobile iOS (`390x844` frame with `viewport-fit=cover` safe-area clearance and `pb-24` bottom scroll room) replaces the sidebar with top floating Liquid Glass router/status pills (`44px` tall), compact `13px` summary chips, grouped inset list sections (`divide-y` with `1px` hairlines), push navigation into Client Detail and Settings sub-screens anchored by a circular floating `<` glass back pill, and a bottom 5-icon floating Liquid Glass capsule with `>= 44x44px` touch targets.

## Elevation & Depth
Web cards use flat tonal layering (`porcelain-ground` canvas -> `slate-rail` navigation -> `card-surface` elevated panels) with `1px` structural hairline borders instead of heavy drop shadows. Elevated depth shadows are reserved exclusively for floating iOS 27 Liquid Glass pills, the bottom 5-icon capsule, Dynamic Island, and modal dialogs.

**Shadow Vocabulary:**
- **iOS Liquid Glass Light** (`0 8px 24px oklch(0.208 0.042 265.755 / 0.10), inset 0 1px 0 oklch(1 0 0 / 0.94)`): Floating top/bottom frosted capsules over scrolling content.
- **iOS Liquid Glass Dark** (`0 10px 28px oklch(0 0 0 / 0.34), inset 0 1px 0 oklch(1 0 0 / 0.16)`): Dark frosted glass separation with crisp neutral specular top rim.
- **Dynamic Island** (`0 8px 22px oklch(0 0 0 / 0.24), inset 0 1px 0 oklch(1 0 0 / 0.14)`): Compact telemetry pill anchored centered at top edge.

**The Single Elevation Rule.** Never nest a bordered or shaded card container inside another `<Card>`, and never emit colored neon shadows or radial spotlight halos behind frames or cards; separate inner rows strictly with whitespace, `<Separator />`, or hairline `divide-y` dividers.

## Shapes
Structural cards use gently rounded corners (`12px` radius via `--radius: 0.75rem`), while inner controls, inputs, and compact shortcut tiles step down proportionally (`8px` to `10px`) to preserve concentric nesting. Status badges, iOS floating capsules, Dynamic Island, Client/Settings segmented pills, and spectrum gauges use full pill radii (`9999px`). Visual telemetry (router isometric SVG, 24-segment health bars, spectrum gauge pin, radial battery cap ring, and geometric SoftAP QR grid) renders cleanly via deterministic vector primitives.

## Components
- **Buttons (`button-primary`, `button-outline`):** `8px` radius, `36px` standard Web height (`>= 44px` min target on iOS), `160ms ease-out` transitions on background/border/color only, `focus-visible` `ring-ring` outline.
- **Hardware & Carrier Health Card:** Combines sculpted matte-white/obsidian `LA7-5G` SVG (showing active front LCD UI vs `cn.kte.mifi` OLED state, dimming only on `airplaneMode` or LCD sleep/stealth), `5G NR SA Connected` badge, Sky Blue `↓` / Violet `↑` throughput readout, 24-segment emerald Carrier Health bar, and continuous red-amber-green Signal Spectrum Gauge pinned at live RSRP (`-84 dBm · Strong`).
- **Dual-Color Telemetry Chart:** Interactive scrubbable SVG area/line plot with Sky Blue download fill (`--chart-dl`), Violet upload line (`--chart-ul`), dashed vertical dynamic `eventMarker` annotation from telemetry, and flat `Throughput | RF Signal` switcher.
- **Compact 5-Tile Shortcuts Strip:** Single horizontal row (`grid-cols-3 sm:grid-cols-5` on Web, 5-across on iOS) linking to `Topology`, `eSIM`, `Wi-Fi`, `VPN`, and `Battery` alongside two concise drill-down rows (`Battery Care` and `5G NR PA`).
- **Segmented Sub-Menu Tabs & Client Detail:** Outlined `bg-card border` sub-tab bar outside cards (`Cellular & SIM | Bands & RF | Multi-WAN | SMS | AT Console`, `Clients | Wi-Fi AP | Topology | Traffic & QoS`, `VPN | DNS & Firewall | Automation | Plugins`), `Settings` grouped under `Device`, `Access`, and `System`, plus push Client Detail panel with per-client traffic chart and Pause control.
- **iOS 27 Floating 5-Icon Liquid Glass Capsule:** Translucent `backdrop-filter: blur(24px) saturate(180%)` pill bar with 5 icon triggers (`Dashboard`, `Internet`, `Network`, `Services`, `Settings`), soft tactile active lens pill, `aria-label`, and `@media (prefers-reduced-transparency: reduce)` solid card fallback.
- **Guarded Destructive `AlertDialog`:** Interrupts only irreversible or hardware-suspending actions (`Airplane Mode`, `LinksField BLE`, `Front LCD`, eSIM profile delete, Reboot Router).

## Do's and Don'ts
### Do:
- **Do** keep navigation grouped into the 5 packet-flow sections (`Dashboard`, `Internet`, `Network`, `Services`, `Settings`) with `Settings` organized into `Device`, `Access`, and `System` groups (`Battery & Thermals` under `Settings -> Device`).
- **Do** pair Sky Blue (`--chart-dl`) exclusively with Download metrics and Electric Violet (`--chart-ul`) exclusively with Upload metrics.
- **Do** maintain at least `13px` (`0.8125rem`) computed font size and `4.5:1` WCAG AA text contrast across both Light (`:root`) and Dark (`.dark`) themes.
- **Do** preserve `44x44px` minimum hit targets, `prefers-reduced-transparency` fallbacks on iOS glass chrome, and `prefers-reduced-motion` zero-duration overrides.
- **Do** keep all web UI assets, icons (`lucide-react`), and scripts 100% offline with synthetic non-PII placeholders only.

### Don't:
- **Don't** add oversized multi-column switch/toggle button grids to `Dashboard` or iOS Home.
- **Don't** restore `Power` as a sixth top-level navigation item.
- **Don't** nest bordered or shaded cards inside `<Card>` containers, or draw `outline`/`box-shadow` card rings on the outer iOS phone frame.
- **Don't** add pre-heading eyebrow kickers, emojis, external CDN links, or dark-mode colored neon glows; keep UI copy concise and plain.
