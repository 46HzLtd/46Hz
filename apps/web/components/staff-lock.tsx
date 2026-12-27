"use client";

// The idle lock of the staff console. The server keeps the time and refuses a locked console every staff call
// (`423 STAFF_LOCKED`); this covers what is already on the screen, tells the server when a person does something here,
// and takes the code that opens it again. The page underneath stays mounted: unsent text is there afterwards.
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { usePathname } from "next/navigation";
import { isAdminPath } from "@/components/crisis-alert-notifier";
import { CodeInput, codeFailure } from "@/components/staff-code";
import { textLinkClassName } from "@/components/ui/button";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, STAFF_LOCKED_EVENT, STAFF_UNLOCKED_EVENT, errorKey, isApiError } from "@/lib/api/client";
import { adminLogout, getAdminSession, touchStaffSession, unlockStaffSession } from "@/lib/api/endpoints";
import type { StaffLockState } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { dropPendingBundle, hasUnconfirmedBundle } from "@/lib/pending-bundle";
import { useSession, type StaffLockView } from "@/lib/session/provider";
import { leaveStaffPush } from "@/lib/staff-push";

/** A person's activity is told to the server at most this often. */
export const ACTIVITY_PING_MS = 60_000;
/** What counts as a person's doing: not `scroll` or `pointermove`, which a page or a shaky desk can cause by itself. */
const ACTIVITY_EVENTS = ["pointerdown", "keydown", "wheel", "touchstart"] as const;
/** The tabs of this browser share one staff session: what one of them learns about its lock, the others hear here. */
const CHANNEL = "hz46-staff-lock";
/** setTimeout counts in 32 bits. */
const MAX_DELAY_MS = 2_147_483_647;

const useIsomorphicLayoutEffect = typeof window === "undefined" ? useEffect : useLayoutEffect;

/**
 * Mounted once for the whole app (app/providers.tsx) and active on the staff console only: a staff member who reads the
 * public pages is not at work in the console, and those pages show nothing a lock would have to cover.
 */
export function StaffLock() {
  const pathname = usePathname();
  const { staffRole, staffLock, setStaffLock, clear } = useSession();
  const active = Boolean(staffRole) && isAdminPath(pathname);
  const locked = staffLock?.locked === true;
  const deadline = staffLock?.deadline ?? null;
  /**
   * The deadline that passed by this tab's clock: covered until the server says otherwise. A new deadline, whoever
   * learned it (this tab, another one, a fresh read of the session), is a new watch.
   */
  const [passed, setPassed] = useState<number | null>(null);
  const overdue = deadline !== null && passed === deadline;
  const channelRef = useRef<BroadcastChannel | null>(null);

  // A call that was refused because of the lock says so to the whole page (lib/api/client.ts).
  useEffect(() => {
    const onLocked = () => setStaffLock({ locked: true, lockInSeconds: null });
    window.addEventListener(STAFF_LOCKED_EVENT, onLocked);
    return () => window.removeEventListener(STAFF_LOCKED_EVENT, onLocked);
  }, [setStaffLock]);

  useEffect(() => {
    if (typeof BroadcastChannel === "undefined") return;
    const channel = new BroadcastChannel(CHANNEL);
    channelRef.current = channel;
    channel.onmessage = (event: MessageEvent<StaffLockState>) => setStaffLock(event.data);
    return () => {
      channelRef.current = null;
      channel.close();
    };
  }, [setStaffLock]);

  /** Takes over what the server just answered and passes it on to the other tabs. */
  const learn = useCallback(
    (state: StaffLockState) => {
      setStaffLock(state);
      channelRef.current?.postMessage({ locked: state.locked, lockInSeconds: state.lockInSeconds });
    },
    [setStaffLock]
  );

  // The page's own watch: timers stop while a computer sleeps, so coming back to the page asks the clock as well.
  useEffect(() => {
    if (!active || locked || deadline === null) return;
    const check = () => {
      if (Date.now() >= deadline) setPassed(deadline);
    };
    const timer = setTimeout(check, Math.min(Math.max(deadline - Date.now(), 0), MAX_DELAY_MS));
    document.addEventListener("visibilitychange", check);
    window.addEventListener("focus", check);
    window.addEventListener("pageshow", check);
    check();
    return () => {
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", check);
      window.removeEventListener("focus", check);
      window.removeEventListener("pageshow", check);
    };
  }, [active, locked, deadline]);

  // Covered first, then the server is asked: another device may have kept the session awake.
  useEffect(() => {
    if (!active || !overdue || locked) return;
    const controller = new AbortController();
    getAdminSession({ signal: controller.signal })
      .then((session) => {
        if (controller.signal.aborted) return;
        if (session.role === null) clear("staff");
        else learn({ locked: session.locked ?? false, lockInSeconds: session.lockInSeconds ?? null });
      })
      // No answer (offline, a restart): it stays covered, and the code asks the server again.
      .catch(() => undefined);
    return () => controller.abort();
  }, [active, overdue, locked, learn, clear]);

  const covered = active && (locked || overdue);

  // Tell the server that somebody is here: at once for the first sign of it, then at most once a minute, the last one
  // of a minute included, so the time always counts from the real last touch.
  useEffect(() => {
    if (!active || covered || deadline === null) return;
    let last = 0;
    let trailing: ReturnType<typeof setTimeout> | null = null;
    let stopped = false;
    const send = () => {
      trailing = null;
      last = Date.now();
      touchStaffSession()
        .then((state) => {
          if (!stopped) learn(state);
        })
        .catch((error: unknown) => {
          if (!stopped && error instanceof ApiError && error.status === 401) clear("staff");
        });
    };
    const note = () => {
      const wait = last + ACTIVITY_PING_MS - Date.now();
      if (wait <= 0) send();
      else trailing ??= setTimeout(send, wait);
    };
    const options = { capture: true, passive: true };
    for (const name of ACTIVITY_EVENTS) window.addEventListener(name, note, options);
    return () => {
      stopped = true;
      if (trailing) clearTimeout(trailing);
      for (const name of ACTIVITY_EVENTS) window.removeEventListener(name, note, options);
    };
    // `deadline` moves with every ping: only whether there is one matters here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, covered, deadline === null, learn, clear]);

  // Whatever was refused meanwhile is asked for again (lib/api/hooks.ts).
  const wasLocked = useRef(locked);
  useEffect(() => {
    if (wasLocked.current && !locked) window.dispatchEvent(new Event(STAFF_UNLOCKED_EVENT));
    wasLocked.current = locked;
  }, [locked]);

  return covered ? <LockScreen onUnlocked={learn} /> : null;
}

/**
 * The cover: a modal dialog that nothing but the right code or signing out takes away. `data-staff-locked` on <html>
 * hides the page for real (globals.css), so nothing of it can be read behind the dialog, found, selected or printed.
 */
function LockScreen({ onUnlocked }: { onUnlocked: (state: StaffLockState) => void }) {
  const { t } = useI18n();
  const { staff, clear } = useSession();
  const id = useId();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [code, setCode] = useState("");
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<{ key: string; invalid: boolean } | null>(null);
  const [confirmingSignOut, setConfirmingSignOut] = useState(false);

  useIsomorphicLayoutEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    const page = document.documentElement;
    const keep = (event: Event) => event.preventDefault();
    const open = () => {
      if (dialog.open) return;
      dialog.showModal();
      inputRef.current?.focus();
    };
    dialog.addEventListener("cancel", keep);
    // A browser may close a dialog on a second Escape whatever `cancel` said.
    dialog.addEventListener("close", open);
    page.setAttribute("data-staff-locked", "");
    open();
    return () => {
      dialog.removeEventListener("cancel", keep);
      dialog.removeEventListener("close", open);
      // The page first: focus can only return to something that shows.
      page.removeAttribute("data-staff-locked");
      if (dialog.open) dialog.close();
    };
  }, []);

  async function unlock(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    setFailure(null);
    setPending(true);
    try {
      onUnlocked(await unlockStaffSession({ code }));
    } catch (error) {
      const next = codeFailure(error);
      setPending(false);
      if (next?.startOver || isApiError(error, "UNAUTHENTICATED")) {
        // Nothing a code could open any more: the twelve hours are over, or the account changed.
        clear("staff");
        return;
      }
      if (next?.invalid) setCode("");
      setFailure(next);
      requestAnimationFrame(() => inputRef.current?.focus());
    }
  }

  async function signOut() {
    if (hasUnconfirmedBundle() && !confirmingSignOut) {
      setConfirmingSignOut(true);
      return;
    }
    try {
      await leaveStaffPush();
      await adminLogout();
    } catch (error) {
      if (!(error instanceof ApiError && error.status === 401)) {
        setFailure({ key: errorKey(error), invalid: false });
        return;
      }
    }
    dropPendingBundle();
    clear("staff");
  }

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={`${id}-title`}
      aria-describedby={`${id}-body`}
      className="staff-lock-dialog m-auto w-[min(26rem,calc(100%-2rem))] bg-transparent p-1 text-foreground"
    >
      <h1 id={`${id}-title`} className="text-2xl font-bold tracking-tight">
        {t("admin.lockTitle")}
      </h1>
      <div id={`${id}-body`} className="mt-2 space-y-1 text-sm leading-relaxed text-muted-foreground">
        <p>{t("admin.lockBody")}</p>
        {staff ? <p>{t("admin.lockAccount", { displayName: staff.displayName, loginId: staff.loginId })}</p> : null}
      </div>
      <form onSubmit={unlock} className="mt-6 space-y-4">
        <CodeInput
          inputRef={inputRef}
          value={code}
          onChange={(value) => {
            setCode(value);
            if (failure?.invalid) setFailure(null);
          }}
          error={failure?.invalid ? t(failure.key) : null}
        />
        {failure && !failure.invalid ? (
          <p role="alert" className="text-xs font-medium text-danger">
            {t(failure.key)}
          </p>
        ) : null}
        <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
          <SubmitButton pending={pending}>{t("admin.lockOpen")}</SubmitButton>
          <button type="button" onClick={() => void signOut()} className={textLinkClassName}>
            {t("admin.logout")}
          </button>
        </div>
        {confirmingSignOut ? (
          <p role="alert" className="text-xs font-medium leading-relaxed text-danger">
            {t("admin.requestsBundleSignOutConfirm")}
          </p>
        ) : null}
      </form>
    </dialog>
  );
}

/** Whether this console locks at all (a development account's never does). */
export const consoleLocks = (lock: StaffLockView | null | undefined): boolean =>
  lock !== null && lock !== undefined && (lock.locked || lock.deadline !== null);
