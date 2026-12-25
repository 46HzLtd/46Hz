"use client";

import Link from "next/link";
import { AlertCircle, ArrowRight, RotateCcw } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { useConfig } from "@/lib/config/provider";
import { consentChanges, consentRetention } from "@/lib/consent";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

/** Why no consent could be taken at the last submit. */
export type ConsentProblem = "required" | "unavailable";

/**
 * The separate consent to the processing of sensitive information: purpose, items, retention with the server's live
 * months, the right to refuse, a link to the full privacy policy, and the box to tick. The sign-up and the page that
 * asks again show this one block, so both ask for the same wording (`onboarding.consentVersion`). Asked again, it says
 * first what changed, in short.
 */
export function SensitiveConsent({
  intro,
  showChanges = false,
  refuse,
  requiredText,
  policyNote,
  checked,
  onChange,
  problem,
  errorId,
  inputRef
}: {
  /** The first sentence: why it is asked now. */
  intro: string;
  /** Sums up what changed since the wording agreed to before (`consent.changes`). */
  showChanges?: boolean;
  /** What refusing means here. */
  refuse: string;
  /** Said at the box when it was left unchecked. */
  requiredText: string;
  /** The sentence above the link to the privacy policy. */
  policyNote: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  problem: ConsentProblem | null;
  errorId: string;
  inputRef: React.Ref<HTMLInputElement>;
}) {
  const { t } = useI18n();
  const { publicConfig, status, refresh } = useConfig();
  // The consent states the server's live retention months; until they are known no consent can be given.
  const retention = consentRetention(publicConfig);
  const missing = problem === "required";
  const rows: Array<[string, React.ReactNode]> = [
    [t("onboarding.consentPurposeLabel"), t("onboarding.consentPurpose")],
    [t("onboarding.consentItemsLabel"), t("onboarding.consentItems")],
    [
      t("onboarding.consentRetentionLabel"),
      retention ? (
        t("onboarding.consentRetention", retention)
      ) : status === "loading" ? (
        <span role="status">{t("onboarding.consentLoading")}</span>
      ) : (
        <span className="flex flex-wrap items-center gap-3">
          <span>{t("onboarding.consentUnavailable")}</span>
          <button type="button" onClick={() => void refresh()} className={buttonVariants("secondary")}>
            <RotateCcw className="h-4 w-4" aria-hidden="true" />
            <span>{t("common.retry")}</span>
          </button>
        </span>
      )
    ],
    [t("onboarding.consentProvideLabel"), t("onboarding.consentProvide")],
    [t("onboarding.consentRefuseLabel"), refuse]
  ];

  return (
    <fieldset
      className={cn(
        "mt-6 rounded-xl border p-4 transition-colors sm:p-5",
        missing ? "border-danger/60 bg-danger/[0.03]" : "border-border/70 bg-background/40"
      )}
    >
      <legend className="inline-flex items-center gap-1.5 px-1.5 text-sm font-semibold tracking-tight text-foreground">
        <span>{t("onboarding.consentTitle")}</span>
        <span className="rounded-md bg-danger/12 px-1.5 py-0.5 text-2xs font-bold text-danger" aria-hidden="true">
          {t("common.requiredTag")}
        </span>
      </legend>
      <p className="text-xs leading-relaxed text-muted-foreground">{intro}</p>
      {showChanges ? (
        <div data-testid="consent-changes" className="mt-3 rounded-xl border border-accent/30 bg-accent/10 px-4 py-3 text-sm leading-relaxed text-foreground">
          <h2 className="font-semibold">{t("consent.changesTitle")}</h2>
          <ul className="mt-1.5 list-disc space-y-1 ps-5">
            {consentChanges(t("consent.changes")).map((change) => (
              <li key={change}>{change}</li>
            ))}
          </ul>
        </div>
      ) : null}
      <dl className="mt-3 space-y-3 text-xs leading-relaxed">
        {rows.map(([label, body]) => (
          <div key={label}>
            <dt className="font-semibold text-foreground">{label}</dt>
            <dd className="mt-0.5 text-muted-foreground">{body}</dd>
          </div>
        ))}
      </dl>
      <p className="mt-4 text-xs leading-relaxed text-muted-foreground">{policyNote}</p>
      <Link
        href="/privacy"
        className="inline-flex min-h-[44px] items-center gap-1 text-xs font-semibold text-accent underline-offset-4 hover:underline"
      >
        <span>{t("privacy.link")}</span>
        <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
      </Link>
      <label
        data-invalid={missing ? "true" : "false"}
        className={cn(
          "mt-2 flex min-h-[44px] cursor-pointer items-start gap-3 rounded-xl border px-3.5 py-3 transition-all has-[:disabled]:cursor-not-allowed has-[:disabled]:opacity-60 has-[:focus-visible]:focus-ring",
          missing
            ? "border-2 border-danger bg-danger/10"
            : "border-border/70 bg-surface hover:border-accent/40 has-[:checked]:border-accent has-[:checked]:bg-accent/5"
        )}
      >
        <input
          ref={inputRef}
          type="checkbox"
          name="sensitiveConsent"
          checked={checked}
          disabled={!retention}
          onChange={(event) => onChange(event.target.checked)}
          aria-required="true"
          aria-invalid={missing ? "true" : "false"}
          aria-describedby={problem ? errorId : undefined}
          className="mt-0.5 h-5 w-5 shrink-0 accent-accent outline-none"
        />
        <span className="text-sm font-medium leading-relaxed text-foreground">
          <span className="mr-1.5 font-bold text-danger" aria-hidden="true">
            [{t("common.requiredTag")}]
          </span>
          {t("onboarding.consentCheckbox")}
        </span>
      </label>
      {problem ? (
        <p
          id={errorId}
          role="alert"
          className="mt-2.5 flex items-start gap-2 rounded-lg border border-danger/35 bg-danger/10 px-3 py-2 text-sm font-semibold text-danger"
        >
          <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
          <span>{missing ? requiredText : t("onboarding.consentUnavailable")}</span>
        </p>
      ) : null}
    </fieldset>
  );
}
