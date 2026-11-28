import { afterEach, describe, expect, it, vi } from "vitest";
import {
  diagnosisStreamUrl,
  endsOwnLease,
  eventStreamUrl,
  openEventStream,
  renewedOwnLease,
  testEventStream,
  type HzEventName
} from "@/lib/api/sse";

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  readyState = 0;
  onopen: ((event: Event) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  closed = false;
  listeners = new Map<string, Set<(event: MessageEvent) => void>>();

  constructor(
    readonly url: string,
    readonly init: EventSourceInit
  ) {
    FakeEventSource.instances.push(this);
  }

  addEventListener(name: string, listener: (event: MessageEvent) => void) {
    if (!this.listeners.has(name)) this.listeners.set(name, new Set());
    this.listeners.get(name)?.add(listener);
  }

  removeEventListener(name: string, listener: (event: MessageEvent) => void) {
    this.listeners.get(name)?.delete(listener);
  }

  close() {
    this.closed = true;
    this.readyState = 2;
  }

  emit(name: string, data: string) {
    for (const listener of this.listeners.get(name) ?? []) listener(new MessageEvent(name, { data }));
  }

  open() {
    this.readyState = 1;
    this.onopen?.(new Event("open"));
  }

  fail(state: 0 | 2) {
    this.readyState = state;
    this.onerror?.(new Event("error"));
  }
}

function setup() {
  FakeEventSource.instances = [];
  const events: Array<[HzEventName, unknown]> = [];
  const states: string[] = [];
  const close = openEventStream(
    { onEvent: (name, payload) => events.push([name, payload]), onStateChange: (state) => states.push(state) },
    (url, init) => new FakeEventSource(url, init) as unknown as EventSource
  );
  return { events, states, close, source: FakeEventSource.instances[0] };
}

describe("openEventStream", () => {
  it("opens one credentialed stream on /api/v1/events/stream", () => {
    const { source } = setup();
    expect(source.url).toBe(eventStreamUrl());
    expect(source.url).toBe("/api/v1/events/stream");
    expect(source.init).toEqual({ withCredentials: true });
  });

  it("parses named events, ignores heartbeats and malformed data", () => {
    const { source, events } = setup();
    source.open();
    source.emit("lease.updated", JSON.stringify({ letterId: "L1", status: "EXPIRED", expiresAt: null, mine: true }));
    source.emit("heartbeat", JSON.stringify({ at: "2026-11-03T00:00:00Z" }));
    source.emit("reply.delivered", "{oops");
    source.emit("letter.available", JSON.stringify({ letterId: "L2", availableAt: "2026-11-03T00:00:00Z" }));
    expect(events).toEqual([
      ["lease.updated", { letterId: "L1", status: "EXPIRED", expiresAt: null, mine: true }],
      ["letter.available", { letterId: "L2", availableAt: "2026-11-03T00:00:00Z" }]
    ]);
  });

  it("emits a synthetic resync after every reconnect (events are not replayed)", () => {
    const { source, events, states } = setup();
    source.open();
    expect(events).toEqual([]);
    source.fail(0);
    source.open();
    source.emit("resync", "{}");
    expect(events).toEqual([
      ["resync", {}],
      ["resync", {}]
    ]);
    expect(states).toEqual(["connecting", "open", "connecting", "open"]);
  });

  it("reports a CLOSED stream and detaches on close()", () => {
    const { source, states, events, close } = setup();
    source.fail(2);
    expect(states.at(-1)).toBe("closed");
    close();
    expect(source.closed).toBe(true);
    source.emit("letter.available", JSON.stringify({ letterId: "L" }));
    expect(events).toEqual([]);
  });

  it("is a no-op without EventSource support", () => {
    const original = globalThis.EventSource;
    vi.stubGlobal("EventSource", undefined);
    try {
      const close = openEventStream({ onEvent: () => undefined });
      expect(() => close()).not.toThrow();
    } finally {
      vi.stubGlobal("EventSource", original);
      vi.unstubAllGlobals();
    }
  });
});

describe("lease.updated helpers (per-recipient `mine` flag)", () => {
  const base = { letterId: "L1", expiresAt: null, mine: true, status: "EXPIRED" as const };
  it("ends only the recipient's own lease on this letter", () => {
    expect(endsOwnLease(base, "L1")).toBe(true);
    expect(endsOwnLease({ ...base, status: "SKIPPED" }, "L1")).toBe(true);
    expect(endsOwnLease({ ...base, mine: false }, "L1")).toBe(false);
    expect(endsOwnLease({ ...base, letterId: "L2" }, "L1")).toBe(false);
    expect(endsOwnLease({ ...base, status: "OFFERED", expiresAt: "2026-11-03T00:15:00Z" }, "L1")).toBe(false);
  });

  it("reports a renewed own lease with its new deadline", () => {
    const renewed = { ...base, status: "OFFERED" as const, expiresAt: "2026-11-03T00:15:00Z" };
    expect(renewedOwnLease(renewed, "L1")).toBe("2026-11-03T00:15:00Z");
    expect(renewedOwnLease({ ...renewed, mine: false }, "L1")).toBeNull();
    expect(renewedOwnLease(base, "L1")).toBeNull();
  });
});

describe("testEventStream", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    FakeEventSource.instances = [];
  });

  it("points at /api/v1/diagnosis/stream", () => {
    expect(diagnosisStreamUrl()).toBe("/api/v1/diagnosis/stream");
  });

  it("opens once, resolves on the first named event, and closes immediately", async () => {
    FakeEventSource.instances = [];
    const pending = testEventStream(diagnosisStreamUrl(), {
      eventName: "diagnosis",
      timeoutMs: 5000,
      factory: (url) => new FakeEventSource(url, {}) as unknown as EventSource
    });
    expect(FakeEventSource.instances).toHaveLength(1);
    const source = FakeEventSource.instances[0];
    expect(source.url).toBe("/api/v1/diagnosis/stream");

    source.open();
    source.emit("diagnosis", JSON.stringify({ at: "2026-11-21T10:00:00Z", sequence: 1 }));
    const result = await pending;
    expect(result.ok).toBe(true);
    if (result.ok) expect(result.firstEventMs).toBeGreaterThanOrEqual(0);
    expect(source.closed).toBe(true);
    expect(FakeEventSource.instances).toHaveLength(1);
  });

  it("closes on first error without reconnecting even when readyState is CONNECTING", async () => {
    FakeEventSource.instances = [];
    const pending = testEventStream("/api/v1/diagnosis/stream", {
      eventName: "diagnosis",
      timeoutMs: 5000,
      factory: (url) => new FakeEventSource(url, {}) as unknown as EventSource
    });
    const source = FakeEventSource.instances[0];
    source.fail(0);
    await expect(pending).resolves.toEqual({ ok: false, reason: "error" });
    expect(source.closed).toBe(true);
    expect(FakeEventSource.instances).toHaveLength(1);
  });

  it("times out cleanly and closes the source", async () => {
    vi.useFakeTimers();
    FakeEventSource.instances = [];
    const pending = testEventStream("/api/v1/diagnosis/stream", {
      eventName: "diagnosis",
      timeoutMs: 1200,
      factory: (url) => new FakeEventSource(url, {}) as unknown as EventSource
    });
    const source = FakeEventSource.instances[0];
    await vi.advanceTimersByTimeAsync(1200);
    await expect(pending).resolves.toEqual({ ok: false, reason: "timeout" });
    expect(source.closed).toBe(true);
  });

  it("closes when aborted via AbortSignal", async () => {
    FakeEventSource.instances = [];
    const controller = new AbortController();
    const pending = testEventStream("/api/v1/diagnosis/stream", {
      eventName: "diagnosis",
      timeoutMs: 5000,
      signal: controller.signal,
      factory: (url) => new FakeEventSource(url, {}) as unknown as EventSource
    });
    const source = FakeEventSource.instances[0];
    controller.abort();
    await expect(pending).resolves.toEqual({ ok: false, reason: "error" });
    expect(source.closed).toBe(true);
  });

  it("reports unsupported when EventSource is unavailable", async () => {
    vi.stubGlobal("EventSource", undefined);
    await expect(testEventStream("/api/v1/diagnosis/stream")).resolves.toEqual({
      ok: false,
      reason: "unsupported"
    });
  });
});
