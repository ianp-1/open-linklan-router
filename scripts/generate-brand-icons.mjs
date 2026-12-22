#!/usr/bin/env node
/**
 * Deterministic single-source generator and verifier for open-linklan brand icons.
 *
 * Usage:
 *   node scripts/generate-brand-icons.mjs          # write vectors, icon.json, and PNGs
 *   node scripts/generate-brand-icons.mjs --check  # verify byte-exact vectors, icon.json, and PNG IHDRs
 */

import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const WEB_DIR = path.join(ROOT, "apps/web");
const WEB_PUBLIC = path.join(WEB_DIR, "public");
const IOS_ICON_DIR = path.join(ROOT, "apps/ios/App/AppIcon.icon");
const IOS_ASSETS_DIR = path.join(IOS_ICON_DIR, "Assets");
const IOS_SCRIPTS_DIR = path.join(ROOT, "apps/ios/scripts");

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const MASKABLE_TRANSFORM = "translate(512 512) scale(0.86) translate(-512 -512)";

const PALETTE = {
  lightTop: "#0A7CFF",
  lightBottom: "#0052C2",
  darkTop: "#0A1324",
  darkBottom: "#152542",
  anchor: "#FFFFFF",
  relayGradTop: "#EBF6FF",
  relayGradBottom: "#C2E3FF",
};

const OBSOLETE_IOS_ASSETS = ["arc-inner.svg", "arc-outer.svg", "core-node.svg", "halo.svg"];

function hexToExtendedSrgb(hex) {
  const clean = hex.replace(/^#/, "");
  if (!/^[0-9a-fA-F]{6}$/.test(clean)) {
    throw new Error(`Invalid hex color: ${hex}`);
  }
  const r = (Number.parseInt(clean.slice(0, 2), 16) / 255).toFixed(5);
  const g = (Number.parseInt(clean.slice(2, 4), 16) / 255).toFixed(5);
  const b = (Number.parseInt(clean.slice(4, 6), 16) / 255).toFixed(5);
  return `extended-srgb:${r},${g},${b},1.00000`;
}

function relayGradientDef(id) {
  return [
    `    <linearGradient id="${id}" x1="0" y1="246" x2="0" y2="778" gradientUnits="userSpaceOnUse">`,
    `      <stop offset="0%" stop-color="${PALETTE.relayGradTop}" />`,
    `      <stop offset="100%" stop-color="${PALETTE.relayGradBottom}" />`,
    "    </linearGradient>",
  ].join("\n");
}

function canonicalLinkPrimitives(relayPaint, indent = "  ") {
  return [
    `${indent}<path d="M 438 324 H 629 M 395 700 H 586" fill="none" stroke="${relayPaint}" stroke-width="44" stroke-linecap="butt" />`,
    `${indent}<path d="M 404.6 404.6 L 619.4 619.4" fill="none" stroke="${PALETTE.anchor}" stroke-width="56" stroke-linecap="butt" />`,
  ].join("\n");
}

function canonicalRelayNodePrimitives(relayPaint, indent = "  ") {
  return [
    `${indent}<circle cx="700" cy="324" r="78" fill="${relayPaint}" />`,
    `${indent}<circle cx="324" cy="700" r="78" fill="${relayPaint}" />`,
  ].join("\n");
}

function canonicalAnchorRingPrimitives(indent = "  ") {
  return [
    `${indent}<circle cx="324" cy="324" r="94" fill="none" stroke="${PALETTE.anchor}" stroke-width="52" />`,
    `${indent}<circle cx="700" cy="700" r="94" fill="none" stroke="${PALETTE.anchor}" stroke-width="52" />`,
  ].join("\n");
}

function buildIosLinksSvg() {
  return [
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">',
    "  <defs>",
    relayGradientDef("relayLinkGrad"),
    "  </defs>",
    canonicalLinkPrimitives("url(#relayLinkGrad)"),
    "</svg>",
    "",
  ].join("\n");
}

function buildIosRelayNodesSvg() {
  return [
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">',
    "  <defs>",
    relayGradientDef("relayNodeGrad"),
    "  </defs>",
    canonicalRelayNodePrimitives("url(#relayNodeGrad)"),
    "</svg>",
    "",
  ].join("\n");
}

function buildIosAnchorRingsSvg() {
  return [
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">',
    canonicalAnchorRingPrimitives(),
    "</svg>",
    "",
  ].join("\n");
}

function buildCanonicalRasterSvg(size, { transform = null, rx = 0 } = {}) {
  const openGroup = transform ? `  <g transform="${transform}">` : "  <g>";
  const bgRect =
    rx > 0
      ? `  <rect width="1024" height="1024" rx="${rx}" fill="url(#tileBg)" />`
      : '  <rect width="1024" height="1024" fill="url(#tileBg)" />';
  return [
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="${size}" height="${size}">`,
    "  <defs>",
    '    <linearGradient id="tileBg" x1="0" y1="0" x2="0" y2="1024" gradientUnits="userSpaceOnUse">',
    `      <stop offset="0%" stop-color="${PALETTE.lightTop}" />`,
    `      <stop offset="100%" stop-color="${PALETTE.lightBottom}" />`,
    "    </linearGradient>",
    relayGradientDef("relayGrad"),
    "  </defs>",
    bgRect,
    openGroup,
    canonicalLinkPrimitives("url(#relayGrad)", "    "),
    canonicalRelayNodePrimitives("url(#relayGrad)", "    "),
    canonicalAnchorRingPrimitives("    "),
    "  </g>",
    "</svg>",
    "",
  ].join("\n");
}

function buildFaviconSvg() {
  return buildCanonicalRasterSvg(32, { rx: 224 });
}

function buildIconComposerJson() {
  const doc = {
    "fill-specializations": [
      {
        value: {
          "linear-gradient": [hexToExtendedSrgb(PALETTE.lightTop), hexToExtendedSrgb(PALETTE.lightBottom)],
        },
      },
      {
        appearance: "dark",
        value: {
          "linear-gradient": [hexToExtendedSrgb(PALETTE.darkTop), hexToExtendedSrgb(PALETTE.darkBottom)],
        },
      },
    ],
    groups: [
      {
        layers: [
          { glass: true, "image-name": "links.svg", name: "links" },
          { glass: true, "image-name": "relay-nodes.svg", name: "relay-nodes" },
          { glass: true, "image-name": "anchor-rings.svg", name: "anchor-rings" },
        ],
        shadow: { kind: "neutral", opacity: 0.35 },
        translucency: { enabled: true, value: 0.35 },
      },
    ],
    "supported-platforms": {
      squares: "shared",
    },
  };
  return `${JSON.stringify(doc, null, 2).replace(/": /g, '" : ')}\n`;
}

const TEXT_OUTPUTS = [
  { path: path.join(WEB_PUBLIC, "favicon.svg"), content: buildFaviconSvg() },
  { path: path.join(IOS_ICON_DIR, "icon.json"), content: buildIconComposerJson() },
  { path: path.join(IOS_ASSETS_DIR, "links.svg"), content: buildIosLinksSvg() },
  { path: path.join(IOS_ASSETS_DIR, "relay-nodes.svg"), content: buildIosRelayNodesSvg() },
  { path: path.join(IOS_ASSETS_DIR, "anchor-rings.svg"), content: buildIosAnchorRingsSvg() },
];

const EXPECTED_IOS_LAYERS = ["links.svg", "relay-nodes.svg", "anchor-rings.svg"];

const PNG_OUTPUTS = [
  {
    path: path.join(WEB_PUBLIC, "favicon-32x32.png"),
    width: 32,
    height: 32,
    colorType: 6,
    svg: () => buildFaviconSvg(),
  },
  {
    path: path.join(WEB_PUBLIC, "apple-touch-icon.png"),
    width: 180,
    height: 180,
    colorType: 2,
    svg: () => buildCanonicalRasterSvg(180),
  },
  {
    path: path.join(WEB_PUBLIC, "icon-192.png"),
    width: 192,
    height: 192,
    colorType: 2,
    svg: () => buildCanonicalRasterSvg(192),
  },
  {
    path: path.join(WEB_PUBLIC, "icon-512.png"),
    width: 512,
    height: 512,
    colorType: 2,
    svg: () => buildCanonicalRasterSvg(512),
  },
  {
    path: path.join(WEB_PUBLIC, "icon-512-maskable.png"),
    width: 512,
    height: 512,
    colorType: 2,
    svg: () => buildCanonicalRasterSvg(512, { transform: MASKABLE_TRANSFORM }),
  },
  {
    path: path.join(IOS_SCRIPTS_DIR, "icon.png"),
    width: 1024,
    height: 1024,
    colorType: 2,
    svg: () => buildCanonicalRasterSvg(1024),
  },
];

const CRC_TABLE = new Uint32Array(256);
for (let i = 0; i < 256; i += 1) {
  let c = i;
  for (let k = 0; k < 8; k += 1) {
    c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  CRC_TABLE[i] = c >>> 0;
}

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const typeBuf = Buffer.from(type, "ascii");
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(data.length, 0);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([lenBuf, typeBuf, data, crcBuf]);
}

function paethPredictor(a, b, c) {
  const p = a + b - c;
  const pa = Math.abs(p - a);
  const pb = Math.abs(p - b);
  const pc = Math.abs(p - c);
  if (pa <= pb && pa <= pc) return a;
  if (pb <= pc) return b;
  return c;
}

function filterScore(row) {
  let sum = 0;
  for (let i = 0; i < row.length; i += 1) {
    const v = row[i];
    sum += v < 128 ? v : 256 - v;
  }
  return sum;
}

function encodePng(width, height, colorType, rgba) {
  const bpp = colorType === 2 ? 3 : 4;
  const stride = width * bpp;
  const pixels = Buffer.alloc(height * stride);

  if (colorType === 2) {
    for (let i = 0, j = 0; i < rgba.length; i += 4, j += 3) {
      if (rgba[i + 3] !== 255) {
        throw new Error(`Expected opaque pixel at byte offset ${i}, got alpha=${rgba[i + 3]}`);
      }
      pixels[j] = rgba[i];
      pixels[j + 1] = rgba[i + 1];
      pixels[j + 2] = rgba[i + 2];
    }
  } else {
    Buffer.from(rgba).copy(pixels);
  }

  const filtered = Buffer.alloc(height * (stride + 1));
  const candidates = Array.from({ length: 5 }, () => Buffer.alloc(stride));

  for (let y = 0; y < height; y += 1) {
    const rowStart = y * stride;
    const prevStart = (y - 1) * stride;

    for (let x = 0; x < stride; x += 1) {
      const raw = pixels[rowStart + x];
      const left = x >= bpp ? pixels[rowStart + x - bpp] : 0;
      const up = y > 0 ? pixels[prevStart + x] : 0;
      const upLeft = y > 0 && x >= bpp ? pixels[prevStart + x - bpp] : 0;

      candidates[0][x] = raw;
      candidates[1][x] = (raw - left) & 0xff;
      candidates[2][x] = (raw - up) & 0xff;
      candidates[3][x] = (raw - ((left + up) >> 1)) & 0xff;
      candidates[4][x] = (raw - paethPredictor(left, up, upLeft)) & 0xff;
    }

    let bestType = 0;
    let bestScore = filterScore(candidates[0]);
    for (let t = 1; t < 5; t += 1) {
      const score = filterScore(candidates[t]);
      if (score < bestScore) {
        bestScore = score;
        bestType = t;
      }
    }

    const outOffset = y * (stride + 1);
    filtered[outOffset] = bestType;
    candidates[bestType].copy(filtered, outOffset + 1);
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = colorType;
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const idat = zlib.deflateSync(filtered, { level: 9, memLevel: 9 });
  return Buffer.concat([
    PNG_SIGNATURE,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", idat),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

function encodeIcoFromPng(pngBuf, width, height) {
  const header = Buffer.alloc(22);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(1, 4);
  header[6] = width >= 256 ? 0 : width;
  header[7] = height >= 256 ? 0 : height;
  header[8] = 0;
  header[9] = 0;
  header.writeUInt16LE(1, 10);
  header.writeUInt16LE(32, 12);
  header.writeUInt32LE(pngBuf.length, 14);
  header.writeUInt32LE(22, 18);
  return Buffer.concat([header, pngBuf]);
}

function findChromium() {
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

function loadPlaywright() {
  const require = createRequire(path.join(WEB_DIR, "package.json"));
  return require("playwright-core");
}

function rel(p) {
  return path.relative(ROOT, p).replace(/\\/g, "/");
}

async function generateAll() {
  const executablePath = findChromium();
  if (!executablePath) {
    throw new Error("Could not find Chromium. Set PLAYWRIGHT_EXECUTABLE_PATH or install Playwright Chromium.");
  }

  fs.mkdirSync(WEB_PUBLIC, { recursive: true });
  fs.mkdirSync(IOS_ASSETS_DIR, { recursive: true });
  fs.mkdirSync(IOS_SCRIPTS_DIR, { recursive: true });

  for (const name of OBSOLETE_IOS_ASSETS) {
    const obsoletePath = path.join(IOS_ASSETS_DIR, name);
    if (fs.existsSync(obsoletePath)) {
      fs.unlinkSync(obsoletePath);
      console.log(`removed ${rel(obsoletePath)}`);
    }
  }

  for (const out of TEXT_OUTPUTS) {
    fs.writeFileSync(out.path, out.content, "utf8");
    console.log(`wrote   ${rel(out.path)} (${Buffer.byteLength(out.content, "utf8")} B)`);
  }

  const { chromium } = loadPlaywright();
  const browser = await chromium.launch({ executablePath, headless: true });
  try {
    const page = await browser.newPage({ viewport: { width: 1024, height: 1024 }, deviceScaleFactor: 1 });
    for (const spec of PNG_OUTPUTS) {
      const svg = spec.svg();
      const rgbaBytes = await page.evaluate(
        async ({ svgMarkup, width, height, opaque }) => {
          const canvas = document.createElement("canvas");
          canvas.width = width;
          canvas.height = height;
          const ctx = canvas.getContext("2d", { alpha: !opaque });
          if (!ctx) throw new Error("2D canvas context unavailable");
          ctx.imageSmoothingEnabled = true;
          ctx.imageSmoothingQuality = "high";
          if (opaque) {
            ctx.fillStyle = "#0052C2";
            ctx.fillRect(0, 0, width, height);
          } else {
            ctx.clearRect(0, 0, width, height);
          }
          const img = new Image();
          img.width = width;
          img.height = height;
          img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svgMarkup)}`;
          await img.decode();
          ctx.drawImage(img, 0, 0, width, height);
          const data = ctx.getImageData(0, 0, width, height).data;
          let binary = "";
          const chunk = 0x8000;
          for (let i = 0; i < data.length; i += chunk) {
            binary += String.fromCharCode(...data.subarray(i, i + chunk));
          }
          return btoa(binary);
        },
        { svgMarkup: svg, width: spec.width, height: spec.height, opaque: spec.colorType === 2 },
      );
      const rgba = Buffer.from(rgbaBytes, "base64");
      const png = encodePng(spec.width, spec.height, spec.colorType, rgba);
      fs.writeFileSync(spec.path, png);
      console.log(`wrote   ${rel(spec.path)} (${png.length} B, ${spec.width}x${spec.height}, colorType=${spec.colorType})`);
      if (path.basename(spec.path) === "favicon-32x32.png") {
        const icoPath = path.join(WEB_PUBLIC, "favicon.ico");
        const ico = encodeIcoFromPng(png, spec.width, spec.height);
        fs.writeFileSync(icoPath, ico);
        console.log(`wrote   ${rel(icoPath)} (${ico.length} B, ${spec.width}x${spec.height}, PNG-in-ICO)`);
      }
    }
  } finally {
    await browser.close();
  }
}

function checkAll() {
  const errors = [];

  for (const out of TEXT_OUTPUTS) {
    if (!fs.existsSync(out.path)) {
      errors.push(`Missing generated file: ${rel(out.path)}`);
      continue;
    }
    const actual = fs.readFileSync(out.path, "utf8");
    if (actual !== out.content) {
      errors.push(`Mismatch in generated file: ${rel(out.path)}`);
    }
  }

  const iconJsonPath = path.join(IOS_ICON_DIR, "icon.json");
  if (fs.existsSync(iconJsonPath)) {
    const iconJson = JSON.parse(fs.readFileSync(iconJsonPath, "utf8"));
    const referenced = iconJson.groups.flatMap((g) => g.layers.map((l) => l["image-name"]));
    for (const name of referenced) {
      const layerPath = path.join(IOS_ASSETS_DIR, name);
      if (!fs.existsSync(layerPath)) {
        errors.push(`icon.json references missing SVG layer: ${rel(layerPath)}`);
      }
    }
    if (fs.existsSync(IOS_ASSETS_DIR)) {
      const present = fs.readdirSync(IOS_ASSETS_DIR).filter((n) => n.endsWith(".svg")).sort();
      const expectedSet = new Set(referenced);
      for (const name of present) {
        if (!expectedSet.has(name)) {
          errors.push(`Orphaned SVG in AppIcon.icon/Assets: ${name}`);
        }
      }
      const missingExpected = EXPECTED_IOS_LAYERS.filter((n) => !expectedSet.has(n));
      if (missingExpected.length > 0) {
        errors.push(`icon.json missing expected layers: ${missingExpected.join(", ")}`);
      }
    }
  }

  for (const spec of PNG_OUTPUTS) {
    if (!fs.existsSync(spec.path)) {
      errors.push(`Missing generated PNG: ${rel(spec.path)}`);
      continue;
    }
    const buf = fs.readFileSync(spec.path);
    if (buf.length < 33 || !buf.subarray(0, 8).equals(PNG_SIGNATURE)) {
      errors.push(`Invalid PNG signature: ${rel(spec.path)}`);
      continue;
    }
    const chunkLen = buf.readUInt32BE(8);
    const chunkType = buf.subarray(12, 16).toString("ascii");
    if (chunkLen !== 13 || chunkType !== "IHDR") {
      errors.push(`Invalid PNG IHDR chunk in ${rel(spec.path)}: type=${chunkType}, len=${chunkLen}`);
      continue;
    }
    const width = buf.readUInt32BE(16);
    const height = buf.readUInt32BE(20);
    const bitDepth = buf[24];
    const colorType = buf[25];
    if (width !== spec.width || height !== spec.height || bitDepth !== 8 || colorType !== spec.colorType) {
      errors.push(
        `Unexpected IHDR in ${rel(spec.path)}: got (${width}x${height}, depth=${bitDepth}, colorType=${colorType}), expected (${spec.width}x${spec.height}, depth=8, colorType=${spec.colorType})`,
      );
    }
    if (buf.subarray(buf.length - 8, buf.length - 4).toString("ascii") !== "IEND") {
      errors.push(`Missing trailing IEND chunk in ${rel(spec.path)}`);
    }
  }

  const favicon32Path = path.join(WEB_PUBLIC, "favicon-32x32.png");
  const faviconIcoPath = path.join(WEB_PUBLIC, "favicon.ico");
  if (!fs.existsSync(faviconIcoPath)) {
    errors.push(`Missing generated ICO: ${rel(faviconIcoPath)}`);
  } else {
    const ico = fs.readFileSync(faviconIcoPath);
    const expectedHeader = Buffer.from([0x00, 0x00, 0x01, 0x00, 0x01, 0x00]);
    if (ico.length < 22 || !ico.subarray(0, 6).equals(expectedHeader)) {
      errors.push(`Invalid ICO header in ${rel(faviconIcoPath)}`);
    } else {
      const icoW = ico[6] === 0 ? 256 : ico[6];
      const icoH = ico[7] === 0 ? 256 : ico[7];
      const payloadLen = ico.readUInt32LE(14);
      const payloadOff = ico.readUInt32LE(18);
      if (icoW !== 32 || icoH !== 32 || payloadOff !== 22 || payloadOff + payloadLen !== ico.length) {
        errors.push(
          `Unexpected ICO directory entry in ${rel(faviconIcoPath)}: ${icoW}x${icoH}, offset=${payloadOff}, len=${payloadLen}, fileLen=${ico.length}`,
        );
      } else if (fs.existsSync(favicon32Path)) {
        const png32 = fs.readFileSync(favicon32Path);
        if (!ico.subarray(22).equals(png32)) {
          errors.push(`ICO payload in ${rel(faviconIcoPath)} does not match ${rel(favicon32Path)}`);
        }
      }
    }
  }

  const sidebarPath = path.join(WEB_DIR, "src/components/SidebarNav.tsx");
  if (!fs.existsSync(sidebarPath)) {
    errors.push(`Missing SidebarNav component: ${rel(sidebarPath)}`);
  } else {
    const sidebarSrc = fs.readFileSync(sidebarPath, "utf8");
    const requiredSnippets = [
      'viewBox="0 0 1024 1024"',
      "M 438 324 H 629 M 395 700 H 586",
      "M 404.6 404.6 L 619.4 619.4",
    ];
    for (const snippet of requiredSnippets) {
      if (!sidebarSrc.includes(snippet)) {
        errors.push(`SidebarNav.tsx missing canonical BrandMark snippet: ${snippet}`);
      }
    }
  }

  if (errors.length > 0) {
    for (const err of errors) {
      console.error(`ERROR: ${err}`);
    }
    process.exitCode = 1;
    return;
  }
  console.log(`brand-icons check passed (${TEXT_OUTPUTS.length} vector/json, ${PNG_OUTPUTS.length} PNGs, 1 ICO, SidebarNav).`);
}

if (process.argv.includes("--check")) {
  checkAll();
} else {
  await generateAll();
}
