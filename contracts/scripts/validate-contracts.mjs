#!/usr/bin/env node
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  HTTP_METHODS,
  RFC3339_FRAC_RE,
  checkAllRefs,
  checkExactKeys,
  checkThermalConsistency,
  collectReachableSchemas,
  createSchemaValidator,
  resolveRef,
  scanDisallowed,
  signalQualityFor,
} from "./validate-helpers.mjs";

const CONTRACTS_DIR = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const OPENAPI_PATH = join(CONTRACTS_DIR, "openapi.json");
const COVERAGE_ALLOWLIST_PATH = join(CONTRACTS_DIR, "coverage-allowlist.json");
const FIXTURES_DIR = join(CONTRACTS_DIR, "fixtures");
const SSE_DIR = join(FIXTURES_DIR, "sse");

const FIXTURE_SCHEMAS = {
  "bootstrap.json": "BootstrapSnapshot",
  "status.json": "RouterStatus",
  "telemetry-history.json": "TelemetryHistory",
  "health.json": "HealthStatus",
  "diagnostics-bundle.json": "DiagnosticsBundle",
  "auth-tokens.json": "AuthTokenListResponse",
  "esim-euicc.json": "EuiccInfo",
  "esim-notifications.json": "EsimNotificationsResponse",
  "modem-sim-slot.json": "SimSlotStatus",
  "modem-bands.json": "ModemBandsState",
  "modem-apns.json": "ApnListResponse",
  "modem-plmn-scan.json": "PlmnScanResponse",
  "modem-at.json": "AtCommandResponse",
  "modem-rf-diagnostics.json": "RfDiagnosticsResponse",
  "modem-rf-auto.json": "RfAutoResponse",
  "sms-threads.json": "SmsThreadsResponse",
  "sms-forwarding.json": "SmsForwardingConfig",
  "clients.json": "ClientsResponse",
  "wifi-softap.json": "SoftApConfig",
  "services-tailscale.json": "TailscaleStatus",
  "services-doh.json": "DohStatus",
  "traffic.json": "TrafficSummary",
  "services-scheduler.json": "SchedulerConfig",
  "power-charging.json": "PowerChargingStatus",
  "power-hardware.json": "PowerHardwareResponse",
  "power-thermal-governor.json": "ThermalGovernorResponse",
  "power-thermals.json": "PowerThermalsStatus",
  "power-leds.json": "PowerLedsStatus",
  "system-debloat.json": "DebloatStatus",
  "ota-status.json": "OtaStatus",
  "lcd-settings.json": "LcdSettings",
  "controls.json": "ControlsState",
  "observability.json": "ObservabilityStatus",
  "wan.json": "WanStatus",
  "wan-wifi-scan.json": "WifiWanScanResponse",
  "wan-wifi-profiles.json": "WifiWanProfilesResponse",
  "plugins.json": "PluginsListResponse",
  "vpn.json": "VpnListResponse",
  "diagnostics-net.json": "NetDiagnosticsResponse",
  "esim-auto-policy.json": "AutoSimPolicyResponse",
  "esim-metadata.json": "EsimMetadataListResponse",
  "config-profiles.json": "ConfigProfilesResponse",
  "services-alerts.json": "RouterAlertsResponse",
  "services-push-vapid-key.json": "WebPushVapidKeyResponse",
  "services-push-subscriptions.json": "WebPushSubscriptionsResponse",
  "diagnostics-speedtest.json": "SpeedtestResponse",
};

const SMS_SINK_FLAGS = [
  ["bark_enabled", "bark", "enabled"],
  ["bark_time_sensitive", "bark", "time_sensitive"],
  ["ntfy_enabled", "ntfy", "enabled"],
  ["webhook_enabled", "webhook", "enabled"],
  ["smtp_enabled", "smtp", "enabled"],
  ["sms_to_sms_enabled", "sms_to_sms", "enabled"],
  ["apns_enabled", "apns", "enabled"],
  ["apns_paid_team_opted_in", "apns", "paid_team_opted_in"],
  ["web_push_enabled", "web_push", "enabled"],
];

const ES10B_STEPS = [
  ["authenticate_server", "Es10bAuthenticateServerRequest", "Es10bAuthenticateServerResponse"],
  ["prepare_download", "Es10bPrepareDownloadRequest", "Es10bPrepareDownloadResponse"],
  ["load_bpp", "Es10bLoadBppRequest", "Es10bLoadBppResponse"],
  ["cancel", "Es10bCancelRequest", "Es10bCancelResponse"],
];

const UNKNOWN_ENUM_CHECKS = [
  ["signal_quality", "SignalQuality"],
  ["stock_lcd_mode", "StockLcdMode"],
  ["esim_profile_state", "EsimProfileState"],
  ["esim_profile_class", "EsimProfileClass"],
  ["esim_download_phase", "EsimDownloadPhase"],
  ["client_connection", "ClientConnection"],
  ["client_category", "ClientCategory"],
  ["ota_trial_status", "OtaTrialStatus"],
  ["thermal_severity", "ThermalSeverity"],
  ["sms_delivery_status", "SmsDeliveryStatus"],
  ["nr_mode", "NrMode"],
  ["doh_provider", "DohProvider"],
  ["tailscale_state", "TailscaleState"],
];

const OP_CONTRACTS = {
  "GET /api/events": { sse: true },
  "POST /api/esim/download": { header: "Idempotency-Key", has409: true, idempotent: false },
  "POST /api/sms": { header: "X-Idempotency-Key", idempotent: false },
  "POST /api/auth/setup": { idempotent: false },
  "POST /api/auth/tokens": { idempotent: false },
  "POST /api/system/reboot": { idempotent: false },
  "DELETE /api/esim/profiles/{iccid}": { idempotent: false },
  "POST /api/esim/es10b/load-bpp": { idempotent: false },
  "POST /api/modem/reset": { idempotent: false },
  "POST /api/modem/at": { idempotent: false },
  "POST /api/modem/rf-auto/sweep": { has409: true, idempotent: false },
  "DELETE /api/modem/rf-auto/map": { idempotent: false },
  "POST /api/ota/apply": { idempotent: false },
  "POST /api/ota/rollback": { idempotent: false },
  "POST /api/wan/wifi/scan": { has409: true },
  "POST /api/wan/wifi/connect": { has409: true, idempotent: false },
  "POST /api/plugins": { idempotent: false },
  "DELETE /api/plugins/{id}": { idempotent: false },
  "POST /api/controls/simulate": { idempotent: false },
};

const SSE_VARIANTS = ["Telemetry", "Power", "Clients", "EsimProgress", "SmsReceived", "OtaState", "LcdSettings", "WanState", "ControlsEvent", "RouterAlert"];

const errors = [];
const fail = (msg) => errors.push(msg);
const spec = JSON.parse(readFileSync(OPENAPI_PATH, "utf8"));
const validateSchema = createSchemaValidator(spec);

const isNullable = (s, t) => Array.isArray(s?.type) && s.type.length === 2 && s.type.includes(t) && s.type.includes("null");

function checkOtaInvariant(label, data) {
  if (data?.trial_status === "running" && (!data.trial_slot || data.trial_slot === data.active_slot)) {
    fail(`${label}: running trial must keep active_slot != trial_slot (active=${data.active_slot}, trial=${data.trial_slot})`);
  }
}

function checkOpenApi() {
  if (spec.openapi !== "3.1.0") fail(`openapi version must be 3.1.0, got ${spec.openapi}`);
  scanDisallowed(spec, "openapi.json", fail);
  checkAllRefs(spec, spec, fail);

  for (const name of ["cookieAuth", "bearerAuth", "loopbackToken"]) {
    if (!spec.components?.securitySchemes?.[name]) fail(`Missing securityScheme '${name}'`);
  }
  if (!spec.components?.schemas?.ApiError) fail("Missing components.schemas.ApiError");

  const mapping = spec.components?.schemas?.SseEvent?.discriminator?.mapping ?? {};
  for (const v of SSE_VARIANTS) {
    if (!mapping[v]) fail(`SseEvent discriminator missing variant '${v}'`);
  }

  const sq = spec.components?.schemas?.SignalQuality;
  if (!sq?.["x-thresholds"] || sq.enum?.join(",") !== "strong,good,fair,weak") {
    fail("SignalQuality must define 4-tier enum and x-thresholds");
  }
  const therm = spec.components?.schemas?.PowerThermalsStatus?.["x-thresholds"];
  if (typeof therm?.elevated_c !== "number" || typeof therm?.hot_c !== "number") {
    fail("PowerThermalsStatus missing x-thresholds elevated_c/hot_c");
  }

  const sinks = spec.components?.schemas?.SmsForwardingSinks?.properties;
  const reqProps = spec.components?.schemas?.SmsForwardingUpdateRequest?.properties;
  if (!sinks || !reqProps) {
    fail("Missing SmsForwardingSinks or SmsForwardingUpdateRequest properties");
  } else {
    for (const [reqKey, sinkKey, sinkProp] of SMS_SINK_FLAGS) {
      const sinkSchema = sinks[sinkKey]?.$ref ? resolveRef(spec, sinks[sinkKey].$ref) : sinks[sinkKey];
      if (sinkSchema?.properties?.[sinkProp]?.type !== "boolean") {
        fail(`SmsForwardingSinks.${sinkKey}.${sinkProp} must be boolean`);
      }
      if (!isNullable(reqProps[reqKey], "boolean")) {
        fail(`SmsForwardingUpdateRequest.${reqKey} must be ["boolean", "null"]`);
      }
    }
    const sp = sinks.smtp?.properties?.port;
    const rp = reqProps.smtp_port;
    if (!isNullable(rp, "integer") || rp?.minimum !== sp?.minimum || rp?.maximum !== sp?.maximum) {
      fail("SmsForwardingUpdateRequest.smtp_port must match SmsForwardingSinks.smtp.port (1..65535)");
    }
  }

  let opCount = 0;
  const actualOps = new Map();
  for (const [path, pathObj] of Object.entries(spec.paths ?? {})) {
    for (const method of HTTP_METHODS) {
      const op = pathObj?.[method];
      if (!op) continue;
      opCount++;
      const key = `${method.toUpperCase()} ${path}`;
      actualOps.set(key, op);
      const sec = op.security ?? spec.security;
      if (Array.isArray(sec) && sec.length > 0 && !op.responses?.["401"]) {
        fail(`${key}: auth-protected endpoint missing 401 Unauthorized response`);
      }
    }
  }
  if (opCount === 0) fail("openapi.json defines zero operations");

  for (const [key, opts] of Object.entries(OP_CONTRACTS)) {
    const op = actualOps.get(key);
    if (!op) {
      fail(`Missing OpenAPI endpoint: ${key}`);
      continue;
    }
    if (opts.idempotent === false && op["x-idempotent"] !== false) fail(`${key}: expected x-idempotent: false`);
    if (opts.has409 && !op.responses?.["409"]) fail(`${key}: missing 409 Conflict response`);
    if (opts.header) {
      const params = (op.parameters ?? []).map((p) => (p.$ref ? resolveRef(spec, p.$ref) : p));
      if (!params.some((p) => p.in === "header" && p.name === opts.header)) {
        fail(`${key}: missing header parameter '${opts.header}'`);
      }
    }
    if (opts.sse && op.responses?.["200"]?.content?.["text/event-stream"]?.schema?.$ref !== "#/components/schemas/SseEvent") {
      fail("GET /api/events must reference SseEvent");
    }
  }

  const reachable = collectReachableSchemas(spec);
  for (const name of Object.keys(spec.components?.schemas ?? {})) {
    if (!reachable.has(name)) fail(`Unreferenced component schema: components.schemas.${name}`);
  }
  return opCount;
}

const CUSTOM_FIXTURES = {
  "esim-es10b.json"(data) {
    checkExactKeys(data, ["challenge", ...ES10B_STEPS.map(([s]) => s)], "esim-es10b.json", fail);
    if (data?.challenge !== undefined) {
      errors.push(...validateSchema(data.challenge, { $ref: "#/components/schemas/Es10bChallengeResponse" }, "esim-es10b.json.challenge"));
    }
    for (const [step, reqS, resS] of ES10B_STEPS) {
      if (!checkExactKeys(data?.[step], ["request", "response"], `esim-es10b.json.${step}`, fail)) continue;
      errors.push(...validateSchema(data[step].request, { $ref: `#/components/schemas/${reqS}` }, `esim-es10b.json.${step}.request`));
      errors.push(...validateSchema(data[step].response, { $ref: `#/components/schemas/${resS}` }, `esim-es10b.json.${step}.response`));
    }
  },
  "unknown-enum-fallback.json"(data) {
    checkExactKeys(data, UNKNOWN_ENUM_CHECKS.map(([f]) => f), "unknown-enum-fallback.json", fail);
    for (const [field, enumName] of UNKNOWN_ENUM_CHECKS) {
      const val = data?.[field];
      if (typeof val !== "string" || !val.trim()) {
        fail(`unknown-enum-fallback.json.${field} must be a non-empty string`);
      } else if ((spec.components.schemas[enumName]?.enum ?? []).includes(val)) {
        fail(`unknown-enum-fallback.json.${field} value '${val}' already exists in ${enumName}`);
      }
    }
  },
};

function checkFixtures() {
  const files = readdirSync(FIXTURES_DIR).filter((f) => f.endsWith(".json")).sort();
  for (const expected of [...Object.keys(FIXTURE_SCHEMAS), ...Object.keys(CUSTOM_FIXTURES)]) {
    if (!files.includes(expected)) fail(`Missing fixture file: contracts/fixtures/${expected}`);
  }
  for (const file of files) {
    const schemaName = FIXTURE_SCHEMAS[file];
    const customCheck = CUSTOM_FIXTURES[file];
    if (!schemaName && !customCheck) {
      fail(`Unmapped fixture file: contracts/fixtures/${file}`);
      continue;
    }
    const raw = readFileSync(join(FIXTURES_DIR, file), "utf8");
    const data = JSON.parse(raw);
    scanDisallowed(data, file, fail);
    if (schemaName) {
      errors.push(...validateSchema(data, { $ref: `#/components/schemas/${schemaName}` }, file));
    } else {
      customCheck(data);
    }

    if (file === "status.json" && signalQualityFor(data.rsrp) !== data.signal_quality) {
      fail(`status.json: signal_quality '${data.signal_quality}' disagrees with rsrp=${data.rsrp}`);
    } else if (file === "telemetry-history.json") {
      if (data.samples.length !== 120) fail(`telemetry-history.json: expected 120 samples, got ${data.samples.length}`);
      data.samples.forEach((s, i) => {
        if (!RFC3339_FRAC_RE.test(s.timestamp)) fail(`telemetry-history.samples[${i}] missing fractional RFC3339`);
        if (signalQualityFor(s.rsrp) !== s.signal_quality) fail(`telemetry-history.samples[${i}] SignalQuality mismatch`);
      });
    } else if (file === "esim-euicc.json" && /\bble\b|6e400001/i.test(raw)) {
      fail("esim-euicc.json must contain zero BLE strings");
    } else if (file === "clients.json") {
      const usb = data.clients.find((c) => c.connection === "usb-rndis");
      if (!usb || usb.rx_mbps !== null || usb.tx_mbps !== null || usb.signal_dbm !== null) {
        fail("clients.json must include usb-rndis client with null rx_mbps/tx_mbps/signal_dbm");
      }
    } else if (file === "power-charging.json" && !data.charge_full_design_anomaly) {
      fail("power-charging.json must exercise charge_full_design > 200% anomaly guard");
    } else if (file === "ota-status.json") {
      checkOtaInvariant("ota-status.json", data);
    } else if (file === "power-thermals.json") {
      checkThermalConsistency(spec, file, data.zones, data.highest_temp_c, data.thresholds, data.overall_severity, fail);
    }
  }
}

function checkSseFiles() {
  const actual = readdirSync(SSE_DIR).filter((f) => f.endsWith(".txt")).sort();
  for (const name of ["telemetry-and-heartbeat.txt", "esim-download-progress.txt", "sms-otp-and-ota.txt"]) {
    if (!actual.includes(name)) fail(`Missing SSE fixture: contracts/fixtures/sse/${name}`);
  }
  const seen = new Set();
  let ping = false;
  let lastEventId = false;
  let sawOtp = false;

  for (const file of actual) {
    const raw = readFileSync(join(SSE_DIR, file), "utf8");
    if (raw.includes("\r") || !raw.endsWith("\n\n")) {
      fail(`${file}: SSE golden file must use LF and end with \\n\\n`);
      continue;
    }
    raw.slice(0, -2).split("\n\n").forEach((block, bi) => {
      let id = null;
      let event = null;
      const dataLines = [];
      for (const line of block.split("\n")) {
        if (line.startsWith(":")) {
          if (line.trim() === ": ping") ping = true;
          if (line.includes("Last-Event-ID:")) lastEventId = true;
        } else if (line.startsWith("id: ")) id = line.slice(4);
        else if (line.startsWith("event: ")) event = line.slice(7);
        else if (line.startsWith("data: ")) dataLines.push(line.slice(6));
        else fail(`${file} block ${bi}: invalid SSE line '${line}'`);
      }
      if (!dataLines.length) return;
      if (!id || !event) return fail(`${file} block ${bi}: SSE event missing id or event field`);
      let payload;
      try {
        payload = JSON.parse(dataLines.join("\n"));
      } catch (err) {
        return fail(`${file} block ${bi}: invalid JSON payload (${err.message})`);
      }
      scanDisallowed(payload, `${file}#${bi}`, fail);
      errors.push(...validateSchema(payload, { $ref: "#/components/schemas/SseEvent" }, `${file}#${bi}`));
      if (payload.type !== event) fail(`${file} block ${bi}: event '${event}' != payload.type '${payload.type}'`);
      if (!RFC3339_FRAC_RE.test(payload.data?.timestamp ?? "")) fail(`${file} block ${bi}: timestamp must include fractional-second RFC3339`);
      if (payload.type === "Telemetry" && signalQualityFor(payload.data?.rsrp) !== payload.data?.signal_quality) {
        fail(`${file} block ${bi}: signal_quality disagrees with rsrp`);
      }
      if (payload.type === "Power") {
        checkThermalConsistency(spec, `${file} block ${bi}`, payload.data?.thermals, payload.data?.highest_temp_c, null, undefined, fail);
      }
      if (payload.type === "OtaState") checkOtaInvariant(`${file} block ${bi}`, payload.data);
      if (payload.type === "SmsReceived" && typeof payload.data?.otp_code === "string" && payload.data.otp_code.length >= 4) sawOtp = true;
      seen.add(payload.type);
    });
  }

  for (const v of SSE_VARIANTS) if (!seen.has(v)) fail(`SSE fixtures missing SseEvent variant '${v}'`);
  if (!ping) fail("SSE fixtures must include ': ping' heartbeat frame");
  if (!lastEventId) fail("SSE fixtures must demonstrate Last-Event-ID reconnect sequence");
  if (!sawOtp) fail("SSE SmsReceived fixture must include extracted otp_code");
}

if (validateSchema(null, { type: ["string", "null"], enum: ["a", "b"] }, "probe").length === 0) {
  fail("Self-check failed: validateSchema must reject null absent from enum");
}
if (validateSchema(null, { type: ["string", "null"], enum: ["a", "b", null] }, "probe").length !== 0) {
  fail("Self-check failed: validateSchema must allow null present in enum");
}

function checkCoverageAllowlist() {
  let raw;
  try {
    raw = JSON.parse(readFileSync(COVERAGE_ALLOWLIST_PATH, "utf8"));
  } catch (err) {
    fail(`Missing or invalid coverage-allowlist.json: ${err.message}`);
    return;
  }
  if (raw?.schema !== 1 || !Array.isArray(raw?.allowlist)) {
    fail("coverage-allowlist.json must have schema: 1 and allowlist: []");
    return;
  }
  const seen = new Set();
  for (const entry of raw.allowlist) {
    if (typeof entry?.op !== "string" || !entry.op.includes(" ")) {
      fail(`coverage-allowlist entry invalid op: ${JSON.stringify(entry)}`);
      continue;
    }
    if (seen.has(entry.op)) fail(`Duplicate coverage-allowlist op: ${entry.op}`);
    seen.add(entry.op);
    const [method, path] = entry.op.split(" ", 2);
    if (!spec.paths?.[path]?.[method.toLowerCase()]) {
      fail(`coverage-allowlist op missing from openapi.json: ${entry.op}`);
    }
    if (typeof entry?.reason !== "string" || entry.reason.trim().length < 5) {
      fail(`coverage-allowlist op '${entry.op}' requires non-empty reason`);
    }
    if (typeof entry?.hil_gate !== "string" || entry.hil_gate.trim().length < 3) {
      fail(`coverage-allowlist op '${entry.op}' requires non-empty hil_gate`);
    }
  }
}

const opCount = checkOpenApi();
checkFixtures();
checkSseFiles();
checkCoverageAllowlist();

if (errors.length > 0) {
  for (const e of errors) console.error(`ERROR: ${e}`);
  process.exit(1);
}
const totalFixtures = Object.keys(FIXTURE_SCHEMAS).length + Object.keys(CUSTOM_FIXTURES).length;
console.log(`contracts validated: ${opCount} endpoints, ${totalFixtures} REST fixtures, 3 SSE streams (0 errors, 0 warnings).`);
