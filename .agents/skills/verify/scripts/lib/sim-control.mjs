import fs from "node:fs";
import path from "node:path";
import { assert, pollUntil } from "./harness.mjs";

export class SimControlClient {
  constructor(controlUrl, dataDir = null) {
    this.controlUrl = controlUrl ? controlUrl.replace(/\/+$/, "") : null;
    this.dataDir = dataDir;
  }

  get enabled() {
    return Boolean(this.controlUrl);
  }

  readStubToken() {
    if (!this.dataDir) return null;
    const p = path.join(this.dataDir, "stub.token");
    if (!fs.existsSync(p)) return null;
    return fs.readFileSync(p, "utf8").trim() || null;
  }

  hasAuthFile() {
    if (!this.dataDir) return false;
    return fs.existsSync(path.join(this.dataDir, "auth.json"));
  }

  async requestJson(method, urlPath, body = null) {
    assert(this.controlUrl, `SimControlClient.${method} ${urlPath} called without --control-url`);
    const res = await fetch(`${this.controlUrl}${urlPath}`, {
      method,
      headers: body ? { "Content-Type": "application/json" } : undefined,
      body: body ? JSON.stringify(body) : undefined,
    });
    const text = await res.text();
    let parsed = null;
    try {
      parsed = text ? JSON.parse(text) : null;
    } catch {
      parsed = { raw: text };
    }
    if (!res.ok) {
      throw new Error(`Sim control ${method} ${urlPath} failed (${res.status}): ${text}`);
    }
    return parsed;
  }

  async health() {
    const data = await this.requestJson("GET", "/_sim/health");
    assert(data?.ok === true, `Expected /_sim/health ok:true, got ${JSON.stringify(data)}`);
    return data;
  }

  async getState() {
    return this.requestJson("GET", "/_sim/state");
  }

  async scenario(action, params = {}) {
    const data = await this.requestJson("POST", "/_sim/scenario", { action, ...params });
    assert(data?.ok === true, `Scenario ${action} did not return ok:true: ${JSON.stringify(data)}`);
    return data;
  }

  async reset() {
    return this.requestJson("POST", "/_sim/reset", {});
  }

  async waitForState(predicate, label, timeoutMs = 15000) {
    return pollUntil(
      async () => {
        const state = await this.getState();
        return predicate(state) ? state : null;
      },
      { timeoutMs, intervalMs: 250, label },
    );
  }
}

export function extractSettingValue(shims, key) {
  if (shims?.settings_system && key in shims.settings_system) return shims.settings_system[key];
  if (!shims?.settings) return undefined;
  const s = shims.settings;
  if (key in s) return s[key];
  if (s.global && key in s.global) return s.global[key];
  if (s.system && key in s.system) return s.system[key];
  if (s.secure && key in s.secure) return s.secure[key];
  if (`global/${key}` in s) return s[`global/${key}`];
  return undefined;
}

export function hasIp6tablesForwardDrop(shims) {
  const rules = shims?.ip6tables;
  if (!rules) return false;
  const flat = Array.isArray(rules) ? rules.join("\n") : JSON.stringify(rules);
  return flat.includes("FORWARD") && flat.includes("DROP");
}

export function hasDisabledPackage(shims, pkg) {
  const list = shims?.disabled_packages ?? [];
  return Array.isArray(list) && list.some((p) => String(p).includes(pkg));
}
