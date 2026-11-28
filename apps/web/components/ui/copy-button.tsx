"use client";

import { useEffect, useRef, useState } from "react";
import { Check, Copy, X } from "lucide-react";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

/** The last message any copy status said: VoiceOver skips a message equal to the previous one from a region. */
let lastMessage = "";

/**
 * Copies `text` to the clipboard (modern-web-guidance: copy-button). The button keeps one name, its visible label (and
 * `ariaLabel` when several copy buttons share a view: it names what is copied and starts with the visible label). The
 * outcome goes into a status line next to the button, outside it, that is empty until a copy: "Copied" or, when the
 * clipboard is refused, a failure. The line clears after 2 s; the icon turns into a check or a cross meanwhile, so the
 * state is never shown by color alone. The button is never disabled: copying again is always possible.
 */
export function CopyButton({
  text,
  copyLabel,
  copiedLabel,
  ariaLabel,
  className,
  onCopied
}: {
  text: string;
  /** The visible label (default `common.copy`). */
  copyLabel?: string;
  /** The success message (default `common.copied`). */
  copiedLabel?: string;
  /** A fuller name that starts with the visible label, when the view has more than one copy button. */
  ariaLabel?: string;
  className?: string;
  onCopied?: () => void;
}) {
  const { t } = useI18n();
  const [outcome, setOutcome] = useState<"copied" | "failed" | null>(null);
  const [message, setMessage] = useState("");
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const fill = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
      if (fill.current) clearTimeout(fill.current);
    },
    []
  );

  function report(ok: boolean) {
    if (timer.current) clearTimeout(timer.current);
    if (fill.current) clearTimeout(fill.current);
    setOutcome(ok ? "copied" : "failed");
    setMessage("");
    let next = ok ? (copiedLabel ?? t("common.copied")) : t("common.copyFailed");
    if (next === lastMessage) next += "\u00A0";
    lastMessage = next;
    // Emptied first and filled a moment later, so a repeated copy is announced again.
    fill.current = setTimeout(() => {
      fill.current = null;
      setMessage(next);
    }, 50);
    timer.current = setTimeout(() => {
      setOutcome(null);
      setMessage("");
    }, 2000);
  }

  async function handleCopy() {
    try {
      if (!navigator.clipboard) throw new Error("clipboard unavailable");
      await navigator.clipboard.writeText(text);
      report(true);
      onCopied?.();
    } catch {
      report(false);
    }
  }

  return (
    <span className="relative inline-flex flex-wrap items-center gap-x-2 gap-y-1">
      <button
        type="button"
        onClick={handleCopy}
        aria-label={ariaLabel}
        data-copied={outcome === "copied" ? "" : undefined}
        data-failed={outcome === "failed" ? "" : undefined}
        className={cn(
          "inline-flex min-h-[44px] min-w-[44px] items-center justify-center gap-1.5 rounded-xl border border-border bg-surface px-3 py-2 text-xs font-medium text-muted-foreground transition-all select-none hover:bg-muted/30 hover:text-foreground active:scale-95",
          className
        )}
      >
        {outcome === "copied" ? (
          <Check className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
        ) : outcome === "failed" ? (
          <X className="h-3.5 w-3.5 text-danger" aria-hidden="true" />
        ) : (
          <Copy className="h-3.5 w-3.5" aria-hidden="true" />
        )}
        <span>{copyLabel ?? t("common.copy")}</span>
      </button>
      <span
        role="status"
        className={cn("text-xs font-semibold", outcome === "failed" ? "text-danger" : "text-accent")}
      >
        {message}
      </span>
    </span>
  );
}
