import { type ReactNode, useId } from "react";
import { cn } from "@/lib/utils";

/** One wave across the lining: half-waves of a sine, each a cubic Bezier. */
function wave(y: number, halves: number): string {
  const step = 600 / halves;
  let path = `M0 ${y}`;
  for (let i = 0; i < halves; i++) {
    const x = i * step;
    const peak = y + (i % 2 ? 5 : -5);
    path += `C${(x + step * 0.364).toFixed(1)} ${peak} ${(x + step * 0.636).toFixed(1)} ${peak} ${(x + step).toFixed(1)} ${y}`;
  }
  return path;
}

/** Seven waves, one for each mode of the Schumann resonance; the seventh, which 46Hz is named after, is the clearest. */
const WAVES = Array.from({ length: 7 }, (_, mode) => wave(60 + mode * 13.5, 4 + mode * 3));
const LINING = "M50 236L250 58Q300 26 350 58L550 236Z";

/**
 * The opened envelope a letter came in, with the letter lying on it: the open flap above, a clear sky printed with waves
 * inside, and the envelope's paper on both sides and below, as long as the letter. That paper is drawn in globals.css,
 * which counts on the size of the flap here. The bright lining is for a letter that was answered and for nothing else, so
 * it says "a reply came" before a word is read. The drawing is decorative.
 */
export function OpenedEnvelope({ children }: { children: ReactNode }) {
  const id = useId().replace(/[^\w-]/g, "");
  return (
    <div className="letter-opened">
      <svg viewBox="16 20 568 220" aria-hidden="true" focusable="false" className="envelope w-full">
        <defs>
          <linearGradient id={`${id}-sky`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0" stopColor="hsl(var(--sky-high))" />
            <stop offset="0.55" stopColor="hsl(var(--sky-mid))" />
            <stop offset="1" stopColor="hsl(var(--sky-low))" />
          </linearGradient>
          <clipPath id={`${id}-lining`}>
            <path d={LINING} />
          </clipPath>
        </defs>
        <path className="envelope-flap" d="M16 240V236L242 42Q300 4 358 42L584 236V240" />
        <path d={LINING} fill={`url(#${id}-sky)`} />
        <g clipPath={`url(#${id}-lining)`}>
          {WAVES.map((path, mode) => (
            <path key={path} className={mode === 6 ? "envelope-wave envelope-wave-seventh" : "envelope-wave"} d={path} />
          ))}
        </g>
      </svg>
      {children}
    </div>
  );
}

/** An envelope that was not opened yet. Decorative. */
export function ClosedEnvelope({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 120 84" aria-hidden="true" focusable="false" className={cn("envelope envelope-small", className)}>
      <rect className="envelope-body" x="2" y="2" width="116" height="80" rx="2" />
      <path className="envelope-flap" d="M2 3L53 43Q60 48.5 67 43L118 3Z" />
    </svg>
  );
}
