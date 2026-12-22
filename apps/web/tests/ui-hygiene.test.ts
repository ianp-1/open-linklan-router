import { describe, expect, test } from "bun:test";
import fs from "node:fs";
import path from "node:path";

const REPO_ROOT = path.resolve(import.meta.dir, "../../..");
const WEB_SRC_DIR = path.join(REPO_ROOT, "apps/web/src");

const VIEWPORT_RE = /\b(?:min-)?h-screen\b/;
const TRANSITION_ALL_RE = /\btransition-all\b/;
const SUB_13PX_RE = /\btext-xs\b|text-\[1[012]px\]/;

function walkFiles(dir: string, exts: string[], out: string[] = []): string[] {
  if (!fs.existsSync(dir)) return out;
  const entries = fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name));
  for (const entry of entries) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkFiles(full, exts, out);
    } else if (exts.some((ext) => entry.name.endsWith(ext))) {
      out.push(full);
    }
  }
  return out;
}

function stripCommentsPreserveLines(source: string): string {
  const parts: string[] = [];
  let segStart = 0;
  let i = 0;
  let quote: string | null = null;
  const len = source.length;
  while (i < len) {
    const ch = source[i];
    if (quote !== null) {
      if (ch === "\\" && i + 1 < len) {
        i += 2;
        continue;
      }
      if (ch === quote) quote = null;
      i += 1;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      quote = ch;
      i += 1;
      continue;
    }
    if (ch === "/") {
      const next = source[i + 1];
      if (next === "/") {
        if (i > segStart) parts.push(source.slice(segStart, i));
        i += 2;
        while (i < len && source[i] !== "\n") i += 1;
        segStart = i;
        continue;
      }
      if (next === "*") {
        if (i > segStart) parts.push(source.slice(segStart, i));
        i += 2;
        let nl = 0;
        while (i < len && !(source[i] === "*" && source[i + 1] === "/")) {
          if (source[i] === "\n") nl += 1;
          i += 1;
        }
        if (nl > 0) parts.push("\n".repeat(nl));
        i += 2;
        segStart = i;
        continue;
      }
    }
    i += 1;
  }
  if (segStart < len) parts.push(source.slice(segStart));
  return parts.length === 1 ? parts[0] : parts.join("");
}

interface ParsedUiFile {
  rel: string;
  lines: string[];
}

function loadParsedFiles(files: string[]): ParsedUiFile[] {
  return files.map((file) => ({
    rel: path.relative(REPO_ROOT, file).replaceAll("\\", "/"),
    lines: stripCommentsPreserveLines(fs.readFileSync(file, "utf8")).split(/\r?\n/),
  }));
}

function findMatches(files: readonly ParsedUiFile[], predicate: (line: string) => boolean): string[] {
  const hits: string[] = [];
  for (const { rel, lines } of files) {
    for (let idx = 0; idx < lines.length; idx += 1) {
      const line = lines[idx];
      if (predicate(line)) {
        hits.push(`${rel}:${idx + 1}: ${line.trim()}`);
      }
    }
  }
  return hits;
}

describe("Static UI hygiene guard", () => {
  const webFiles = loadParsedFiles(walkFiles(WEB_SRC_DIR, [".ts", ".tsx"]));

  test("forbids h-screen and min-h-screen in apps/web/src", () => {
    expect(findMatches(webFiles, (line) => VIEWPORT_RE.test(line))).toEqual([]);
  });

  test("forbids transition-all in apps/web/src", () => {
    expect(findMatches(webFiles, (line) => TRANSITION_ALL_RE.test(line))).toEqual([]);
  });

  test("forbids sub-13px Tailwind text classes in apps/web/src", () => {
    expect(findMatches(webFiles, (line) => SUB_13PX_RE.test(line))).toEqual([]);
  });
});
