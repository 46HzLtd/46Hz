"use client";

import { useEffect, useRef, useState } from "react";
import Link from "next/link";
import { useRouter, useSearchParams } from "next/navigation";
import { AlertCircle, ArrowRight, ChevronDown, KeyRound, RotateCcw, ShieldCheck } from "lucide-react";
import { MigrationCodeReveal } from "@/components/migration-code-reveal";
import { SessionRecoveryForm } from "@/components/session-recovery-form";
import { Under14Notice } from "@/components/under14-notice";
import { buttonVariants } from "@/components/ui/button";
import { SubmitButton } from "@/components/ui/submit-button";
import { TactileSelect } from "@/components/ui/tactile-select";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { errorKey, isApiError } from "@/lib/api/client";
import { onboard } from "@/lib/api/endpoints";
import type { OnboardAgeRange, ReplyType, UserProfile } from "@/lib/api/types.gen";
import { OnboardAgeRangeValues, ReplyTypeValues } from "@/lib/api/types.gen";
import { AGE_LABEL_KEYS } from "@/lib/age";
import { useConfig } from "@/lib/config/provider";
import { consentRetention, consentVersion } from "@/lib/consent";
import { useRedirectSignedIn } from "@/lib/guards";
import { DEBUG_LOCALE, isStandardLocale } from "@/lib/i18n/config";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { persistPreferences } from "@/lib/preferences-client";
import { useSession } from "@/lib/session/provider";
import { readUnder14Hold, startUnder14Hold } from "@/lib/under14";
import { cn } from "@/lib/utils";

const RADIO_CARD =
  "group relative flex items-center min-h-[44px] px-3.5 py-2.5 rounded-xl border text-xs sm:text-sm font-medium cursor-pointer transition-all hover:border-accent/40 hover:bg-muted/30 has-[:checked]:border-accent has-[:checked]:bg-accent/5 has-[:checked]:font-semibold has-[:focus-visible]:focus-ring";

const CONSENT_ERROR_ID = "onboarding-consent-error";
const AGE_ERROR_ID = "onboarding-age-error";
const AGE_HINT_ID = "onboarding-age-hint";
const AGE_LABEL_ID = "onboarding-age-label";

/** Why no consent could be taken at the last submit. */
type ConsentProblem = "required" | "unavailable";

/**
 * `/onboarding` — create an anonymous session (then reveal the migration code once) or recover one.
 *
 * A session is created only with the separate consent to the processing of sensitive information (purpose, items,
 * retention with the server's live months, the right to refuse) and a link to the full privacy policy (`/privacy`).
 * No age is chosen beforehand: it decides who reads the letters and cannot be changed later, so the person says it.
 * Answering "under 14" and pressing the button makes no account and calls no API: the view shows the youth line and
 * the way to the EXIT page instead, and this browser remembers the answer for a day (lib/under14.ts), after which the
 * age question can be answered again.
 */
export function OnboardingView() {
  const { t, locale, setLocale } = useI18n();
  const headingRef = usePageTitle(t("onboarding.title"));
  const { config, publicConfig, status: configStatus, refresh: refreshConfig } = useConfig();
  const { localeOptions, setUser, refresh } = useSession();
  const router = useRouter();
  const params = useSearchParams();
  // The reveal step holds the new profile back from the session context: a signed-in user would be redirected away.
  const [created, setCreated] = useState<{ user: UserProfile; code: string } | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [restoring, setRestoring] = useState(false);
  const [age, setAge] = useState<OnboardAgeRange | null>(null);
  const [ageMissing, setAgeMissing] = useState(false);
  const [consented, setConsented] = useState(false);
  const [consentProblem, setConsentProblem] = useState<ConsentProblem | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [restoreOpen, setRestoreOpen] = useState(() => params.get("error") === "invalid_code");
  // `answeredHere`: the person answered on this page view (focus moves to the notice), not on an earlier visit.
  const [under14, setUnder14] = useState<{ until: number; answeredHere: boolean } | null>(null);
  const ageRef = useRef<HTMLFieldSetElement>(null);
  const consentRef = useRef<HTMLInputElement>(null);
  const guard = useRedirectSignedIn("/write", !restoring);

  // A remembered "under 14" answer (the cookie is readable only in the browser, so after hydration).
  useEffect(() => {
    const until = readUnder14Hold();
    if (until !== null) setUnder14({ until, answeredHere: false });
  }, []);

  // The age question opens again when the hold ends, also on a page left open.
  const under14Until = under14?.until ?? null;
  useEffect(() => {
    if (under14Until === null) return;
    const timer = window.setTimeout(() => setUnder14(null), Math.max(0, under14Until - Date.now()));
    return () => window.clearTimeout(timer);
  }, [under14Until]);

  // Keep the recovery disclosure expanded whenever the URL reports a failed code attempt.
  const hasInvalidCodeError = params.get("error") === "invalid_code";
  useEffect(() => {
    if (hasInvalidCodeError) setRestoreOpen(true);
  }, [hasInvalidCodeError]);

  if (created) {
    return (
      <section className="mx-auto max-w-xl py-2">
        <MigrationCodeReveal
          code={created.code}
          onContinue={() => {
            setUser(created.user);
            void refresh();
            router.replace("/write");
          }}
        />
      </section>
    );
  }

  if (guard.status === "redirecting") return <PageSkeleton />;

  const renderRestoreCard = (open: boolean, showFirstTimeHint: boolean) => (
    <div className="mt-6">
      <details
        open={open}
        onToggle={(event) => {
          if (!under14) setRestoreOpen(event.currentTarget.open);
        }}
        data-testid="onboarding-restore-disclosure"
        className="group overflow-hidden rounded-2xl border border-dashed border-border/85 bg-muted/25 transition-colors"
      >
        <summary className="flex min-h-[52px] cursor-pointer list-none flex-wrap items-center justify-between gap-2 px-5 py-3.5 text-sm font-semibold text-foreground transition-colors hover:bg-muted/40 [&::-webkit-details-marker]:hidden">
          <span className="flex items-center gap-2.5 leading-snug">
            <KeyRound className="h-4 w-4 shrink-0 text-muted-foreground transition-colors group-open:text-accent" aria-hidden="true" />
            <span>{t("onboarding.restoreDisclosureTitle")}</span>
          </span>
          <span className="flex shrink-0 items-center gap-2">
            <span className="rounded-full border border-border/80 bg-surface px-2.5 py-0.5 text-2xs font-medium text-muted-foreground">
              {t("onboarding.restoreOptionalBadge")}
            </span>
            <ChevronDown
              className="h-4 w-4 text-muted-foreground transition-transform duration-200 group-open:rotate-180"
              aria-hidden="true"
            />
          </span>
        </summary>
        <div className="border-t border-border/60 bg-surface p-6 sm:p-8">
          <div className="mb-3 flex items-center gap-2 border-b border-border/60 pb-3">
            <KeyRound className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
            <h2 id="onboarding-restore-title" className="text-base font-semibold tracking-tight text-foreground">
              {t("onboarding.restoreTitle")}
            </h2>
          </div>
          <p id="onboarding-restore-help" className="mb-4 text-xs leading-relaxed text-muted-foreground">
            {t("onboarding.restoreHelp")}
          </p>
          <SessionRecoveryForm
            onRestored={() => setRestoring(true)}
            labelledBy="onboarding-restore-title"
            describedBy="onboarding-restore-help"
          />
        </div>
      </details>
      {showFirstTimeHint ? (
        <p className="mt-2 px-1 text-xs leading-relaxed text-muted-foreground">{t("onboarding.restoreFirstTimeHint")}</p>
      ) : null}
    </div>
  );

  // Shown without waiting for `/session/me`: the youth line must be reachable when the server is not.
  if (under14) {
    return (
      <section className="mx-auto max-w-xl py-2">
        <Under14Notice until={under14.until} focusOnMount={under14.answeredHere} />
        {renderRestoreCard(true, false)}
      </section>
    );
  }

  if (guard.status !== "ready") return <PageSkeleton />;

  const showError = hasInvalidCodeError;
  // The consent states the server's live retention months; until they are known no consent can be given.
  const retention = consentRetention(publicConfig);

  function holdUnder14() {
    setError(null);
    setConsentProblem(null);
    // The form comes back with no age chosen and the consent unchecked once the hold has passed.
    setConsented(false);
    setAge(null);
    setAgeMissing(false);
    setUnder14({ until: startUnder14Hold(), answeredHere: true });
  }

  // A submit handler, not a form action: React resets a form after its action, which would put the controlled age
  // choice and consent box back to their first-render state in the DOM and forget the language and reply choices.
  async function handleCreate(formData: FormData) {
    if (submitting) return;
    setError(null);
    setConsentProblem(null);
    if (!age) {
      setAgeMissing(true);
      const first = ageRef.current?.querySelector<HTMLInputElement>('input[name="ageRange"]');
      first?.focus();
      first?.scrollIntoView?.({ behavior: "smooth", block: "center" });
      return;
    }
    // The age comes first, as on the server: under 14 is answered before the consent is looked at, and never sent.
    if (age === "UNDER_14") {
      holdUnder14();
      return;
    }
    if (!retention) {
      setConsentProblem("unavailable");
      return;
    }
    if (!consented) {
      setConsentProblem("required");
      consentRef.current?.focus();
      consentRef.current?.scrollIntoView?.({ behavior: "smooth", block: "center" });
      return;
    }
    const requested = String(formData.get("language") ?? "");
    const language = requested === DEBUG_LOCALE || !isStandardLocale(requested) ? config.i18n.defaultLocale : requested;
    const rawType = String(formData.get("preferredReplyType") ?? "COMFORT");
    const preferredReplyType = ((ReplyTypeValues as readonly string[]).includes(rawType) ? rawType : "COMFORT") as ReplyType;
    setSubmitting(true);
    try {
      const result = await onboard({
        language,
        ageRange: age,
        preferredReplyType,
        sensitiveConsent: true,
        consentVersion: consentVersion(locale)
      });
      const userLanguage = result.user.language;
      if (isStandardLocale(userLanguage)) {
        setLocale(userLanguage);
        void persistPreferences({ locale: userLanguage });
      }
      setCreated({ user: result.user, code: result.migrationCode });
    } catch (failure) {
      // The server's own refusal of an under-14 answer (never sent by this view) leads to the same notice.
      if (isApiError(failure, "UNDER_14")) {
        holdUnder14();
        return;
      }
      setError(failure);
    } finally {
      setSubmitting(false);
    }
  }

  const consentRows: Array<[string, React.ReactNode]> = [
    [t("onboarding.consentPurposeLabel"), t("onboarding.consentPurpose")],
    [t("onboarding.consentItemsLabel"), t("onboarding.consentItems")],
    [
      t("onboarding.consentRetentionLabel"),
      retention ? (
        t("onboarding.consentRetention", retention)
      ) : configStatus === "loading" ? (
        <span role="status">{t("onboarding.consentLoading")}</span>
      ) : (
        <span className="flex flex-wrap items-center gap-3">
          <span>{t("onboarding.consentUnavailable")}</span>
          <button type="button" onClick={() => void refreshConfig()} className={buttonVariants("secondary")}>
            <RotateCcw className="h-4 w-4" aria-hidden="true" />
            <span>{t("common.retry")}</span>
          </button>
        </span>
      )
    ],
    [t("onboarding.consentProvideLabel"), t("onboarding.consentProvide")],
    [t("onboarding.consentRefuseLabel"), t("onboarding.consentRefuse")]
  ];

  return (
    <section className="mx-auto max-w-xl py-2">
      <div className="mb-6">
        <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
          {t("onboarding.title")}
        </h1>
        <p className="mt-2 text-sm leading-relaxed text-muted-foreground">{t("onboarding.subtitle")}</p>
      </div>

      {showError && (
        <div
          role="alert"
          aria-live="polite"
          className="animate-entry mb-6 flex items-center gap-2.5 rounded-xl border border-rose-500/30 bg-rose-500/10 p-3.5 text-xs sm:text-sm font-semibold text-rose-800 dark:text-rose-300"
        >
          <AlertCircle className="h-4.5 w-4.5 shrink-0 text-rose-600 dark:text-rose-400" aria-hidden="true" />
          <span>{t("onboarding.errorInvalidCode")}</span>
        </div>
      )}

      <form
        noValidate
        aria-labelledby="onboarding-create-title"
        onSubmit={(event) => {
          event.preventDefault();
          void handleCreate(new FormData(event.currentTarget));
        }}
        className="rounded-2xl border border-border/85 bg-surface p-6 sm:p-8 shadow-soft"
      >
        <div className="flex items-center gap-2 border-b border-border/60 pb-3 mb-5">
          <ShieldCheck className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
          <h2 id="onboarding-create-title" className="text-base font-semibold tracking-tight text-foreground">
            {t("onboarding.startSession")}
          </h2>
        </div>

        <label
          className="text-xs font-semibold uppercase tracking-wider text-muted-foreground block mb-1.5"
          htmlFor="language"
        >
          {t("language.label")}
        </label>
        <TactileSelect
          key={locale}
          id="language"
          name="language"
          defaultValue={locale}
          ariaLabel={t("language.label")}
          icon="languages"
          options={localeOptions.map((option) => ({ value: option.value, label: option.label }))}
        />

        {/* role="radiogroup": a fieldset is a plain group, and only a radio group can say that a choice is required or
            was missing. */}
        <fieldset
          ref={ageRef}
          role="radiogroup"
          aria-labelledby={AGE_LABEL_ID}
          aria-required="true"
          aria-invalid={ageMissing}
          aria-describedby={ageMissing ? `${AGE_ERROR_ID} ${AGE_HINT_ID}` : AGE_HINT_ID}
          className="mt-5"
        >
          <legend className="mb-1.5 inline-flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
            <span id={AGE_LABEL_ID}>{t("onboarding.ageRange")}</span>
            <span className="rounded-md bg-danger/12 px-1.5 py-0.5 text-2xs font-bold text-danger" aria-hidden="true">
              {t("common.requiredTag")}
            </span>
          </legend>
          <p id={AGE_HINT_ID} className="mb-2 text-xs leading-relaxed text-muted-foreground">
            {t("onboarding.ageHint")}
          </p>
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
            {OnboardAgeRangeValues.map((value) => (
              <label key={value} className={cn(RADIO_CARD, ageMissing ? "border-danger/60 bg-danger/[0.03]" : "border-border/70 bg-background/40")}>
                <input
                  className="sr-only peer"
                  type="radio"
                  name="ageRange"
                  value={value}
                  checked={age === value}
                  onChange={() => {
                    setAge(value);
                    setAgeMissing(false);
                  }}
                  required
                />
                {/* The chosen age shows a filled dot (drawn as a border, which forced colors keep) and bold text, never
                    only a color change: the dot is not the radio's sibling, so it follows the card's :has(:checked). */}
                <span
                  aria-hidden="true"
                  className="h-4 w-4 rounded-full border-2 border-input bg-surface flex items-center justify-center mr-2.5 shrink-0 transition-all peer-checked:border-accent group-hover:border-accent"
                >
                  <span className="size-0 rounded-full border-4 border-accent scale-0 transition-transform duration-150 group-has-[:checked]:scale-100" />
                </span>
                <span className="text-foreground">{t(AGE_LABEL_KEYS[value])}</span>
              </label>
            ))}
          </div>
          {ageMissing ? (
            <p
              id={AGE_ERROR_ID}
              role="alert"
              className="mt-2.5 flex items-start gap-2 rounded-lg border border-danger/35 bg-danger/10 px-3 py-2 text-sm font-semibold text-danger"
            >
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
              <span>{t("onboarding.ageRequired")}</span>
            </p>
          ) : null}
          {/* A server with the counselor pool says what 14 to 17 means before the account exists (older servers: nothing). */}
          <div aria-live="polite">
            {age === "UNDER_18" && publicConfig?.counselorPool === true ? (
              <p
                role="note"
                data-testid="onboarding-under18-note"
                className="mt-2.5 rounded-xl border border-accent/25 bg-accent/5 px-3.5 py-2.5 text-xs leading-relaxed text-foreground/85"
              >
                {t("onboarding.under18CounselorNote")}
              </p>
            ) : null}
          </div>
        </fieldset>

        <label
          className="mt-5 block text-xs font-semibold uppercase tracking-wider text-muted-foreground mb-1.5"
          htmlFor="preferredReplyType"
        >
          {t("onboarding.replyPreference")}
        </label>
        <TactileSelect
          id="preferredReplyType"
          name="preferredReplyType"
          defaultValue="COMFORT"
          ariaLabel={t("onboarding.replyPreference")}
          icon="heart-handshake"
          options={ReplyTypeValues.map((value) => ({ value, label: t(`replyType.${value}`) }))}
        />

        <fieldset
          className={cn(
            "mt-6 rounded-xl border p-4 transition-colors sm:p-5",
            consentProblem === "required"
              ? "border-danger/60 bg-danger/[0.03]"
              : "border-border/70 bg-background/40"
          )}
        >
          <legend className="inline-flex items-center gap-1.5 px-1.5 text-sm font-semibold tracking-tight text-foreground">
            <span>{t("onboarding.consentTitle")}</span>
            <span
              className="rounded-md bg-danger/12 px-1.5 py-0.5 text-2xs font-bold text-danger"
              aria-hidden="true"
            >
              {t("common.requiredTag")}
            </span>
          </legend>
          <p className="text-xs leading-relaxed text-muted-foreground">{t("onboarding.consentIntro")}</p>
          <dl className="mt-3 space-y-3 text-xs leading-relaxed">
            {consentRows.map(([label, body]) => (
              <div key={label}>
                <dt className="font-semibold text-foreground">{label}</dt>
                <dd className="mt-0.5 text-muted-foreground">{body}</dd>
              </div>
            ))}
          </dl>
          <p className="mt-4 text-xs leading-relaxed text-muted-foreground">{t("privacy.onboardingNote")}</p>
          <Link
            href="/privacy"
            className="inline-flex min-h-[44px] items-center gap-1 text-xs font-semibold text-accent underline-offset-4 hover:underline"
          >
            <span>{t("privacy.link")}</span>
            <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
          </Link>
          <label
            data-invalid={consentProblem === "required" ? "true" : "false"}
            className={cn(
              "mt-2 flex min-h-[44px] cursor-pointer items-start gap-3 rounded-xl border px-3.5 py-3 transition-all has-[:disabled]:cursor-not-allowed has-[:disabled]:opacity-60 has-[:focus-visible]:focus-ring",
              consentProblem === "required"
                ? "border-2 border-danger bg-danger/10"
                : "border-border/70 bg-surface hover:border-accent/40 has-[:checked]:border-accent has-[:checked]:bg-accent/5"
            )}
          >
            <input
              ref={consentRef}
              type="checkbox"
              name="sensitiveConsent"
              checked={consented}
              disabled={!retention}
              onChange={(event) => {
                setConsented(event.target.checked);
                if (event.target.checked) setConsentProblem(null);
              }}
              aria-required="true"
              aria-invalid={consentProblem === "required" ? "true" : "false"}
              aria-describedby={consentProblem ? CONSENT_ERROR_ID : undefined}
              className="mt-0.5 h-5 w-5 shrink-0 accent-accent outline-none"
            />
            <span className="text-sm font-medium leading-relaxed text-foreground">
              <span className="mr-1.5 font-bold text-danger" aria-hidden="true">
                [{t("common.requiredTag")}]
              </span>
              {t("onboarding.consentCheckbox")}
            </span>
          </label>
          {consentProblem ? (
            <p
              id={CONSENT_ERROR_ID}
              role="alert"
              className="mt-2.5 flex items-start gap-2 rounded-lg border border-danger/35 bg-danger/10 px-3 py-2 text-sm font-semibold text-danger"
            >
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
              <span>{t(consentProblem === "required" ? "onboarding.consentRequired" : "onboarding.consentUnavailable")}</span>
            </p>
          ) : null}
        </fieldset>

        {error ? (
          <p role="alert" className="mt-5 flex items-start gap-2 text-sm font-semibold text-danger">
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
            <span>{t(errorKey(error))}</span>
          </p>
        ) : null}

        <div className="mt-6 space-y-2.5 pt-2">
          {consentProblem === "required" ? (
            <p
              data-testid="onboarding-submit-blocker"
              className="flex items-center gap-1.5 text-xs font-semibold text-danger"
            >
              <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span>{t("onboarding.consentSubmitHint")}</span>
            </p>
          ) : null}
          <SubmitButton pending={submitting}>{t("onboarding.create")}</SubmitButton>
        </div>
      </form>

      {renderRestoreCard(restoreOpen, true)}
    </section>
  );
}
