"use client";

import { useEffect, useId, useState, useSyncExternalStore } from "react";
import { Bell, BellOff } from "lucide-react";
import { smallTextLinkClassName } from "@/components/ui/button";
import {
  alertSwitchState,
  notificationPermission,
  readAlertsEnabled,
  requestNotificationPermission,
  setAlertsEnabled,
  subscribeAlertsEnabled,
  type AlertSwitchState
} from "@/lib/crisis-alerts";
import { errorKey } from "@/lib/api/client";
import { testStaffPush } from "@/lib/api/endpoints";
import { useI18n } from "@/lib/i18n/context";
import type { TranslationKey } from "@/lib/i18n/keys.gen";
import { useSession } from "@/lib/session/provider";
import { connectStaffPush, disconnectStaffPush, staffPushSupported, useStaffPush } from "@/lib/staff-push";
import { cn } from "@/lib/utils";

/** The remembered switch of this browser (off before hydration and wherever the cookie cannot be read). */
export function useAlertsEnabled(): boolean {
  return useSyncExternalStore(subscribeAlertsEnabled, readAlertsEnabled, () => false);
}

const PROBLEM_KEYS: Partial<Record<AlertSwitchState, TranslationKey>> = {
  denied: "admin.alertNotifyDenied",
  unsupported: "admin.alertNotifyUnsupported",
  insecure: "admin.alertNotifyInsecure"
};

/**
 * The staff switch for crisis alerts as browser notifications (`lib/crisis-alerts.ts`). Shown only to staff who can
 * moderate content or counsel (a counselor's switch is worded for the counselor queue). The browser is asked for
 * permission only here, inside the click; a denied permission, a browser without notifications or an insecure address
 * leaves the switch unusable with a line that says why.
 *
 * On, the browser also gets the alerts with the console closed (`lib/staff-push.ts`), and a test alert shows that it
 * does. Where that cannot be, a line says that a console tab has to stay open. `compact` (the dashboard header) keeps the
 * explanation for screen readers and shows only what is wrong.
 */
export function CrisisAlertToggle({ compact = false, className }: { compact?: boolean; className?: string }) {
  const { t, locale } = useI18n();
  const { staffRole, staffCapabilities } = useSession();
  const enabled = useAlertsEnabled();
  const push = useStaffPush();
  const [test, setTest] = useState<{ asking: boolean; says: string | null }>({ asking: false, says: null });
  const [mounted, setMounted] = useState(false);
  const [asking, setAsking] = useState(false);
  const [, setRevision] = useState(0);
  const descriptionId = useId();

  useEffect(() => {
    setMounted(true);
    // The person may change the site's notification setting in another tab or the browser settings.
    const reread = () => setRevision((value) => value + 1);
    document.addEventListener("visibilitychange", reread);
    window.addEventListener("focus", reread);
    return () => {
      document.removeEventListener("visibilitychange", reread);
      window.removeEventListener("focus", reread);
    };
  }, []);

  const moderating = staffCapabilities?.canModerateContent === true;
  const counseling = staffCapabilities?.canCounsel === true;
  if (!staffRole || !(moderating || counseling)) return null;
  // Moderators (and ADMIN) keep the crisis wording; a counselor's switch speaks of the counselor queue.
  const counselOnly = counseling && !moderating;

  const state: AlertSwitchState = mounted ? alertSwitchState(enabled) : "off";
  const on = state === "on";
  const usable = state === "on" || state === "off";
  // On, but only for as long as a console tab is open.
  const pageOnly = !on ? undefined : !staffPushSupported() ? "admin.alertNotifyPageOnlyBrowser" : push === "failed" ? "admin.alertNotifyPageOnly" : undefined;
  const problem = PROBLEM_KEYS[state] ?? pageOnly;

  async function toggle() {
    if (asking || !usable) return;
    setTest({ asking: false, says: null });
    if (on) {
      setAlertsEnabled(false);
      await disconnectStaffPush();
      return;
    }
    if (notificationPermission() !== "granted") {
      setAsking(true);
      const answer = await requestNotificationPermission();
      setAsking(false);
      setRevision((value) => value + 1);
      if (answer !== "granted") return;
    }
    setAlertsEnabled(true);
    await connectStaffPush(locale);
  }

  async function sendTest() {
    if (test.asking) return;
    setTest({ asking: true, says: null });
    try {
      const { sent, failures } = await testStaffPush();
      setTest({
        asking: false,
        says: sent > 0 ? t("admin.alertNotifyTestSent") : t("admin.alertNotifyTestFailed", { reason: failures[0] ?? "GONE" })
      });
    } catch (error) {
      setTest({ asking: false, says: t(errorKey(error)) });
    }
  }

  const Icon = on ? Bell : BellOff;
  return (
    <div className={cn(compact ? "max-w-xs" : "space-y-2", className)}>
      <button
        type="button"
        role="switch"
        aria-checked={on}
        aria-disabled={!usable || asking ? true : undefined}
        aria-describedby={descriptionId}
        onClick={() => void toggle()}
        className={cn(
          "inline-flex min-h-[44px] min-w-[44px] items-center gap-2.5 rounded-xl border px-3 py-2 text-xs font-semibold transition-colors",
          on ? "border-accent/50 bg-accent/10 text-foreground" : "border-border/80 bg-surface text-muted-foreground",
          usable ? "hover:border-accent/50 hover:text-foreground" : "cursor-not-allowed opacity-70"
        )}
      >
        <Icon className={cn("h-4 w-4 shrink-0", on ? "text-accent" : "text-muted-foreground")} aria-hidden="true" />
        <span className="text-left">{t(counselOnly ? "admin.alertNotifyLabelCounsel" : "admin.alertNotifyLabel")}</span>
        <span
          aria-hidden="true"
          className={cn(
            "hz-switch-track relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors",
            on ? "bg-accent" : "bg-muted"
          )}
        >
          <span
            className={cn(
              "hz-switch-thumb inline-block h-4 w-4 rounded-full bg-background shadow-xs transition-transform",
              on ? "translate-x-4.5" : "translate-x-0.5"
            )}
          />
        </span>
        <span aria-hidden="true" className="shrink-0 whitespace-nowrap text-2xs">
          {on ? t("admin.alertNotifyOn") : t("admin.alertNotifyOff")}
        </span>
      </button>
      <p
        id={descriptionId}
        className={
          problem
            ? cn("text-xs leading-relaxed text-warning-text", compact && "mt-1.5")
            : compact
              ? "sr-only"
              : "text-xs leading-relaxed text-muted-foreground"
        }
      >
        {problem ? t(problem) : t(counselOnly ? "admin.alertNotifyHintCounsel" : "admin.alertNotifyHint")}
      </p>
      {on && push === "on" && !compact ? (
        <div className="flex flex-wrap items-center gap-x-4">
          <button type="button" onClick={() => void sendTest()} aria-disabled={test.asking || undefined} className={cn(smallTextLinkClassName, "text-foreground")}>
            {t("admin.alertNotifyTest")}
          </button>
          <p role="status" className="text-xs leading-relaxed text-foreground">
            {test.says}
          </p>
        </div>
      ) : null}
    </div>
  );
}
