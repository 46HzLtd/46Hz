/**
 * Pure geometry and software particle renderer for 46Hz's 7-petal Schumann harmonic dot mandala.
 *
 * Seven overlapping translucent petals (the 7th Schumann harmonic, 46 Hz) are sampled onto a
 * hexagonal dot lattice. On inhale (4 s) the dots bloom outward along organic curved paths; during
 * hold (5 s) they float weightlessly with a soft shimmer; on exhale (4 s) they gather smoothly
 * back into the calm 7-petal emblem. Pointer taps spawn radial ripple waves across the field.
 *
 * Zero DOM dependencies so the field math and pixel buffer rendering can be unit-tested in Node.
 */

export const SCHUMANN_PETAL_COUNT = 7;

export interface MandalaDot {
  /** Polar distance from center in normalized [-1, 1] canvas space. */
  readonly dist: number;
  /** Polar angle in radians. */
  readonly angle: number;
  /** Outward radial drift distance at peak breath energy (0..1). */
  readonly outDist: number;
  /** Gentle angular swirl applied as the dot blooms outward. */
  readonly swirl: number;
  /** Per-dot weightless hover phase, frequency and amplitude. */
  readonly flutterPhase: number;
  readonly flutterFreq: number;
  readonly flutterAmp: number;
  /** Relative optical dot radius multiplier. */
  readonly radius: number;
  /** Base opacity (0..1). */
  readonly alpha: number;
  /** Petal-harmonized sRGB channels (0..255). */
  readonly r: number;
  readonly g: number;
  readonly b: number;
  /** True for outer ambient stardust particles beyond the 7-petal core. */
  readonly ambient: boolean;
}

export interface DotFlowRipple {
  /** Ripple origin in normalized [-1, 1] canvas space. */
  readonly x: number;
  readonly y: number;
  /** Time in seconds when the ripple was created. */
  readonly bornAtSec: number;
}

export interface DotFlowRenderOptions {
  /** Smooth 0..1 breath expansion energy from `breathingEnergyAt`. */
  readonly energy: number;
  /** Monotonic animation time in seconds (frozen when paused or reduced-motion). */
  readonly timeSec: number;
  /** Active interactive tap/click ripples. */
  readonly ripples?: readonly DotFlowRipple[];
  /** Static reduced-motion presentation (gathered emblem, zero drift/ripples). */
  readonly reducedMotion?: boolean;
  /** Forced-colors / high-contrast mode: draw crisp monochrome foreground dots. */
  readonly highContrast?: boolean;
  /** Optional RGB override for high-contrast foreground (defaults to white). */
  readonly highContrastRgb?: readonly [number, number, number];
}

/** 7 harmonious 46Hz petal stops (anchored on #7CC8F2, #3FAEAE, #27786B and calm twilight hues). */
const PETAL_PALETTE: readonly (readonly [number, number, number])[] = [
  [124, 200, 242], // 46Hz luminous sky (#7CC8F2)
  [88, 214, 204],  // aqua breath
  [68, 194, 178],  // 46Hz sea-teal (#3FAEAE softened)
  [118, 224, 190], // tranquil mint
  [136, 204, 240], // calm cerulean
  [158, 184, 238], // twilight periwinkle
  [196, 234, 226]  // warm pearl-jade
];

const PEARL_HIGHLIGHT: readonly [number, number, number] = [242, 251, 249];
const RIPPLE_DURATION_SEC = 1.85;
const RIPPLE_SPEED = 0.92;
const RIPPLE_BAND = 0.22;

/** Deterministic Mulberry32 PRNG so the dot constellation is identical across renders and tests. */
function createPrng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function smoothstep(edge0: number, edge1: number, x: number): number {
  const t = Math.max(0, Math.min(1, (x - edge0) / (edge1 - edge0)));
  return t * t * (3 - 2 * t);
}

/**
 * Generates the hexagonal-lattice 7-petal Schumann mandala dot field in normalized [-1, 1] space.
 * Pure and deterministic: safe to cache once per component lifecycle.
 */
export function buildSchumannMandalaDots(step = 0.032): readonly MandalaDot[] {
  const rand = createPrng(0x46_07_2026);
  const dots: MandalaDot[] = [];

  // Seven evenly spaced elliptical petals (7th Schumann harmonic): overlapping glass lenses near
  // the heart with crisp negative-space valleys between the 7 outer petal tips.
  const petalCenterRadius = 0.295;
  const petalAxisA = 0.265; // radial half-length along petal axis
  const petalAxisB = 0.148; // tangential half-width across petal
  const petals: {
    cx: number;
    cy: number;
    cos: number;
    sin: number;
    rgb: readonly [number, number, number];
  }[] = [];
  for (let k = 0; k < SCHUMANN_PETAL_COUNT; k++) {
    const theta = -Math.PI / 2 + (k * Math.PI * 2) / SCHUMANN_PETAL_COUNT;
    const cos = Math.cos(theta);
    const sin = Math.sin(theta);
    petals.push({
      cx: cos * petalCenterRadius,
      cy: sin * petalCenterRadius,
      cos,
      sin,
      rgb: PETAL_PALETTE[k % PETAL_PALETTE.length]
    });
  }

  const dy = step * (Math.sqrt(3) / 2);
  const bound = petalCenterRadius + petalAxisA + step;

  let row = 0;
  for (let gy = -bound; gy <= bound; gy += dy, row++) {
    const xOffset = (row & 1) === 1 ? step * 0.5 : 0;
    for (let gx = -bound; gx <= bound; gx += step) {
      // Tiny organic sub-pixel jitter keeps the hex grid silky rather than moiré-prone.
      const x = gx + xOffset + (rand() - 0.5) * step * 0.14;
      const y = gy + (rand() - 0.5) * step * 0.14;

      let totalWeight = 0;
      let rSum = 0;
      let gSum = 0;
      let bSum = 0;
      let hits = 0;
      let peakRim = 0;

      for (let k = 0; k < petals.length; k++) {
        const p = petals[k];
        const dx = x - p.cx;
        const py = y - p.cy;
        // Project into the petal's local radial (u) and tangential (v) frame.
        const u = dx * p.cos + py * p.sin;
        const v = -dx * p.sin + py * p.cos;
        const d = Math.hypot(u / petalAxisA, v / petalAxisB);
        if (d >= 1) continue;

        hits++;
        // Crisp luminous glass-petal rim + airy translucent inner veil (visionOS Mindfulness feel).
        const rim = smoothstep(0.64, 0.92, d) * (1 - smoothstep(0.92, 1.0, d));
        const body = 0.28 * (1 - 0.35 * d * d);
        const w = body + rim * 0.82;
        if (rim > peakRim) peakRim = rim;

        totalWeight += w;
        rSum += p.rgb[0] * w;
        gSum += p.rgb[1] * w;
        bSum += p.rgb[2] * w;
      }

      if (hits === 0 || totalWeight < 0.22) continue;

      let r = rSum / totalWeight;
      let g = gSum / totalWeight;
      let b = bSum / totalWeight;

      // Overlapping glass-petal intersections lift gently toward luminous warm pearl.
      const overlapLift = Math.min(0.52, (hits - 1) * 0.18 + peakRim * 0.28);
      r = Math.round(r + (PEARL_HIGHLIGHT[0] - r) * overlapLift);
      g = Math.round(g + (PEARL_HIGHLIGHT[1] - g) * overlapLift);
      b = Math.round(b + (PEARL_HIGHLIGHT[2] - b) * overlapLift);

      const dist = Math.hypot(x, y);
      const angle = Math.atan2(y, x);
      const radialFactor = Math.min(1, dist / 0.56);

      dots.push({
        dist,
        angle,
        outDist: 0.08 + radialFactor * 0.16 + rand() * 0.08,
        swirl: (rand() - 0.5) * 0.24 + (radialFactor - 0.35) * 0.14,
        flutterPhase: rand() * Math.PI * 2,
        flutterFreq: 0.65 + rand() * 0.9,
        flutterAmp: 0.006 + rand() * 0.014,
        radius: 0.8 + Math.min(0.52, peakRim * 0.42 + (hits - 1) * 0.1) + rand() * 0.08,
        alpha: Math.min(0.96, 0.38 + totalWeight * 0.42 + (hits - 1) * 0.07),
        r,
        g,
        b,
        ambient: false
      });
    }
  }

  // Sparse ambient stardust halo hovering softly outside the 7 petals.
  const ambientCount = 54;
  for (let i = 0; i < ambientCount; i++) {
    const angle = (i / ambientCount) * Math.PI * 2 + (rand() - 0.5) * 0.24;
    const dist = 0.58 + rand() * 0.26;
    const rgb = PETAL_PALETTE[i % PETAL_PALETTE.length];
    dots.push({
      dist,
      angle,
      outDist: 0.07 + rand() * 0.11,
      swirl: (rand() - 0.5) * 0.3,
      flutterPhase: rand() * Math.PI * 2,
      flutterFreq: 0.45 + rand() * 0.7,
      flutterAmp: 0.015 + rand() * 0.022,
      radius: 0.65 + rand() * 0.45,
      alpha: 0.18 + rand() * 0.24,
      r: Math.round(rgb[0] * 0.85 + PEARL_HIGHLIGHT[0] * 0.15),
      g: Math.round(rgb[1] * 0.85 + PEARL_HIGHLIGHT[1] * 0.15),
      b: Math.round(rgb[2] * 0.85 + PEARL_HIGHLIGHT[2] * 0.15),
      ambient: true
    });
  }

  return dots;
}

/** Removes expired ripples beyond `RIPPLE_DURATION_SEC`. */
export function pruneRipples(ripples: readonly DotFlowRipple[], timeSec: number): DotFlowRipple[] {
  return ripples.filter((r) => timeSec - r.bornAtSec >= 0 && timeSec - r.bornAtSec < RIPPLE_DURATION_SEC);
}

/**
 * Renders one antialiased frame of the 7-petal DotFlow mandala into an RGBA byte buffer
 * (`ImageData.data` of length `width * height * 4`).
 *
 * Uses endian-agnostic `Uint8ClampedArray` writes with an optical soft-core Gaussian dot kernel
 * so overlapping petals glow smoothly against the transparent twilight backdrop.
 */
export function renderDotFlowFrame(
  data: Uint8ClampedArray,
  width: number,
  height: number,
  dots: readonly MandalaDot[],
  options: DotFlowRenderOptions
): void {
  data.fill(0);
  if (width <= 0 || height <= 0 || dots.length === 0) return;

  const reduced = Boolean(options.reducedMotion);
  const energy = reduced ? 0.14 : Math.max(0, Math.min(1, options.energy));
  const timeSec = reduced ? 0 : options.timeSec;
  const highContrast = Boolean(options.highContrast);
  const hcRgb = options.highContrastRgb ?? PEARL_HIGHLIGHT;

  const activeRipples =
    !reduced && options.ripples && options.ripples.length > 0
      ? options.ripples
          .map((rip) => {
            const age = timeSec - rip.bornAtSec;
            if (age < 0 || age >= RIPPLE_DURATION_SEC) return null;
            const life = 1 - age / RIPPLE_DURATION_SEC;
            return {
              x: rip.x,
              y: rip.y,
              waveR: age * RIPPLE_SPEED,
              strength: life * life
            };
          })
          .filter((r): r is NonNullable<typeof r> => r !== null)
      : [];

  const cx = width * 0.5;
  const cy = height * 0.5;
  const half = Math.min(width, height) * 0.5;
  // Base pixel radius scales proportionally with backing resolution so 1x and 2x look identical.
  const baseDotPx = Math.max(1.5, half * 0.0155);

  // Coherent lotus bloom first, then soft stardust drift near inhale peak & 5-second hold.
  const release = smoothstep(0.28, 1.0, energy);
  const bloomScale = 0.84 + energy * 0.32;
  const baseRot = timeSec * 0.09 + energy * 0.38;

  for (let i = 0; i < dots.length; i++) {
    const dot = dots[i];
    if (reduced && dot.ambient) continue;

    const rNorm = dot.dist * bloomScale + release * dot.outDist;
    const theta = dot.angle + baseRot + release * dot.swirl;

    const shimmerScale = reduced ? 0 : (0.18 + 0.82 * energy) * dot.flutterAmp;
    const fx = shimmerScale > 0 ? Math.cos(timeSec * dot.flutterFreq + dot.flutterPhase) * shimmerScale : 0;
    const fy =
      shimmerScale > 0
        ? Math.sin(timeSec * (dot.flutterFreq * 0.83) + dot.flutterPhase * 1.3) * shimmerScale
        : 0;

    let nx = Math.cos(theta) * rNorm + fx;
    let ny = Math.sin(theta) * rNorm + fy;

    let rippleBoost = 0;
    for (let k = 0; k < activeRipples.length; k++) {
      const rip = activeRipples[k];
      const dx = nx - rip.x;
      const dy = ny - rip.y;
      const d = Math.hypot(dx, dy);
      const delta = d - rip.waveR;
      if (Math.abs(delta) < RIPPLE_BAND) {
        const wave = Math.exp(-(delta * delta) / (RIPPLE_BAND * RIPPLE_BAND * 0.22)) * rip.strength;
        if (d > 0.0001) {
          const push = wave * 0.085;
          nx += (dx / d) * push;
          ny += (dy / d) * push;
        }
        rippleBoost = Math.min(1, rippleBoost + wave * 0.7);
      }
    }

    const px = cx + nx * half;
    const py = cy + ny * half;
    const dotPx = baseDotPx * dot.radius * (1 + energy * 0.12 + rippleBoost * 0.25);
    const splatLimit = dotPx * 1.45;

    const minX = Math.max(0, Math.floor(px - splatLimit));
    const maxX = Math.min(width - 1, Math.ceil(px + splatLimit));
    const minY = Math.max(0, Math.floor(py - splatLimit));
    const maxY = Math.min(height - 1, Math.ceil(py + splatLimit));
    if (minX > maxX || minY > maxY) continue;

    // Ambient stardust twinkles softly; petal dots brighten warmly near inhale/hold peak and ripples.
    const twinkle = dot.ambient && !reduced ? 0.65 + 0.35 * Math.sin(timeSec * 1.4 + dot.flutterPhase) : 1;
    const dotAlpha = Math.min(
      1,
      dot.alpha * twinkle * (dot.ambient ? 0.72 + energy * 0.45 : 0.86 + energy * 0.16) + rippleBoost * 0.35
    );

    const dr = highContrast
      ? hcRgb[0]
      : Math.min(255, Math.round(dot.r + (PEARL_HIGHLIGHT[0] - dot.r) * (energy * 0.16 + rippleBoost * 0.65)));
    const dg = highContrast
      ? hcRgb[1]
      : Math.min(255, Math.round(dot.g + (PEARL_HIGHLIGHT[1] - dot.g) * (energy * 0.16 + rippleBoost * 0.65)));
    const db = highContrast
      ? hcRgb[2]
      : Math.min(255, Math.round(dot.b + (PEARL_HIGHLIGHT[2] - dot.b) * (energy * 0.16 + rippleBoost * 0.65)));

    const invR2 = 1 / (dotPx * dotPx);

    for (let iy = minY; iy <= maxY; iy++) {
      const dyPx = iy + 0.5 - py;
      const dy2 = dyPx * dyPx;
      const rowBase = iy * width;

      for (let ix = minX; ix <= maxX; ix++) {
        const dxPx = ix + 0.5 - px;
        const normD2 = (dxPx * dxPx + dy2) * invR2;
        if (normD2 > 2.1) continue;

        // Soft optical pearl falloff (crisp bright center + silky translucent bokeh skirt).
        const cov = Math.exp(-normD2 * 2.35);
        const sa = cov * dotAlpha;
        if (sa <= 0.004) continue;

        const idx = (rowBase + ix) << 2;
        const da = data[idx + 3] / 255;
        const outA = sa + da * (1 - sa);
        if (outA <= 0) continue;

        const invOutA = 1 / outA;
        // Soft luminous blend: overlapping pearls lift gently rather than muddying.
        const keepDest = da * (1 - sa * 0.68);
        data[idx] = Math.min(255, (dr * sa + data[idx] * keepDest) * invOutA);
        data[idx + 1] = Math.min(255, (dg * sa + data[idx + 1] * keepDest) * invOutA);
        data[idx + 2] = Math.min(255, (db * sa + data[idx + 2] * keepDest) * invOutA);
        data[idx + 3] = Math.min(255, Math.round(outA * 255));
      }
    }
  }
}
