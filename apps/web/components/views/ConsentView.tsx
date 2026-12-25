"use client";

import { useEffect, useId, useRef, useState } from "react";
import Link from "next/link";
import { useRouter, useSearchParams } from "next/navigation";
import { ArrowRight, CheckCircle2 } from "lucide-react";
import { SensitiveConsent, type ConsentProblem } from "@/components/sensitive-consent";
import { fieldErrorCode } from "@/components/staff-form-fields";
import { buttonVariants } from "@/components/ui/button";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey } from "@/lib/api/client";
import { renewConsent } from "@/lib/api/endpoints";
import { useConfig } from "@/lib/config/provider";
import { consentNextPath, consentRetention, consentVersion } from "@/lib/consent";
import { useAuthErrorHandler, useRequireUser } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { useSession } from "@/lib/session/provider";
import { usePageTitle } from "@/lib/use-page-title";

/**
 * `/settings/consent` — asks again for the consent to the processing of sensitive information after its wording
 * changed (`consentRenewal` of the profile). Until then nothing new can be written; everything already there can still
 * be read and deleted, and the helplines need no consent. A page older than the wording asked for never shows its old
 * text as if it were the new one: it asks the person to load it again.
 */
export function ConsentView() {
  const guard = useRequireUser();
  const { t, locale } = useI18n();
  const needed = guard.user?.consentRenewal ?? null;
  const title = t(needed === null ? "onboarding.consentTitle" : "consent.renewTitle");
  const headingRef = usePageTitle(title);
  const { publicConfig } = useConfig();
  const { setUser } = useSession();
  const handleAuthError = useAuthErrorHandler();
  const router = useRouter();
  const next = consentNextPath(useSearchParams().get("next"));
  const errorId = useId();
  const boxRef = useRef<HTMLInputElement>(null);
  // The form and its button are gone once the consent is given: the focus goes to the heading above what replaced them.
  const sectionRef = useRef<HTMLElement>(null);
  const agreedHere = useRef(false);
  const [checked, setChecked] = useState(false);
  const [problem, setProblem] = useState<ConsentProblem | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [outdated, setOutdated] = useState(false);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (needed === null && agreedHere.current) {
      agreedHere.current = false;
      sectionRef.current?.querySelector("h1")?.focus();
    }
  }, [needed]);

  if (guard.status !== "ready" || !guard.user) return <GuardFallback guard={guard} />;
  const shown = consentVersion(locale);
  const pageIsOld = outdated || (needed !== null && shown < needed);

  async function agree() {
    if (saving) return;
    setError(null);
    if (!consentRetention(publicConfig)) return setProblem("unavailable");
    if (!checked) {
      setProblem("required");
      boxRef.current?.focus();
      return;
    }
    setSaving(true);
    try {
      const renewed = await renewConsent({ sensitiveConsent: true, consentVersion: shown });
      agreedHere.current = next === null;
      setUser(renewed);
      if (next) router.replace(next);
    } catch (failure) {
      if (handleAuthError(failure, "user")) return;
      if (fieldErrorCode(failure, "consentVersion") === "outdated") setOutdated(true);
      else setError(failure);
    } finally {
      setSaving(false);
    }
  }

  return (
    <section ref={sectionRef} className="mx-auto max-w-xl py-2">
      <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
        {title}
      </h1>
      {needed === null ? (
        <div className="mt-6 rounded-2xl border border-border/85 bg-surface p-6 shadow-soft">
          <p role="status" className="flex items-start gap-2 text-sm font-medium text-foreground">
            <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-accent" aria-hidden="true" />
            <span>{t("consent.renewDone")}</span>
          </p>
          <Link href="/inbox" className={`${buttonVariants("secondary")} mt-4`}>
            {t("nav.inbox")}
          </Link>
        </div>
      ) : pageIsOld ? (
        <div className="mt-6 rounded-2xl border border-border/85 bg-surface p-6 shadow-soft">
          <p role="alert" className="text-sm leading-relaxed text-foreground">
            {t("consent.renewUpdate")}
          </p>
          <button type="button" onClick={() => window.location.reload()} className={`${buttonVariants("primary")} mt-4`}>
            {t("consent.renewReload")}
          </button>
        </div>
      ) : (
        <form
          noValidate
          onSubmit={(event) => {
            event.preventDefault();
            void agree();
          }}
          className="mt-4"
        >
          <SensitiveConsent
            intro={t("consent.renewIntro")}
            showChanges
            refuse={t("consent.renewRefuse")}
            requiredText={t("consent.renewRequired")}
            policyNote={t("consent.renewPolicyNote")}
            checked={checked}
            onChange={(value) => {
              setChecked(value);
              if (value) setProblem(null);
            }}
            problem={problem}
            errorId={errorId}
            inputRef={boxRef}
          />
          {error ? (
            <p role="alert" className="mt-4 text-sm font-semibold text-danger">
              {t(errorKey(error))}
            </p>
          ) : null}
          <div className="mt-6">
            <SubmitButton pending={saving}>{t("consent.renewSubmit")}</SubmitButton>
          </div>
        </form>
      )}
      {needed === null ? null : (
        <div className="mt-8 border-t border-border/60 pt-5 text-sm leading-relaxed text-muted-foreground">
          <p>{t("consent.renewOpen")}</p>
          <ul role="list" className="mt-2 flex flex-wrap gap-x-5">
            {(
              [
                ["/inbox", "nav.inbox"],
                ["/settings/delete", "mailbox.delete"],
                ["/support-resources", "resources.title"]
              ] as const
            ).map(([href, key]) => (
              <li key={href}>
                <Link
                  href={href}
                  className="inline-flex min-h-[44px] items-center gap-1 font-semibold text-accent underline-offset-4 hover:underline"
                >
                  <span>{t(key)}</span>
                  <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
                </Link>
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}
