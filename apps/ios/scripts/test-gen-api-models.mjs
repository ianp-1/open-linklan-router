import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const GEN_SCRIPT = path.resolve(HERE, "gen-api-models.mjs");
const OPENAPI_PATH = path.resolve(HERE, "../../../contracts/openapi.json");

function runGen(args = []) {
  return execFileSync(process.execPath, [GEN_SCRIPT, ...args], {
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
  });
}

function stripStringsAndComments(swiftSource) {
  let out = "";
  let i = 0;
  while (i < swiftSource.length) {
    const ch = swiftSource[i];
    const next = swiftSource[i + 1];
    if (ch === "/" && next === "/") {
      while (i < swiftSource.length && swiftSource[i] !== "\n") i += 1;
      continue;
    }
    if (ch === "/" && next === "*") {
      i += 2;
      while (i < swiftSource.length && !(swiftSource[i] === "*" && swiftSource[i + 1] === "/")) {
        i += 1;
      }
      i += 2;
      continue;
    }
    if (ch === '"') {
      i += 1;
      while (i < swiftSource.length) {
        if (swiftSource[i] === "\\") {
          i += 2;
          continue;
        }
        if (swiftSource[i] === '"') {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }
    out += ch;
    i += 1;
  }
  return out;
}

function assertBalancedDelimiters(code) {
  const stack = [];
  const pairs = { ")": "(", "]": "[", "}": "{" };
  let line = 1;
  for (let i = 0; i < code.length; i += 1) {
    const ch = code[i];
    if (ch === "\n") line += 1;
    if (ch === "(" || ch === "[" || ch === "{") {
      stack.push({ ch, line });
    } else if (ch in pairs) {
      const top = stack.pop();
      assert.ok(top && top.ch === pairs[ch], `Unmatched '${ch}' at line ${line}`);
    }
  }
  assert.equal(stack.length, 0, `Unclosed delimiter(s): ${JSON.stringify(stack)}`);
}

test("generates deterministic Swift output covering all openapi.json schemas", () => {
  const first = runGen();
  const second = runGen();
  assert.equal(first, second, "generator output must be byte-for-byte deterministic");

  const spec = JSON.parse(fs.readFileSync(OPENAPI_PATH, "utf8"));
  const schemaNames = Object.keys(spec.components?.schemas ?? {});
  assert.ok(schemaNames.length > 0, "openapi.json must define schemas");

  for (const name of schemaNames) {
    const declRe = new RegExp(`^public (struct|enum) ${name}\\b.*Sendable`, "m");
    assert.match(first, declRe, `missing top-level Sendable type for schema ${name}`);
    const codableRe = new RegExp(`^public (struct|enum) ${name}:.*Codable`, "m");
    assert.match(first, codableRe, `missing Codable conformance for schema ${name}`);
  }
});

test("generated Swift has balanced delimiters, no Any leaks, and unknown-preserving enums", () => {
  const output = runGen();
  const code = stripStringsAndComments(output);
  assertBalancedDelimiters(code);

  assert.doesNotMatch(code, /\bAny\b/, "generated Swift must not leak Any");
  assert.doesNotMatch(code, /\bAnyObject\b/, "generated Swift must not leak AnyObject");
  assert.doesNotMatch(code, /\bcase\s+Type\b/, "must not shadow metatype Type");

  const enumBlocks = code.split(/^public enum /m).slice(1);
  assert.ok(enumBlocks.length > 0, "expected generated enum declarations");
  for (const block of enumBlocks) {
    const name = block.match(/^([A-Za-z0-9_]+)/)?.[1] ?? "<unknown>";
    if (name === "CodingKeys" || name === "JSONValue") continue;
    if (block.includes("RawRepresentable")) {
      assert.match(block, /\bcase unknown\(String\)/, `${name} must include case unknown(String)`);
    } else if (name === "SseEvent") {
      assert.match(block, /\bcase unknown\(type: String\)/, "SseEvent must include unknown fallback");
    }

    const body = block.slice(0, block.indexOf("\n    public init") >= 0 ? block.indexOf("\n    public init") : block.length);
    const caseNames = [...body.matchAll(/^\s*case\s+(`?[A-Za-z_][A-Za-z0-9_]*`?)/gm)].map((m) =>
      m[1].replaceAll("`", ""),
    );
    const seen = new Set();
    for (const c of caseNames) {
      assert.ok(!seen.has(c), `duplicate enum case '${c}' in ${name}`);
      seen.add(c);
    }
  }
});

test("supports --out and --check pass/fail drift detection", () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "linklan-ios-gen-"));
  const outPath = path.join(tmpDir, "Generated", "ApiModels.swift");
  try {
    const missing = spawnSync(process.execPath, [GEN_SCRIPT, "--check", outPath], { encoding: "utf8" });
    assert.notEqual(missing.status, 0, "--check must fail when target file is missing");

    runGen(["--out", outPath]);
    assert.ok(fs.existsSync(outPath), "--out must create target file");

    const ok = spawnSync(process.execPath, [GEN_SCRIPT, "--check", outPath], { encoding: "utf8" });
    assert.equal(ok.status, 0, `--check must pass on fresh output: ${ok.stderr}`);

    fs.appendFileSync(outPath, "\n// drift\n", "utf8");
    const stale = spawnSync(process.execPath, [GEN_SCRIPT, "--check", outPath], { encoding: "utf8" });
    assert.notEqual(stale.status, 0, "--check must fail on stale output");
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});
