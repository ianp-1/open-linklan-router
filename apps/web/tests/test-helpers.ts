import fs from "node:fs";
import path from "node:path";

export const FIXTURES_DIR = path.resolve(import.meta.dir, "../../../contracts/fixtures");

export function readFixture<T>(relPath: string): T {
  return JSON.parse(fs.readFileSync(path.join(FIXTURES_DIR, relPath), "utf8")) as T;
}

export function readFixtureText(relPath: string): string {
  return fs.readFileSync(path.join(FIXTURES_DIR, relPath), "utf8");
}

export class MockEventSource {
  static instances: MockEventSource[] = [];
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSED = 2;
  readyState = MockEventSource.OPEN;
  onopen: (() => void) | null = null;
  onmessage: ((ev: MessageEvent<string>) => void) | null = null;
  onerror: (() => void) | null = null;
  private listeners = new Map<string, Array<(ev: MessageEvent<string>) => void>>();

  constructor(public readonly url: string) {
    MockEventSource.instances.push(this);
  }

  addEventListener(type: string, fn: (ev: MessageEvent<string>) => void): void {
    const list = this.listeners.get(type) ?? [];
    list.push(fn);
    this.listeners.set(type, list);
  }

  emit(type: string, payload: unknown): void {
    const ev = { data: JSON.stringify(payload) } as MessageEvent<string>;
    for (const fn of this.listeners.get(type) ?? []) fn(ev);
  }

  emitOpen(): void {
    this.readyState = MockEventSource.OPEN;
    this.onopen?.();
  }

  emitError(closed = false): void {
    if (closed) this.readyState = MockEventSource.CLOSED;
    this.onerror?.();
  }

  close(): void {
    this.readyState = MockEventSource.CLOSED;
  }
}

export class MockDocument {
  visibilityState: DocumentVisibilityState = "visible";
  private listeners = new Map<string, Set<() => void>>();

  addEventListener(type: string, fn: () => void): void {
    const set = this.listeners.get(type) ?? new Set();
    set.add(fn);
    this.listeners.set(type, set);
  }

  removeEventListener(type: string, fn: () => void): void {
    this.listeners.get(type)?.delete(fn);
  }

  setVisibility(next: DocumentVisibilityState): void {
    this.visibilityState = next;
    for (const fn of this.listeners.get("visibilitychange") ?? []) fn();
  }
}

export function installFakeClock() {
  let now = 1_700_000_000_000;
  let nextId = 1;
  const intervals = new Map<number, { fn: () => void; ms: number; nextAt: number }>();
  const origDateNow = Date.now;
  const origSetInterval = globalThis.setInterval;
  const origClearInterval = globalThis.clearInterval;

  Date.now = () => now;
  globalThis.setInterval = ((fn: () => void, ms = 0) => {
    const id = nextId++;
    intervals.set(id, { fn, ms, nextAt: now + ms });
    return id as unknown as ReturnType<typeof setInterval>;
  }) as typeof setInterval;
  globalThis.clearInterval = ((id?: ReturnType<typeof setInterval>) => {
    if (id !== undefined) intervals.delete(id as unknown as number);
  }) as typeof clearInterval;

  return {
    advance(ms: number) {
      const target = now + ms;
      while (true) {
        let earliestId: number | null = null;
        let earliestAt = target + 1;
        for (const [id, entry] of intervals) {
          if (entry.nextAt <= target && entry.nextAt < earliestAt) {
            earliestAt = entry.nextAt;
            earliestId = id;
          }
        }
        if (earliestId === null) break;
        const entry = intervals.get(earliestId);
        if (!entry) break;
        now = entry.nextAt;
        entry.nextAt += entry.ms;
        entry.fn();
      }
      now = target;
    },
    restore() {
      Date.now = origDateNow;
      globalThis.setInterval = origSetInterval;
      globalThis.clearInterval = origClearInterval;
    },
  };
}
