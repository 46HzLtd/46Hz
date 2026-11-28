"use client";

import { usePathname, useRouter } from "next/navigation";
import { useAlertsEnabled } from "@/components/crisis-alert-toggle";
import { showAlertNotification, showCounselNotification } from "@/lib/crisis-alerts";
import { useHzEvent } from "@/lib/events/provider";
import { useI18n } from "@/lib/i18n/context";
import { useSession } from "@/lib/session/provider";

/** `/admin` and every page under it (the static export adds a trailing slash). */
export function isAdminPath(pathname: string | null | undefined): boolean {
  return pathname === "/admin" || Boolean(pathname?.startsWith("/admin/"));
}

/**
 * Mounted once inside the events provider. On the staff console, with the switch on, it turns each `moderation.alert`
 * of the shared stream into one browser notification for a staff member who can moderate content, and each
 * `counsel.letter` (a new letter of someone aged 14 to 17 in the counselor queue) into one for a staff member who
 * counsels (the permission is checked again per alert: the person may have withdrawn it). Both need the capabilities
 * read: a role alone never turns notifications on. Renders nothing.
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
