# Web Dashboard, Auth & SSE Verification

Verifies `/`, `AuthDialog` setup/login/401 re-auth flows, direct `EventSource` SSE freshness banners, 120-sample throughput/RF charts, and the `-120..-70` dBm 4-tier signal gauge.

## Sub-features

- `dashboard-auth-session`: `AuthDialog` (`setup`, `login`, form-preserving `reauth` on `401`) with `Remember me` switch (off = ephemeral cookie; on = 30-day persistent cookie).
- `dashboard-freshness-sse`: `TopHeader`/`FreshnessBanner` `Live`, `Stale (>5s)`, `Restarting`, and `Offline` badges from direct `EventSource` heartbeats and `ota.trial_active`.
- `dashboard-carrier-signal`: `Router & Carrier Health` (`RouterDeviceGraphic` OLED state, active WAN pill -> `/internet/wan`, WAN IP, 4-tier `SignalSpectrumGauge`).
- `dashboard-charts-topology`: `Live Throughput & Signal` (`Throughput`/`RF Signal` switcher, 120-sample ring), `Battery & Thermal Health` (-> `/settings/battery`), 4 quick shortcuts (`eSIM`, `Wi-Fi`, `VPN`, `Multi-WAN`), and `Connected Clients` summary (`--` for `usb-rndis` -> `/network/clients`).

## How to get to it (user POV)

- Open `/` in `vite preview` or live `:9090`. Use desktop sidebar (`1280x800`), mobile 5-tab bar (`aria-label="Mobile sections"`) / `Open navigation menu` drawer (`390x844`), and `Sign Out` footer button.

## Driving it with Playwright (`verify-web-e2e.mjs`)

- Run `bun run --cwd apps/web verify:ui` for `/` smoke or `bun run --cwd apps/web verify:e2e -- --demo --no-build` to switch `Throughput`/`RF Signal`, verify `Live` badge, and exercise Sign Out / Sign In.
- Against live `tools/sim-la7`, verify `AuthDialog` sign-in and `401` re-auth preserves unsaved inputs.

## Gotchas

- `vite preview` serves stateful `/api/*` and `/api/events` directly in `apps/web/vite.config.ts` (no bundled `?demo=1` fixture adapter).
- Telemetry counters set `aria-live="off"` to prevent 1 Hz screen-reader spam; assert `.tabular-nums` text or chart SVG updates instead.
