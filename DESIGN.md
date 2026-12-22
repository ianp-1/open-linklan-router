---
name: open-linklan
description: Calm local 5G router console uniting Ubiquiti UniFi telemetry clarity, GL.iNet hardware simplicity, and iOS 27 Liquid Glass.
colors:
  porcelain-ground: "#f5f5f7"
  slate-rail: "#eeeef0"
  card-surface: "#ffffff"
  hairline-border: "#e4e4e7"
  ink-primary: "#18181b"
  ink-muted: "#636366"
  cobalt-action: "#0066cc"
  cobalt-bright: "#007aff"
  switch-on: "#248a3d"
  sky-download: "#0284c7"
  sky-download-text: "#0369a1"
  violet-upload: "#6d28d9"
  violet-upload-text: "#5b21b6"
  emerald-healthy: "#15803d"
  emerald-soft: "#eaf7ee"
  amber-caution: "#a15207"
  amber-soft: "#fef4e5"
  crimson-danger: "#b91c1c"
  crimson-soft: "#fdecec"
  dark-ground: "#0e0e10"
  dark-rail: "#151517"
  dark-surface: "#1c1c1e"
  dark-border: "#2e2e32"
  dark-ink: "#f5f5f7"
  dark-muted: "#98989d"
  dark-cobalt: "#0a84ff"
  dark-switch-on: "#30d158"
  dark-sky: "#32ade6"
  dark-violet: "#9e77ed"
typography:
  page-title:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI Variable Text\", \"Segoe UI\", system-ui, sans-serif"
    fontSize: "1.5rem"
    fontWeight: 600
    lineHeight: 1.25
    letterSpacing: "-0.02em"
  section-heading:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI Variable Text\", \"Segoe UI\", system-ui, sans-serif"
    fontSize: "1rem"
    fontWeight: 600
    lineHeight: 1.35
    letterSpacing: "-0.01em"
  metric-hero:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI Variable Text\", \"Segoe UI\", system-ui, sans-serif"
    fontSize: "1.75rem"
    fontWeight: 600
    lineHeight: 1.15
    letterSpacing: "-0.02em"
    fontFeature: "\"tnum\""
  body:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI Variable Text\", \"Segoe UI\", system-ui, sans-serif"
    fontSize: "0.875rem"
    fontWeight: 400
    lineHeight: 1.5
  label:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI Variable Text\", \"Segoe UI\", system-ui, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 500
    lineHeight: 1.35
  mono-data:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"SF Pro Text\", \"SF Pro Display\", \"Segoe UI Variable Text\", \"Segoe UI\", system-ui, sans-serif"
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
    backgroundColor: "#ebf3fc"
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
Name: open-linklan
Colors: primary: cobalt-action #0066cc; secondary: sky-download #0284c7; neutral: porcelain-ground #f5f5f7; semantic: emerald-healthy #15803d (+23 more in the sidecar)
Fonts: -apple-system (page-title, section-heading, metric-hero, body, label, mono-data with tnum)
Type sizes: page-title 1.5rem, section-heading 1rem, metric-hero 1.75rem, body 0.875rem, label 0.8125rem, mono-data 0.8125rem
Spacing: xs 4px, sm 8px, md 16px, lg 24px, rail 236px
Radius: sm 8px, md 10px, lg 12px, xl 16px, pill 9999px
North Star: "The Calm Field Console"
Rules:
- The Dual-Direction Telemetry Rule. Always encode Download rates and curves in Sky Blue and Upload rates and curves in Electric Violet across both Web and iOS charts, client rows, and traffic breakdowns so operators parse direction at a glance without reading units twice.
- The Restrained Status Rule. Reserve Emerald, Amber, and Crimson strictly for real link, thermal, and safety states paired with text labels; never paint decorative badges or dark-mode neon backdrops in status hues.
- The 13px Floor Rule. Root `html` stays `16px` and `body` stays `14px`; no rendered label, table caption, badge, or mobile tab glyph text may drop below `0.8125rem` (`13px`).
- The Single Elevation Rule. Never nest a bordered or shaded card container inside another `<Card>`, and never emit colored neon shadows or radial spotlight halos behind frames or cards; separate inner rows strictly with whitespace, `<Separator />`, or hairline `divide-y` divi...
Elevation:
- iOS Liquid Glass Light: 0 8px 24px oklch(0.208 0.042 265.755 / 0.10), inset 0 1px 0 oklch(1 0 0 / 0.94)
- iOS Liquid Glass Dark: 0 10px 28px oklch(0 0 0 / 0.34), inset 0 1px 0 oklch(1 0 0 / 0.16)
- Dynamic Island: 0 8px 22px oklch(0 0 0 / 0.24), inset 0 1px 0 oklch(1 0 0 / 0.14)
Don't:
- Don't add oversized multi-column switch/toggle button grids to `Dashboard` or iOS Home.
- Don't restore `Power` as a sixth top-level navigation item.
- Don't nest bordered or shaded cards inside `<Card>` containers, or draw `outline`/`box-shadow` card rings on the outer iOS phone frame.
- Don't add pre-heading eyebrow kickers, emojis, external CDN links, or dark-mode colored neon glows; keep UI copy concise and plain.
Do:
- Do keep navigation grouped into the 5 packet-flow sections (`Dashboard`, `Internet`, `Network`, `Services`, `Settings`) with `Settings` organized into `Device`, `Access`, and `System` groups (`Battery & Thermals` under `Settings -> Device`).
- (+4 more)
Components (8): Buttons (`button-primary`, `button-outline`), Dual-Color Telemetry Chart, Guarded Destructive `AlertDialog, Primary Button, Outline Button, Navigation Rail Item, Compact Shortcut Tile, Settings Menu Row
Map: apps/web/
Full: .impeccable/design-full.md (read a section when you need its detail)
