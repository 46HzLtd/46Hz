"use client";

import { useEffect } from "react";
import { usePathname, useRouter } from "next/navigation";
import { useAlertsEnabled } from "@/components/crisis-alert-toggle";
import { showAlertNotification, showCounselNotification } from "@/lib/crisis-alerts";
import { useHzEvent } from "@/lib/events/provider";
import { useI18n } from "@/lib/i18n/context";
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
 * have withdrawn it). Both need the capabilities read: a role alone never turns notifications on. Renders nothing.
 */
export function CrisisAlertNotifier() {
  const pathname = usePathname();
  const router = useRouter();
  const { t } = useI18n();
  const { staffRole, staffCapabilities } = useSession();
  const enabled = useAlertsEnabled();
  const listening = Boolean(staffRole && enabled && isAdminPath(pathname));
  const moderating = listening && staffCapabilities?.canModerateContent === true;
  const counseling = listening && staffCapabilities?.canCounsel === true;
  const recording = staffCanModerate(staffRole, staffCapabilities);

  useEffect(() => {
    if (!recording) clearLiveAlerts();
  }, [recording]);
  useHzEvent("moderation.alert", recordLiveAlert, { enabled: recording });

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
