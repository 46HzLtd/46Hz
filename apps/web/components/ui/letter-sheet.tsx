import type { ComponentProps, ReactNode } from "react";
import { cn } from "@/lib/utils";

/**
 * A sheet of letter paper. `when` says who wrote it and when, above the first line. The writing itself carries the class
 * `letter-lines`: every line of it sits on a ruled line, at any text size (globals.css).
 */
export function LetterSheet({
  when,
  className,
  children,
  ...rest
}: Omit<ComponentProps<"article">, "children"> & { when?: ReactNode; children: ReactNode }) {
  return (
    <article className={cn("letter-sheet", className)} {...rest}>
      {when ? <p className="letter-when">{when}</p> : null}
      {children}
    </article>
  );
}
