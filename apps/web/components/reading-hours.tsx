"use client";

import Link from "next/link";
import { useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { readingHoursText, readingIsClosed } from "@/lib/reading-hours";
import { cn } from "@/lib/utils";

/**
 * When staff read letters and replies, as the operator states it (nothing when they do not), and while nobody does,
 * where to talk to someone at once. `exit={false}` where the way to EXIT already stands beside it.
 */
export function ReadingHours({ exit = true, className }: { exit?: boolean; className?: string }) {
  const { t, locale } = useI18n();
  const { publicConfig } = useConfig();
  const hours = publicConfig?.delivery?.readingHours;
  if (!hours) return null;
  const closed = readingIsClosed(hours);
  return (
    <div data-testid="reading-hours" className={cn("leading-relaxed", className)}>
      <p>
        {readingHoursText(hours, locale, t)}
        {closed ? ` ${t("letter.readingClosed")}` : null}
      </p>
      {closed && exit ? (
        <Link href="/support-resources" className="inline-flex min-h-[44px] items-center font-bold text-foreground underline underline-offset-4">
          {t("resources.title")}
        </Link>
      ) : null}
    </div>
  );
}
