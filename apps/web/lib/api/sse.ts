// Server-sent events (`GET /api/v1/events/stream`, cookie auth). One stream per tab is managed by EventsProvider.
import { apiBase } from "./client";
import type { CounselLetter, LeaseUpdated, LetterAvailable, ModerationAlert, ReplyDelivered, ResyncEvent } from "./types.gen";

/** Event payloads by SSE `event:` name. `resync` is also emitted locally after every reconnect. */
export interface HzEventMap {
  "lease.updated": LeaseUpdated;
  "letter.available": LetterAvailable;
  "reply.delivered": ReplyDelivered;
  "moderation.alert": ModerationAlert;
  /** A letter of someone aged 14 to 17 entered the counselor queue (sent to COUNSELOR and ADMIN streams only; no text). */
  "counsel.letter": CounselLetter;
  resync: ResyncEvent;
}

export type HzEventName = keyof HzEventMap;

export const HZ_EVENT_NAMES: readonly HzEventName[] = [
  "lease.updated",
  "letter.available",
  "reply.delivered",
  "moderation.alert",
  "counsel.letter",
  "resync"
];

export type StreamState = "connecting" | "open" | "closed";

/**
 * `lease.updated` for `letterId` that ends the recipient's own lease (`mine` + any status but `OFFERED`): the composer
 * switches to its "lease expired" panel. Updates with `mine: false` only mean the letter's availability changed.
 */
export function endsOwnLease(event: LeaseUpdated, letterId: string): boolean {
  return event.letterId === letterId && event.mine && event.status !== "OFFERED";
}

/** `lease.updated` that renews the recipient's own lease (e.g. from another tab): the new deadline, else null. */
export function renewedOwnLease(event: LeaseUpdated, letterId: string): string | null {
  return event.letterId === letterId && event.mine && event.status === "OFFERED" ? event.expiresAt : null;
}

export interface EventStreamHandlers {
  onEvent: <N extends HzEventName>(name: N, payload: HzEventMap[N]) => void;
  onStateChange?: (state: StreamState) => void;
}

export type EventSourceFactory = (url: string, init: EventSourceInit) => EventSource;

export function eventStreamUrl(): string {
  return `${apiBase()}/events/stream`;
}

export function diagnosisStreamUrl(): string {
  return `${apiBase()}/diagnosis/stream`;
}

export type StreamTestResult =
  | { ok: true; firstEventMs: number }
  | { ok: false; reason: "error" | "timeout" | "unsupported" };

export interface StreamTestOptions {
  eventName?: string;
  timeoutMs?: number;
  signal?: AbortSignal;
  factory?: (url: string) => EventSource;
}

/**
 * Opens a one-shot SSE check, resolves on the first named event, and ALWAYS closes immediately on event, error,
 * timeout, or abort (never auto-reconnects).
 */
export function testEventStream(url: string, options: StreamTestOptions = {}): Promise<StreamTestResult> {
  const { eventName = "message", timeoutMs = 8000, signal, factory } = options;
  if (!factory && typeof EventSource === "undefined") {
    return Promise.resolve({ ok: false, reason: "unsupported" });
  }
  if (signal?.aborted) {
    return Promise.resolve({ ok: false, reason: "error" });
  }

  return new Promise<StreamTestResult>((resolve) => {
    const create = factory ?? ((targetUrl: string) => new EventSource(targetUrl));
    const now = () =>
      typeof performance !== "undefined" && typeof performance.now === "function" ? performance.now() : Date.now();
    const started = now();

    let source: EventSource;
    try {
      source = create(url);
    } catch {
      resolve({ ok: false, reason: "error" });
      return;
    }

    let settled = false;
    let timer: ReturnType<typeof setTimeout> | null = null;

    const finish = (result: StreamTestResult) => {
      if (settled) return;
      settled = true;
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
      signal?.removeEventListener("abort", onAbort);
      source.removeEventListener(eventName, onEvent);
      source.onopen = null;
      source.onerror = null;
      source.close();
      resolve(result);
    };

    const onEvent = () => {
      finish({ ok: true, firstEventMs: Math.max(0, Math.round(now() - started)) });
    };

    const onAbort = () => {
      finish({ ok: false, reason: "error" });
    };

    source.addEventListener(eventName, onEvent);
    source.onerror = () => finish({ ok: false, reason: "error" });
    signal?.addEventListener("abort", onAbort, { once: true });

    timer = setTimeout(() => finish({ ok: false, reason: "timeout" }), Math.max(0, timeoutMs));

    if (source.readyState === 2 /* CLOSED */) {
      finish({ ok: false, reason: "error" });
    }
  });
}

/**
 * Opens the shared event stream. The browser reconnects on its own while `readyState` is CONNECTING; every reopen
 * after the first one emits a synthetic `resync` (events are not replayed, subscribers refetch). When the stream ends
 * up CLOSED (401, 429, a 502/500 from the proxy while hz-server restarts) this source stays closed:
 * `openReconnectingEventStream` opens a new one later. `heartbeat` events are ignored. Returns the close function.
 */
export function openEventStream(handlers: EventStreamHandlers, factory?: EventSourceFactory): () => void {
  if (!factory && typeof EventSource === "undefined") return () => undefined;
  const create: EventSourceFactory = factory ?? ((url, init) => new EventSource(url, init));
  let source: EventSource;
  try {
    source = create(eventStreamUrl(), { withCredentials: true });
  } catch {
    handlers.onStateChange?.("closed");
    return () => undefined;
  }
  let opened = false;
  let closed = false;
  handlers.onStateChange?.("connecting");

  const listeners: Array<[string, (event: MessageEvent) => void]> = HZ_EVENT_NAMES.map((name) => [
    name,
    (event: MessageEvent) => {
      let payload: unknown = {};
      if (typeof event.data === "string" && event.data.length > 0) {
        try {
          payload = JSON.parse(event.data);
        } catch {
          return;
        }
      }
      handlers.onEvent(name, payload as HzEventMap[typeof name]);
    }
  ]);
  for (const [name, listener] of listeners) source.addEventListener(name, listener as EventListener);

  source.onopen = () => {
    if (closed) return;
    handlers.onStateChange?.("open");
    if (opened) handlers.onEvent("resync", {});
    opened = true;
  };
  source.onerror = () => {
    if (closed) return;
    if (source.readyState === 2 /* CLOSED */) {
      closed = true;
      handlers.onStateChange?.("closed");
    } else {
      handlers.onStateChange?.("connecting");
    }
  };

  return () => {
    closed = true;
    for (const [name, listener] of listeners) source.removeEventListener(name, listener as EventListener);
    source.onopen = null;
    source.onerror = null;
    source.close();
  };
}

/** The first wait before a CLOSED stream is opened again; it doubles with every failed attempt. */
export const RECONNECT_MIN_MS = 2_000;
/** The longest wait between two attempts. */
export const RECONNECT_MAX_MS = 60_000;

/**
 * The wait before reconnect attempt `attempt` (0 for the first): `RECONNECT_MIN_MS` doubled per attempt, capped at
 * `RECONNECT_MAX_MS`, minus up to a quarter at random so tabs that lost the same server do not come back in step.
 */
export function reconnectDelay(attempt: number, random: () => number = Math.random): number {
  const base = Math.min(RECONNECT_MAX_MS, RECONNECT_MIN_MS * 2 ** Math.max(0, Math.min(attempt, 16)));
  const jitter = Math.min(1, Math.max(0, random()));
  return Math.round(base * (1 - 0.25 * jitter));
}

export interface ReconnectingStreamOptions {
  factory?: EventSourceFactory;
  /**
   * Asked before every new source after one ended CLOSED. Resolve true to open it, false to stop (the session is gone:
   * the caller turns that into a session change, which closes this stream); a rejection (hz-server still restarting)
   * waits for the next, longer delay.
   */
  beforeReopen?: () => Promise<boolean>;
  random?: () => number;
}

/**
 * The shared event stream that comes back by itself. A source that ends CLOSED (the browser gives up on a non-200
 * answer such as the proxy's 502/500 while hz-server restarts, or a 429 from the per-credential stream cap) is
 * replaced after `reconnectDelay` (about 2 s growing to 60 s, back to the start once a source opens), each time after
 * `beforeReopen` agreed. Coming back online or to a visible page tries at once. There is never more than one source;
 * the first `open` of every replacement emits `resync`, like the browser's own reconnects. Returns the close function,
 * which also cancels a pending attempt and removes the window and document listeners.
 */
export function openReconnectingEventStream(handlers: EventStreamHandlers, options: ReconnectingStreamOptions = {}): () => void {
  const { factory, beforeReopen, random = Math.random } = options;
  if (!factory && typeof EventSource === "undefined") return () => undefined;

  let stopped = false;
  /** `beforeReopen` said the session is gone: no timer until the page comes back online or visible. */
  let parked = false;
  let checking = false;
  let attempt = 0;
  let generation = 0;
  let closeSource: (() => void) | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;

  const clearTimer = () => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  };

  const schedule = () => {
    if (stopped || parked || checking || closeSource || timer !== null) return;
    const delay = reconnectDelay(attempt, random);
    attempt += 1;
    timer = setTimeout(() => {
      timer = null;
      void reopen();
    }, delay);
  };

  const start = (replacement: boolean) => {
    const id = ++generation;
    let resyncPending = replacement;
    let ended = false;
    const close = openEventStream(
      {
        onEvent: (name, payload) => {
          if (!stopped && id === generation) handlers.onEvent(name, payload);
        },
        onStateChange: (state) => {
          if (stopped || id !== generation) return;
          handlers.onStateChange?.(state);
          if (state === "open") {
            attempt = 0;
            if (resyncPending) {
              resyncPending = false;
              handlers.onEvent("resync", {});
            }
          } else if (state === "closed") {
            ended = true;
            const dead = closeSource;
            closeSource = null;
            dead?.();
            schedule();
          }
        }
      },
      factory
    );
    // A factory that threw reports "closed" before returning: nothing to keep then.
    if (ended || stopped || id !== generation) close();
    else closeSource = close;
  };

  async function reopen(): Promise<void> {
    if (stopped || checking || closeSource) return;
    clearTimer();
    checking = true;
    let verdict: "open" | "stop" | "retry";
    try {
      verdict = !beforeReopen || (await beforeReopen()) ? "open" : "stop";
    } catch {
      verdict = "retry";
    }
    checking = false;
    if (stopped || closeSource) return;
    if (verdict === "stop") {
      parked = true;
      return;
    }
    if (verdict === "retry") {
      schedule();
      return;
    }
    start(true);
  }

  /** Back online or visible: try now instead of waiting out the delay (never while a source is live). */
  const wake = () => {
    if (stopped || checking || closeSource) return;
    parked = false;
    void reopen();
  };
  const onVisibility = () => {
    if (document.visibilityState === "visible") wake();
  };
  const hasWindow = typeof window !== "undefined" && typeof window.addEventListener === "function";
  const hasDocument = typeof document !== "undefined" && typeof document.addEventListener === "function";
  if (hasWindow) window.addEventListener("online", wake);
  if (hasDocument) document.addEventListener("visibilitychange", onVisibility);

  start(false);

  return () => {
    stopped = true;
    clearTimer();
    if (hasWindow) window.removeEventListener("online", wake);
    if (hasDocument) document.removeEventListener("visibilitychange", onVisibility);
    const close = closeSource;
    closeSource = null;
    close?.();
  };
}
