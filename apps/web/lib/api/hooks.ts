"use client";

import { useCallback, useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { useAuthErrorHandler, type AuthScope } from "@/lib/guards";
import { STAFF_UNLOCKED_EVENT, isAbortError, isApiError } from "./client";

export interface ApiQueryOptions {
  /** Redirect on session-ending errors (see useAuthErrorHandler). */
  auth?: AuthScope;
}

export interface ApiQueryResult<T> {
  data: T | undefined;
  error: unknown;
  /** True while a request for the current key is in flight (previous data stays visible). */
  loading: boolean;
  refetch: () => Promise<void>;
  setData: Dispatch<SetStateAction<T | undefined>>;
}

/**
 * Minimal data hook (no SWR/React Query): runs `fetcher(signal)` whenever `key` changes; `key === null` disables it.
 * StrictMode-safe and abortable: each run owns an AbortController, unmount/key change aborts it, and results of
 * aborted or superseded runs are ignored. The latest `fetcher` is always used, so inline lambdas are fine.
 */
export function useApiQuery<T>(
  key: string | null,
  fetcher: (signal: AbortSignal) => Promise<T>,
  options: ApiQueryOptions = {}
): ApiQueryResult<T> {
  const [data, setData] = useState<T | undefined>(undefined);
  const [error, setError] = useState<unknown>(null);
  const [loading, setLoading] = useState<boolean>(key !== null);
  const fetcherRef = useRef(fetcher);
  fetcherRef.current = fetcher;
  const controllerRef = useRef<AbortController | null>(null);
  const handleAuthError = useAuthErrorHandler();
  const handleRef = useRef(handleAuthError);
  handleRef.current = handleAuthError;
  const authRef = useRef(options.auth);
  authRef.current = options.auth;
  /** Refused because the staff console is locked: neither data nor an error, asked again once a code opened it. */
  const waitingRef = useRef(false);

  const run = useCallback(async (): Promise<void> => {
    controllerRef.current?.abort();
    const controller = new AbortController();
    controllerRef.current = controller;
    setLoading(true);
    try {
      const result = await fetcherRef.current(controller.signal);
      if (controller.signal.aborted) return;
      waitingRef.current = false;
      setData(result);
      setError(null);
    } catch (failure) {
      if (controller.signal.aborted || isAbortError(failure)) return;
      waitingRef.current = authRef.current === "staff" && isApiError(failure, "STAFF_LOCKED");
      if (waitingRef.current) return;
      if (authRef.current && handleRef.current(failure, authRef.current)) return;
      setError(failure);
    } finally {
      if (controllerRef.current === controller) setLoading(false);
    }
  }, []);

  const dataKeyRef = useRef<string | null>(key);
  useEffect(() => {
    if (dataKeyRef.current !== key) {
      // A different resource: never show the previous one's data or error while the new one loads.
      dataKeyRef.current = key;
      setData(undefined);
      setError(null);
    }
    if (key === null) {
      controllerRef.current?.abort();
      setLoading(false);
      return;
    }
    void run();
    return () => {
      controllerRef.current?.abort();
    };
  }, [key, run]);

  useEffect(() => {
    if (key === null) return;
    const onUnlocked = () => {
      if (waitingRef.current) void run();
    };
    window.addEventListener(STAFF_UNLOCKED_EVENT, onUnlocked);
    return () => window.removeEventListener(STAFF_UNLOCKED_EVENT, onUnlocked);
  }, [key, run]);

  const refetch = useCallback(async () => {
    if (key !== null) await run();
  }, [key, run]);

  return { data, error, loading, refetch, setData };
}
