import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import https from "node:https";
import { createRequire } from "node:module";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import zlib from "node:zlib";

export function assert(cond, msg) {
  if (!cond) throw new Error(msg);
}

export async function pollUntil(fn, { timeoutMs = 15000, intervalMs = 50, label = "condition" } = {}) {
  const deadline = Date.now() + timeoutMs;
  let lastErr = null;
  while (Date.now() < deadline) {
    try {
      const res = await fn();
      if (res) return res;
    } catch (err) {
      lastErr = err;
    }
    await new Promise((r) => setTimeout(r, intervalMs));
  }
  const detail = lastErr instanceof Error ? `: ${lastErr.message}` : "";
  throw new Error(`Timed out waiting for ${label}${detail}`);
}

export function findChromium() {
  const envPath = process.env.PLAYWRIGHT_EXECUTABLE_PATH;
  if (envPath && fs.existsSync(envPath)) return envPath;

  const cacheRoots = [
    process.env.PLAYWRIGHT_BROWSERS_PATH,
    process.env.LOCALAPPDATA ? path.join(process.env.LOCALAPPDATA, "ms-playwright") : null,
    path.join(os.homedir(), ".cache", "ms-playwright"),
    path.join(os.homedir(), "Library", "Caches", "ms-playwright"),
  ].filter(Boolean);

  for (const root of cacheRoots) {
    if (!fs.existsSync(root)) continue;
    const dirs = fs
      .readdirSync(root, { withFileTypes: true })
      .filter((d) => d.isDirectory() && d.name.startsWith("chromium-"))
      .map((d) => d.name)
      .sort((a, b) => Number(b.replace(/\D+/g, "")) - Number(a.replace(/\D+/g, "")));
    for (const dir of dirs) {
      const candidates = [
        path.join(root, dir, "chrome-win64", "chrome.exe"),
        path.join(root, dir, "chrome-linux64", "chrome"),
        path.join(root, dir, "chrome-linux", "chrome"),
        path.join(root, dir, "chrome-mac-arm64", "Google Chrome for Testing.app", "Contents", "MacOS", "Google Chrome for Testing"),
        path.join(root, dir, "chrome-mac-x64", "Google Chrome for Testing.app", "Contents", "MacOS", "Google Chrome for Testing"),
        path.join(root, dir, "chrome-mac", "Chromium.app", "Contents", "MacOS", "Chromium"),
      ];
      const hit = candidates.find((p) => fs.existsSync(p));
      if (hit) return hit;
    }
  }

  const systemCandidates = [
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
    "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/usr/bin/google-chrome",
  ];
  return systemCandidates.find((p) => fs.existsSync(p)) ?? null;
}

export function loadPlaywright(webDir) {
  const require = createRequire(path.join(webDir, "package.json"));
  return require("playwright-core");
}

export function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      const port = typeof addr === "object" && addr ? addr.port : 0;
      srv.close((err) => (err ? reject(err) : resolve(port)));
    });
  });
}

function fetchText(url) {
  const transport = url.startsWith("https://") ? https : http;
  return new Promise((resolve, reject) => {
    const req = transport.get(url, (res) => {
      const chunks = [];
      res.on("data", (chunk) => chunks.push(chunk));
      res.on("end", () => {
        try {
          const raw = Buffer.concat(chunks);
          const enc = String(res.headers["content-encoding"] ?? "").toLowerCase();
          const buf = enc.includes("gzip")
            ? zlib.gunzipSync(raw)
            : enc.includes("deflate")
              ? zlib.inflateSync(raw)
              : raw;
          resolve({ status: res.statusCode ?? 0, body: buf.toString("utf8") });
        } catch (err) {
          reject(err);
        }
      });
    });
    req.on("error", reject);
    req.setTimeout(1500, () => req.destroy(new Error("HTTP probe timeout")));
  });
}

export async function waitForReady(url, child = null, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (child && child.exitCode !== null) {
      throw new Error(`Vite preview exited early with code ${child.exitCode}`);
    }
    try {
      const { status, body } = await fetchText(url);
      if (status === 200 && /<div id=["']root["']/i.test(body)) return;
    } catch {
      // Server still starting
    }
    await new Promise((r) => setTimeout(r, 25));
  }
  throw new Error(`Timed out waiting for ${url} readiness`);
}

export async function startVitePreview(webDir, noBuild) {
  const viteBin = path.join(webDir, "node_modules", "vite", "bin", "vite.js");
  assert(fs.existsSync(viteBin), `Missing Vite binary at ${viteBin}. Run bun install --cwd apps/web.`);
  if (!noBuild || !fs.existsSync(path.join(webDir, "dist", "index.html"))) {
    const bunCmd = process.platform === "win32" ? "bun.exe" : "bun";
    const build = spawnSync(bunCmd, ["run", "--cwd", webDir, "build"], { stdio: "inherit" });
    assert(build.status === 0, `Web build failed with exit ${build.status}`);
  }
  const port = await getFreePort();
  const baseUrl = `http://127.0.0.1:${port}`;
  const serverLogs = [];
  const child = spawn(process.execPath, [viteBin, "preview", "--host", "127.0.0.1", "--port", String(port), "--strictPort"], {
    cwd: webDir,
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stdout.on("data", (d) => serverLogs.push(d.toString("utf8")));
  child.stderr.on("data", (d) => serverLogs.push(d.toString("utf8")));
  await waitForReady(`${baseUrl}/`, child);
  return { baseUrl, child, serverLogs };
}

export async function stopChild(child) {
  if (!child || child.exitCode !== null) return;
  child.kill("SIGTERM");
  await Promise.race([
    new Promise((r) => child.once("exit", r)),
    new Promise((r) => setTimeout(r, 400)),
  ]);
  if (child.exitCode === null) child.kill("SIGKILL");
}

export class DiagnosticsTracker {
  constructor(targetOrigin) {
    this.targetOrigin = targetOrigin;
    this.consoleErrors = [];
    this.pageErrors = [];
    this.failedRequests = [];
    this.httpErrors = [];
    this.externalRequests = [];
    this.expected401Depth = 0;
    this.expectedDenylist403Depth = 0;
    this.allowed401Count = 0;
    this.allowed403Count = 0;
  }

  async withExpected401(fn) {
    this.expected401Depth += 1;
    try {
      return await fn();
    } finally {
      this.expected401Depth -= 1;
    }
  }

  async withDenylist403(fn) {
    this.expectedDenylist403Depth += 1;
    try {
      return await fn();
    } finally {
      this.expectedDenylist403Depth -= 1;
    }
  }

  attachPage(page) {
    page.on("console", (msg) => {
      if (msg.type() !== "error") return;
      const text = msg.text();
      const loc = msg.location()?.url ?? "";
      if (this.expected401Depth > 0 && text.includes("401") && loc.startsWith(`${this.targetOrigin}/api/`)) {
        return;
      }
      if (this.expectedDenylist403Depth > 0 && text.includes("403") && loc.startsWith(`${this.targetOrigin}/api/modem/at`)) {
        return;
      }
      this.consoleErrors.push(loc ? `${text} (${loc})` : text);
    });

    page.on("pageerror", (err) => {
      this.pageErrors.push(err.message);
    });

    page.on("requestfailed", (req) => {
      const errText = req.failure()?.errorText ?? "failed";
      const reqUrl = req.url();
      let sameOrigin = false;
      try {
        sameOrigin = new URL(reqUrl).origin === this.targetOrigin;
      } catch {
        sameOrigin = false;
      }
      if (sameOrigin && errText.includes("ERR_ABORTED")) {
        return;
      }
      this.failedRequests.push(`${reqUrl} (${errText})`);
    });

    page.on("response", (res) => {
      const status = res.status();
      if (status < 400) return;
      const resUrl = res.url();
      if (status === 401 && this.expected401Depth > 0 && resUrl.startsWith(`${this.targetOrigin}/api/`)) {
        this.allowed401Count += 1;
        return;
      }
      if (status === 403 && this.expectedDenylist403Depth > 0 && resUrl.startsWith(`${this.targetOrigin}/api/modem/at`)) {
        this.allowed403Count += 1;
        return;
      }
      this.httpErrors.push(`${status} ${resUrl}`);
    });

    page.on("request", (req) => {
      const reqUrl = req.url();
      if (reqUrl.startsWith("http://") || reqUrl.startsWith("https://")) {
        if (new URL(reqUrl).origin !== this.targetOrigin) {
          this.externalRequests.push(reqUrl);
        }
      }
    });
  }

  hasErrors() {
    return (
      this.consoleErrors.length > 0 ||
      this.pageErrors.length > 0 ||
      this.failedRequests.length > 0 ||
      this.httpErrors.length > 0 ||
      this.externalRequests.length > 0
    );
  }
}

export function buildAppUrl(baseUrl, routePath, { theme = null } = {}) {
  const cleanPath = routePath.startsWith("/") ? routePath : `/${routePath}`;
  const url = new URL(`${baseUrl}${cleanPath}`);
  if (theme) url.searchParams.set("theme", theme);
  return url.toString();
}

export async function assertRenderedAndNoOverflow(page, label) {
  const metrics = await page.evaluate(() => {
    const root = document.getElementById("root");
    const rect = root?.getBoundingClientRect();
    const textLen = (root?.innerText ?? "").trim().length;
    return {
      hasRoot: Boolean(root),
      height: rect?.height ?? 0,
      textLen,
      scrollWidth: document.documentElement.scrollWidth,
      innerWidth: window.innerWidth,
      overflow: document.documentElement.scrollWidth - window.innerWidth,
    };
  });
  assert(metrics.hasRoot && metrics.height > 0 && metrics.textLen > 0, `${label}: #root rendered empty`);
  assert(
    metrics.scrollWidth <= metrics.innerWidth + 1,
    `${label}: horizontal overflow ${metrics.scrollWidth} > ${metrics.innerWidth} + 1`,
  );
  return metrics;
}

export async function assertUiHygiene(page, label, { isMobile = false } = {}) {
  const issues = await page.evaluate(({ checkMobile }) => {
    const violations = [];
    const SKIP_TAGS = new Set(["SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE"]);

    const isVisible = (el) => {
      if (!(el instanceof HTMLElement)) return false;
      if (el.closest(".sr-only") || el.closest('[aria-hidden="true"]')) return false;
      const style = window.getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden" || parseFloat(style.opacity) === 0) {
        return false;
      }
      const rect = el.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0;
    };

    const getAccessibleName = (el) => {
      const ariaLabel = el.getAttribute("aria-label")?.trim();
      if (ariaLabel) return ariaLabel;
      const labelledBy = el.getAttribute("aria-labelledby")?.trim();
      if (labelledBy) {
        const text = labelledBy
          .split(/\s+/)
          .map((id) => document.getElementById(id)?.textContent?.trim() ?? "")
          .filter(Boolean)
          .join(" ");
        if (text) return text;
      }
      if (el.id) {
        const linked = document.querySelector(`label[for="${CSS.escape(el.id)}"]`);
        if (linked?.textContent?.trim()) return linked.textContent.trim();
      }
      const wrappingLabel = el.closest("label");
      if (wrappingLabel?.textContent?.trim()) return wrappingLabel.textContent.trim();
      return (el.innerText ?? "").trim();
    };

    // 1. 13px floor rule (DESIGN.md): filter direct text nodes BEFORE layout/style queries
    const allEls = document.body ? document.body.querySelectorAll("*") : [];
    for (const el of allEls) {
      if (!(el instanceof HTMLElement) || SKIP_TAGS.has(el.tagName)) continue;
      let hasDirectText = false;
      for (const node of el.childNodes) {
        if (node.nodeType === Node.TEXT_NODE && node.textContent && node.textContent.trim().length > 0) {
          hasDirectText = true;
          break;
        }
      }
      if (!hasDirectText) continue;
      if (el.closest("svg") || !isVisible(el)) continue;
      const fontSize = parseFloat(window.getComputedStyle(el).fontSize);
      if (Number.isFinite(fontSize) && fontSize < 12.9) {
        const snippet = (el.textContent ?? "").trim().slice(0, 40);
        violations.push(`font-size ${fontSize.toFixed(1)}px < 13px on <${el.tagName.toLowerCase()}> "${snippet}"`);
      }
    }

    // 2. Accessible names (fixing-accessibility)
    const namedSelector = 'button, a[href], input:not([type="hidden"]), select, textarea, [role="switch"], [role="tab"]';
    for (const el of document.querySelectorAll(namedSelector)) {
      if (!isVisible(el)) continue;
      if (!getAccessibleName(el)) {
        const idHint = el.id ? `#${el.id}` : "";
        const roleHint = el.getAttribute("role") ? `[role="${el.getAttribute("role")}"]` : "";
        violations.push(`missing accessible name on <${el.tagName.toLowerCase()}${idHint}${roleHint}>`);
      }
    }

    // 3. Mobile tap targets (390x844)
    if (checkMobile) {
      const tapSelector = 'button, a[href], [role="tab"], [role="switch"], input:not([type="hidden"]), select';
      for (const el of document.querySelectorAll(tapSelector)) {
        if (!isVisible(el)) continue;
        const ariaLabel = el.getAttribute("aria-label") ?? "";
        if (ariaLabel.startsWith("About ")) continue;
        const rect = el.getBoundingClientRect();
        let effectiveHeight = rect.height;
        const beforeStyle = window.getComputedStyle(el, "::before");
        if (beforeStyle.content !== "none" && beforeStyle.position === "absolute") {
          const bTop = parseFloat(beforeStyle.top);
          const bBottom = parseFloat(beforeStyle.bottom);
          if (Number.isFinite(bTop) && Number.isFinite(bBottom)) {
            effectiveHeight = Math.max(effectiveHeight, rect.height - bTop - bBottom);
          }
        }
        if (effectiveHeight < 40) {
          const name = (getAccessibleName(el) || el.tagName.toLowerCase()).slice(0, 40);
          violations.push(`mobile tap target height ${effectiveHeight.toFixed(1)}px < 40px on "${name}"`);
        }
      }
    }

    // 4. Single-elevation rule (DESIGN.md)
    const nestedCards = document.querySelectorAll('[data-slot="card"] [data-slot="card"]').length;
    if (nestedCards > 0) {
      violations.push(`nested [data-slot="card"] count = ${nestedCards} (expected 0)`);
    }

    return violations;
  }, { checkMobile: isMobile });

  if (issues.length > 0) {
    const preview = issues.slice(0, 15).join("; ");
    const suffix = issues.length > 15 ? ` (+${issues.length - 15} more)` : "";
    throw new Error(`${label}: UI hygiene failed (${issues.length}): ${preview}${suffix}`);
  }
}

export function cardTitle(page, textOrRegex) {
  return page.locator('[data-slot="card-title"]').filter({ hasText: textOrRegex }).first();
}

export async function ensureSwitch(locator, desired) {
  const checked = (await locator.getAttribute("aria-checked")) === "true";
  if (checked !== desired) {
    await locator.click();
  }
}

export async function navigateSpa(page, sectionName, tabMatcher = null) {
  const navBtn = page.getByRole("navigation", { name: "Router sections" }).getByRole("button", { name: sectionName, exact: true });
  await navBtn.click();
  if (tabMatcher) {
    await page.getByRole("tab", { name: tabMatcher }).first().click();
  }
  await page.locator("main").waitFor({ state: "visible", timeout: 10000 });
}

export async function captureScreenshot(page, shotsDir, brainDir, filename, caption, shotsList) {
  const outPath = path.join(shotsDir, filename);
  await page.screenshot({ path: outPath, fullPage: true, animations: "disabled" });
  let brainPath = null;
  if (brainDir) {
    fs.mkdirSync(brainDir, { recursive: true });
    brainPath = path.join(brainDir, filename);
    fs.copyFileSync(outPath, brainPath);
  }
  shotsList.push({ filename, path: outPath, brainPath, caption });
  return outPath;
}
