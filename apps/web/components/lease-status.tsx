"use client";

import { useEffect, useRef, useState } from "react";
import { Clock, RefreshCw, TimerOff } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { StatusBadge } from "@/components/ui/status-badge";
import { endsOwnLease, renewedOwnLease } from "@/lib/api/sse";
import type { LeaseState } from "@/lib/api/types.gen";
import { formatCountdown } from "@/lib/dates";
import { useHzEvent } from "@/lib/events/provider";
import { useI18n } from "@/lib/i18n/context";

/** Polite announcements while the lease runs out (minutes left). */
export const LEASE_WARNING_MINUTES = [5, 1] as const;

export type LeaseEndReason = "timeout" | "event";

const defaultNow = () => (typeof performance !== "undefined" ? performance.now() : Date.now());

function parseTime(value: string | null | undefined): number | null {
  if (!value) return null;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : null;
}

/**
 * Live lease banner for `/reply/[letterId]` (§9.9). The deadline is anchored on the local monotonic clock
 * (`now() + remainingSeconds`), so client clock skew never matters; `leaseExpiresAt` is only used to measure how far
 * a renewal from another tab (`lease.updated` with `mine`, `OFFERED`) moves it. The lease ends at 0 or on a
 * `lease.updated` for this letter with `mine` and a status other than `OFFERED`; `onEnded` fires once per lease.
 */
export function LeaseStatus({
  letterId,
  lease,
  onEnded,
  now = defaultNow
}: {
  letterId: string;
  lease: Pick<LeaseState, "remainingSeconds" | "leaseExpiresAt" | "leaseDurationMinutes">;
  onEnded: (reason: LeaseEndReason) => void;
  now?: () => number;
}) {
  const { t } = useI18n();
  const nowRef = useRef(now);
  nowRef.current = now;
  const onEndedRef = useRef(onEnded);
  onEndedRef.current = onEnded;

  const deadlineRef = useRef(0);
  const expiresAtRef = useRef<number | null>(null);
  const endedRef = useRef(false);
  const announcedRef = useRef(new Set<number>());
  const [remaining, setRemaining] = useState(() => Math.max(0, Math.ceil(lease.remainingSeconds)));
  const [announcement, setAnnouncement] = useState("");

  // A new lease object (claim / reclaim) re-anchors the countdown.
  useEffect(() => {
    deadlineRef.current = nowRef.current() + Math.max(0, lease.remainingSeconds) * 1000;
    expiresAtRef.current = parseTime(lease.leaseExpiresAt);
    endedRef.current = false;
    announcedRef.current = new Set();
    setAnnouncement("");
    setRemaining(Math.max(0, Math.ceil(lease.remainingSeconds)));
  }, [lease]);

  useEffect(() => {
    const end = (reason: LeaseEndReason) => {
      if (endedRef.current) return;
      endedRef.current = true;
      onEndedRef.current(reason);
    };
    const tick = () => {
      const left = Math.max(0, Math.ceil((deadlineRef.current - nowRef.current()) / 1000));
      setRemaining(left);
      for (const minutes of LEASE_WARNING_MINUTES) {
        if (left > 0 && left <= minutes * 60 && !announcedRef.current.has(minutes)) {
          // Announce only the most urgent threshold crossed (a late start inside the last minute skips "5").
          for (const m of LEASE_WARNING_MINUTES) if (m >= minutes) announcedRef.current.add(m);
          setAnnouncement(t("reply.leaseEndingSoon", { minutes: String(minutes) }));
        }
      }
      if (left === 0) end("timeout");
    };
    tick();
    const interval = setInterval(tick, 1000);
    return () => clearInterval(interval);
  }, [lease, t]);

  useHzEvent(
    "lease.updated",
    (event) => {
      if (endedRef.current) return;
      if (endsOwnLease(event, letterId)) {
        endedRef.current = true;
        onEndedRef.current("event");
        return;
      }
      const renewed = parseTime(renewedOwnLease(event, letterId));
      if (renewed !== null && expiresAtRef.current !== null && renewed > expiresAtRef.current) {
        deadlineRef.current += renewed - expiresAtRef.current;
        expiresAtRef.current = renewed;
        announcedRef.current = new Set();
        setAnnouncement("");
      }
    },
    { letterId }
  );

  return (
    <div className="flex flex-col items-end gap-1">
      <StatusBadge tone="good">
        <Clock className="h-3.5 w-3.5 mr-1" aria-hidden="true" />
        {t("reply.reservedForYou", { minutes: String(lease.leaseDurationMinutes) })}
      </StatusBadge>
      <span role="timer" aria-live="off" className="font-mono text-xs font-semibold text-muted-foreground">
        {t("reply.leaseRemaining", { time: formatCountdown(remaining) })}
      </span>
      <div role="status" aria-live="polite" className="sr-only">
        {announcement}
      </div>
    </div>
  );
}

/** Shown when the lease ended; drafts stay in the composer while the responder reclaims. */
export function LeaseExpiredPanel({ onReclaim, reclaiming }: { onReclaim: () => void; reclaiming: boolean }) {
  const { t } = useI18n();
  return (
    <div
      role="alert"
      className="animate-entry mt-6 rounded-2xl border border-amber-500/35 bg-amber-500/10 p-5 sm:p-6 text-sm text-foreground shadow-2xs"
    >
      <div className="flex items-start gap-3">
        <TimerOff className="h-5 w-5 shrink-0 text-amber-600 dark:text-amber-400 mt-0.5" aria-hidden="true" />
        <div className="flex-1">
          <h2 className="font-bold text-foreground">{t("reply.leaseExpiredTitle")}</h2>
          <p className="mt-1 text-xs sm:text-sm leading-relaxed text-muted-foreground">{t("reply.leaseExpiredDesc")}</p>
          <button
            type="button"
            onClick={onReclaim}
            disabled={reclaiming}
            aria-busy={reclaiming}
            className={`${buttonVariants("primary")} mt-4`}
          >
            <RefreshCw className={`h-4 w-4 ${reclaiming ? "animate-spin" : ""}`} aria-hidden="true" />
            <span>{t("reply.reclaimLease")}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
