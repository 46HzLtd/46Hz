import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  BREATHING_CYCLE_MS,
  BREATHING_DEFAULT_CYCLES,
  BREATHING_EXHALE_MS,
  BREATHING_HOLD_MS,
  BREATHING_INHALE_MS,
  breathingEnergyAt,
  breathingStateAt,
  discreteRingPercent,
  idleBreathingState
} from "@/lib/resources/breathing";
import {
  SCHUMANN_PETAL_COUNT,
  buildSchumannMandalaDots,
  pruneRipples,
  renderDotFlowFrame
} from "@/lib/resources/breathing-dotflow";
import { synthesizeBreathCycleBuffer } from "@/lib/resources/breathing-audio";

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

  it("produces a continuous cosine breath energy curve across inhale, buoyant hold, and exhale", () => {
    expect(breathingEnergyAt(breathingStateAt(0))).toBeCloseTo(0, 4);
    expect(breathingEnergyAt(breathingStateAt(2_000))).toBeCloseTo(0.5, 4);
    expect(breathingEnergyAt(breathingStateAt(4_000))).toBeCloseTo(1, 4);
    expect(breathingEnergyAt(breathingStateAt(6_500))).toBeCloseTo(0.965, 3);
    expect(breathingEnergyAt(breathingStateAt(9_000))).toBeCloseTo(1, 4);
    expect(breathingEnergyAt(breathingStateAt(11_000))).toBeCloseTo(0.5, 4);
    expect(breathingEnergyAt(breathingStateAt(52_000))).toBeCloseTo(0.04, 4);
    expect(breathingEnergyAt(idleBreathingState())).toBeCloseTo(0.08, 4);
  });

  it("builds a deterministic 7-petal Schumann dot mandala and renders antialiased RGBA frames", () => {
    const a = buildSchumannMandalaDots();
    const b = buildSchumannMandalaDots();
    expect(a.length).toBeGreaterThan(500);
    expect(a).toEqual(b);

    // Every one of the 7 Schumann harmonic sectors contains petal dots.
    const sectorCounts = new Array<number>(SCHUMANN_PETAL_COUNT).fill(0);
    for (const dot of a) {
      if (dot.ambient) continue;
      const norm = (dot.angle + Math.PI) / (Math.PI * 2);
      const sector = Math.min(SCHUMANN_PETAL_COUNT - 1, Math.floor(norm * SCHUMANN_PETAL_COUNT));
      sectorCounts[sector]++;
    }
    for (const count of sectorCounts) {
      expect(count).toBeGreaterThan(30);
    }

    const width = 96;
    const height = 96;
    const bufA = new Uint8ClampedArray(width * height * 4);
    const bufB = new Uint8ClampedArray(width * height * 4);

    // Reduced motion renders a static, time- and ripple-invariant 7-petal emblem.
    renderDotFlowFrame(bufA, width, height, a, {
      energy: 0.1,
      timeSec: 0,
      reducedMotion: true
    });
    renderDotFlowFrame(bufB, width, height, a, {
      energy: 0.95,
      timeSec: 12.5,
      ripples: [{ x: 0, y: 0, bornAtSec: 12.2 }],
      reducedMotion: true
    });
    expect(bufA).toEqual(bufB);
    expect(bufA.some((v) => v > 0)).toBe(true);

    // Live motion expands pixels when breath energy increases and prunes expired ripples.
    renderDotFlowFrame(bufA, width, height, a, { energy: 0, timeSec: 1.0 });
    renderDotFlowFrame(bufB, width, height, a, { energy: 0.95, timeSec: 5.0 });
    expect(bufA).not.toEqual(bufB);

    const active = pruneRipples(
      [
        { x: 0, y: 0, bornAtSec: 0.2 },
        { x: 0.1, y: -0.1, bornAtSec: 4.5 }
      ],
      5.0
    );
    expect(active).toHaveLength(1);
    expect(active[0].bornAtSec).toBe(4.5);
  });

  it("synthesizes a finite, click-free 13-second 4-5-4 breath soundscape buffer", () => {
    const sampleRate = 8_000;
    const samples = new Float32Array((BREATHING_CYCLE_MS / 1_000) * sampleRate);
    synthesizeBreathCycleBuffer(samples, sampleRate);

    let peak = 0;
    for (let i = 0; i < samples.length; i++) {
      expect(Number.isFinite(samples[i])).toBe(true);
      peak = Math.max(peak, Math.abs(samples[i]));
    }
    expect(peak).toBeGreaterThan(0.02);
    expect(peak).toBeLessThanOrEqual(0.95);
    expect(Math.abs(samples[0])).toBeLessThan(0.01);
    expect(Math.abs(samples[samples.length - 1])).toBeLessThan(0.01);
  });
});
