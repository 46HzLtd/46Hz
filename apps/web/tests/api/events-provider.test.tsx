// @vitest-environment jsdom
// EventsProvider after an hz-server restart: the stream the browser gave up on comes back once `/session/me` still
// names the same person, views refetch on `resync`, and a session that is gone ends it instead of looping.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("@/lib/api/endpoints", () => ({ getMe: vi.fn() }));

const session = {
  status: "ready" as const,
  me: null,
  user: { id: "user-1" } as { id: string } | null,
  staffRole: null as "ADMIN" | "MODERATOR" | null,
  staff: null,
  staffCapabilities: null,
  isSysAdmin: false,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { ApiError } from "@/lib/api/client";
import { getMe } from "@/lib/api/endpoints";
import type { MeResponse } from "@/lib/api/types.gen";
import { RECONNECT_MAX_MS, RECONNECT_MIN_MS } from "@/lib/api/sse";
import { EventsProvider, confirmStreamSession, useEventStreamState, useHzEvent } from "@/lib/events/provider";

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  readyState = 0;
  onopen: ((event: Event) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  closed = false;

  constructor(readonly url: string) {
    FakeEventSource.instances.push(this);
  }

  addEventListener() {}
  removeEventListener() {}

  close() {
    this.closed = true;
    this.readyState = 2;
  }

  open() {
    this.readyState = 1;
    this.onopen?.(new Event("open"));
  }

  giveUp() {
    this.readyState = 2;
    this.onerror?.(new Event("error"));
  }
}

function me(user: { id: string } | null, staffRole: MeResponse["staffRole"] = null): MeResponse {
  return { availableLocales: [], locale: "ko_KR", staffRole, theme: "system", user } as unknown as MeResponse;
}

const latest = () => FakeEventSource.instances.at(-1) as FakeEventSource;
const live = () => FakeEventSource.instances.filter((source) => !source.closed);

const resyncs = vi.fn();
let shownState = "";
function Probe() {
  useHzEvent("resync", resyncs);
  shownState = useEventStreamState();
  return null;
}

let root: Root | undefined;
let container: HTMLDivElement;

async function render() {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <EventsProvider>
        <Probe />
      </EventsProvider>
    );
  });
}

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  // No jitter: every delay is the full one.
  vi.spyOn(Math, "random").mockReturnValue(0);
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  session.user = { id: "user-1" };
  session.staffRole = null;
  Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "visible" });
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe("EventsProvider reconnects", () => {
  it("opens a new stream after the backoff once the session is the same, and views refetch after it opens", async () => {
    vi.mocked(getMe).mockResolvedValue(me({ id: "user-1" }));
    await render();
    expect(FakeEventSource.instances).toHaveLength(1);
    await act(async () => latest().open());
    expect(shownState).toBe("open");

    // hz-server restarts: the proxy answers the browser's reconnect with 502, the browser gives up.
    await act(async () => latest().giveUp());
    expect(shownState).toBe("closed");
    await advance(RECONNECT_MIN_MS - 1);
    expect(getMe).not.toHaveBeenCalled();
    await advance(1);
    expect(getMe).toHaveBeenCalledTimes(1);
    expect(FakeEventSource.instances).toHaveLength(2);
    expect(resyncs).not.toHaveBeenCalled();

    await act(async () => latest().open());
    expect(resyncs).toHaveBeenCalledTimes(1);
    expect(shownState).toBe("open");
    expect(live()).toHaveLength(1);
    expect(session.refresh).not.toHaveBeenCalled();
    expect(session.clear).not.toHaveBeenCalled();
  });

  it("keeps waiting, longer each time, while /session/me fails", async () => {
    vi.mocked(getMe).mockRejectedValueOnce(new ApiError(502, "INTERNAL")).mockResolvedValue(me({ id: "user-1" }));
    await render();
    await act(async () => latest().giveUp());
    await advance(RECONNECT_MIN_MS);
    expect(getMe).toHaveBeenCalledTimes(1);
    expect(FakeEventSource.instances).toHaveLength(1);
    // A failed read is not a session change: the session layer is left alone.
    expect(session.refresh).not.toHaveBeenCalled();
    await advance(RECONNECT_MIN_MS * 2);
    expect(FakeEventSource.instances).toHaveLength(2);
  });

  it("stops reconnecting on a 401 and forgets the session", async () => {
    vi.mocked(getMe).mockRejectedValue(new ApiError(401, "UNAUTHENTICATED"));
    await render();
    await act(async () => latest().giveUp());
    await advance(RECONNECT_MIN_MS);
    expect(session.clear).toHaveBeenCalledWith("all");
    await advance(RECONNECT_MAX_MS * 10);
    expect(getMe).toHaveBeenCalledTimes(1);
    expect(FakeEventSource.instances).toHaveLength(1);
  });

  it("turns a signed-out session into a session re-read instead of a reconnect", async () => {
    vi.mocked(getMe).mockResolvedValue(me(null));
    await render();
    await act(async () => latest().giveUp());
    await advance(RECONNECT_MIN_MS);
    expect(session.refresh).toHaveBeenCalledTimes(1);
    await advance(RECONNECT_MAX_MS * 10);
    expect(getMe).toHaveBeenCalledTimes(1);
    expect(FakeEventSource.instances).toHaveLength(1);
  });

  it("reopens when the session re-read still names the same person after all", async () => {
    vi.mocked(getMe).mockResolvedValue(me(null));
    session.refresh.mockResolvedValueOnce(me({ id: "user-1" }) as never);
    await render();
    await act(async () => latest().open());
    await act(async () => latest().giveUp());
    await advance(RECONNECT_MIN_MS);
    expect(session.refresh).toHaveBeenCalledTimes(1);
    expect(FakeEventSource.instances).toHaveLength(2);
    await act(async () => latest().open());
    expect(resyncs).toHaveBeenCalledTimes(1);
    expect(live()).toHaveLength(1);
  });

  it("never runs two streams when the page comes back while one is live", async () => {
    vi.mocked(getMe).mockResolvedValue(me({ id: "user-1" }));
    await render();
    await act(async () => latest().open());
    await act(async () => {
      window.dispatchEvent(new Event("online"));
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await advance(RECONNECT_MAX_MS);
    expect(FakeEventSource.instances).toHaveLength(1);
    expect(getMe).not.toHaveBeenCalled();
  });

  it("cancels a pending reconnect on unmount", async () => {
    vi.mocked(getMe).mockResolvedValue(me({ id: "user-1" }));
    await render();
    await act(async () => latest().giveUp());
    act(() => root?.unmount());
    root = undefined;
    await advance(RECONNECT_MAX_MS);
    expect(getMe).not.toHaveBeenCalled();
    expect(FakeEventSource.instances).toHaveLength(1);
  });
});

describe("confirmStreamSession", () => {
  const current = () => ({ user: { id: "user-1" } as never, staffRole: "MODERATOR" as const, refresh: vi.fn(async () => null), clear: vi.fn() });

  it("agrees while the same user and role are signed in", async () => {
    vi.mocked(getMe).mockResolvedValue(me({ id: "user-1" }, "MODERATOR"));
    const value = current();
    await expect(confirmStreamSession(value)).resolves.toBe(true);
    expect(value.refresh).not.toHaveBeenCalled();
  });

  it("re-reads the session when the role or the user changed, and stops when the re-read confirms it", async () => {
    vi.mocked(getMe).mockResolvedValue(me({ id: "user-1" }, null));
    const value = current();
    value.refresh.mockResolvedValueOnce(me({ id: "user-1" }, null) as never);
    await expect(confirmStreamSession(value)).resolves.toBe(false);
    expect(value.refresh).toHaveBeenCalledTimes(1);
    vi.mocked(getMe).mockResolvedValue(me({ id: "user-2" }, "MODERATOR"));
    value.refresh.mockResolvedValueOnce(me({ id: "user-2" }, "MODERATOR") as never);
    await expect(confirmStreamSession(value)).resolves.toBe(false);
    expect(value.refresh).toHaveBeenCalledTimes(2);
    // A failed re-read (null) is no reason to reopen either.
    await expect(confirmStreamSession(value)).resolves.toBe(false);
    expect(value.refresh).toHaveBeenCalledTimes(3);
  });

  it("agrees after all when the re-read names the same user and role", async () => {
    vi.mocked(getMe).mockResolvedValue(me(null, null));
    const value = current();
    value.refresh.mockResolvedValueOnce(me({ id: "user-1" }, "MODERATOR") as never);
    await expect(confirmStreamSession(value)).resolves.toBe(true);
    expect(value.refresh).toHaveBeenCalledTimes(1);
  });

  it("rejects on a failed read other than 401", async () => {
    vi.mocked(getMe).mockRejectedValue(new ApiError(0, "INTERNAL"));
    const value = current();
    await expect(confirmStreamSession(value)).rejects.toBeInstanceOf(ApiError);
    expect(value.clear).not.toHaveBeenCalled();
    expect(value.refresh).not.toHaveBeenCalled();
  });
});
