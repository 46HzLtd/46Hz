import React from "react";
import { cn } from "@/lib/utils";

export const buttonClassName =
  "inline-flex min-h-[44px] items-center justify-center gap-2 rounded-xl px-4 py-2.5 text-sm font-semibold transition-all duration-150 active:scale-[0.98] disabled:cursor-not-allowed disabled:opacity-60 disabled:active:scale-100 select-none";

export function buttonVariants(
  variant: "primary" | "secondary" | "danger" | "ghost" = "primary"
): string {
  return cn(
    buttonClassName,
    variant === "primary" &&
      "bg-accent text-accent-foreground shadow-xs hover:bg-accent/90 hover:shadow-sm",
    variant === "secondary" &&
      "border border-border/80 bg-surface text-foreground shadow-2xs hover:bg-muted/60 hover:border-border",
    variant === "danger" &&
      "bg-danger text-danger-foreground shadow-xs hover:bg-danger/90 hover:shadow-sm",
    variant === "ghost" &&
      "text-muted-foreground hover:bg-muted/60 hover:text-foreground"
  );
}

const TEXT_LINK = "inline-flex min-h-[44px] min-w-[44px] items-center underline decoration-1 underline-offset-[0.28em] hover:decoration-2";

/** A quiet action that reads as text. It is underlined, and as large a target as every other control. */
export const textLinkClassName = `${TEXT_LINK} text-base`;

/** The same beside small print. (`!`: a button otherwise takes the size of the text around it, globals.css.) */
export const smallTextLinkClassName = `${TEXT_LINK} text-sm!`;

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: "primary" | "secondary" | "danger" | "ghost";
}

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant = "primary", ...props }, ref) => {
    return (
      <button
        ref={ref}
        className={cn(buttonVariants(variant), className)}
        {...props}
      />
    );
  }
);
Button.displayName = "Button";
