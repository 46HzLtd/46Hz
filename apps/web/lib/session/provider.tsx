"use client";

import React, { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { getAdminSession, getMe } from "@/lib/api/endpoints";
import type {
  AdminSessionResponse,
  MeResponse,
  StaffCapabilities,
  StaffLockState,
  StaffRole,
  StaffSessionAccount,
  UserProfile
} from "@/lib/api/types.gen";
import { DEBUG_LOCALE, getAvailableLocaleOptions } from "@/lib/i18n/config";
import { DEBUG_LOCALE_ATTR } from "@/lib/i18n/boot-script";
import { LOCALE_COOKIE, browserLanguages, resolveClientLocale } from "@/lib/i18n/resolve";
import { getClientLocale, setClientLocale } from "@/lib/i18n/store";
import type { LocaleOption } from "@/lib/i18n/types";
import { readCookie } from "@/lib/preferences-client";
import { forgetUnsentLetter } from "@/lib/unsent-letter";

export type SessionStatus = "loading" | "ready" | "error";

/** The idle lock of the staff console, in this browser's own time (the server says "in so many seconds"). */
export interface StaffLockView {
  locked: boolean;
  /** `Date.now()` at which it locks unless somebody does something; null while locked and when it never locks. */
  deadline: number | null;
}

const lockView = (state: StaffLockState): StaffLockView => ({
  locked: state.locked,
  deadline: state.lockInSeconds === null ? null : Date.now() + state.lockInSeconds * 1000
});

export interface SessionContextValue {
  /** `loading` until the first `GET /session/me` settles; `error` when it failed (network/server). */
  status: SessionStatus;
  me: MeResponse | null;
  user: UserProfile | null;
  staffRole: StaffRole | null;
  /**
   * The signed-in staff account (`GET /admin/session`, read only when `/session/me` reports a staff role); null
   * without a staff session, or when that read failed (the role alone still works then).
   */
  staff: StaffSessionAccount | null;
  /**
   * What the signed-in staff account may do (`GET /admin/session` `capabilities`, read with `staff`); null without a
   * staff session or when that read failed. `canExportCompliancePacket` is true only for the representative's account
   * (the requests screen). UX only: hz-server answers every call with 401/403 itself.
   */
  staffCapabilities: StaffCapabilities | null;
  /** The console's idle lock (components/staff-lock.tsx); null without a staff session or when that read failed. */
  staffLock: StaffLockView | null;
  /** Takes over what the server just said about the lock. */
  setStaffLock: (state: StaffLockState) => void;
  /** `staffRole === "ADMIN"` (enables the `debug` locale option). */
  isSysAdmin: boolean;
  /** Locale options for the pickers (adds `debug` for ADMIN staff). */
  localeOptions: LocaleOption[];
  error: unknown;
  /** Re-reads `/session/me` (after onboarding, recovery, login, logout…). */
  refresh: () => Promise<MeResponse | null>;
  /** Forgets local session state without a request (after logout or a 401). */
  clear: (scope?: "user" | "staff" | "all") => void;
  /** Replaces the cached profile (e.g. from an onboarding/recovery/preferences response). */
  setUser: (user: UserProfile | null) => void;
}

const noopRefresh = async () => null;

const SessionContext = createContext<SessionContextValue>({
  status: "loading",
  me: null,
  user: null,
  staffRole: null,
  staff: null,
  staffCapabilities: null,
  staffLock: null,
  setStaffLock: () => undefined,
  isSysAdmin: false,
  localeOptions: getAvailableLocaleOptions(false),
  error: null,
  refresh: noopRefresh,
  clear: () => undefined,
  setUser: () => undefined
});

/** Applies or drops the admin-only `debug` locale once the staff role is known. */
function syncDebugLocale(staffRole: StaffRole | null): void {
  if (typeof document === "undefined") return;
  const wantsDebug =
    document.documentElement.hasAttribute(DEBUG_LOCALE_ATTR) || readCookie(LOCALE_COOKIE) === DEBUG_LOCALE;
  if (staffRole === "ADMIN" && wantsDebug) {
    setClientLocale(DEBUG_LOCALE);
  } else if (staffRole !== "ADMIN" && getClientLocale() === DEBUG_LOCALE) {
    setClientLocale(resolveClientLocale({ cookieLocale: readCookie(LOCALE_COOKIE), languages: browserLanguages() }));
  }
}

interface StaffSessionRead {
  account: StaffSessionAccount | null;
  capabilities: StaffCapabilities | null;
  lock: StaffLockView | null;
}

const NO_STAFF: StaffSessionRead = { account: null, capabilities: null, lock: null };

const staffRead = (session: AdminSessionResponse): StaffSessionRead => ({
  account: session.account ?? null,
  capabilities: session.capabilities ?? null,
  lock: lockView({ locked: session.locked ?? false, lockInSeconds: session.lockInSeconds ?? null })
});

/**
 * The staff account behind a staff role and what it may do (`GET /admin/session` never 401s). A failed read is not a
 * session error: the role from `/session/me` keeps the console usable, only the account's name, id and capabilities
 * are unknown.
 */
async function readStaffAccount(me: MeResponse): Promise<StaffSessionRead> {
  if (!me.staffRole) return NO_STAFF;
  try {
    return staffRead(await getAdminSession());
  } catch {
    return NO_STAFF;
  }
}

export function SessionProvider({ children }: { children: React.ReactNode }) {
  const [status, setStatus] = useState<SessionStatus>("loading");
  const [me, setMe] = useState<MeResponse | null>(null);
  const [staff, setStaff] = useState<StaffSessionRead>(NO_STAFF);
  const [error, setError] = useState<unknown>(null);
  const requestRef = useRef(0);

  const refresh = useCallback(async (): Promise<MeResponse | null> => {
    const request = ++requestRef.current;
    try {
      const next = await getMe();
      const account = await readStaffAccount(next);
      if (request !== requestRef.current) return next;
      setMe(next);
      setStaff(account);
      setError(null);
      setStatus("ready");
      return next;
    } catch (failure) {
      if (request === requestRef.current) {
        setError(failure);
        setStatus("error");
      }
      return null;
    }
  }, []);

  useEffect(() => {
    void refresh();
    return () => {
      // Ignore a response that lands after unmount (StrictMode mounts twice).
      requestRef.current += 1;
    };
  }, [refresh]);

  const clear = useCallback((scope: "user" | "staff" | "all" = "user") => {
    requestRef.current += 1;
    setMe((previous) => {
      const base: MeResponse = previous ?? {
        availableLocales: getAvailableLocaleOptions(false),
        locale: getClientLocale(),
        staffRole: null,
        theme: "system",
        user: null
      };
      return {
        ...base,
        user: scope === "staff" ? base.user : null,
        staffRole: scope === "user" ? base.staffRole : null
      };
    });
    if (scope !== "user") setStaff(NO_STAFF);
    setStatus("ready");
  }, []);

  const setUser = useCallback((user: UserProfile | null) => {
    setMe((previous) =>
      previous
        ? { ...previous, user }
        : { availableLocales: getAvailableLocaleOptions(false), locale: getClientLocale(), staffRole: null, theme: "system", user }
    );
    setStatus("ready");
  }, []);

  const setStaffLock = useCallback((state: StaffLockState) => {
    setStaff((previous) => ({ ...previous, lock: lockView(state) }));
  }, []);

  // What was being written belongs to the letterbox it was written in: it goes when that letterbox closes here.
  const letterbox = me?.user?.id ?? null;
  const letterboxRef = useRef<string | null>(null);
  useEffect(() => {
    if (letterboxRef.current !== null && letterboxRef.current !== letterbox) forgetUnsentLetter();
    letterboxRef.current = letterbox;
  }, [letterbox]);

  const currentRole = me?.staffRole ?? null;
  useEffect(() => {
    if (status === "ready") syncDebugLocale(currentRole);
  }, [status, currentRole]);

  const value = useMemo<SessionContextValue>(() => {
    const staffRole = me?.staffRole ?? null;
    const isSysAdmin = staffRole === "ADMIN";
    // Only an account of the role `/session/me` reports (a stale read from before a role change is dropped, and its
    // capabilities with it).
    const current = staffRole && staff.account?.role === staffRole;
    return {
      status,
      me,
      user: me?.user ?? null,
      staffRole,
      staff: current ? staff.account : null,
      staffCapabilities: current ? staff.capabilities : null,
      staffLock: staffRole ? staff.lock : null,
      setStaffLock,
      isSysAdmin,
      localeOptions: getAvailableLocaleOptions(isSysAdmin),
      error,
      refresh,
      clear,
      setUser
    };
  }, [status, me, staff, error, refresh, clear, setUser, setStaffLock]);

  return <SessionContext.Provider value={value}>{children}</SessionContext.Provider>;
}

/** Current session (outside a provider: `loading` forever, so guards never redirect in isolated tests). */
export function useSession(): SessionContextValue {
  return useContext(SessionContext);
}
