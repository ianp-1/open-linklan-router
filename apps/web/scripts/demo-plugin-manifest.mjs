export const SECRET_MASK = "••••••";

const PLUGIN_ID_RE = /^[a-z0-9][a-z0-9-]{0,31}$/;
const SHA256_RE = /^[0-9a-f]{64}$/;
const VALID_CAPABILITIES = new Set(["ui_proxy", "dns", "tun", "vpn", "background"]);
const VALID_FIELD_TYPES = new Set(["string", "secret", "integer", "boolean", "select"]);

export function validatePluginId(id) {
  if (!PLUGIN_ID_RE.test(id)) {
    return "plugin id must be 1..=32 lowercase alphanumeric or hyphen chars starting with alphanumeric";
  }
  return null;
}

function validateBinaryPath(rel) {
  if (typeof rel !== "string" || !rel || rel.startsWith("/") || rel.includes("\\") || rel.includes("\0")) {
    return "plugin binary path must be a safe relative path";
  }
  for (const seg of rel.split("/")) {
    if (!seg || seg === "." || seg === "..") {
      return "plugin binary path must not contain empty, '.', or '..' segments";
    }
  }
  return null;
}

function parseTomlScalar(raw) {
  const value = raw.trim();
  if ((value.startsWith('"') && value.endsWith('"')) || (value.startsWith("'") && value.endsWith("'"))) {
    return value.slice(1, -1);
  }
  if (value === "true") return true;
  if (value === "false") return false;
  if (/^-?\d+$/.test(value)) return Number.parseInt(value, 10);
  if (value.startsWith("[") && value.endsWith("]")) {
    const inner = value.slice(1, -1).trim();
    if (!inner) return [];
    const items = [];
    let current = "";
    let quote = null;
    for (let i = 0; i < inner.length; i++) {
      const ch = inner[i];
      if (quote) {
        current += ch;
        if (ch === quote && inner[i - 1] !== "\\") quote = null;
      } else if (ch === '"' || ch === "'") {
        quote = ch;
        current += ch;
      } else if (ch === ",") {
        if (current.trim()) items.push(parseTomlScalar(current));
        current = "";
      } else {
        current += ch;
      }
    }
    if (quote) throw new Error("unterminated string in TOML array");
    if (current.trim()) items.push(parseTomlScalar(current));
    return items;
  }
  throw new Error(`unsupported TOML value: ${value}`);
}

function stripTomlComment(line) {
  let quote = null;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (quote) {
      if (ch === quote && line[i - 1] !== "\\") quote = null;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === "#") {
      return line.slice(0, i);
    }
  }
  return line;
}

export function parseManifestToml(tomlText) {
  if (typeof tomlText !== "string" || !tomlText.trim()) {
    return { error: "manifest_toml must be a non-empty string" };
  }
  const root = { env: {}, config_fields: [] };
  let target = root;
  try {
    for (const rawLine of tomlText.split(/\r?\n/)) {
      const line = stripTomlComment(rawLine).trim();
      if (!line) continue;
      if (line === "[[config_fields]]") {
        const entry = {};
        root.config_fields.push(entry);
        target = entry;
        continue;
      }
      if (line === "[env]") {
        target = root.env;
        continue;
      }
      if (line.startsWith("[")) {
        return { error: `unsupported TOML section: ${line}` };
      }
      const eq = line.indexOf("=");
      if (eq <= 0) return { error: `invalid TOML line: ${line}` };
      const key = line.slice(0, eq).trim();
      const val = parseTomlScalar(line.slice(eq + 1));
      if (!key) return { error: `empty TOML key in line: ${line}` };
      target[key] = val;
    }
  } catch (err) {
    return { error: err instanceof Error ? err.message : "invalid TOML syntax" };
  }

  const idErr = typeof root.id === "string" ? validatePluginId(root.id) : "manifest id is required";
  if (idErr) return { error: idErr };
  if (typeof root.name !== "string" || !root.name.trim()) return { error: "manifest name is required" };
  if (typeof root.version !== "string" || !root.version.trim()) {
    return { error: "manifest version is required" };
  }
  const binErr = validateBinaryPath(root.binary);
  if (binErr) return { error: binErr };
  if (typeof root.sha256 !== "string" || !SHA256_RE.test(root.sha256)) {
    return { error: "plugin sha256 must be exactly 64 lowercase hex characters" };
  }

  const capabilities = Array.isArray(root.capabilities) ? root.capabilities : [];
  if (capabilities.some((c) => typeof c !== "string" || !VALID_CAPABILITIES.has(c))) {
    return { error: "manifest capabilities contain an invalid entry" };
  }
  const checkPort = (val, name, minUnpriv) => {
    if (val === undefined || val === null) return null;
    if (!Number.isInteger(val) || val < (minUnpriv ? 1024 : 1) || val > 65535) {
      return `${name} must be a valid port number`;
    }
    if (minUnpriv && val === 9090) return `${name} cannot collide with agent port 9090`;
    return null;
  };
  const portErr = checkPort(root.ui_port, "ui_port", true) ?? checkPort(root.dns_port, "dns_port", false);
  if (portErr) return { error: portErr };
  if (root.max_rss_mb != null && (!Number.isInteger(root.max_rss_mb) || root.max_rss_mb < 1)) {
    return { error: "max_rss_mb must be a positive integer" };
  }

  const configFields = [];
  for (const field of root.config_fields) {
    if (typeof field.key !== "string" || !field.key.trim()) {
      return { error: "config_fields entry missing key" };
    }
    if (typeof field.label !== "string" || !field.label.trim()) {
      return { error: `config_fields '${field.key}' missing label` };
    }
    if (typeof field.field_type !== "string" || !VALID_FIELD_TYPES.has(field.field_type)) {
      return { error: `config_fields '${field.key}' has invalid field_type` };
    }
    configFields.push({
      key: field.key,
      label: field.label,
      field_type: field.field_type,
      default: field.default ?? null,
      required: Boolean(field.required),
      description: typeof field.description === "string" ? field.description : "",
      options: Array.isArray(field.options) ? field.options.map(String) : [],
    });
  }

  return {
    manifest: {
      id: root.id,
      name: root.name,
      version: root.version,
      description: typeof root.description === "string" ? root.description : "",
      binary: root.binary,
      sha256: root.sha256,
      args: Array.isArray(root.args) ? root.args.map(String) : [],
      capabilities,
      ui_port: root.ui_port ?? null,
      dns_port: root.dns_port ?? null,
      max_rss_mb: root.max_rss_mb ?? null,
      autostart: Boolean(root.autostart),
      env: Object.fromEntries(Object.entries(root.env).map(([k, v]) => [k, String(v)])),
      config_fields: configFields,
    },
  };
}

export function buildRedactedConfigView(manifest, rawValues) {
  const entries = [];
  const values = {};
  const secret_present = {};
  for (const field of manifest.config_fields ?? []) {
    const hasOverride = Object.hasOwn(rawValues, field.key);
    const effective = hasOverride ? rawValues[field.key] : (field.default ?? null);
    const isSet =
      effective !== null &&
      effective !== undefined &&
      !(typeof effective === "string" && effective.length === 0);
    let value = null;
    if (field.field_type === "secret") {
      secret_present[field.key] = isSet;
      if (isSet) {
        value = SECRET_MASK;
        values[field.key] = SECRET_MASK;
      }
    } else if (effective !== null && effective !== undefined) {
      value = effective;
      values[field.key] = effective;
    }
    entries.push({
      key: field.key,
      label: field.label,
      field_type: field.field_type,
      required: Boolean(field.required),
      description: field.description ?? "",
      options: [...(field.options ?? [])],
      value,
      is_set: isSet,
    });
  }
  return { plugin_id: manifest.id, entries, values, secret_present };
}

export function validateConfigFieldValue(field, value) {
  switch (field.field_type) {
    case "string":
    case "secret":
      return typeof value === "string" ? null : `config field '${field.key}' must be a string`;
    case "integer":
      return Number.isInteger(value) ? null : `config field '${field.key}' must be an integer`;
    case "boolean":
      return typeof value === "boolean" ? null : `config field '${field.key}' must be a boolean`;
    case "select":
      return typeof value === "string" && field.options.includes(value)
        ? null
        : `config field '${field.key}' must be one of: ${field.options.join(", ")}`;
    default:
      return `unsupported field type '${field.field_type}'`;
  }
}
