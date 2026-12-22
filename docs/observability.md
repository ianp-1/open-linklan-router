# OpenTelemetry (OTLP/HTTP) Observability

Open-Linklan supports optional **OTLP/HTTP JSON** export for traces, redacted logs, and periodic metrics across all four surfaces:
- **`apps/api` (`linklan-agent`):** HTTP server spans (`ErrorLogDetail`), redacted `LogRing`, `shim_exec` failures, OTA/reboot lifecycle, metric transition alerts, LA7-5G system logs (`/dev/kmsg`, filtered `logcat`, `supervisor.log`, `tailscaled.log`, boot/rollback summary), and `/proc` `system.*` + cellular/battery/thermal/client gauges to `{endpoint}/v1/{traces,logs,metrics}` via `AndroidDnsResolver`.
- **`apps/web`, `apps/ios`, `apps/lcd`:** Attach W3C `traceparent` headers and batch client spans, crash reports, and error/lifecycle diagnostics to `POST /api/telemetry/ingest` (`apps/ios` also supports an optional HTTPS-only direct OTLP fallback).

## Configuration

External OTLP export is **disabled by default** (`enabled: false`, empty `endpoint: ""`). No telemetry leaves the router unless you explicitly configure an OTLP/HTTP collector (such as Grafana Tempo/Loki/Mimir, Jaeger, OpenTelemetry Collector, or self-hosted observability stacks). Offline `--mock`, `SIM_LA7_STATE_FILE` simulator runs, and Demo Mode stay completely isolated with zero outbound OTLP traffic and skip `/dev/kmsg` and `logcat`.

- **Env / CLI override (takes precedence, sets `env_override: true`):** `LINKLAN_OTLP_ENDPOINT` (`https://...`, or `off`/`false`/`none`/`disabled`), `LINKLAN_OTLP_HEADERS`, `LINKLAN_OTLP_SERVICE_NAME`, or `--otlp-endpoint off`.
- **Runtime config:** **Settings -> System -> Logs & Telemetry** (`/settings/logs`) or `/data/local/linklan-agent/config.toml` `[observability]` (`0600`) via `GET`/`PUT /api/settings/observability` (returns `header_keys`, never raw secrets) and `POST /api/settings/observability/test`.

## LA7-5G System Log Sources (`apps/api`)

All collectors run asynchronously on `current_thread` Tokio (`.max_blocking_threads(4)`, zero permanent `spawn_blocking` threads):
- **Boot context (`sys::boot`):** One-shot `WARN` on non-empty `state/last_rollback_reason` + `INFO` slot/version/kernel summary.
- **`/dev/kmsg` (`sys::kmsg`):** `O_RDONLY | O_NONBLOCK | O_CLOEXEC` (skipped in mock/sim; disabled on `EACCES`/`ENOENT`/`EPERM`). Drains last `24` records on open, up to `40` every `5s`.
- **Filtered `logcat` (`sys::logcat`):** `tokio::process::Command` with `kill_on_drop(true)` (skipped in mock/sim), `-v epoch -b main,system,radio,crash -T 1` (`*:W` + `LinklanLcd:D`, `LinklanBootStub:D`, `OpenLinklan:D`, `hostapd:I`, `dnsmasq:I`, `wificond:I`, `Tethering:I`, `Netd:I`, `AndroidRuntime:E`, `DEBUG:I`), killed immediately on disable, backoff `5s -> 60s`.
- **File tailers:** `supervisor.log` & `tailscaled.log` polled every `5s` via `tokio::fs` (initial tail `16 KB`/`24` lines; tracks inode+offset across rotation; cap `64 KB`/`64` lines/tick).
- **Metric transitions:** Hysteresis alerts for thermal (`cpu >= 80C`/`battery >= 45C`, clear `<= 74C`/`41C`), low battery (`<= 15%`, clear `>= 20%`), poor RSRP (`<= -115 dBm`, clear `>= -108 dBm`).

## Loop Prevention, Redaction & Memory Caps

- **Zero self-logging/tracing loops:** `/api/telemetry/ingest` (`256 KB` cap) and `/api/events` emit no spans; system log collectors drop lines matching `/v1/{logs,traces,metrics}`, the configured collector host, or `chatty  : identical`; `OtelExporter` uses a logless `BinRunner`; iOS `OSLogStore` skips `category == "telemetry"`.
- **W3C correlation:** `otel_trace_middleware` continues incoming `traceparent`, echoes `traceparent` + `x-trace-id`, and populates `ApiError.request_id`.
- **Redaction:** All spans, logs, and sensitive attribute keys pass through `LogRedactor::redact` (tokens, passwords, secrets, cookies, PSKs, Bark/HMAC/SMTP keys, `tskey-*`, `lpa:1$*`, `llk_*`, MACs, phone numbers, IMEI/EID/ICCID/IMSI/MSISDN/15–32 digit IDs).
- **Rate & buffer caps:** System logs capped at `80` / `10s` (coalesced `WARN` on drop); Web/LCD `30` / `10s` (LCD never drops crashes). `apps/api` buffers `512` spans / `1024` logs / `32` metric points (`<= 128` items/POST, `2048`-byte body cap, `5s -> 60s` backoff); Web/iOS `120`/`160`; LCD `60`/`80`.
