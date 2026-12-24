"use client";

import { LetterEditor } from "@/components/letter-editor";
import { OperatorTrustCard } from "@/components/operator-trust-card";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { useRequireUser } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";

/** `/write` — compose a letter; the editor posts `POST /letters/preview` and opens the review step. */
export function WriteView() {
  const guard = useRequireUser({ writes: true });
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("write.title"));
  if (guard.status !== "ready") return <GuardFallback guard={guard} />;

  return (
    <section className="mx-auto max-w-2xl py-2">
      <div className="mb-6">
        <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
          {t("write.title")}
        </h1>
        <p className="mt-2 text-sm leading-relaxed text-muted-foreground">{t("write.subtitle")}</p>
      </div>

      <LetterEditor
        locale={locale}
        labels={{
          title: t("write.title"),
          subtitle: t("write.subtitle"),
          label: t("write.label"),
          placeholder: t("write.placeholder"),
          review: t("write.review")
        }}
      />

      <OperatorTrustCard variant="compact" className="mt-6" />
    </section>
  );
}
