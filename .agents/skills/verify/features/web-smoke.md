# Web Smoke Verification

Verifies `apps/web` builds cleanly and renders `/` non-empty at `1280x800` and `390x844` in light/dark modes with zero horizontal overflow, zero external CDN requests, and zero console/page/HTTP errors.

## Sub-features

- `web-build-and-serve`: builds `apps/web/dist` and starts an isolated `vite preview` on an ephemeral `127.0.0.1` port (or targets an existing `--url`).
- `web-responsive-render`: non-empty `#root` and `scrollWidth <= innerWidth + 1` across all 4 viewport/theme combinations.
- `web-offline-hygiene`: zero `console.error`, `pageerror`, `requestfailed`, HTTP `>= 400`, or non-origin HTTP(S) requests.

## How to get to it (user POV)

- Open `/` at desktop (`1280x800`) and mobile (`390x844`) viewports in both light and dark color schemes.

## Driving it with Playwright (`verify-web-e2e.mjs --smoke`)

Preconditions: `bun run --cwd apps/web verify:doctor` reports `ok: true` (and target server is running if `--url` is passed).

- **Preview sweep:** `bun run --cwd apps/web verify:ui` (builds `apps/web/dist`, runs all 4 viewport/theme passes, terminates only its own preview PID, outputs `report.json` + 4 PNGs under `--out` or default `.audit/verify/web-<ts>/`).
- **Live `:9090` sweep:** `node .agents/skills/verify/scripts/verify-web-e2e.mjs --smoke --url http://127.0.0.1:9090`.
- **Inspect evidence:** Verify `report.json` (`ok: true`, empty error arrays) and visually inspect all 4 PNGs.

## Gotchas

- `vite preview` serves stateful `/api/*` and `/api/events` directly from `contracts/fixtures/` in `apps/web/vite.config.ts`.
- `--smoke` runs all 4 viewport/theme passes in parallel using `?theme=light` / `?theme=dark`.
