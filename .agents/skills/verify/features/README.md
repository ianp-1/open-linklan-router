# `open-linklan` Verification Feature Map

Index of user-facing verification recipes for `open-linklan`. Run preflight, launch, and proof/cleanup rules from [../SKILL.md](../SKILL.md), then follow the matching feature recipe below.

> **Preview vs. Live `:9090`:** `vite preview` serves stateful `/api/*` and `/api/events` SSE from `contracts/fixtures/` inside `apps/web/vite.config.ts` preview middleware (never drive a user-started `:5173` dev server). Pass `--url http://127.0.0.1:9090` to verify live `tools/sim-la7`.

## Feature Entry Contract

Each feature file starts with an H1 title and one intro paragraph, followed by exactly four H2 sections in order: `Sub-features`, `How to get to it (user POV)`, `Driving it with <harness>`, and `Gotchas`.

## Features

- [Web Smoke](./web-smoke.md) — build/serve, `1280x800` & `390x844` light/dark render, overflow, and offline/console/HTTP error gates.
- [Web Dashboard, Auth & SSE](./web-dashboard.md) — `/`, Argon2id auth & 401 re-auth modal, direct `EventSource` freshness, 120-sample charts, `-120..-70` dBm gauge.
- [Web Internet (Cellular, Multi-WAN & SMS)](./web-cellular.md) — `/internet/{esim,radio,wan,sms,at}` + legacy `/cellular/*`, `/services/wan` redirects.
- [Web Network & Services](./web-clients-services.md) — `/network/{clients,wifi,topology,traffic}` and `/services/{vpn,dns,automation,plugins}` + legacy redirects.
- [Web Settings](./web-settings.md) — Device (`/settings/{general,battery,hardware}`), Access (`/settings/security`), System (`/settings/{updates,cleanup,tools,logs}`) + legacy redirects.
- [iOS Companion](./ios-companion.md) — macOS `xcodebuild test`, `verify-ios-sim.sh`, `-demo` & `-sim-url` launches, 5-tab traversal, light/dark captures.
