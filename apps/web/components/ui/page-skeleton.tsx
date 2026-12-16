"use client";

import { useEffect, useState } from "react";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

let lastAnnouncement = "";

/**
 * Loading placeholder for route data: a persistent polite status element announces loading once after mount while the
 * placeholder silhouette itself stays `aria-busy="true"`, `aria-hidden="true"`, and `inert`.
 */
export function PageSkeleton({ label, className }: { label?: string; className?: string }) {
  const { t } = useI18n();
  const message = label ?? t("common.loadingAria");
  const [announcement, setAnnouncement] = useState("");

  useEffect(() => {
    // Populate the live region after mount so assistive tech observes a change; append a no-break space when the
    // message repeats so VoiceOver announces consecutive loads.
    const timer = window.setTimeout(() => {
      const next = message === lastAnnouncement ? `${message}\u00A0` : message;
      lastAnnouncement = next;
      setAnnouncement(next);
    }, 50);
    return () => {
      window.clearTimeout(timer);
      setAnnouncement("");
    };
  }, [message]);

  return (
    <div className={cn("mx-auto max-w-2xl", className)}>
      <p role="status" className="sr-only">
        {announcement}
      </p>
      <div
        aria-busy="true"
        aria-hidden="true"
        inert
        className="hz-skeleton rounded-3xl border border-border/70 bg-surface/70 p-6 sm:p-8 shadow-soft backdrop-blur-xs"
      >
        <div className="flex items-center justify-between border-b border-border/60 pb-4">
          <div className="flex items-center gap-2.5">
            <div className="hz-skeleton-shape h-7 w-7 rounded-xl" />
            <div className="hz-skeleton-shape h-5 w-32 rounded-lg" />
          </div>
          <div className="hz-skeleton-shape h-4 w-16 rounded-full" />
        </div>
        <div className="mt-6 space-y-3">
          <div className="hz-skeleton-shape h-4 w-3/4 rounded-md" />
          <div className="hz-skeleton-shape h-4 w-full rounded-md" />
          <div className="hz-skeleton-shape h-4 w-5/6 rounded-md" />
          <div className="hz-skeleton-shape h-4 w-2/3 rounded-md" />
        </div>
        <div className="mt-8 flex items-center justify-between border-t border-border/50 pt-4">
          <div className="hz-skeleton-shape h-3 w-28 rounded-md" />
          <div className="hz-skeleton-shape h-9 w-24 rounded-xl" />
        </div>
      </div>
    </div>
  );
}
