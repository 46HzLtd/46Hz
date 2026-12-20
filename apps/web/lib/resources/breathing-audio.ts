import {
  BREATHING_CYCLE_MS,
  BREATHING_HOLD_MS,
  BREATHING_INHALE_MS
} from "@/lib/resources/breathing";

/**
 * Opt-in, 100% CSP-safe Web Audio procedural breath soundscape for the 4-5-4 cadence.
 *
 * Muted by default and lazy-initialized only inside an explicit user click gesture. Uses zero
 * `Blob` URLs, zero Web Workers, and zero external audio files so strict `default-src 'self'` CSP
 * stays intact. Synthesizes a single seamless 13-second mono loop (4 s airy inhale swell, 5 s
 * whisper-quiet buoyant stillness, 4 s warm sighing exhale) with smooth gain fades on every start,
 * pause, mute, completion and unmount.
 */

const SAMPLE_RATE = 22_050;
const TARGET_GAIN = 0.22;
const FADE_SECONDS = 0.35;

/** Generates one click-free 13-second 4-5-4 filtered-breath mono waveform into `samples`. */
export function synthesizeBreathCycleBuffer(samples: Float32Array, sampleRate = SAMPLE_RATE): void {
  const totalSamples = samples.length;
  if (totalSamples === 0) return;

  const cycleSec = BREATHING_CYCLE_MS / 1_000;
  const inhaleSec = BREATHING_INHALE_MS / 1_000;
  const holdEndSec = (BREATHING_INHALE_MS + BREATHING_HOLD_MS) / 1_000;

  // Deterministic PRNG for warm pink-ish breath noise.
  let seed = 0x2026_0046;
  const nextNoise = () => {
    seed = (seed + 0x6d2b79f5) >>> 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return (((t ^ (t >>> 14)) >>> 0) / 4294967296) * 2 - 1;
  };

  // Three-pole cascaded low-pass + gentle high-pass removes harsh hiss and rumble.
  let lp1 = 0;
  let lp2 = 0;
  let lp3 = 0;
  let hpState = 0;
  let prevNoise = 0;

  // Subtle warm drone harmonics (F3 / C4) that whisper gently during the 5-second hold.
  const twoPiOverRate = (Math.PI * 2) / sampleRate;

  for (let i = 0; i < totalSamples; i++) {
    const t = (i / totalSamples) * cycleSec;

    let env = 0;
    let cutoffHz = 240;
    let padEnv = 0;

    if (t < inhaleSec) {
      // 4 s inhale: silky rising airflow (220 Hz → 520 Hz)
      const p = t / inhaleSec;
      env = Math.sin(Math.PI * p) ** 1.35 * 0.78;
      cutoffHz = 220 + 300 * (0.5 - 0.5 * Math.cos(Math.PI * p));
      padEnv = 0.12 * (0.5 - 0.5 * Math.cos(Math.PI * p));
    } else if (t < holdEndSec) {
      // 5 s hold: serene buoyant stillness with a barely audible warm air bed
      const p = (t - inhaleSec) / (holdEndSec - inhaleSec);
      env = 0.08 + 0.05 * Math.sin(Math.PI * p);
      cutoffHz = 210;
      padEnv = 0.14 + 0.06 * Math.sin(Math.PI * p);
    } else {
      // 4 s exhale: warm descending release (450 Hz → 150 Hz) fading cleanly to zero
      const p = (t - holdEndSec) / (cycleSec - holdEndSec);
      env = Math.sin(Math.PI * p) ** 1.25 * 0.85;
      cutoffHz = 450 - 300 * (0.5 - 0.5 * Math.cos(Math.PI * p));
      padEnv = 0.12 * (1 - p);
    }

    // Pink-ish pre-shaped white noise
    const white = nextNoise();
    const pink = 0.65 * white + 0.35 * prevNoise;
    prevNoise = pink;

    // Gentle high-pass (~90 Hz) keeps the breath airy without muddy bass
    hpState = 0.975 * (hpState + pink - white * 0.02);
    const airy = pink - hpState * 0.25;

    // Smooth single-pole cascade following the breath cutoff curve
    const alpha = Math.min(0.45, (2 * Math.PI * cutoffHz) / sampleRate);
    lp1 += alpha * (airy - lp1);
    lp2 += alpha * (lp1 - lp2);
    lp3 += alpha * (lp2 - lp3);

    // Whisper-soft pure harmonic undertone (174 Hz + 261 Hz)
    const pad =
      (Math.sin(i * twoPiOverRate * 174) * 0.65 + Math.sin(i * twoPiOverRate * 261) * 0.35) *
      padEnv *
      0.09;

    // Short 40 ms edge taper guarantees zero click across the 13 s loop seam.
    const edgeSamples = Math.min(Math.floor(sampleRate * 0.04), Math.floor(totalSamples / 4));
    let edge = 1;
    if (i < edgeSamples) edge = i / edgeSamples;
    else if (i > totalSamples - edgeSamples) edge = (totalSamples - i) / edgeSamples;

    samples[i] = Math.max(-0.95, Math.min(0.95, (lp3 * 3.1 * env + pad) * edge));
  }
}

interface AudioContextCtor {
  new (): AudioContext;
}

function getAudioContextCtor(): AudioContextCtor | null {
  if (typeof window === "undefined") return null;
  const win = window as unknown as { AudioContext?: AudioContextCtor; webkitAudioContext?: AudioContextCtor };
  return win.AudioContext ?? win.webkitAudioContext ?? null;
}

export class BreathingSoundscape {
  private ctx: AudioContext | null = null;
  private buffer: AudioBuffer | null = null;
  private source: AudioBufferSourceNode | null = null;
  private gain: GainNode | null = null;
  private playing = false;

  /** Returns true when Web Audio is available in this browser environment. */
  static isSupported(): boolean {
    return getAudioContextCtor() !== null;
  }

  /** Starts or smoothly unmutes the breath loop aligned to `elapsedMs` inside the 13 s cycle. */
  start(elapsedMs: number): boolean {
    const Ctor = getAudioContextCtor();
    if (!Ctor) return false;

    try {
      if (!this.ctx) {
        this.ctx = new Ctor();
      }
      if (this.ctx.state === "suspended") {
        void this.ctx.resume();
      }
      if (!this.buffer) {
        const frameCount = Math.round((BREATHING_CYCLE_MS / 1_000) * SAMPLE_RATE);
        const buf = this.ctx.createBuffer(1, frameCount, SAMPLE_RATE);
        synthesizeBreathCycleBuffer(buf.getChannelData(0), SAMPLE_RATE);
        this.buffer = buf;
      }

      this.stopNode();

      const gain = this.ctx.createGain();
      const now = this.ctx.currentTime;
      gain.gain.setValueAtTime(0.0001, now);
      gain.gain.linearRampToValueAtTime(TARGET_GAIN, now + FADE_SECONDS);
      gain.connect(this.ctx.destination);

      const source = this.ctx.createBufferSource();
      source.buffer = this.buffer;
      source.loop = true;
      source.connect(gain);

      const cycleSec = BREATHING_CYCLE_MS / 1_000;
      const offsetSec = ((Math.max(0, elapsedMs) / 1_000) % cycleSec + cycleSec) % cycleSec;
      source.start(now, offsetSec);

      this.gain = gain;
      this.source = source;
      this.playing = true;
      return true;
    } catch {
      this.playing = false;
      return false;
    }
  }

  /** Smoothly fades out and stops the active loop while keeping the synthesized buffer cached. */
  stop(): void {
    this.playing = false;
    if (!this.ctx || !this.gain || !this.source) {
      this.stopNode();
      return;
    }
    const source = this.source;
    const gain = this.gain;
    this.source = null;
    this.gain = null;

    try {
      const now = this.ctx.currentTime;
      gain.gain.cancelScheduledValues(now);
      gain.gain.setValueAtTime(Math.max(0.0001, gain.gain.value), now);
      gain.gain.linearRampToValueAtTime(0.0001, now + FADE_SECONDS);
      source.stop(now + FADE_SECONDS + 0.04);
      source.onended = () => {
        try {
          source.disconnect();
          gain.disconnect();
        } catch {
          // Ignore disconnect after context close.
        }
      };
    } catch {
      try {
        source.stop();
        source.disconnect();
        gain.disconnect();
      } catch {
        // Ignore already stopped nodes.
      }
    }
  }

  /** Stops playback and releases the AudioContext cleanly on unmount. */
  dispose(): void {
    this.playing = false;
    this.stopNode();
    const ctx = this.ctx;
    this.ctx = null;
    this.buffer = null;
    if (ctx) {
      void ctx.close().catch(() => {});
    }
  }

  get isPlaying(): boolean {
    return this.playing;
  }

  private stopNode(): void {
    if (this.source) {
      try {
        this.source.stop();
        this.source.disconnect();
      } catch {
        // Already stopped.
      }
      this.source = null;
    }
    if (this.gain) {
      try {
        this.gain.disconnect();
      } catch {
        // Already disconnected.
      }
      this.gain = null;
    }
  }
}
