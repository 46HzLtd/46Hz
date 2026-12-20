"use client";

import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { Check, Pause, Play, RotateCcw, Volume2, VolumeX } from "lucide-react";
import {
  BREATHING_DEFAULT_CYCLES,
  breathingEnergyAt,
  breathingStateAt,
  discreteRingPercent,
  type BreathingSnapshot
} from "@/lib/resources/breathing";
import {
  buildSchumannMandalaDots,
  pruneRipples,
  renderDotFlowFrame,
  type DotFlowRipple
} from "@/lib/resources/breathing-dotflow";
import { BreathingSoundscape } from "@/lib/resources/breathing-audio";

type TranslateFn = (key: string, replacements?: Record<string, string>) => string;

interface BreathingGuideProps {
  id?: string;
  t: TranslateFn;
  totalCycles?: number;
}

const REDUCED_MOTION_QUERY = "(prefers-reduced-motion: reduce)";
const FORCED_COLORS_QUERY = "(forced-colors: active)";
const MAX_BACKING_SIZE = 520;
const HALO_BASE_SCALES = [0.76, 0.96, 1.16] as const;

function subscribeMedia(queryStr: string): (onChange: () => void) => () => void {
  return (onChange: () => void) => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
      return () => {};
    }
    const query = window.matchMedia(queryStr);
    query.addEventListener?.("change", onChange);
    return () => query.removeEventListener?.("change", onChange);
  };
}

function getMediaSnapshot(queryStr: string): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return false;
  }
  return window.matchMedia(queryStr).matches;
}

const subscribeReducedMotion = subscribeMedia(REDUCED_MOTION_QUERY);
const subscribeForcedColors = subscribeMedia(FORCED_COLORS_QUERY);

function usePrefersReducedMotion(): boolean {
  return useSyncExternalStore(
    subscribeReducedMotion,
    () => getMediaSnapshot(REDUCED_MOTION_QUERY),
    () => false
  );
}

function useForcedColors(): boolean {
  return useSyncExternalStore(
    subscribeForcedColors,
    () => getMediaSnapshot(FORCED_COLORS_QUERY),
    () => false
  );
}

function tryGet2dContext(canvas: HTMLCanvasElement): CanvasRenderingContext2D | null {
  // jsdom defines HTMLCanvasElement without implementing 2D rendering or ImageData.
  if (typeof ImageData !== "function") return null;
  try {
    return canvas.getContext("2d");
  } catch {
    return null;
  }
}

/**
 * Interactive 4-5-4 breathing sanctuary (4 s inhale · 5 s hold · 4 s exhale × 4 breaths).
 *
 * Draws an Apple Vision Pro–inspired 7-petal Schumann harmonic dot mandala on `<canvas>` with
 * compositor-only concentric halo waves, interactive pointer ripples, an opt-in CSP-safe Web Audio
 * breath soundscape (muted by default), WCAG 2.2.2 pause/resume, polite phase-only live
 * announcements, and a static reduced-motion / forced-colors fallback.
 */
export function BreathingGuide({ id, t, totalCycles = BREATHING_DEFAULT_CYCLES }: BreathingGuideProps) {
  const reducedMotion = usePrefersReducedMotion();
  const forcedColors = useForcedColors();
  const dots = useMemo(() => buildSchumannMandalaDots(), []);

  const [sessionKey, setSessionKey] = useState(0);
  const [isPaused, setIsPaused] = useState(false);
  const [soundOn, setSoundOn] = useState(false);
  const [state, setState] = useState<BreathingSnapshot>(() => breathingStateAt(0, totalCycles));

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const glowRef = useRef<HTMLDivElement | null>(null);
  const haloRefs = useRef<(HTMLDivElement | null)[]>([null, null, null]);
  const imageDataRef = useRef<ImageData | null>(null);
  const elapsedRef = useRef(0);
  const animTimeRef = useRef(0);
  const ripplesRef = useRef<DotFlowRipple[]>([]);
  const soundRef = useRef<BreathingSoundscape | null>(null);

  const drawFrame = useCallback(
    (energy: number, timeSec: number) => {
      // Update compositor-only concentric halo rings & glow directly without triggering React renders.
      if (glowRef.current) {
        const glowScale = reducedMotion ? 0.92 : 0.78 + energy * 0.42;
        const glowOpacity = reducedMotion ? 0.32 : 0.22 + energy * 0.36;
        glowRef.current.style.transform = `scale(${glowScale.toFixed(4)})`;
        glowRef.current.style.opacity = glowOpacity.toFixed(3);
      }
      for (let i = 0; i < HALO_BASE_SCALES.length; i++) {
        const el = haloRefs.current[i];
        if (!el) continue;
        const base = HALO_BASE_SCALES[i];
        const scale = reducedMotion ? base : base + energy * (0.22 + i * 0.09);
        const opacity = reducedMotion ? 0.14 - i * 0.03 : Math.max(0.03, (0.28 - i * 0.065) * (0.45 + energy * 0.75));
        el.style.transform = `scale(${scale.toFixed(4)})`;
        el.style.opacity = opacity.toFixed(3);
      }

      const canvas = canvasRef.current;
      if (!canvas) return;
      const ctx = tryGet2dContext(canvas);
      if (!ctx) return;

      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const cssSize = Math.max(160, Math.round(canvas.clientWidth || 280));
      const targetSize = Math.min(MAX_BACKING_SIZE, Math.max(160, Math.round(cssSize * dpr)));
      if (canvas.width !== targetSize || canvas.height !== targetSize) {
        canvas.width = targetSize;
        canvas.height = targetSize;
        imageDataRef.current = null;
      }

      let img = imageDataRef.current;
      if (!img || img.width !== targetSize || img.height !== targetSize) {
        img = ctx.createImageData(targetSize, targetSize);
        imageDataRef.current = img;
      }

      ripplesRef.current = pruneRipples(ripplesRef.current, timeSec);
      renderDotFlowFrame(img.data, targetSize, targetSize, dots, {
        energy,
        timeSec,
        ripples: ripplesRef.current,
        reducedMotion,
        highContrast: forcedColors
      });
      ctx.putImageData(img, 0, 0);
    },
    [dots, forcedColors, reducedMotion]
  );

  // Dispose audio cleanly on unmount.
  useEffect(() => {
    return () => {
      soundRef.current?.dispose();
      soundRef.current = null;
    };
  }, []);

  // Re-render static mandala cleanly when resized, paused, completed, or theme/motion prefs change.
  useEffect(() => {
    const current = breathingStateAt(elapsedRef.current, totalCycles);
    drawFrame(breathingEnergyAt(current), animTimeRef.current);
  }, [drawFrame, state.phase, isPaused, sessionKey, totalCycles]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      const current = breathingStateAt(elapsedRef.current, totalCycles);
      drawFrame(breathingEnergyAt(current), animTimeRef.current);
    });
    observer.observe(canvas);
    return () => observer.disconnect();
  }, [drawFrame, totalCycles]);

  const restart = useCallback(() => {
    elapsedRef.current = 0;
    animTimeRef.current = 0;
    ripplesRef.current = [];
    setIsPaused(false);
    setState(breathingStateAt(0, totalCycles));
    setSessionKey((k) => k + 1);
    if (soundOn && soundRef.current) {
      soundRef.current.start(0);
    }
  }, [soundOn, totalCycles]);

  const togglePause = useCallback(() => {
    setIsPaused((prev) => {
      const nextPaused = !prev;
      if (nextPaused) {
        soundRef.current?.stop();
      } else if (soundOn && soundRef.current) {
        soundRef.current.start(elapsedRef.current);
      }
      return nextPaused;
    });
  }, [soundOn]);

  const toggleSound = useCallback(() => {
    setSoundOn((prev) => {
      const nextOn = !prev;
      if (!soundRef.current) {
        soundRef.current = new BreathingSoundscape();
      }
      if (nextOn) {
        const current = breathingStateAt(elapsedRef.current, totalCycles);
        if (current.isActive && !isPaused) {
          soundRef.current.start(elapsedRef.current);
        }
      } else {
        soundRef.current.stop();
      }
      return nextOn;
    });
  }, [isPaused, totalCycles]);

  const handleStagePointerDown = useCallback(
    (e: React.PointerEvent<HTMLCanvasElement>) => {
      if (reducedMotion || isPaused) return;
      const rect = e.currentTarget.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return;
      const nx = ((e.clientX - rect.left) / rect.width) * 2 - 1;
      const ny = ((e.clientY - rect.top) / rect.height) * 2 - 1;
      ripplesRef.current = [
        ...ripplesRef.current.slice(-4),
        { x: nx, y: ny, bornAtSec: animTimeRef.current }
      ];
    },
    [isPaused, reducedMotion]
  );

  // Main clock + canvas loop (freezes cleanly when paused or complete; low-frequency timer under reduced motion).
  useEffect(() => {
    if (isPaused) return;
    const initial = breathingStateAt(elapsedRef.current, totalCycles);
    if (!initial.isActive) return;

    let lastNow = performance.now();

    if (reducedMotion) {
      const timer = window.setInterval(() => {
        const now = performance.now();
        elapsedRef.current += Math.max(0, now - lastNow);
        lastNow = now;
        const next = breathingStateAt(elapsedRef.current, totalCycles);
        setState((prev) =>
          prev.phase === next.phase &&
          prev.cycle === next.cycle &&
          prev.secondsRemaining === next.secondsRemaining &&
          prev.isActive === next.isActive
            ? prev
            : next
        );
        if (!next.isActive) {
          soundRef.current?.stop();
          setSoundOn(false);
          window.clearInterval(timer);
        }
      }, 200);
      return () => window.clearInterval(timer);
    }

    let rafId = 0;
    const tick = (now: number) => {
      const deltaMs = Math.max(0, now - lastNow);
      lastNow = now;
      elapsedRef.current += deltaMs;
      // Cap per-frame visual time step so returning from a background tab stays calm.
      animTimeRef.current += Math.min(deltaMs, 100) / 1_000;

      const next = breathingStateAt(elapsedRef.current, totalCycles);
      drawFrame(breathingEnergyAt(next), animTimeRef.current);

      setState((prev) =>
        prev.phase === next.phase &&
        prev.cycle === next.cycle &&
        prev.secondsRemaining === next.secondsRemaining &&
        prev.isActive === next.isActive &&
        Math.abs(prev.ringPercent - next.ringPercent) < 4
          ? prev
          : next
      );

      if (next.isActive) {
        rafId = window.requestAnimationFrame(tick);
      } else {
        soundRef.current?.stop();
        setSoundOn(false);
      }
    };

    rafId = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(rafId);
  }, [drawFrame, isPaused, reducedMotion, sessionKey, totalCycles]);

  const phaseLabel = isPaused && state.isActive ? t("resources.breathPaused") : t(state.labelKey);
  const cycleText = state.isActive
    ? t("resources.breathCycle", { current: String(state.cycle), total: String(state.totalCycles) })
    : "";
  const secondsText = state.isActive
    ? t("resources.breathSecondsLeft", { seconds: String(state.secondsRemaining) })
    : "";

  const ringValue = reducedMotion ? discreteRingPercent(state) : state.ringPercent;
  const ringValueText = state.isActive
    ? isPaused
      ? `${phaseLabel} · ${cycleText}`
      : `${phaseLabel} · ${secondsText} · ${cycleText}`
    : phaseLabel;

  return (
    <div
      id={id}
      data-testid="breathing-guide"
      data-phase={state.phase}
      data-paused={isPaused ? "true" : "false"}
      className="breathing-sanctuary animate-entry mt-4 p-5 sm:p-7"
    >
      {/* Polite live region: updates ONLY on phase transitions, pause/resume, or completion — never every second */}
      <p role="status" aria-live="polite" className="sr-only">
        {state.phase === "complete" || state.isActive ? phaseLabel : ""}
      </p>

      {/* Top whisper row: subtle breath cycle label & glowing luminous pips */}
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
        <span data-testid="breathing-cycle-label" className="breathing-sanctuary-muted font-medium">
          {state.isActive ? cycleText : t("resources.exitBreathPattern")}
        </span>
        <div className="flex items-center gap-1.5" aria-hidden="true">
          {Array.from({ length: state.totalCycles }, (_, idx) => {
            const breathNumber = idx + 1;
            const isDone = state.phase === "complete" || (state.isActive && breathNumber < state.cycle);
            const isCurrent = state.isActive && breathNumber === state.cycle;
            const pipState = isCurrent ? "current" : isDone ? "done" : "pending";
            return (
              <span
                key={breathNumber}
                data-state={pipState}
                className={`breathing-sanctuary-pip h-1.5 rounded-full transition-all duration-500 ${
                  isCurrent ? "w-5" : "w-1.5"
                }`}
              />
            );
          })}
        </div>
      </div>

      {/* Centerpiece: Vision Pro–style 7-petal Schumann harmonic DotFlow mandala */}
      <div className="mt-4 flex flex-col items-center text-center">
        <div className="breathing-stage">
          <div ref={glowRef} aria-hidden="true" className="breathing-ambient-glow" />
          {HALO_BASE_SCALES.map((_, idx) => (
            <div
              key={idx}
              ref={(el) => {
                haloRefs.current[idx] = el;
              }}
              aria-hidden="true"
              className="breathing-halo-wave"
            />
          ))}

          <canvas
            ref={canvasRef}
            onPointerDown={handleStagePointerDown}
            aria-hidden="true"
            className="breathing-dotflow-canvas"
          />

          {state.phase === "complete" ? (
            <div
              aria-hidden="true"
              className="pointer-events-none absolute z-10 grid h-12 w-12 place-items-center rounded-full border border-emerald-200/35 bg-emerald-950/55 text-emerald-200 backdrop-blur-xs"
            >
              <Check className="h-6 w-6" />
            </div>
          ) : null}
        </div>

        {/* Semantic progress for assistive technologies (surfaces as a clean bar under forced-colors) */}
        <progress
          className="breathing-semantic-progress"
          data-phase={state.phase}
          value={ringValue}
          max={100}
          aria-label={t("resources.breathingRingAria")}
          aria-valuetext={ringValueText}
        />

        {/* Airy phase instruction & whisper-quiet seconds indicator (no screaming stopwatch digits) */}
        <p
          data-testid="breathing-phase-label"
          className="breathing-sanctuary-ink mt-3 max-w-md text-lg sm:text-xl font-medium tracking-tight transition-opacity duration-500"
        >
          {phaseLabel}
        </p>

        {state.isActive ? (
          <p className="breathing-sanctuary-muted mt-1.5 flex items-center justify-center gap-2 text-xs tabular-nums">
            <span data-testid="breathing-countdown">{secondsText}</span>
            <span aria-hidden="true">·</span>
            <span>{t("resources.exitBreathPattern")}</span>
          </p>
        ) : null}

        {/* Quiet 44px controls: Pause/Resume (WCAG 2.2.2) + opt-in calm breath soundscape (or Restart when complete) */}
        {state.phase === "complete" ? (
          <button
            type="button"
            onClick={restart}
            className="breathing-sanctuary-restart mt-5 inline-flex items-center justify-center gap-2 rounded-full px-5 py-2.5 text-xs sm:text-sm font-semibold"
          >
            <RotateCcw className="h-4 w-4" aria-hidden="true" />
            <span className="text-box-trim">{t("resources.exitBreathStart")}</span>
          </button>
        ) : (
          <>
            <div className="mt-5 flex flex-wrap items-center justify-center gap-2.5">
              <button
                type="button"
                data-testid="breathing-pause-toggle"
                onClick={togglePause}
                className="breathing-sanctuary-pill inline-flex items-center justify-center gap-2 rounded-full px-4 py-2 text-xs font-medium"
              >
                {isPaused ? (
                  <Play className="h-3.5 w-3.5" aria-hidden="true" />
                ) : (
                  <Pause className="h-3.5 w-3.5" aria-hidden="true" />
                )}
                <span className="text-box-trim">
                  {isPaused ? t("resources.breathResume") : t("resources.breathPause")}
                </span>
              </button>

              <button
                type="button"
                data-testid="breathing-sound-toggle"
                data-active={soundOn ? "true" : "false"}
                onClick={toggleSound}
                className="breathing-sanctuary-pill inline-flex items-center justify-center gap-2 rounded-full px-4 py-2 text-xs font-medium"
              >
                {soundOn ? (
                  <Volume2 className="h-3.5 w-3.5" aria-hidden="true" />
                ) : (
                  <VolumeX className="h-3.5 w-3.5" aria-hidden="true" />
                )}
                <span className="text-box-trim">
                  {soundOn ? t("resources.breathSoundOff") : t("resources.breathSoundOn")}
                </span>
              </button>
            </div>

            {!reducedMotion ? (
              <p className="breathing-sanctuary-muted mt-3 text-2xs opacity-80">
                {t("resources.breathTapHint")}
              </p>
            ) : null}
          </>
        )}
      </div>
    </div>
  );
}
