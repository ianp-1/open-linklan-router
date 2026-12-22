#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const OPENAPI_PATH = path.resolve(HERE, "../../../contracts/openapi.json");
const OUT_PATH = path.resolve(HERE, "../src/api/schema.d.ts");

function refName(ref) {
  const name = ref.split("/").pop();
  return `components["schemas"][${JSON.stringify(name)}]`;
}

function keyLit(key) {
  return /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(key) ? key : JSON.stringify(key);
}

function renderSchema(schema, indent = 2) {
  if (!schema || typeof schema !== "object") return "unknown";
  if (schema.$ref) return refName(schema.$ref);

  const union = schema.anyOf ?? schema.oneOf;
  if (Array.isArray(union) && union.length > 0) {
    return union.map((s) => renderSchema(s, indent)).join(" | ");
  }

  if (Array.isArray(schema.enum)) {
    const lits = schema.enum.map((v) => JSON.stringify(v));
    if (Array.isArray(schema.type) && schema.type.includes("null") && !lits.includes("null")) {
      lits.push("null");
    }
    return lits.join(" | ");
  }

  if (Array.isArray(schema.type)) {
    return schema.type.map((t) => renderSchema({ ...schema, type: t }, indent)).join(" | ");
  }

  switch (schema.type) {
    case "string":
      return "string";
    case "integer":
    case "number":
      return "number";
    case "boolean":
      return "boolean";
    case "null":
      return "null";
    case "array": {
      const inner = renderSchema(schema.items, indent);
      return inner.includes(" | ") || inner.includes("\n") ? `(${inner})[]` : `${inner}[]`;
    }
    case "object": {
      const props = schema.properties ?? {};
      const keys = Object.keys(props);
      const req = new Set(schema.required ?? []);
      const pad = " ".repeat(indent + 2);
      const closePad = " ".repeat(indent);

      if (keys.length === 0) {
        if (schema.additionalProperties && typeof schema.additionalProperties === "object") {
          return `Record<string, ${renderSchema(schema.additionalProperties, indent)}>`;
        }
        return schema.additionalProperties === false ? "Record<string, never>" : "Record<string, unknown>";
      }

      const lines = keys.map((k) => {
        const opt = req.has(k) ? "" : "?";
        return `${pad}${keyLit(k)}${opt}: ${renderSchema(props[k], indent + 2)};`;
      });
      if (schema.additionalProperties && typeof schema.additionalProperties === "object") {
        lines.push(`${pad}[key: string]: ${renderSchema(schema.additionalProperties, indent + 2)};`);
      }
      return `{\n${lines.join("\n")}\n${closePad}}`;
    }
    default:
      if (schema.properties) return renderSchema({ ...schema, type: "object" }, indent);
      return "unknown";
  }
}

const spec = JSON.parse(fs.readFileSync(OPENAPI_PATH, "utf8"));
const schemas = spec.components?.schemas ?? {};
const out = `// Auto-generated from contracts/openapi.json by scripts/gen-api-types.mjs
export interface components {
  schemas: {
${Object.keys(schemas)
  .map((name) => `    ${keyLit(name)}: ${renderSchema(schemas[name], 4).replace(/\n\s*/g, " ")};`)
  .join("\n")}
  };
}
`;

fs.writeFileSync(OUT_PATH, out, "utf8");
console.log(
  `Generated ${path.relative(process.cwd(), OUT_PATH)} (${Object.keys(schemas).length} schemas, ${out.split("\n").length} lines)`,
);
