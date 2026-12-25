"use client";

import { useState } from "react";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey } from "@/lib/api/client";
import { expandResonance } from "@/lib/api/endpoints";
import { configReplacements, useConfig } from "@/lib/config/provider";

interface ResonanceMeterProps {
  current: number;
  max: number;
  letterId?: string;
  isAuthor?: boolean;
  t: (key: string, values?: Record<string, string>) => string;
  /** Called after a successful (or already-done) expansion; refetch the letter. */
  onExpanded?: () => void;
}

/** How many replies came of those a letter takes, and the writer's one way to take more. */
export function ResonanceMeter({
  current,
  max,
  letterId,
  isAuthor = false,
  t,
  onExpanded
}: ResonanceMeterProps) {
  const { config } = useConfig();
  const [error, setError] = useState<unknown>(null);
  const isFulfilled = current >= max;
  const isExpanded = max >= config.resonance.expandedMaxReplies;
  // Copy about the policy takes the live caps; copy about this letter takes its own cap, as the meter label does.
  const values = { ...configReplacements(config), max: String(max) };
  const clampedCurrent = Math.min(current, max);

  async function handleExpand() {
    if (!letterId) return;
    setError(null);
    try {
      await expandResonance(letterId);
      onExpanded?.();
    } catch (failure) {
      if (failure instanceof ApiError && failure.code === "ALREADY_EXPANDED") onExpanded?.();
      else setError(failure);
    }
  }

  return (
    <section aria-label={t("resonance.title")} className="border-t border-border/70 pt-6">
      <div className="flex flex-wrap items-baseline justify-between gap-x-6 gap-y-1">
        <h3 className="text-base text-muted-foreground">{t("resonance.title")}</h3>
        <p className="text-base font-bold tabular-nums text-foreground">
          {t("resonance.meterLabel", { current: String(clampedCurrent), max: String(max) })}
        </p>
      </div>

      {/* One stroke for each reply the letter can receive */}
      <div
        className="mt-3 flex gap-1.5"
        role="progressbar"
        aria-label={`${t("resonance.title")}: ${clampedCurrent}/${max}`}
        aria-valuenow={clampedCurrent}
        aria-valuemin={0}
        aria-valuemax={max}
        aria-valuetext={t("resonance.progressAria", { current: String(clampedCurrent), max: String(max) })}
      >
        {Array.from({ length: max }, (_, index) => (
          <span
            key={index}
            aria-hidden="true"
            className={`h-1.5 flex-1 rounded-full ${index < current ? "bg-accent" : "bg-border"}`}
          />
        ))}
      </div>

      <div className="mt-3 text-base leading-relaxed text-foreground" role="status" aria-live="polite">
        {isExpanded ? <span className="sr-only">{t("resonance.expandedBadge", values)} </span> : null}
        {isFulfilled
          ? t("resonance.fulfilledDesc")
          : isExpanded
            ? t("resonance.expandedDesc", values)
            : t("resonance.defaultDesc", values)}
      </div>
      <p className="mt-1 text-sm leading-relaxed text-muted-foreground">{t("resonance.schumannNote", values)}</p>

      {isAuthor && !isExpanded && letterId ? (
        <form action={handleExpand} className="mt-4">
          <input type="hidden" name="letterId" value={letterId} />
          <SubmitButton variant="secondary">{t("resonance.expandButton", values)}</SubmitButton>
          <p className="mt-2 text-sm leading-relaxed text-muted-foreground">{t("resonance.expandNote", values)}</p>
          {error ? (
            <p role="alert" className="mt-2 text-sm font-semibold text-danger">
              {t(errorKey(error))}
            </p>
          ) : null}
        </form>
      ) : null}
    </section>
  );
}
