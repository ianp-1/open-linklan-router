import { afterEach, describe, expect, test } from "bun:test";
import { QueryClient } from "@tanstack/react-query";
import type { ChargingState, PowerChargingStatus, RouterStatus, SseEvent } from "@/api/types";
import { deriveLanSlash24 } from "@/components/services/TailscaleTab";
import { applySseEventToCache } from "@/hooks/sseCacheReducer";
import { parseLpaActivationCode } from "@/lib/qr";
import { inferDeskChargePreset, STALE_WATCHDOG_MS } from "@/lib/sse";
import { SseClient, type SseConnectionStatus } from "@/lib/sseClient";
import { installFakeClock, MockDocument, MockEventSource, readFixture } from "./test-helpers";

/** Deterministic Mulberry32 PRNG for reproducible property tests. */
function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function randInt(rng: () => number, min: number, max: number): number {
  return min + Math.floor(rng() * (max - min + 1));
}

function pick<T>(rng: () => number, items: readonly T[]): T {
  return items[Math.floor(rng() * items.length)] as T;
}

const origEventSource = globalThis.EventSource;
const origDocument = globalThis.document;
const origFetch = globalThis.fetch;
let restoreClock: (() => void) | null = null;

afterEach(() => {
  MockEventSource.instances = [];
  globalThis.EventSource = origEventSource;
  globalThis.document = origDocument;
  globalThis.fetch = origFetch;
  restoreClock?.();
  restoreClock = null;
});

describe("Historical bug invariants (property-based)", () => {
  /**
   * Commit d5bac9d (#129) + Commit b28fac7 (#118):
   * Power SSE ticks must keep `power-charging.desk_preset` strictly synchronized via
   * `inferDeskChargePreset(enable_sc, sc_tuisoc)` and propagate `router_watts` without
   * clobbering unrelated cached PowerChargingStatus fields.
   */
  test("Power SSE reducer preserves desk_preset invariant and propagates router_watts across 200 random streams", () => {
    const rng = mulberry32(0x129b28fa);
    const baseCharging = readFixture<PowerChargingStatus>("power-charging.json");
    const baseStatus = readFixture<RouterStatus>("status.json");
    const socChoices = [50, 55, 60, 65, 70, 75, 80, 85, 90, 95, 100] as const;
    const states: readonly ChargingState[] = ["charging", "capped", "full", "discharging"];

    const qc = new QueryClient();
    qc.setQueryData<PowerChargingStatus>(["power-charging"], {
      ...baseCharging,
      enable_sc: true,
      sc_tuisoc: 80,
      desk_preset: "daily_80",
      sc_ibat_limit: 1750,
    });
    qc.setQueryData<RouterStatus>(["status"], baseStatus);

    for (let i = 0; i < 200; i++) {
      const enableSc = rng() > 0.25;
      const scTuisoc = pick(rng, socChoices);
      const batteryPct = randInt(rng, 1, 100);
      const chargingState = pick(rng, states);
      const chargingWatts = chargingState === "charging" ? Number((rng() * 15).toFixed(2)) : 0;
      const routerWatts = Number((0.5 + rng() * 6.5).toFixed(3));
      const anomaly = rng() > 0.85;

      const event: SseEvent = {
        type: "Power",
        data: {
          battery_pct: batteryPct,
          charging_state: chargingState,
          charging_watts: chargingWatts,
          router_watts: routerWatts,
          enable_sc: enableSc,
          sc_tuisoc: scTuisoc,
          charge_full_design_anomaly: anomaly,
          highest_temp_c: 35 + randInt(rng, 0, 20),
          thermals: [],
        },
      };

      applySseEventToCache(qc, event);

      const nextCharging = qc.getQueryData<PowerChargingStatus>(["power-charging"]);
      const nextStatus = qc.getQueryData<RouterStatus>(["status"]);
      const expectedPreset = inferDeskChargePreset(enableSc, scTuisoc);

      expect(nextCharging?.enable_sc).toBe(enableSc);
      expect(nextCharging?.sc_tuisoc).toBe(scTuisoc);
      expect(nextCharging?.desk_preset).toBe(expectedPreset);
      expect(nextCharging?.router_watts).toBe(routerWatts);
      expect(nextCharging?.sc_ibat_limit).toBe(1750);
      expect(nextStatus?.router_watts).toBe(routerWatts);
      expect(nextStatus?.enable_sc).toBe(enableSc);
      expect(nextStatus?.sc_tuisoc).toBe(scTuisoc);
    }
    qc.clear();
  });

  /**
   * Commit 9671c3a (#64):
   * `parseLpaActivationCode` must accept bare `1$<smdp>[$<matchingId>...]` codes equivalently
   * to `LPA:1$<smdp>[$<matchingId>...]` (case-insensitive) while rejecting wrong versions or
   * empty SM-DP+ hosts.
   */
  test("parseLpaActivationCode treats bare 1$ equivalently to LPA:1$ across 250 random codes", () => {
    const rng = mulberry32(0x9671c3a);
    const tlds = ["example.com", "rsp.example.net", "smdp.example.org"] as const;
    const alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ0123456789-";
    const randToken = (len: number) =>
      Array.from({ length: len }, () => alphabet[randInt(rng, 0, alphabet.length - 1)]).join("");

    for (let i = 0; i < 250; i++) {
      const host = `smdp-${randInt(rng, 1, 999)}.${pick(rng, tlds)}`;
      const matchingId = rng() > 0.15 ? `MATCH-${randToken(8)}` : "";
      const oid = rng() > 0.5 ? `1.3.6.1.4.1.${randInt(rng, 100, 9999)}` : "";
      const ccFlag = rng() > 0.5 ? "1" : "";
      const body = [host, matchingId, oid, ccFlag].join("$");

      const canonical = parseLpaActivationCode(`LPA:1$${body}`);
      const lower = parseLpaActivationCode(`  lpa:1$${body}  `);
      const bare = parseLpaActivationCode(`1$${body}`);
      const bareTrim = parseLpaActivationCode(`\t1$${body}\n`);

      expect(canonical.valid).toBe(true);
      expect(canonical.smdp).toBe(host);
      expect(canonical.matchingId).toBe(matchingId);
      expect(canonical.oid).toBe(oid || null);
      expect(canonical.ccRequired).toBe(ccFlag === "1");

      expect(lower).toEqual(canonical);
      expect(bare).toEqual(canonical);
      expect(bareTrim).toEqual(canonical);

      // Wrong version or blank SM-DP+ must always fail.
      const badVer = pick(rng, ["0$", "2$", "LPA:2$", "LPA:$", ""]);
      expect(parseLpaActivationCode(`${badVer}${body}`).valid).toBe(false);
      expect(parseLpaActivationCode(`1$$${matchingId}`).valid).toBe(false);
      expect(parseLpaActivationCode("1$").valid).toBe(false);
    }
  });

  /**
   * Commit 4f69393 (#30):
   * Once SSE transitions to `stale` or `offline`, any number of bare `onopen` events without a
   * real parsed SSE frame must NEVER flap status back to `live`; only a real frame restores `live`.
   * Visibility hidden/visible transitions pause and resume cleanly without leaking EventSources.
   */
  test("SseClient never flaps stale/offline -> live on bare onopen across randomized sequences", () => {
    const rng = mulberry32(0x4f69393);
    const clock = installFakeClock();
    restoreClock = () => clock.restore();

    globalThis.EventSource = MockEventSource as unknown as typeof EventSource;
    const doc = new MockDocument();
    globalThis.document = doc as unknown as Document;
    globalThis.fetch = (async () => new Response("ok", { status: 200 })) as typeof fetch;

    const statuses: SseConnectionStatus[] = [];
    let currentStatus: SseConnectionStatus = "connecting";
    const client = new SseClient({
      enabled: true,
      esimDownloadActive: false,
      onEvent: () => {},
      onStatusChange: (s) => {
        currentStatus = s;
        statuses.push(s);
      },
    });
    client.start();

    // Initial connecting -> live on first open is allowed.
    MockEventSource.instances.at(-1)?.emitOpen();
    expect(currentStatus).toBe("live");

    for (let round = 0; round < 30; round++) {
      // Force either stale (watchdog silence) or offline (closed error).
      if (rng() > 0.5) {
        clock.advance(STALE_WATCHDOG_MS + 1500);
        expect(currentStatus).toBe("stale");
      } else {
        MockEventSource.instances.at(-1)?.emitError(true);
        expect(currentStatus).toBe("offline");
        clock.advance(11_000);
      }

      // Fire 1..5 bare onopen reconnects without any data frames: MUST NOT flap to live!
      const opens = randInt(rng, 1, 5);
      for (let k = 0; k < opens; k++) {
        MockEventSource.instances.at(-1)?.emitOpen();
        expect(currentStatus).not.toBe("live");
      }

      // Now deliver a real Power frame -> MUST recover to live.
      MockEventSource.instances.at(-1)?.emit("Power", {
        type: "Power",
        data: {
          battery_pct: 80,
          charging_state: "capped",
          charging_watts: 0,
          router_watts: 2.1,
          enable_sc: true,
          sc_tuisoc: 80,
          charge_full_design_anomaly: false,
          highest_temp_c: 37,
          thermals: [],
        },
      });
      expect(currentStatus).toBe("live");
    }

    // Hiding tab closes active EventSource; resuming opens a fresh one.
    const beforeHide = MockEventSource.instances.length;
    doc.setVisibility("hidden");
    expect(MockEventSource.instances.at(-1)?.readyState).toBe(MockEventSource.CLOSED);
    doc.setVisibility("visible");
    expect(MockEventSource.instances.length).toBeGreaterThan(beforeHide);

    client.dispose();
  });

  /**
   * Commit 20db0a9 (#145):
   * `deriveLanSlash24` must derive `<a.b.c>.0/24` dynamically from any valid IPv4 router LAN IP
   * (never returning a hardcoded `192.168.43.0/24`) and reject malformed/out-of-range inputs.
   */
  test("deriveLanSlash24 derives dynamic /24 subnets and rejects invalid inputs across 200 random IPs", () => {
    const rng = mulberry32(0x20db0a9);

    for (let i = 0; i < 200; i++) {
      const a = randInt(rng, 1, 254);
      const b = randInt(rng, 0, 255);
      const c = randInt(rng, 0, 255);
      const d = randInt(rng, 1, 254);
      const ip = `${a}.${b}.${c}.${d}`;
      expect(deriveLanSlash24(ip)).toBe(`${a}.${b}.${c}.0/24`);
      expect(deriveLanSlash24(`  ${ip}  `)).toBe(`${a}.${b}.${c}.0/24`);

      // Invalid octets (>255), wrong octet counts, or non-numeric garbage must return null.
      const badOctet = randInt(rng, 256, 999);
      expect(deriveLanSlash24(`${a}.${badOctet}.${c}.${d}`)).toBeNull();
      expect(deriveLanSlash24(`${a}.${b}.${c}`)).toBeNull();
      expect(deriveLanSlash24(`${a}.${b}.${c}.${d}.1`)).toBeNull();
      expect(deriveLanSlash24(`${a}.x.${c}.${d}`)).toBeNull();
    }
    expect(deriveLanSlash24("")).toBeNull();
    expect(deriveLanSlash24(null)).toBeNull();
    expect(deriveLanSlash24(undefined)).toBeNull();
  });
});
