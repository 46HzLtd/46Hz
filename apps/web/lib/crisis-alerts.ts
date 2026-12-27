// Crisis alerts as browser notifications for staff (web admin only). hz-server sends `moderation.alert` on the staff
// event stream when a letter or reply is screened HIGH or BLOCKED; a staff tab that can moderate, with the switch on
// and notifications granted, turns it into a page `Notification` (in the background too). With the console closed the
// same alert comes through the browser's push service (lib/staff-push.ts), in the same words and with the same tag. A
// notification carries the kind and the risk level only, never any letter or reply text, because the OS shows it in its
// notification centre and on the lock screen.
// Counselors (and ADMIN) get `counsel.letter` the same way: a letter of someone aged 14 to 17 entered the counselor
// queue; the notification names the risk level only and opens `/admin/counsel?letter=<id>`.
import type { CounselLetter, ModerationAlert } from "@/lib/api/types.gen";
import { RiskLevelValues } from "@/lib/api/types.gen";
import type { TranslationKey } from "@/lib/i18n/keys.gen";
import type { TranslateFn } from "@/lib/i18n/translator";
import { readCookie, writeScopedPreferenceCookie } from "@/lib/preferences-client";

/** The per-browser switch: `1` on, anything else off. Limited to `/admin`, so it never travels with an API call. */
export const STAFF_ALERTS_COOKIE = "hz_staff_alerts";
export const STAFF_ALERTS_COOKIE_PATH = "/admin";

/** The only icon the web app ships (same origin, so no CSP change). */
export const ALERT_ICON = "/icon.svg";

/** Whether this page can show notifications at all. */
export type NotificationSupport = "supported" | "unsupported" | "insecure";

/** What the switch shows: it can be used only in `off` and `on`. */
export type AlertSwitchState = "unsupported" | "insecure" | "denied" | "off" | "on";

type AlertTarget = Pick<ModerationAlert, "targetType" | "targetId" | "maskingPending">;
type AlertKind = Pick<ModerationAlert, "targetType" | "riskLevel" | "maskingPending">;

interface NotificationLike {
  onclick: ((this: unknown, event: Event) => unknown) | null;
  close(): void;
}

interface NotificationConstructorLike {
  new (title: string, options?: NotificationOptions): NotificationLike;
  readonly permission: NotificationPermission;
  requestPermission(callback?: (permission: NotificationPermission) => void): Promise<NotificationPermission> | void;
}

function notificationApi(): NotificationConstructorLike | null {
  if (typeof window === "undefined") return null;
  const api = (window as unknown as { Notification?: NotificationConstructorLike }).Notification;
  return typeof api === "function" ? api : null;
}

/**
 * `unsupported` without the Notification API (some mobile browsers, embedded views), `insecure` outside a secure
 * context (any http address but localhost), where browsers never grant it.
 */
export function notificationSupport(): NotificationSupport {
  if (!notificationApi()) return "unsupported";
  if (typeof window !== "undefined" && window.isSecureContext === false) return "insecure";
  return "supported";
}

/** The browser's current answer (`default` until asked); `denied` where notifications cannot work at all. */
export function notificationPermission(): NotificationPermission {
  const api = notificationApi();
  if (!api || notificationSupport() !== "supported") return "denied";
  return api.permission;
}

/** The switch state from the remembered choice and what the browser allows. */
export function alertSwitchState(enabled: boolean): AlertSwitchState {
  const support = notificationSupport();
  if (support !== "supported") return support;
  const permission = notificationPermission();
  if (permission === "denied") return "denied";
  return enabled && permission === "granted" ? "on" : "off";
}

/**
 * Asks the browser for permission. Call it only from the switch's click handler: browsers ignore (or penalise) a
 * request without a user gesture. Handles the older callback form as well as the promise.
 */
export async function requestNotificationPermission(): Promise<NotificationPermission> {
  const api = notificationApi();
  if (!api || notificationSupport() !== "supported") return "denied";
  try {
    return await new Promise<NotificationPermission>((resolve) => {
      const result = api.requestPermission(resolve);
      if (result && typeof (result as Promise<NotificationPermission>).then === "function") {
        (result as Promise<NotificationPermission>).then(resolve, () => resolve(api.permission));
      }
    });
  } catch {
    return api.permission;
  }
}

// --- The remembered switch -------------------------------------------------------------------------------------

const listeners = new Set<() => void>();

/** Whether staff alerts are switched on in this browser (the cookie; off when it cannot be read). */
export function readAlertsEnabled(): boolean {
  return readCookie(STAFF_ALERTS_COOKIE) === "1";
}

/** Remembers the switch in this browser and tells every mounted switch and the notifier. */
export function setAlertsEnabled(enabled: boolean): void {
  writeScopedPreferenceCookie(STAFF_ALERTS_COOKIE, enabled ? "1" : "0", STAFF_ALERTS_COOKIE_PATH);
  for (const listener of [...listeners]) listener();
}

/** Subscribe to switch changes (useSyncExternalStore). */
export function subscribeAlertsEnabled(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

// --- What an alert says ----------------------------------------------------------------------------------------

const KNOWN_RISKS = new Set<string>(RiskLevelValues);

/** The risk level's label; a level a newer server adds reads as unknown. */
export function riskLabel(riskLevel: string | null | undefined, t: TranslateFn): string {
  return riskLevel && KNOWN_RISKS.has(riskLevel) ? t(`status.${riskLevel}`) : t("status.unrecognized");
}

/** The dashboard's live line for an alert: the kind and the risk level, nothing from the text. */
export function liveAlertText(alert: AlertKind, t: TranslateFn): string {
  const key: TranslationKey = alert.maskingPending
    ? "admin.liveAlertMasking"
    : alert.targetType === "LETTER"
      ? "admin.liveAlertHighRisk"
      : alert.targetType === "REPLY"
        ? "admin.liveAlertReply"
        : "admin.liveAlertOther";
  return t(key, { riskLevel: riskLabel(alert.riskLevel, t) });
}

/** The notification's title and body: neutral copy, the kind and the risk level only. */
export function alertNotificationText(alert: AlertKind, t: TranslateFn): { title: string; body: string } {
  const bodyKey: TranslationKey = alert.maskingPending
    ? "admin.alertNotifyBodyMasking"
    : alert.targetType === "LETTER"
      ? "admin.alertNotifyBody.LETTER"
      : alert.targetType === "REPLY"
        ? "admin.alertNotifyBody.REPLY"
        : "admin.alertNotifyBodyOther";
  return { title: t("admin.alertNotifyTitle"), body: t(bodyKey, { riskLevel: riskLabel(alert.riskLevel, t) }) };
}

/**
 * One notification per target: several open console tabs (each with its own stream) collapse into one. The alert that
 * comes while the text is being masked has a tag of its own: a browser replaces a notification with the same tag
 * without a sound, and the second one, which says that the text can be read now, must be noticed.
 */
export function alertNotificationTag(alert: AlertTarget): string {
  return `hz-alert-${alert.targetType}-${alert.targetId}${alert.maskingPending ? "-masking" : ""}`;
}

/**
 * Where a click on the alert leads: the letter or reply review page, else the dashboard. The dashboard too while the
 * personal data is being masked: the review page does not exist yet, and the dashboard says what waits.
 */
export function alertTargetPath(alert: AlertTarget): string {
  if (alert.maskingPending) return "/admin";
  const id = encodeURIComponent(alert.targetId);
  if (alert.targetType === "LETTER" && alert.targetId) return `/admin/letters/${id}`;
  if (alert.targetType === "REPLY" && alert.targetId) return `/admin/replies/${id}`;
  return "/admin";
}

// --- Counselor alerts --------------------------------------------------------------------------------------------

type CounselTarget = Pick<CounselLetter, "letterId" | "riskLevel">;

/** A counselor notification's title and body: neutral copy and the risk level, nothing from the letter. */
export function counselNotificationText(alert: Pick<CounselLetter, "riskLevel">, t: TranslateFn): { title: string; body: string } {
  return {
    title: t("admin.alertNotifyCounselTitle"),
    body: t("admin.alertNotifyBodyOther", { riskLevel: riskLabel(alert.riskLevel, t) })
  };
}

/**
 * One notification per counselor-queue letter, however many console tabs are open. It is the moderation alert's tag
 * for the same letter, so an ADMIN (who both moderates and counsels) gets one notification for a HIGH letter of someone
 * aged 14 to 17, not two: the later one replaces the earlier.
 */
export function counselNotificationTag(alert: Pick<CounselLetter, "letterId">): string {
  return alertNotificationTag({ targetType: "LETTER", targetId: alert.letterId });
}

/** Where a click on a counselor alert leads: that letter in the counselor console (a query, not a dynamic route). */
export function counselTargetPath(alert: Pick<CounselLetter, "letterId">): string {
  return alert.letterId ? `/admin/counsel?letter=${encodeURIComponent(alert.letterId)}` : "/admin/counsel";
}

/** The counselor console's live line for a new queue letter: the risk level only. */
export function counselLiveText(alert: Pick<CounselLetter, "riskLevel">, t: TranslateFn): string {
  return t("admin.counselLiveNew", { riskLevel: riskLabel(alert.riskLevel, t) });
}

/** Shows one notification for a `counsel.letter` (see `showAlertNotification`). */
export function showCounselNotification(
  alert: CounselTarget,
  t: TranslateFn,
  navigate: (path: string) => void
): NotificationLike | null {
  const { title, body } = counselNotificationText(alert, t);
  return showNotification(title, body, counselNotificationTag(alert), counselTargetPath(alert), navigate);
}

/**
 * Shows one notification for `alert` (nothing unless notifications are supported and granted). A click focuses this
 * tab, opens the review page and closes the notification. The constructor is wrapped: Android Chrome throws without a
 * service worker, and a browser may refuse for its own reasons; the dashboard and lists still update then.
 */
export function showAlertNotification(
  alert: ModerationAlert,
  t: TranslateFn,
  navigate: (path: string) => void
): NotificationLike | null {
  const { title, body } = alertNotificationText(alert, t);
  return showNotification(title, body, alertNotificationTag(alert), alertTargetPath(alert), navigate);
}

function showNotification(
  title: string,
  body: string,
  tag: string,
  path: string,
  navigate: (path: string) => void
): NotificationLike | null {
  const api = notificationApi();
  if (!api || notificationPermission() !== "granted") return null;
  let notification: NotificationLike;
  try {
    notification = new api(title, { body, tag, icon: ALERT_ICON });
  } catch {
    return null;
  }
  notification.onclick = (event: Event) => {
    event?.preventDefault?.();
    try {
      window.focus();
    } catch {
      // A browser may refuse to focus; the navigation still happens.
    }
    navigate(path);
    notification.close();
  };
  return notification;
}
