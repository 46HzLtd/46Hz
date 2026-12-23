"use client";

import { useEffect, useRef, useState } from "react";
import Link from "next/link";
import { ArrowRight, ShieldAlert, X } from "lucide-react";
import { alertTargetPath, liveAlertText } from "@/lib/crisis-alerts";
import { useI18n } from "@/lib/i18n/context";
import { dismissLiveAlert, useLiveAlerts } from "@/lib/live-alerts";
import { useSession } from "@/lib/session/provider";
import { staffCanModerate } from "@/lib/staff-roles";
import { formatDate } from "@/lib/utils";

/** Alerts shown one by one; the rest are counted, with the way to the list that puts them first. */
const SHOWN = 3;

/**
 * The crisis alerts nobody has opened yet, on every page of the staff console (it sits in the console navigation): what
 * came, when, and the way straight to its review page. Each one is announced, also when it says the same as the last.
 */
export function StaffAlertBar() {
  const { t, locale } = useI18n();
  const { staffRole, staffCapabilities } = useSession();
  const { alerts, received } = useLiveAlerts();
  const announced = useRef(received);
  const [announcement, setAnnouncement] = useState("");

  useEffect(() => {
    const isNew = received > announced.current;
    announced.current = received;
    // Emptied when one is dismissed, so that a later alert with the same words is a change and is read out.
    setAnnouncement(
      isNew && alerts[0]
        ? t("admin.liveAlertAnnounce", { alert: liveAlertText(alerts[0], t), count: String(alerts.length) })
        : ""
    );
    // `t` changes with the locale only; a locale change is not a new alert.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [alerts, received]);

  if (!staffCanModerate(staffRole, staffCapabilities)) return null;
  const more = alerts.length - SHOWN;

  return (
    <>
      <p role="status" aria-live="polite" className="sr-only">
        {announcement}
      </p>
      {alerts.length > 0 ? (
        <section
          aria-label={t("admin.liveAlertsLabel")}
          data-testid="staff-alert-bar"
          className="rounded-xl border border-rose-500/40 bg-rose-500/10 px-3.5 py-1.5 text-rose-800 dark:text-rose-300"
        >
          <ul role="list" className="divide-y divide-rose-500/20">
            {alerts.slice(0, SHOWN).map((alert) => (
              <li key={`${alert.targetType}-${alert.targetId}`} className="flex items-center gap-2">
                <Link
                  href={alertTargetPath(alert)}
                  className="group flex min-h-[44px] flex-1 flex-wrap items-center gap-x-2.5 gap-y-0.5 py-1.5 text-sm font-semibold underline-offset-4 hover:underline"
                >
                  <ShieldAlert className="h-4 w-4 shrink-0" aria-hidden="true" />
                  <span>{liveAlertText(alert, t)}</span>
                  <time dateTime={alert.at} className="text-xs font-medium">
                    {formatDate(alert.at, locale)}
                  </time>
                  <ArrowRight className="h-4 w-4 shrink-0" aria-hidden="true" />
                </Link>
                <button
                  type="button"
                  onClick={() => dismissLiveAlert(alert.targetType, alert.targetId)}
                  aria-label={`${t("admin.liveAlertDismiss")}: ${liveAlertText(alert, t)} ${formatDate(alert.at, locale)}`}
                  className="grid min-h-[44px] min-w-[44px] shrink-0 place-items-center rounded-lg hover:bg-rose-500/15"
                >
                  <X className="h-4 w-4" aria-hidden="true" />
                </button>
              </li>
            ))}
          </ul>
          {more > 0 ? (
            <Link
              href="/admin/letters"
              className="inline-flex min-h-[44px] items-center text-xs font-semibold underline underline-offset-4"
            >
              {t("admin.liveAlertsMore", { count: String(more) })}
            </Link>
          ) : null}
        </section>
      ) : null}
    </>
  );
}
