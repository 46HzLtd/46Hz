/**
 * Clock-driven 4-5-4 breathing cadence (4 s inhale, 5 s hold, 4 s exhale × 4 cycles).
 *
 * Mirrors `Hz46.Core.Support.BreathingCadence` and the `motion.breathing.*` tokens in
 * `shared/tokens/design-tokens.json`. State is always computed from elapsed time so
 * throttled timers or background tabs never drift the rhythm.
 */

export const BREATHING_INHALE_MS = 4_000;
export const BREATHING_HOLD_MS = 5_000;
export const BREATHING_EXHALE_MS = 4_000;
export const BREATHING_CYCLE_MS = BREATHING_INHALE_MS + BREATHING_HOLD_MS + BREATHING_EXHALE_MS;
export const BREATHING_DEFAULT_CYCLES = 4;

export type ActiveBreathingPhase = "inhale" | "hold" | "exhale";
export type BreathingPhase = "idle" | ActiveBreathingPhase | "complete";

export type BreathingLabelKey =
  | "resources.breathReady"
  | "resources.breathInhale"
  | "resources.breathHold"
  | "resources.breathExhale"
  | "resources.breathComplete";

export interface BreathingPhaseStep {
  readonly phase: ActiveBreathingPhase;
  readonly durationMs: number;
  readonly seconds: number;
  readonly labelKey: Exclude<BreathingLabelKey, "resources.breathReady" | "resources.breathComplete">;
}

export const BREATHING_PHASES: readonly BreathingPhaseStep[] = [
  { phase: "inhale", durationMs: BREATHING_INHALE_MS, seconds: 4, labelKey: "resources.breathInhale" },
  { phase: "hold", durationMs: BREATHING_HOLD_MS, seconds: 5, labelKey: "resources.breathHold" },
  { phase: "exhale", durationMs: BREATHING_EXHALE_MS, seconds: 4, labelKey: "resources.breathExhale" }
];

export interface BreathingSnapshot {
  readonly phase: BreathingPhase;
  readonly cycle: number;
  readonly totalCycles: number;
  readonly phaseElapsedMs: number;
  readonly phaseDurationMs: number;
  /** 0..1 progress through the active phase (1 when complete, 0 when idle). */
  readonly phaseProgress: number;
  /** 0..100 progress value for `<progress class="breathing-progress-ring">`. */
  readonly ringPercent: number;
  /** Whole seconds left in the active phase, rounded up (4, 3, 2, 1 or 5..1; 0 when idle/complete). */
  readonly secondsRemaining: number;
  /** Organic scale factor (0.68..1.0) for the breathing orb; static when reduced motion is preferred. */
  readonly orbScale: number;
  readonly labelKey: BreathingLabelKey;
  readonly isActive: boolean;
}

const MIN_ORB_SCALE = 0.68;
const MAX_ORB_SCALE = 1.0;

/** Idle snapshot before the person starts a session. */
export function idleBreathingState(totalCycles = BREATHING_DEFAULT_CYCLES): BreathingSnapshot {
  const cycles = Math.max(1, Math.floor(totalCycles));
  return {
    phase: "idle",
    cycle: 0,
    totalCycles: cycles,
    phaseElapsedMs: 0,
    phaseDurationMs: 0,
    phaseProgress: 0,
    ringPercent: 0,
    secondsRemaining: 0,
    orbScale: 0.76,
    labelKey: "resources.breathReady",
    isActive: false
  };
}

/** Pure snapshot `elapsedMs` after the start of a breathing session. */
export function breathingStateAt(elapsedMs: number, totalCycles = BREATHING_DEFAULT_CYCLES): BreathingSnapshot {
  const cycles = Math.max(1, Math.floor(totalCycles));
  const clamped = Math.max(0, Number.isFinite(elapsedMs) ? elapsedMs : 0);
  const totalMs = BREATHING_CYCLE_MS * cycles;

  if (clamped >= totalMs) {
    return {
      phase: "complete",
      cycle: cycles,
      totalCycles: cycles,
      phaseElapsedMs: 0,
      phaseDurationMs: 0,
      phaseProgress: 1,
      ringPercent: 100,
      secondsRemaining: 0,
      orbScale: 0.86,
      labelKey: "resources.breathComplete",
      isActive: false
    };
  }

  const cycleIndex = Math.floor(clamped / BREATHING_CYCLE_MS);
  let offset = clamped - cycleIndex * BREATHING_CYCLE_MS;

  for (const step of BREATHING_PHASES) {
    if (offset < step.durationMs) {
      const progress = Math.min(1, Math.max(0, offset / step.durationMs));
      const secondsRemaining = Math.ceil(Math.max(0, (step.durationMs - offset) / 1_000));
      return {
        phase: step.phase,
        cycle: cycleIndex + 1,
        totalCycles: cycles,
        phaseElapsedMs: offset,
        phaseDurationMs: step.durationMs,
        phaseProgress: progress,
        ringPercent: Math.round(progress * 1000) / 10,
        secondsRemaining,
        orbScale: orbScaleFor(step.phase, progress),
        labelKey: step.labelKey,
        isActive: true
      };
    }
    offset -= step.durationMs;
  }

  // Fallback for floating-point edge at exact cycle boundary.
  const last = BREATHING_PHASES[BREATHING_PHASES.length - 1];
  return {
    phase: last.phase,
    cycle: cycleIndex + 1,
    totalCycles: cycles,
    phaseElapsedMs: last.durationMs,
    phaseDurationMs: last.durationMs,
    phaseProgress: 1,
    ringPercent: 100,
    secondsRemaining: 1,
    orbScale: MIN_ORB_SCALE,
    labelKey: last.labelKey,
    isActive: true
  };
}

function orbScaleFor(phase: ActiveBreathingPhase, progress: number): number {
  const span = MAX_ORB_SCALE - MIN_ORB_SCALE;
  if (phase === "inhale") {
    // Cosine ease-in-out expansion: 0.68 -> 1.0
    const eased = 0.5 - 0.5 * Math.cos(Math.PI * progress);
    return Number((MIN_ORB_SCALE + span * eased).toFixed(4));
  }
  if (phase === "hold") {
    return MAX_ORB_SCALE;
  }
  // Cosine ease-in-out contraction: 1.0 -> 0.68
  const eased = 0.5 + 0.5 * Math.cos(Math.PI * progress);
  return Number((MIN_ORB_SCALE + span * eased).toFixed(4));
}

/** Discrete whole-second ring value for reduced-motion mode so the ring never sweeps continuously. */
export function discreteRingPercent(state: BreathingSnapshot): number {
  if (state.phase === "complete") return 100;
  if (!state.isActive || state.phaseDurationMs <= 0) return 0;
  const totalSeconds = Math.max(1, Math.round(state.phaseDurationMs / 1_000));
  const elapsedSeconds = Math.min(totalSeconds, Math.max(0, totalSeconds - state.secondsRemaining + 1));
  return Math.round((elapsedSeconds / totalSeconds) * 100);
}

/**
 * Smooth continuous breath-expansion curve (0..1) for the 7-petal luminous dot mandala and
 * concentric halo waves. Continuous in value and slope at every 4-5-4 phase boundary.
 *
 * - `inhale` (4 s): cosine ease-in-out 0 → 1 as petals bloom into drifting stardust.
 * - `hold` (5 s): weightless suspended peak (1 → 0.965 → 1) so the field feels airy, not frozen.
 * - `exhale` (4 s): cosine ease-in-out 1 → 0 as particles curve back into the 7-petal mandala.
 * - `idle` / `complete`: resting gathered state near 0.
 */
export function breathingEnergyAt(state: BreathingSnapshot): number {
  if (state.phase === "inhale") {
    return 0.5 - 0.5 * Math.cos(Math.PI * state.phaseProgress);
  }
  if (state.phase === "hold") {
    return 1 - 0.035 * Math.sin(Math.PI * state.phaseProgress);
  }
  if (state.phase === "exhale") {
    return 0.5 + 0.5 * Math.cos(Math.PI * state.phaseProgress);
  }
  if (state.phase === "complete") {
    return 0.04;
  }
  return 0.08;
}
