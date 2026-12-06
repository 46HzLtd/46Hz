import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  BREATHING_CYCLE_MS,
  BREATHING_DEFAULT_CYCLES,
  BREATHING_EXHALE_MS,
  BREATHING_HOLD_MS,
  BREATHING_INHALE_MS,
  breathingStateAt,
  discreteRingPercent,
  idleBreathingState
} from "@/lib/resources/breathing";

describe("4-5-4 breathing cadence", () => {
  it("stays in sync with the generated motion.breathing design tokens", () => {
    const css = readFileSync(new URL("../../app/tokens.gen.css", import.meta.url), "utf8");
    expect(css).toContain(`--hz-motion-breathing-inhale: ${BREATHING_INHALE_MS}ms;`);
    expect(css).toContain(`--hz-motion-breathing-hold: ${BREATHING_HOLD_MS}ms;`);
    expect(css).toContain(`--hz-motion-breathing-exhale: ${BREATHING_EXHALE_MS}ms;`);
    expect(BREATHING_CYCLE_MS).toBe(13_000);
    expect(BREATHING_DEFAULT_CYCLES).toBe(4);
  });

  it("maps elapsed timestamps accurately across inhale, hold, exhale, next cycle and completion", () => {
    const start = breathingStateAt(0);
    expect(start.phase).toBe("inhale");
    expect(start.cycle).toBe(1);
    expect(start.secondsRemaining).toBe(4);
    expect(start.ringPercent).toBe(0);
    expect(start.orbScale).toBeCloseTo(0.68, 2);

    const midInhale = breathingStateAt(2_000);
    expect(midInhale.phase).toBe("inhale");
    expect(midInhale.secondsRemaining).toBe(2);
    expect(midInhale.ringPercent).toBe(50);
    expect(midInhale.orbScale).toBeCloseTo(0.84, 2);

    const holdStart = breathingStateAt(4_000);
    expect(holdStart.phase).toBe("hold");
    expect(holdStart.secondsRemaining).toBe(5);
    expect(holdStart.orbScale).toBe(1);

    const exhaleStart = breathingStateAt(9_000);
    expect(exhaleStart.phase).toBe("exhale");
    expect(exhaleStart.secondsRemaining).toBe(4);
    expect(exhaleStart.orbScale).toBeCloseTo(1, 2);

    const cycle2 = breathingStateAt(13_000);
    expect(cycle2.phase).toBe("inhale");
    expect(cycle2.cycle).toBe(2);
    expect(cycle2.secondsRemaining).toBe(4);

    const done = breathingStateAt(52_000);
    expect(done.phase).toBe("complete");
    expect(done.isActive).toBe(false);
    expect(done.ringPercent).toBe(100);
    expect(done.labelKey).toBe("resources.breathComplete");
  });

  it("clamps negative timestamps and computes discrete reduced-motion steps", () => {
    expect(breathingStateAt(-500).phase).toBe("inhale");
    expect(idleBreathingState().phase).toBe("idle");
    expect(discreteRingPercent(idleBreathingState())).toBe(0);
    expect(discreteRingPercent(breathingStateAt(0))).toBe(25);
    expect(discreteRingPercent(breathingStateAt(3_500))).toBe(100);
    expect(discreteRingPercent(breathingStateAt(4_000))).toBe(20);
    expect(discreteRingPercent(breathingStateAt(52_000))).toBe(100);
  });
});
