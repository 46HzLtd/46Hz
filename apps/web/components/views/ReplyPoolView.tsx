"use client";

import { useEffect, useRef } from "react";
import { HeartHandshake, Sparkles } from "lucide-react";
import { CounselorOnlyPanel } from "@/components/counselor-only-panel";
import { LetterCard } from "@/components/letter-card";
import { TranslatedContentBox } from "@/components/translated-content-box";
import { TrustRestrictedPanel } from "@/components/trust-restricted-panel";
import { EmptyState } from "@/components/ui/empty-state";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { ApiError } from "@/lib/api/client";
import { getReplyPool } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import { useConfig } from "@/lib/config/provider";
import { useHzEvent } from "@/lib/events/provider";
import { useRequireUser } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";

/** v0.2.2 pool size. */
export const POOL_LIMIT = 8;
/** SSE bursts (claims, releases, approvals) collapse into one refetch. */
export const POOL_REFETCH_DEBOUNCE_MS = 1000;

/**
 * `/reply` — the peer pool (AI-recommended first), refreshed live from `letter.available` / `lease.updated`. Someone
 * aged 14 to 17 (`counselorOnly` on the profile or the pool, or a `403 MINOR_PEER_REPLY`) gets the counselor panel
 * instead: the pool is not asked when the profile already says so.
 */
export function ReplyPoolView() {
  const guard = useRequireUser();
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("reply.opportunitiesTitle"));
  const { config, publicConfig } = useConfig();
  const uiLocale = locale === "debug" ? config.i18n.defaultLocale : locale;
  const translationEnabled = publicConfig?.ai?.translation === true;
  const counselorOnlyUser = guard.user?.counselorOnly === true;
  const ready = guard.status === "ready" && !counselorOnlyUser;
  const language = locale === "debug" ? undefined : locale;
  const pool = useApiQuery(
    ready ? `reply-pool:${language ?? "default"}` : null,
    (signal) => getReplyPool({ limit: POOL_LIMIT, language }, { signal }),
    { auth: "user" }
  );

  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const refetchRef = useRef(pool.refetch);
  refetchRef.current = pool.refetch;
  const scheduleRefetch = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      timer.current = null;
      void refetchRef.current();
    }, POOL_REFETCH_DEBOUNCE_MS);
  };
  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    []
  );
  useHzEvent("letter.available", scheduleRefetch, { enabled: ready });
  useHzEvent("lease.updated", scheduleRefetch, { enabled: ready });
  useHzEvent("resync", scheduleRefetch, { enabled: ready });

  if (guard.status !== "ready") return <GuardFallback guard={guard} />;
  if (
    counselorOnlyUser ||
    pool.data?.counselorOnly === true ||
    (pool.error instanceof ApiError && pool.error.code === "MINOR_PEER_REPLY")
  ) {
    return <CounselorOnlyPanel />;
  }
  if (
    pool.data?.trustRestricted === true ||
    (pool.error instanceof ApiError && pool.error.code === "TRUST_RESTRICTED")
  ) {
    return <TrustRestrictedPanel />;
  }
  if (pool.error && !pool.data) return <ErrorPanel error={pool.error} onRetry={() => void pool.refetch()} />;
  if (!pool.data) return <PageSkeleton />;

  const { letters, matchReasons } = pool.data;
  const recommendedIds = new Set(pool.data.aiRanked ? pool.data.recommendedIds : []);

  return (
    <section className="mx-auto max-w-3xl py-2">
      <div className="mb-6">
        <div className="flex flex-wrap items-center gap-2 mb-3">
          <div className="inline-flex items-center gap-1.5 rounded-full border border-accent/25 bg-accent/10 px-3 py-1 text-xs font-semibold text-accent select-none">
            <HeartHandshake className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{t("reply.poolTitle")}</span>
          </div>
          {recommendedIds.size > 0 && (
            <div className="inline-flex items-center gap-1.5 rounded-full border border-teal-500/30 bg-teal-500/10 px-3 py-1 text-xs font-medium text-teal-700 dark:text-teal-400 select-none">
              <Sparkles className="h-3 w-3" aria-hidden="true" />
              <span>{t("reply.aiResonanceRecommended")}</span>
            </div>
          )}
        </div>
        <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
          {t("reply.opportunitiesTitle")}
        </h1>
        <p className="mt-2 text-sm leading-relaxed text-muted-foreground">{t("reply.opportunitiesSubtitle")}</p>
      </div>

      <div className="mt-6">
        {letters.length === 0 ? (
          <EmptyState title={t("reply.noLettersTitle")} body={t("reply.noLettersBody")} />
        ) : (
          // role="list": Safari drops the list semantics of a list styled without markers.
          <ul role="list" className="space-y-4">
            {letters.map((letter) => (
              <li key={letter.id} className="space-y-2">
                <LetterCard
                  letter={{ ...letter, replies: letter.replyCount }}
                  href={`/reply/${encodeURIComponent(letter.id)}`}
                  mode="responder"
                  isResonanceRecommended={recommendedIds.has(letter.id)}
                  resonanceReason={matchReasons[letter.id] ?? letter.matchReason ?? undefined}
                  expandedMaxReplies={config.resonance.expandedMaxReplies}
                  locale={locale}
                  t={t}
                />
                <TranslatedContentBox
                  variant="card"
                  compact
                  hideOriginalWhenUntranslated
                  originalText={letter.processedText}
                  targetType="LETTER"
                  targetId={letter.id}
                  targetLocale={uiLocale}
                  scope="user"
                  translationEnabled={translationEnabled}
                  testId={`pool-letter-translation-${letter.id}`}
                />
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}
