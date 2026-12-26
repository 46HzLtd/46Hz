import { cn } from "@/lib/utils";

const PERIOD = 64;

/** A sine drawn in half-waves, each a cubic Bezier: wider than any column, and one period longer to travel. */
const WAVE = (() => {
  const half = PERIOD / 2;
  let path = "M0 12";
  for (let i = 0; i < 38; i++) {
    const x = i * half;
    const y = i % 2 ? 18.5 : 5.5;
    path += `C${(x + half * 0.364).toFixed(1)} ${y} ${(x + half * 0.636).toFixed(1)} ${y} ${x + half} 12`;
  }
  return path;
})();

/**
 * A line across the page that says whether something answers: it waves while it does, lies flat while it is silent, and
 * travels while the answer is awaited (globals.css). Decorative: the words beside it say the same.
 */
export function WaveLine({ state, className }: { state: "waves" | "travels" | "flat"; className?: string }) {
  return (
    <svg data-state={state} aria-hidden="true" focusable="false" className={cn("wave-line", className)}>
      <path d={WAVE} />
    </svg>
  );
}
