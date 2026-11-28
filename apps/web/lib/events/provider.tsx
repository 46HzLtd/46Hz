"use client";

import React, { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { ApiError } from "@/lib/api/client";
import { getMe } from "@/lib/api/endpoints";
import { openReconnectingEventStream, type HzEventMap, type HzEventName, type StreamState } from "@/lib/api/sse";
import type { MeResponse } from "@/lib/api/types.gen";
import { useSession, type SessionContextValue } from "@/lib/session/provider";

type Listener = (name: HzEventName, payload: HzEventMap[HzEventName]) => void;

interface EventsContextValue {
  subscribe: (listener: Listener) => () => void;
  state: StreamState;
}

const EventsContext = createContext<EventsContextValue>({
  subscribe: () => () => undefined,
  state: "closed"
});

/**
 * Who the shared stream is opened for: the user, the staff account and its role (null without any session). Signing in
 * as another staff account with the same role changes it, so the stream of the previous account is never kept.
 */
export function streamIdentity(session: {
  status: string;
  user: { id: string } | null;
  staffRole: string | null;
  staff?: { id: string } | null;
}): string | null {
  const { status, user, staffRole, staff } = session;
  if (status !== "ready" || (!user && !staffRole)) return null;
  return `${user?.id ?? "-"}|${staffRole ? (staff?.id ?? "?") : "-"}|${staffRole ?? "-"}`;
}

/**
 * Before a stream that ended CLOSED is opened again: re-reads `/session/me` (the server may have restarted, or the
 * session may be gone). True while the same user and staff role are signed in. Otherwise the session layer re-reads
 * the session: when it still names the same user and role the answer is true after all; when it changed, the new
 * identity closes this stream and the answer is false, so no reconnect loop starts. A 401 forgets the session (false).
 * A failed read (hz-server still restarting) rejects: the stream waits longer and asks again.
 */
export async function confirmStreamSession(
  session: Pick<SessionContextValue, "user" | "staffRole" | "refresh" | "clear">
): Promise<boolean> {
  const userId = session.user?.id ?? null;
  const staffRole = session.staffRole ?? null;
  const same = (me: MeResponse) => (me.user?.id ?? null) === userId && (me.staffRole ?? null) === staffRole;
  let me: MeResponse;
  try {
    me = await getMe();
  } catch (error) {
    if (error instanceof ApiError && error.status === 401) {
      session.clear("all");
      return false;
    }
    throw error;
  }
  if (same(me)) return true;
  const refreshed = await session.refresh();
  return refreshed !== null && same(refreshed);
}

/**
 * One `EventSource` per tab, opened only while a user or staff session exists. It is reopened whenever the session
 * identity changes (login, logout, recovery, another staff account). A stream that ended CLOSED (an hz-server restart
 * behind the proxy, the per-credential stream cap) comes back by itself with a growing delay, after
 * `confirmStreamSession`, and views refetch on the `resync` that follows.
 */
export function EventsProvider({ children }: { children: React.ReactNode }) {
  const session = useSession();
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const listenersRef = useRef(new Set<Listener>());
  const [state, setState] = useState<StreamState>("closed");
  const identity = streamIdentity(session);

  useEffect(() => {
    if (identity === null) {
      setState("closed");
      return;
    }
    return openReconnectingEventStream(
      {
        onEvent: (name, payload) => {
          for (const listener of [...listenersRef.current]) listener(name, payload);
        },
        onStateChange: setState
      },
      { beforeReopen: () => confirmStreamSession(sessionRef.current) }
    );
  }, [identity]);

  const subscribe = useCallback((listener: Listener) => {
    listenersRef.current.add(listener);
    return () => {
      listenersRef.current.delete(listener);
    };
  }, []);

  const value = useMemo<EventsContextValue>(() => ({ subscribe, state }), [subscribe, state]);

  return <EventsContext.Provider value={value}>{children}</EventsContext.Provider>;
}

/**
 * Subscribes to one server event. With `letterId`, payloads for other letters are skipped (`resync` always passes:
 * events are not replayed after a reconnect, so refetch). The latest `handler` is always called.
 */
export function useHzEvent<N extends HzEventName>(
  name: N,
  handler: (payload: HzEventMap[N]) => void,
  options: { letterId?: string | null; enabled?: boolean } = {}
): void {
  const { subscribe } = useContext(EventsContext);
  const handlerRef = useRef(handler);
  handlerRef.current = handler;
  const { letterId, enabled = true } = options;

  useEffect(() => {
    if (!enabled) return;
    return subscribe((eventName, payload) => {
      if (eventName !== name) return;
      if (letterId && eventName !== "resync" && (payload as { letterId?: string }).letterId !== letterId) return;
      handlerRef.current(payload as HzEventMap[N]);
    });
  }, [subscribe, name, letterId, enabled]);
}

/** Stream connection state (`connecting` | `open` | `closed`). */
export function useEventStreamState(): StreamState {
  return useContext(EventsContext).state;
}
