"use client";

import { useEffect } from "react";
import { usePathname, useRouter } from "next/navigation";
import { useAlertsEnabled } from "@/components/crisis-alert-toggle";
import { alertSwitchState, showAlertNotification, showCounselNotification } from "@/lib/crisis-alerts";
import { useHzEvent } from "@/lib/events/provider";
import { useI18n } from "@/lib/i18n/context";
import { OPEN_ALERT_MESSAGE, connectStaffPush } from "@/lib/staff-push";
import { clearLiveAlerts, recordLiveAlert } from "@/lib/live-alerts";
import { useSession } from "@/lib/session/provider";
import { staffCanModerate } from "@/lib/staff-roles";

/** `/admin` and every page under it (the static export adds a trailing slash). */
export function isAdminPath(pathname: string | null | undefined): boolean {
  return pathname === "/admin" || Boolean(pathname?.startsWith("/admin/"));
}

/**
 * Mounted once inside the events provider. For a staff member who moderates it keeps each `moderation.alert` of the
 * shared stream for the console's alert bar (components/staff-alert-bar.tsx), whichever page is open and whether the
 * notification switch is on or not, until the staff session ends.
 *
 * On the staff console, with the switch on, it also turns each `moderation.alert` into one browser notification for a
 * staff member who can moderate content, and each `counsel.letter` (a new letter of someone aged 14 to 17 in the
 * counselor queue) into one for a staff member who counsels (the permission is checked again per alert: the person may
 * have withdrawn it). Both need the capabilities read: a role alone never turns notifications on.
 *
 * With the switch on it also keeps this browser subscribed for the time the console is closed (lib/staff-push.ts): once
 * per page load, account and language. An open console and the push worker give the same alert the same tag, so a person
 * sees one notification. A click on one of the worker's leads the open console there. Renders nothing.
 */
export function CrisisAlertNotifier() {
  const pathname = usePathname();
  const router = useRouter();
  const { t, locale } = useI18n();
  const { staff, staffRole, staffCapabilities } = useSession();
  const enabled = useAlertsEnabled();
  const listening = Boolean(staffRole && enabled && isAdminPath(pathname));
  const moderating = listening && staffCapabilities?.canModerateContent === true;
  const counseling = listening && staffCapabilities?.canCounsel === true;
  const recording = staffCanModerate(staffRole, staffCapabilities);

  useEffect(() => {
    if (!recording) clearLiveAlerts();
  }, [recording]);
  useHzEvent("moderation.alert", recordLiveAlert, { enabled: recording });

  const connects = moderating || counseling;
  const accountId = staff?.id;
  useEffect(() => {
    if (connects && accountId && alertSwitchState(true) === "on") void connectStaffPush(locale);
  }, [connects, accountId, locale]);

  useEffect(() => {
    const worker = navigator.serviceWorker;
    if (!worker) return;
    const open = (event: MessageEvent) => {
      const { type, url } = (event.data ?? {}) as { type?: unknown; url?: unknown };
      if (type === OPEN_ALERT_MESSAGE && typeof url === "string" && isAdminPath(url.split("?")[0])) router.push(url);
    };
    worker.addEventListener("message", open);
    return () => worker.removeEventListener("message", open);
  }, [router]);

  useHzEvent(
    "moderation.alert",
    (alert) => {
      showAlertNotification(alert, t, (path) => router.push(path));
    },
    { enabled: moderating }
  );
  useHzEvent(
    "counsel.letter",
    (alert) => {
      showCounselNotification(alert, t, (path) => router.push(path));
    },
    { enabled: counseling }
  );

  return null;
}
