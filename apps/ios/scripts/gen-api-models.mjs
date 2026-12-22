#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_SPEC_PATH = path.resolve(HERE, "../../../contracts/openapi.json");

const SWIFT_KEYWORDS = new Set([
  "associatedtype", "class", "deinit", "enum", "extension", "fileprivate", "func",
  "import", "init", "inout", "internal", "let", "open", "operator", "private",
  "precedencegroup", "protocol", "public", "rethrows", "static", "struct",
  "subscript", "typealias", "var", "break", "case", "catch", "continue",
  "default", "defer", "do", "else", "fallthrough", "for", "guard", "if", "in",
  "repeat", "return", "throw", "switch", "where", "while", "as", "false", "is",
  "nil", "self", "Self", "super", "throws", "true", "try", "any", "some",
]);

function escapeIdent(ident) {
  return SWIFT_KEYWORDS.has(ident) ? `\`${ident}\`` : ident;
}

function splitWords(raw) {
  return String(raw)
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replace(/[^A-Za-z0-9]+/g, " ")
    .trim()
    .split(/\s+/)
    .filter(Boolean);
}

function toPascalCase(raw) {
  const words = splitWords(raw);
  if (words.length === 0) return "Value";
  const joined = words
    .map((w) => w.charAt(0).toUpperCase() + w.slice(1).toLowerCase())
    .join("");
  return /^[0-9]/.test(joined) ? `Value${joined}` : joined;
}

function toCamelCase(raw) {
  const words = splitWords(raw);
  if (words.length === 0) return "value";
  const joined = words
    .map((w, idx) => {
      const lower = w.toLowerCase();
      return idx === 0 ? lower : lower.charAt(0).toUpperCase() + lower.slice(1);
    })
    .join("");
  return /^[0-9]/.test(joined) ? `value${joined}` : joined;
}

function refTypeName(ref) {
  return ref.split("/").pop();
}

function isNullableSchema(schema) {
  if (!schema || typeof schema !== "object") return false;
  if (schema.type === "null") return true;
  if (Array.isArray(schema.type) && schema.type.includes("null")) return true;
  if (Array.isArray(schema.enum) && schema.enum.includes(null)) return true;
  const union = schema.anyOf ?? schema.oneOf;
  return Array.isArray(union) && union.some((s) => isNullableSchema(s));
}

function nonNullBranch(schema) {
  const union = schema.anyOf ?? schema.oneOf;
  if (Array.isArray(union)) {
    const nonNull = union.filter((s) => s?.type !== "null");
    if (nonNull.length === 1) return nonNull[0];
  }
  if (Array.isArray(schema.type)) {
    const nonNull = schema.type.filter((t) => t !== "null");
    if (nonNull.length === 1) {
      const copy = { ...schema, type: nonNull[0] };
      if (Array.isArray(copy.enum)) copy.enum = copy.enum.filter((v) => v !== null);
      return copy;
    }
  }
  return schema;
}

function isStringEnum(schema) {
  return (
    schema &&
    Array.isArray(schema.enum) &&
    schema.enum.length > 0 &&
    schema.enum.every((v) => typeof v === "string") &&
    (!schema.type || schema.type === "string")
  );
}

function isIntEnum(schema) {
  return (
    schema &&
    Array.isArray(schema.enum) &&
    schema.enum.length > 0 &&
    schema.enum.every((v) => typeof v === "number" && Number.isInteger(v)) &&
    schema.type === "integer"
  );
}

function intSwiftType(propName) {
  if (propName && (propName.endsWith("_bytes") || propName.endsWith("_ns"))) {
    return "Int64";
  }
  return "Int";
}

function uniqueCaseNames(values) {
  const used = new Set();
  const hasLiteralUnknown = values.some((v) => toCamelCase(v) === "unknown");
  return values.map((raw) => {
    let base = toCamelCase(raw);
    if (hasLiteralUnknown && base === "unknown") base = "unknownValue";
    let candidate = base;
    let idx = 2;
    while (used.has(candidate) || candidate === "unknown") {
      candidate = `${base}${idx++}`;
    }
    used.add(candidate);
    return { raw, ident: candidate };
  });
}

function renderStringEnum(name, values, indent = "") {
  const cases = uniqueCaseNames(values);
  const lines = [
    `${indent}public enum ${name}: RawRepresentable, Codable, Hashable, Sendable {`,
    ...cases.map((c) => `${indent}    case ${escapeIdent(c.ident)}`),
    `${indent}    case unknown(String)`,
    "",
    `${indent}    public init(rawValue: String) {`,
    `${indent}        switch rawValue {`,
    ...cases.map(
      (c) => `${indent}        case ${JSON.stringify(c.raw)}: self = .${escapeIdent(c.ident)}`,
    ),
    `${indent}        default: self = .unknown(rawValue)`,
    `${indent}        }`,
    `${indent}    }`,
    "",
    `${indent}    public var rawValue: String {`,
    `${indent}        switch self {`,
    ...cases.map(
      (c) => `${indent}        case .${escapeIdent(c.ident)}: return ${JSON.stringify(c.raw)}`,
    ),
    `${indent}        case .unknown(let value): return value`,
    `${indent}        }`,
    `${indent}    }`,
    "",
    `${indent}    public init(from decoder: any Decoder) throws {`,
    `${indent}        let value = try decoder.singleValueContainer().decode(String.self)`,
    `${indent}        self.init(rawValue: value)`,
    `${indent}    }`,
    "",
    `${indent}    public func encode(to encoder: any Encoder) throws {`,
    `${indent}        var container = encoder.singleValueContainer()`,
    `${indent}        try container.encode(rawValue)`,
    `${indent}    }`,
    `${indent}}`,
  ];
  return lines.join("\n");
}

function renderJsonValueHelper() {
  return [
    "public enum JSONValue: Codable, Sendable, Equatable {",
    "    case string(String)",
    "    case number(Double)",
    "    case bool(Bool)",
    "    case object([String: JSONValue])",
    "    case array([JSONValue])",
    "    case null",
    "",
    "    public init(from decoder: any Decoder) throws {",
    "        let container = try decoder.singleValueContainer()",
    "        if container.decodeNil() {",
    "            self = .null",
    "        } else if let value = try? container.decode(Bool.self) {",
    "            self = .bool(value)",
    "        } else if let value = try? container.decode(Double.self) {",
    "            self = .number(value)",
    "        } else if let value = try? container.decode(String.self) {",
    "            self = .string(value)",
    "        } else if let value = try? container.decode([String: JSONValue].self) {",
    "            self = .object(value)",
    "        } else if let value = try? container.decode([JSONValue].self) {",
    "            self = .array(value)",
    "        } else {",
    "            throw DecodingError.dataCorruptedError(in: container, debugDescription: \"Unsupported JSON value\")",
    "        }",
    "    }",
    "",
    "    public func encode(to encoder: any Encoder) throws {",
    "        var container = encoder.singleValueContainer()",
    "        switch self {",
    "        case .string(let v): try container.encode(v)",
    "        case .number(let v): try container.encode(v)",
    "        case .bool(let v): try container.encode(v)",
    "        case .object(let v): try container.encode(v)",
    "        case .array(let v): try container.encode(v)",
    "        case .null: try container.encodeNil()",
    "        }",
    "    }",
    "}",
  ].join("\n");
}

function renderDiscriminatedUnion(name, schema) {
  const disc = schema.discriminator.propertyName;
  const mapping = schema.discriminator.mapping ?? {};
  const entries = Object.entries(mapping).map(([tag, ref]) => ({
    tag,
    caseIdent: toCamelCase(tag),
    typeName: refTypeName(ref),
  }));
  const lines = [
    `public enum ${name}: Codable, Sendable, Equatable {`,
    ...entries.map((e) => `    case ${escapeIdent(e.caseIdent)}(${e.typeName})`),
    `    case unknown(${disc}: String)`,
    "",
    "    private enum CodingKeys: String, CodingKey {",
    toCamelCase(disc) === disc
      ? `        case ${escapeIdent(toCamelCase(disc))}`
      : `        case ${escapeIdent(toCamelCase(disc))} = ${JSON.stringify(disc)}`,
    "    }",
    "",
    "    public init(from decoder: any Decoder) throws {",
    "        let container = try decoder.container(keyedBy: CodingKeys.self)",
    `        let kind = try container.decode(String.self, forKey: .${escapeIdent(toCamelCase(disc))})`,
    "        switch kind {",
    ...entries.map(
      (e) =>
        `        case ${JSON.stringify(e.tag)}: self = .${escapeIdent(e.caseIdent)}(try ${e.typeName}(from: decoder))`,
    ),
    `        default: self = .unknown(${disc}: kind)`,
    "        }",
    "    }",
    "",
    "    public func encode(to encoder: any Encoder) throws {",
    "        switch self {",
    ...entries.map(
      (e) => `        case .${escapeIdent(e.caseIdent)}(let payload): try payload.encode(to: encoder)`,
    ),
    "        case .unknown(let kind):",
    "            var container = encoder.container(keyedBy: CodingKeys.self)",
    `            try container.encode(kind, forKey: .${escapeIdent(toCamelCase(disc))})`,
    "        }",
    "    }",
    "}",
  ];
  return lines.join("\n");
}

function renderStruct(name, schema, ctx, indent = "") {
  const props = schema.properties ?? {};
  const keys = Object.keys(props);
  const req = new Set(schema.required ?? []);
  const nested = [];
  const fields = [];

  for (const key of keys) {
    const rawProp = props[key];
    const optional = !req.has(key) || isNullableSchema(rawProp);
    const propIdent = toCamelCase(key);
    const nestedBase = toPascalCase(key);
    const swiftType = resolveType(rawProp, nestedBase, key, nested, ctx, `${indent}    `);
    const finalType = optional ? `${swiftType}?` : swiftType;
    fields.push({ key, ident: propIdent, swiftType: finalType, optional });
  }

  const lines = [`${indent}public struct ${name}: Codable, Sendable, Equatable {`];
  for (const block of nested) {
    lines.push(block);
    lines.push("");
  }

  if (fields.length === 0) {
    lines.push(`${indent}    public init() {}`);
    lines.push(`${indent}}`);
    return lines.join("\n");
  }

  for (const f of fields) {
    lines.push(`${indent}    public var ${escapeIdent(f.ident)}: ${f.swiftType}`);
  }
  lines.push("");

  const initParams = fields.map(
    (f) => `${escapeIdent(f.ident)}: ${f.swiftType}${f.optional ? " = nil" : ""}`,
  );
  lines.push(`${indent}    public init(${initParams.join(", ")}) {`);
  for (const f of fields) {
    lines.push(`${indent}        self.${escapeIdent(f.ident)} = ${escapeIdent(f.ident)}`);
  }
  lines.push(`${indent}    }`);
  lines.push("");

  lines.push(`${indent}    public enum CodingKeys: String, CodingKey {`);
  for (const f of fields) {
    if (f.ident === f.key) {
      lines.push(`${indent}        case ${escapeIdent(f.ident)}`);
    } else {
      lines.push(`${indent}        case ${escapeIdent(f.ident)} = ${JSON.stringify(f.key)}`);
    }
  }
  lines.push(`${indent}    }`);
  lines.push(`${indent}}`);
  return lines.join("\n");
}

function resolveType(rawSchema, nestedName, propName, nestedOut, ctx, indent) {
  if (!rawSchema || typeof rawSchema !== "object") {
    ctx.needsJsonValue = true;
    return "JSONValue";
  }
  const schema = nonNullBranch(rawSchema);
  if (schema.$ref) return refTypeName(schema.$ref);

  if (isStringEnum(schema)) {
    const enumName = `${nestedName}Value`;
    nestedOut.push(renderStringEnum(enumName, schema.enum, indent));
    return enumName;
  }

  if (isIntEnum(schema)) {
    return intSwiftType(propName);
  }

  if (schema.type === "string") return "String";
  if (schema.type === "integer") return intSwiftType(propName);
  if (schema.type === "number") return "Double";
  if (schema.type === "boolean") return "Bool";
  if (schema.type === "array") {
    const itemType = resolveType(schema.items, `${nestedName}Item`, propName, nestedOut, ctx, indent);
    return `[${itemType}]`;
  }
  if (schema.type === "object" || schema.properties) {
    const props = schema.properties ?? {};
    if (Object.keys(props).length === 0) {
      if (schema.additionalProperties && typeof schema.additionalProperties === "object") {
        const valType = resolveType(
          schema.additionalProperties,
          `${nestedName}Entry`,
          propName,
          nestedOut,
          ctx,
          indent,
        );
        return `[String: ${valType}]`;
      }
      ctx.needsJsonValue = true;
      return "[String: JSONValue]";
    }
    nestedOut.push(renderStruct(nestedName, schema, ctx, indent));
    return nestedName;
  }

  ctx.needsJsonValue = true;
  return "JSONValue";
}

export function generateSwiftModels(spec) {
  const schemas = spec.components?.schemas ?? {};
  const ctx = { needsJsonValue: false };
  const bodyBlocks = [];

  for (const [name, schema] of Object.entries(schemas)) {
    if (schema.discriminator && Array.isArray(schema.oneOf)) {
      bodyBlocks.push(renderDiscriminatedUnion(name, schema));
    } else if (isStringEnum(schema)) {
      bodyBlocks.push(renderStringEnum(name, schema.enum));
    } else {
      bodyBlocks.push(renderStruct(name, schema, ctx));
    }
  }

  const header = [
    "// Auto-generated from contracts/openapi.json by apps/ios/scripts/gen-api-models.mjs",
    "// Do not edit by hand.",
    "",
    "import Foundation",
    "",
  ];
  if (ctx.needsJsonValue) {
    header.push(renderJsonValueHelper(), "");
  }
  return `${header.join("\n")}${bodyBlocks.join("\n\n")}\n`;
}

function parseArgs(argv) {
  const opts = { spec: DEFAULT_SPEC_PATH, out: null, check: null };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--spec" && argv[i + 1]) {
      opts.spec = path.resolve(argv[++i]);
    } else if (arg === "--out" && argv[i + 1]) {
      opts.out = path.resolve(argv[++i]);
    } else if (arg === "--check" && argv[i + 1]) {
      opts.check = path.resolve(argv[++i]);
    } else if (arg === "--help" || arg === "-h") {
      console.log("Usage: node gen-api-models.mjs [--spec <openapi.json>] [--out <path> | --check <path>]");
      process.exit(0);
    } else {
      throw new Error(`Unknown or incomplete argument: ${arg}`);
    }
  }
  if (opts.out && opts.check) {
    throw new Error("Pass either --out or --check, not both.");
  }
  return opts;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const spec = JSON.parse(fs.readFileSync(opts.spec, "utf8"));
  const output = generateSwiftModels(spec);

  if (opts.check) {
    if (!fs.existsSync(opts.check)) {
      console.error(`Drift check failed: missing ${opts.check}`);
      process.exit(1);
    }
    const existing = fs.readFileSync(opts.check, "utf8");
    if (existing !== output) {
      console.error(`Drift check failed: ${opts.check} is out of date with ${opts.spec}`);
      process.exit(1);
    }
    console.log(`OK: ${opts.check} matches ${opts.spec}`);
    return;
  }

  if (opts.out) {
    fs.mkdirSync(path.dirname(opts.out), { recursive: true });
    fs.writeFileSync(opts.out, output, "utf8");
    const count = Object.keys(spec.components?.schemas ?? {}).length;
    console.log(`Generated ${opts.out} (${count} schemas, ${output.split("\n").length} lines)`);
    return;
  }

  process.stdout.write(output);
}

const isEntrypoint =
  process.argv[1] && path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url));
if (isEntrypoint) {
  main();
}
