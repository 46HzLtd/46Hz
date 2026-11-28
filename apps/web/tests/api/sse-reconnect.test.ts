// @vitest-environment jsdom
// The shared stream after the browser gave up on it (a 502/500 from the proxy while hz-server restarts, a 429): a new
// source comes after a growing delay, views get a `resync`, a session that is gone stops it, and never two at once.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  RECONNECT_MAX_MS,
  RECONNECT_MIN_MS,
  openReconnectingEventStream,
  reconnectDelay,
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

  /** The browser's answer to a non-200 reconnect: readyState CLOSED, one error event, no more retries. */
  giveUp() {
    this.readyState = 2;
    this.onerror?.(new Event("error"));
  }
}

const live = () => FakeEventSource.instances.filter((source) => !source.closed);
const latest = () => FakeEventSource.instances.at(-1) as FakeEventSource;

function setup(beforeReopen?: () => Promise<boolean>) {
  FakeEventSource.instances = [];
  const events: Array<[HzEventName, unknown]> = [];
  const states: string[] = [];
  const close = openReconnectingEventStream(
    { onEvent: (name, payload) => events.push([name, payload]), onStateChange: (state) => states.push(state) },
    {
      factory: (url, init) => new FakeEventSource(url, init) as unknown as EventSource,
      beforeReopen,
      // No jitter: every delay is the full one, so the tests can step to it exactly.
      random: () => 0
    }
  );
  return { events, states, close };
}

let visibility: DocumentVisibilityState = "visible";

beforeEach(() => {
  vi.useFakeTimers();
  visibility = "visible";
  Object.defineProperty(document, "visibilityState", { configurable: true, get: () => visibility });
});

afterEach(() => {
  vi.useRealTimers();
});

describe("reconnectDelay", () => {
  it("starts near two seconds, doubles, stops at a minute and is spread by jitter", () => {
    expect(reconnectDelay(0, () => 0)).toBe(RECONNECT_MIN_MS);
    expect(reconnectDelay(1, () => 0)).toBe(RECONNECT_MIN_MS * 2);
    expect(reconnectDelay(2, () => 0)).toBe(RECONNECT_MIN_MS * 4);
    expect(reconnectDelay(10, () => 0)).toBe(RECONNECT_MAX_MS);
    expect(reconnectDelay(1000, () => 0)).toBe(RECONNECT_MAX_MS);
    expect(reconnectDelay(0, () => 1)).toBe(RECONNECT_MIN_MS * 0.75);
    expect(reconnectDelay(10, () => 1)).toBe(RECONNECT_MAX_MS * 0.75);
    for (let i = 0; i < 20; i += 1) {
      const delay = reconnectDelay(3);
      expect(delay).toBeGreaterThanOrEqual(RECONNECT_MIN_MS * 8 * 0.75);
      expect(delay).toBeLessThanOrEqual(RECONNECT_MIN_MS * 8);
    }
  });
});

describe("openReconnectingEventStream", () => {
  it("replaces a source the browser gave up on after the delay, and emits resync once the new one opens", async () => {
    const beforeReopen = vi.fn(async () => true);
    const { events, states, close } = setup(beforeReopen);
    const first = latest();
    first.open();
    first.giveUp();
    expect(states).toEqual(["connecting", "open", "closed"]);
    expect(first.closed).toBe(true);

    await vi.advanceTimersByTimeAsync(RECONNECT_MIN_MS - 1);
    expect(FakeEventSource.instances).toHaveLength(1);
    expect(beforeReopen).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(1);
    expect(beforeReopen).toHaveBeenCalledTimes(1);
    expect(FakeEventSource.instances).toHaveLength(2);
    const second = latest();
    expect(second.init).toEqual({ withCredentials: true });
    expect(events).toEqual([]);

    second.open();
    expect(events).toEqual([["resync", {}]]);
    expect(states.at(-1)).toBe("open");
    // Its events reach the handlers; the dead source's never do.
    second.emit("letter.available", JSON.stringify({ letterId: "L1", availableAt: "2026-11-19T00:00:00Z" }));
    first.emit("letter.available", JSON.stringify({ letterId: "L0", availableAt: "2026-11-19T00:00:00Z" }));
    expect(events.map(([name]) => name)).toEqual(["resync", "letter.available"]);
    close();
  });

  it("waits longer after every failed attempt and starts over once a source opens", async () => {
    const beforeReopen = vi.fn(async () => true);
    const { close } = setup(beforeReopen);
    latest().giveUp();
    await vi.advanceTimersByTimeAsync(RECONNECT_MIN_MS);
    expect(FakeEventSource.instances).toHaveLength(2);

    latest().giveUp();
    await vi.advanceTimersByTimeAsync(RECONNECT_MIN_MS * 2 - 1);
    expect(FakeEventSource.instances).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(FakeEventSource.instances).toHaveLength(3);

    latest().open();
    latest().giveUp();
    await vi.advanceTimersByTimeAsync(RECONNECT_MIN_MS);
    expect(FakeEventSource.instances).toHaveLength(4);
    close();
  });

  it("asks again later while the session read fails (hz-server still restarting)", async () => {
    const beforeReopen = vi.fn<() => Promise<boolean>>().mockRejectedValueOnce(new Error("502")).mockResolvedValue(true);
    const { close } = setup(beforeReopen);
    latest().giveUp();
    await vi.advanceTimersByTimeAsync(RECONNECT_MIN_MS);
    expect(beforeReopen).toHaveBeenCalledTimes(1);
    expect(FakeEventSource.instances).toHaveLength(1);

    await vi.advanceTimersByTimeAsync(RECONNECT_MIN_MS * 2);
    expect(beforeReopen).toHaveBeenCalledTimes(2);
    expect(FakeEventSource.instances).toHaveLength(2);
    close();
  });

  it("stops for good when the session is gone", async () => {
    const beforeReopen = vi.fn(async () => false);
    const { close } = setup(beforeReopen);
    latest().giveUp();
    await vi.advanceTimersByTimeAsync(RECONNECT_MIN_MS);
    expect(beforeReopen).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(RECONNECT_MAX_MS * 10);
    expect(beforeReopen).toHaveBeenCalledTimes(1);
    expect(FakeEventSource.instances).toHaveLength(1);
    close();
  });

  it("tries at once when the page comes back online or visible, but never beside a live source", async () => {
    const beforeReopen = vi.fn(async () => true);
    const { close } = setup(beforeReopen);
    const first = latest();

    // A live source (connecting or open) is left alone.
    window.dispatchEvent(new Event("online"));
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(0);
    expect(beforeReopen).not.toHaveBeenCalled();
    expect(FakeEventSource.instances).toHaveLength(1);
    first.open();

    first.giveUp();
    window.dispatchEvent(new Event("online"));
    await vi.advanceTimersByTimeAsync(0);
    expect(FakeEventSource.instances).toHaveLength(2);
    // The pending timer went with it: still one live source after the delay.
    await vi.advanceTimersByTimeAsync(RECONNECT_MAX_MS);
    expect(FakeEventSource.instances).toHaveLength(2);
    expect(live()).toHaveLength(1);

    latest().giveUp();
    visibility = "hidden";
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(0);
    expect(FakeEventSource.instances).toHaveLength(2);
    visibility = "visible";
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(0);
    expect(FakeEventSource.instances).toHaveLength(3);
    expect(live()).toHaveLength(1);
    close();
  });

  it("starts one attempt at a time while the session read is pending", async () => {
    let answer: (value: boolean) => void = () => undefined;
    const beforeReopen = vi.fn(() => new Promise<boolean>((resolve) => (answer = resolve)));
    const { close } = setup(beforeReopen);
    latest().giveUp();
    await vi.advanceTimersByTimeAsync(RECONNECT_MIN_MS);
    window.dispatchEvent(new Event("online"));
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(RECONNECT_MAX_MS);
    expect(beforeReopen).toHaveBeenCalledTimes(1);
    answer(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(FakeEventSource.instances).toHaveLength(2);
    expect(live()).toHaveLength(1);
    close();
  });

  it("cancels a pending attempt and its listeners on close", async () => {
    const beforeReopen = vi.fn(async () => true);
    const { close, states } = setup(beforeReopen);
    latest().giveUp();
    close();
    await vi.advanceTimersByTimeAsync(RECONNECT_MAX_MS);
    window.dispatchEvent(new Event("online"));
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(0);
    expect(beforeReopen).not.toHaveBeenCalled();
    expect(FakeEventSource.instances).toHaveLength(1);
    expect(states).toEqual(["connecting", "closed"]);
  });

  it("closes the live source on close and reports nothing after", () => {
    const { close, states, events } = setup(async () => true);
    const source = latest();
    close();
    expect(source.closed).toBe(true);
    source.open();
    expect(states).toEqual(["connecting"]);
    expect(events).toEqual([]);
  });

  it("drops a session read that answers after close", async () => {
    let answer: (value: boolean) => void = () => undefined;
    const { close } = setup(() => new Promise<boolean>((resolve) => (answer = resolve)));
    latest().giveUp();
    await vi.advanceTimersByTimeAsync(RECONNECT_MIN_MS);
    close();
    answer(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(FakeEventSource.instances).toHaveLength(1);
  });

  it("retries a factory that throws", async () => {
    FakeEventSource.instances = [];
    let calls = 0;
    const states: string[] = [];
    const close = openReconnectingEventStream(
      { onEvent: () => undefined, onStateChange: (state) => states.push(state) },
      {
        factory: (url, init) => {
          calls += 1;
          if (calls === 1) throw new Error("blocked");
          return new FakeEventSource(url, init) as unknown as EventSource;
        },
        random: () => 0
      }
    );
    expect(states).toEqual(["closed"]);
    await vi.advanceTimersByTimeAsync(RECONNECT_MIN_MS);
    expect(FakeEventSource.instances).toHaveLength(1);
    expect(states).toEqual(["closed", "connecting"]);
    close();
  });
});
