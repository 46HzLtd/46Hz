"use client";

// Client auth guards — UX only. hz-server stays the authority (401/403 on every call).
import { useCallback, useEffect, useRef } from "react";
import { useRouter } from "next/navigation";
import { ApiError } from "@/lib/api/client";
import type { StaffCapabilities, StaffRole, StaffSessionAccount, UserProfile } from "@/lib/api/types.gen";
import { CONSENT_PATH } from "@/lib/consent";
import { normalizePathname } from "@/lib/routing";
import { useSession } from "@/lib/session/provider";
import { staffCanCounsel, staffCanModerate } from "@/lib/staff-roles";

export const ONBOARDING_PATH = "/onboarding";
export const SUSPENDED_PATH = "/support-resources?suspended=1";
export const STAFF_LOGIN_PATH = "/admin";

export type AuthScope = "user" | "staff";

/**
 * Returns a handler for API errors that end the session: user scope — `UNAUTHENTICATED` → clear + `/onboarding`,
 * `SUSPENDED` → `/support-resources?suspended=1`; staff scope — 401 → clear staff + `/admin`. Returns true when the
 * error was handled (the caller should render nothing more than a skeleton).
 */
export function useAuthErrorHandler(): (error: unknown, scope: AuthScope) => boolean {
  const router = useRouter();
  const { clear } = useSession();
  return useCallback(
    (error: unknown, scope: AuthScope) => {
      if (!(error instanceof ApiError)) return false;
      if (scope === "staff") {
        if (error.status === 401 || error.code === "UNAUTHENTICATED") {
          clear("staff");
          router.replace(STAFF_LOGIN_PATH);
          return true;
        }
        return false;
      }
      if (error.code === "SUSPENDED") {
        router.replace(SUSPENDED_PATH);
        return true;
      }
      if (error.status === 401 || error.code === "UNAUTHENTICATED") {
        clear("user");
        router.replace(ONBOARDING_PATH);
        return true;
      }
      return false;
    },
    [router, clear]
  );
}

/**
 * `refused`: a staff page the signed-in role does not use (a COUNSELOR on a moderation page, a MODERATOR on the
 * counselor console). The view asks nothing of the server and GuardFallback says so with a way back to `/admin`.
 */
export type GuardStatus = "loading" | "redirecting" | "error" | "refused" | "ready";

export interface UserGuard {
  status: GuardStatus;
  user: UserProfile | null;
  error: unknown;
  retry: () => void;
}

/**
 * Requires a user session: no user → `/onboarding`; suspended → `/support-resources?suspended=1`. Render a skeleton
 * unless `status === "ready"` (`error` = `/session/me` failed: show an error panel with `retry`).
 * `allowSuspended` keeps a suspended user on the page: only for views whose API calls hz-server answers for a
 * suspended user as well ("My records").
 * `writes`: the page is for writing something new, which needs the consent the server asks for now: someone who still
 * has to renew it goes to `/settings/consent` first, and comes back. Asked only on the way in: a page that is open
 * already keeps what is being written (the server's `CONSENT_REQUIRED` is shown there instead).
 */
export function useRequireUser(options: { allowSuspended?: boolean; writes?: boolean } = {}): UserGuard {
  const router = useRouter();
  const session = useSession();
  const { status, user, refresh, error } = session;
  const allowSuspended = options.allowSuspended === true;
  const entered = useRef(false);
  const target =
    status !== "ready"
      ? null
      : user === null
        ? ONBOARDING_PATH
        : user.suspended && !allowSuspended
          ? SUSPENDED_PATH
          : options.writes === true && user.consentRenewal && !entered.current
            ? CONSENT_PATH
            : null;

  useEffect(() => {
    if (target === CONSENT_PATH) router.replace(`${target}?next=${encodeURIComponent(normalizePathname(window.location.pathname))}`);
    else if (target) router.replace(target);
    else if (status === "ready") entered.current = true;
  }, [target, status, router]);

  const retry = useCallback(() => void refresh(), [refresh]);
  if (status === "loading") return { status: "loading", user: null, error: null, retry };
  if (status === "error") return { status: "error", user: null, error, retry };
  if (target) return { status: "redirecting", user: null, error: null, retry };
  return { status: "ready", user, error: null, retry };
}

/**
 * Runs `then` when the consent that was asked for again has been given, here or in another tab: what was refused for
 * want of it can go on, and an error that still says so is out of date.
 */
export function useConsentGiven(then: () => void): void {
  const { user } = useSession();
  const asked = Boolean(user?.consentRenewal);
  const known = user !== null;
  const wasAsked = useRef(asked);
  const latest = useRef(then);
  useEffect(() => {
    latest.current = then;
  });
  useEffect(() => {
    if (wasAsked.current && !asked && known) latest.current();
    wasAsked.current = asked;
  }, [asked, known]);
}

/** For `useState<unknown>` errors: drops a refusal for want of the consent, keeps any other. */
export const withoutConsentError = (error: unknown): unknown =>
  error instanceof ApiError && error.code === "CONSENT_REQUIRED" ? null : error;

export interface StaffGuard {  status: GuardStatus;
  role: StaffRole | null;
  /** The signed-in staff account (null when unknown: the role alone still decides what the view shows). */
  account: StaffSessionAccount | null;
  /**
   * What the account may do (`GET /admin/session`); null when unknown (that read failed or an older server). A view
   * that depends on a capability treats null as "ask the server" and renders its 403 answer.
   */
  capabilities: StaffCapabilities | null;
  /** `adminOnly` route opened by a MODERATOR: render the `admin.adminRequired*` panel (or a read-only form). */
  adminRequired: boolean;
  isAdmin: boolean;
  error: unknown;
  retry: () => void;
}

/** What a staff page is for: moderating content (ADMIN | MODERATOR) or the counselor console (ADMIN | MODERATOR). */
export type StaffScope = "moderate" | "counsel";

/**
 * Requires a staff session (no role → `/admin`). `adminOnly` never redirects a MODERATOR; check `adminRequired`.
 * `scope` refuses a role whose capabilities do not cover the page (status `refused`), e.g. against an older server.
 */
export function useRequireStaff(options: { adminOnly?: boolean; scope?: StaffScope } = {}): StaffGuard {
  const router = useRouter();
  const { status, staffRole, staff, staffCapabilities, refresh, error } = useSession();
  const redirect = status === "ready" && staffRole === null;

  useEffect(() => {
    if (redirect) router.replace(STAFF_LOGIN_PATH);
  }, [redirect, router]);

  const retry = useCallback(() => void refresh(), [refresh]);
  const base = { role: null, account: null, capabilities: null, adminRequired: false, isAdmin: false, retry };
  if (status === "loading") return { ...base, status: "loading", error: null };
  if (status === "error") return { ...base, status: "error", error };
  if (redirect) return { ...base, status: "redirecting", error: null };
  const capabilities = staffCapabilities ?? null;
  const allowed =
    options.scope === "moderate"
      ? staffCanModerate(staffRole, capabilities)
      : options.scope === "counsel"
        ? staffCanCounsel(staffRole, capabilities)
        : true;
  if (!allowed) return { ...base, role: staffRole, account: staff ?? null, capabilities, status: "refused", error: null };
  return {
    status: "ready",
    role: staffRole,
    account: staff ?? null,
    capabilities: staffCapabilities ?? null,
    adminRequired: Boolean(options.adminOnly) && staffRole !== "ADMIN",
    isAdmin: staffRole === "ADMIN",
    error: null,
    retry
  };
}

/**
 * Reverse guard for `/onboarding`: an existing user goes to `target` (`/write`; a suspended user is then bounced by
 * that page's useRequireUser). `status` is `loading` until `/session/me` settles, `redirecting` for a signed-in user,
 * `ready` for a visitor (a failed `/session/me` also counts as a visitor: onboarding must stay usable).
 */
export function useRedirectSignedIn(target = "/write", enabled = true): { status: GuardStatus } {
  const router = useRouter();
  const { status, user } = useSession();
  // `enabled = false` while the view itself navigates elsewhere (e.g. recovery → `/inbox?restored=1`).
  const redirect = enabled && status === "ready" && user !== null;

  useEffect(() => {
    if (redirect) router.replace(target);
  }, [redirect, router, target]);

  if (status === "loading") return { status: "loading" };
  if (redirect) return { status: "redirecting" };
  return { status: "ready" };
}
