"use client";

import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { Check, RotateCcw } from "lucide-react";
import {
  BREATHING_DEFAULT_CYCLES,
  BREATHING_PHASES,
  breathingStateAt,
  discreteRingPercent,
  type BreathingPhase,
  type BreathingSnapshot
} from "@/lib/resources/breathing";

type TranslateFn = (key: string, replacements?: Record<string, string>) => string;

interface BreathingGuideProps {
  id?: string;
  t: TranslateFn;
  totalCycles?: number;
}

const REDUCED_MOTION_QUERY = "(prefers-reduced-motion: reduce)";

function subscribeReducedMotion(onChange: () => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return () => {};
  }
  const query = window.matchMedia(REDUCED_MOTION_QUERY);
  query.addEventListener?.("change", onChange);
  return () => query.removeEventListener?.("change", onChange);
}

function getReducedMotionSnapshot(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return false;
  }
  return window.matchMedia(REDUCED_MOTION_QUERY).matches;
}

function usePrefersReducedMotion(): boolean {
  return useSyncExternalStore(subscribeReducedMotion, getReducedMotionSnapshot, () => false);
}

const ORB_PHASE_CLASS: Record<BreathingPhase, string> = {
  idle: "border-emerald-500/35 bg-emerald-500/12 dark:border-emerald-400/35 dark:bg-emerald-400/15",
  inhale: "border-emerald-500/55 bg-emerald-500/18 dark:border-emerald-400/55 dark:bg-emerald-400/20",
  hold: "border-success/70 bg-success/20 dark:border-emerald-300/65 dark:bg-emerald-400/24",
  exhale: "border-accent/55 bg-accent/15 dark:border-teal-400/50 dark:bg-teal-400/18",
  complete: "border-success/65 bg-success/16 dark:border-emerald-400/60 dark:bg-emerald-500/20"
};

/**
 * Interactive 4-5-4 breathing stabilizer (4 s inhale · 5 s hold · 4 s exhale × 4 breaths).
 *
 * Uses a native `<progress>` circular ring (`modern-web-guidance`: `progress-ring`), compositor-only
 * `transform`/`opacity` orb motion (`motion`), polite phase-only screen-reader announcements (`accessibility`),
 * and a static reduced-motion presentation where the text and countdown lead.
 */
export function BreathingGuide({ id, t, totalCycles = BREATHING_DEFAULT_CYCLES }: BreathingGuideProps) {
  const reducedMotion = usePrefersReducedMotion();
  const [sessionKey, setSessionKey] = useState(0);
  const [state, setState] = useState<BreathingSnapshot>(() => breathingStateAt(0, totalCycles));

  const restart = useCallback(() => {
    setState(breathingStateAt(0, totalCycles));
    setSessionKey((k) => k + 1);
  }, [totalCycles]);

  useEffect(() => {
    const startedAt = performance.now();

    if (reducedMotion) {
      // Reduced motion: poll every 200 ms and update state only when the whole second or phase changes.
      const timer = window.setInterval(() => {
        const next = breathingStateAt(performance.now() - startedAt, totalCycles);
        setState((prev) =>
          prev.phase === next.phase &&
          prev.cycle === next.cycle &&
          prev.secondsRemaining === next.secondsRemaining
            ? prev
            : next
        );
        if (!next.isActive) {
          window.clearInterval(timer);
        }
      }, 200);
      return () => window.clearInterval(timer);
    }

    let rafId = 0;
    const tick = (now: number) => {
      const next = breathingStateAt(now - startedAt, totalCycles);
      setState(next);
      if (next.isActive) {
        rafId = window.requestAnimationFrame(tick);
      }
    };
    rafId = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(rafId);
  }, [reducedMotion, sessionKey, totalCycles]);

  const phaseLabel = t(state.labelKey);
  const cycleText = state.isActive
    ? t("resources.breathCycle", { current: String(state.cycle), total: String(state.totalCycles) })
    : "";
  const secondsText = state.isActive
    ? t("resources.breathSecondsLeft", { seconds: String(state.secondsRemaining) })
    : "";

  const ringValue = reducedMotion ? discreteRingPercent(state) : state.ringPercent;
  const ringValueText = state.isActive ? `${phaseLabel} · ${secondsText} · ${cycleText}` : phaseLabel;
  const orbScale = reducedMotion ? 0.86 : state.orbScale;
  const haloOpacity = reducedMotion
    ? 0.16
    : state.phase === "hold"
      ? 0.34
      : state.phase === "inhale"
        ? 0.14 + state.phaseProgress * 0.2
        : state.phase === "exhale"
          ? 0.34 - state.phaseProgress * 0.2
          : 0.18;

  return (
    <div
      id={id}
      data-testid="breathing-guide"
      data-phase={state.phase}
      className="animate-entry mt-4 rounded-2xl border border-emerald-600/25 bg-gradient-to-b from-emerald-500/8 via-surface/75 to-surface/40 p-5 sm:p-7 dark:border-emerald-400/25 dark:from-emerald-500/12 dark:via-surface/60"
    >
      {/* Polite live region: text changes ONLY on phase transitions and completion, never every second */}
      <p role="status" aria-live="polite" className="sr-only">
        {state.phase === "complete" || state.isActive ? phaseLabel : ""}
      </p>

      {/* Top row: cycle indicator & breath progress dots */}
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
        <span data-testid="breathing-cycle-label" className="font-semibold text-muted-foreground">
          {state.isActive ? cycleText : t("resources.exitBreathPattern")}
        </span>
        <div className="flex items-center gap-1.5" aria-hidden="true">
          {Array.from({ length: state.totalCycles }, (_, idx) => {
            const breathNumber = idx + 1;
            const isDone = state.phase === "complete" || (state.isActive && breathNumber < state.cycle);
            const isCurrent = state.isActive && breathNumber === state.cycle;
            return (
              <span
                key={breathNumber}
                className={`h-2 rounded-full transition-all duration-300 ${
                  isCurrent
                    ? "w-6 bg-exit dark:bg-success"
                    : isDone
                      ? "w-2 bg-success/75"
                      : "w-2 bg-border"
                }`}
              />
            );
          })}
        </div>
      </div>

      {/* Centerpiece: semantic circular <progress> ring + compositor-driven breathing orb */}
      <div className="mt-6 flex flex-col items-center text-center">
        <div className="breathing-ring-wrapper">
          <progress
            className="breathing-progress-ring"
            data-phase={state.phase}
            value={ringValue}
            max={100}
            aria-label={t("resources.breathingRingAria")}
            aria-valuetext={ringValueText}
            style={{ "--value": ringValue } as React.CSSProperties}
          />

          {/* Soft ambient halo (compositor transform + opacity only) */}
          <div
            aria-hidden="true"
            className="pointer-events-none absolute h-40 w-40 rounded-full bg-emerald-400/30 blur-xl will-change-transform"
            style={{
              transform: `scale(${(orbScale * 0.96).toFixed(4)})`,
              opacity: Number(haloOpacity.toFixed(3))
            }}
          />

          {/* Organic inner breathing orb */}
          <div
            aria-hidden="true"
            className={`pointer-events-none absolute h-36 w-36 rounded-full border-2 shadow-soft will-change-transform ${ORB_PHASE_CLASS[state.phase]}`}
            style={{
              transform: `scale(${orbScale.toFixed(4)})`
            }}
          />

          {/* Center readout hidden from AT because <progress aria-valuetext> + visible heading below own it */}
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center px-4"
          >
            {state.phase === "complete" ? (
              <span className="grid h-12 w-12 place-items-center rounded-full bg-success/15 text-success">
                <Check className="h-7 w-7" />
              </span>
            ) : (
              <span
                data-testid="breathing-countdown"
                className="text-3xl sm:text-4xl font-extrabold tabular-nums tracking-tight text-foreground"
              >
                {secondsText}
              </span>
            )}
          </div>
        </div>

        {/* Phase instruction sits outside the fixed circle so 200% text wraps cleanly without clipping */}
        <p
          data-testid="breathing-phase-label"
          className="mt-5 max-w-md text-base sm:text-lg font-extrabold tracking-tight text-foreground"
        >
          {phaseLabel}
        </p>

        {/* 3-step 4-5-4 rhythm strip (duration above, full phase label below so no word or "(4s)" splits awkwardly) */}
        <div className="mt-4 grid w-full max-w-xl grid-cols-1 gap-2 sm:grid-cols-3">
          {BREATHING_PHASES.map((step) => {
            const isCurrentStep = state.phase === step.phase;
            const stepSeconds = t("resources.breathSecondsLeft", { seconds: String(step.seconds) });
            return (
              <div
                key={step.phase}
                aria-current={isCurrentStep ? "step" : undefined}
                data-active={isCurrentStep ? "true" : "false"}
                className={`flex flex-col items-center justify-center gap-1 rounded-xl border px-3 py-2.5 text-center transition-colors ${
                  isCurrentStep
                    ? "border-exit bg-exit/14 text-foreground shadow-2xs dark:border-success dark:bg-emerald-500/20"
                    : "border-border/70 bg-background/50 text-muted-foreground"
                }`}
              >
                <span className="inline-flex items-center gap-1.5 text-2xs font-extrabold tabular-nums tracking-wide">
                  {isCurrentStep ? (
                    <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-exit dark:bg-success" aria-hidden="true" />
                  ) : null}
                  <span className={isCurrentStep ? "text-success" : "opacity-80"}>{stepSeconds}</span>
                </span>
                <span className={`text-xs leading-snug ${isCurrentStep ? "font-bold text-foreground" : "font-medium"}`}>
                  {t(step.labelKey)}
                </span>
              </div>
            );
          })}
        </div>

        {state.phase === "complete" ? (
          <button
            type="button"
            onClick={restart}
            className="mt-5 inline-flex min-h-[44px] items-center justify-center gap-2 rounded-xl bg-exit px-5 py-2.5 text-xs sm:text-sm font-bold text-exit-foreground shadow-soft transition-all hover:brightness-95 active:scale-[0.98]"
          >
            <RotateCcw className="h-4 w-4" aria-hidden="true" />
            <span className="text-box-trim">{t("resources.exitBreathStart")}</span>
          </button>
        ) : (
          <p className="mt-3 text-xs text-muted-foreground">
            {t("resources.exitBreathPattern")}
          </p>
        )}
      </div>
    </div>
  );
}
