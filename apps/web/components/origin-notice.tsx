"use client";

import { useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

/**
 * One calm line beside a submit control (letter confirm, reply send, passage comment): the connection record of the
 * submission is sealed, kept for the live `originRetentionMonths` and opened only when the person asks for it, on a request a court is involved in or when a life is in danger.
 * Plain text in the reading order before the button, never an alert or a step. Give the submit control
 * `aria-describedby={id}` so it is read with the button as well.
 */
export function OriginNotice({
  id,
  className,
  t: customT
}: {
  id?: string;
  className?: string;
  /** The form's own translator, when it renders in a locale other than the page's. */
  t?: (key: string, values?: Record<string, string>) => string;
}) {
  const { t: contextT } = useI18n();
  const t = customT ?? contextT;
  const months = useConfig().config.privacy.originRetentionMonths;
  return (
    <p id={id} className={cn("text-xs leading-relaxed text-muted-foreground", className)}>
      {t("privacy.originNotice", { months: String(months) })}
    </p>
  );
}
