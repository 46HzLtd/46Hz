"use client";

import type { CSSProperties, ReactNode } from "react";
import Link from "next/link";
import { ArrowLeft, ArrowRight, RotateCcw } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { StatusBadge } from "@/components/ui/status-badge";
import { AiProcessingRegionValues, type AiProcessingRegion, type PublicConfig } from "@/lib/api/types.gen";
import { brandReplacements, sourceUrl, useConfig } from "@/lib/config/provider";
import { intlLocale } from "@/lib/dates";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import type { TranslationKey } from "@/lib/i18n/keys.gen";
import type { TranslateFn } from "@/lib/i18n/translator";

/**
 * What the policy states from the server's live settings (`GET /config/public`): numbers as strings, company facts
 * trimmed. `null` means the server did not send the item: a blank company fact (the page says it is not published
 * yet) or a number an older server leaves out (the sentence that needs it is left out, and the page says so).
 */
export interface PrivacyFacts {
  /** `session.cookieMaxAgeDays`: an unused device session expires after this many days. */
  cookieDays: string | null;
  /** `privacy.originRetentionMonths`: ordinary origin records. */
  originMonths: string | null;
  /** `privacy.troublingRetentionMonths`: troubling origin records and sealed copies of deleted letters. */
  troublingMonths: string | null;
  /** `privacy.staffAccessLogRetentionMonths`. */
  staffLogMonths: string | null;
  /** `privacy.staffCodeBanDays`: wrong codes at the staff sign-in, and the browsers staff signed in on. */
  staffCodeDays: string | null;
  /** `privacy.staffCodeAlone`: the code of the app signs staff in alone (assumed when the server does not say). */
  staffCodeAlone: boolean;
  /** `privacy.draftRetentionDays`: a letter never sent is kept this many days. */
  draftDays: string | null;
  /** `privacy.expiredMailboxLetterDays`: a letterbox without any session keeps its letters this many days. */
  expiredMailboxDays: string | null;
  /** `privacy.mailboxRetentionMonths`: the letterbox itself, once nothing is left in it. */
  mailboxMonths: string | null;
  /** `privacy.moderationLogRetentionMonths`: the staff's review history. */
  reviewLogMonths: string | null;
  /** `privacy.backupRetentionDays`: how long a database backup copy is kept. */
  backupDays: string | null;
  /** `privacy.preservationHoldDays` and its one extension, `privacy.preservationExtensionDays`. */
  holdDays: string | null;
  extensionDays: string | null;
  operatorName: string | null;
  officerName: string | null;
  contact: string | null;
  /** `privacy.retentionAppealContact`: the objection contact (the privacy contact when blank). */
  appealContact: string | null;
  aiProcessorName: string | null;
  /** A region this build does not know (a newer server's) reads as not published. */
  aiRegion: AiProcessingRegion | null;
  aiCountry: string | null;
  /** `privacy.policyEffectiveDate` (`YYYY-MM-DD`). */
  effectiveDate: string | null;
  /** Whether letter text goes to an AI provider at all (`ai.enabled`; assumed when the server does not say). */
  aiEnabled: boolean;
}

/** The numbers every live sentence of the policy needs. */
const LIVE_NUMBERS = [
  "cookieDays",
  "originMonths",
  "troublingMonths",
  "staffLogMonths",
  "draftDays",
  "expiredMailboxDays",
  "mailboxMonths",
  "reviewLogMonths",
  "backupDays",
  "holdDays",
  "extensionDays"
] as const;

const count = (value: unknown): string | null =>
  typeof value === "number" && Number.isInteger(value) && value >= 0 ? String(value) : null;
const fact = (value: unknown): string | null => (typeof value === "string" && value.trim() ? value.trim() : null);

/** The live facts of the policy from `GET /config/public`. */
export function privacyFacts(config: PublicConfig): PrivacyFacts {
  const privacy: Partial<PublicConfig["privacy"]> = config.privacy ?? {};
  const region = privacy.aiProcessingRegion;
  return {
    cookieDays: count(config.session?.cookieMaxAgeDays),
    originMonths: count(privacy.originRetentionMonths),
    troublingMonths: count(privacy.troublingRetentionMonths),
    staffLogMonths: count(privacy.staffAccessLogRetentionMonths),
    staffCodeDays: count(privacy.staffCodeBanDays),
    staffCodeAlone: privacy.staffCodeAlone !== false,
    draftDays: count(privacy.draftRetentionDays),
    expiredMailboxDays: count(privacy.expiredMailboxLetterDays),
    mailboxMonths: count(privacy.mailboxRetentionMonths),
    reviewLogMonths: count(privacy.moderationLogRetentionMonths),
    backupDays: count(privacy.backupRetentionDays),
    holdDays: count(privacy.preservationHoldDays),
    extensionDays: count(privacy.preservationExtensionDays),
    operatorName: fact(privacy.operatorName),
    officerName: fact(privacy.officerName),
    contact: fact(privacy.contact),
    appealContact: fact(privacy.retentionAppealContact),
    aiProcessorName: fact(privacy.aiProcessorName),
    aiRegion: region && (AiProcessingRegionValues as readonly string[]).includes(region) ? region : null,
    aiCountry: fact(privacy.aiProcessingCountry),
    effectiveDate: fact(privacy.policyEffectiveDate),
    aiEnabled: config.ai?.enabled !== false
  };
}

/** True when the server left out a number a sentence of the policy needs (an older server). */
export function missingLiveNumbers(facts: PrivacyFacts): boolean {
  return LIVE_NUMBERS.some((name) => facts[name] === null);
}

const POLICY_DATE = /^(\d{4})-(\d{2})-(\d{2})$/;
/**
 * The day of the wording that Article 24 lists the corrections of. An operator who states this date or a later one has
 * gone through their own facts again, the country of processing among them.
 */
const WORDING_DATE = "2026-12-26";

/**
 * The effective date in the UI locale. The setting is a calendar date, not an instant, so it is formatted in UTC (a
 * reader west of Greenwich would otherwise see the day before); anything else is shown as it is.
 */
export function formatPolicyDate(value: string, locale: string): string {
  const match = POLICY_DATE.exec(value);
  if (!match) return value;
  const [year, month, day] = [Number(match[1]), Number(match[2]), Number(match[3])];
  const date = new Date(0);
  date.setUTCFullYear(year, month - 1, day);
  if (date.getUTCFullYear() !== year || date.getUTCMonth() !== month - 1 || date.getUTCDate() !== day) return value;
  try {
    return new Intl.DateTimeFormat(intlLocale(locale), { year: "numeric", month: "long", day: "numeric", timeZone: "UTC" }).format(date);
  } catch {
    return value;
  }
}

/**
 * `t(key, values)` once every value is known, else null: a sentence with a live number is shown only with the
 * server's number, never with a guess.
 */
function liveSentence(t: TranslateFn, key: TranslationKey, values: Record<string, string | null | undefined>): string | null {
  const filled: Record<string, string> = {};
  for (const [name, value] of Object.entries(values)) {
    if (value === null || value === undefined) return null;
    filled[name] = value;
  }
  return t(key, filled);
}

interface PolicySectionSpec {
  id: string;
  titleKey: TranslationKey;
  body: ReactNode;
}

function PolicySection({ id, title, children }: { id: string; title: string; children: ReactNode }) {
  // A plain section with a heading (no accessible name, so it does not become one more landmark); scroll-margin keeps
  // the heading clear of the sticky header when the contents link jumps to it.
  return (
    <section id={id} className="stationery-paper animate-entry scroll-mt-24 p-6 sm:p-8">
      <h2 className="text-lg font-bold tracking-tight text-foreground sm:text-xl">{title}</h2>
      <div className="mt-4 space-y-3 text-sm leading-relaxed text-muted-foreground">{children}</div>
    </section>
  );
}

function SubHeading({ children }: { children: ReactNode }) {
  return <h3 className="pt-3 text-sm font-semibold text-foreground">{children}</h3>;
}

/** A bulleted list of sentences; null entries (a live sentence without its number yet) are left out. */
function Bullets({ items }: { items: Array<string | null | false> }) {
  const shown = items.filter((item): item is string => typeof item === "string" && item.length > 0);
  if (shown.length === 0) return null;
  return (
    <ul className="list-disc space-y-2 pl-5 marker:text-accent/70">
      {shown.map((item) => (
        <li key={item}>{item}</li>
      ))}
    </ul>
  );
}

/** A label and its value; a blank company fact reads "not published yet". */
function FactList({ rows }: { rows: Array<[string, string]> }) {
  return (
    <dl className="space-y-2 rounded-xl border border-border/70 bg-background/60 p-4">
      {rows.map(([label, value]) => (
        <div key={label} className="flex flex-col gap-0.5 sm:flex-row sm:gap-4">
          <dt className="shrink-0 font-semibold text-foreground sm:w-56">{label}</dt>
          <dd className="break-words text-foreground">{value}</dd>
        </div>
      ))}
    </dl>
  );
}

/**
 * Accessible responsive 4-column table (Modern Web Guidance: responsive-table + accessibility).
 * Keyboard-scrollable region backed by a visible `<caption>`, `scope="col"`/`scope="row"` headers, and CSS custom
 * properties that inject localized labels in the narrow `@container` stacked layout.
 */
function PolicyTable({
  captionId,
  caption,
  headers,
  rows
}: {
  captionId: string;
  caption: string;
  headers: [string, string, string, string];
  rows: Array<[string, string, string, string]>;
}) {
  const labelVars = {
    "--col-2": JSON.stringify(headers[1]),
    "--col-3": JSON.stringify(headers[2]),
    "--col-4": JSON.stringify(headers[3])
  } as CSSProperties;

  return (
    <div tabIndex={0} role="region" aria-labelledby={captionId} className="privacy-table-wrapper">
      <table className="privacy-table" style={labelVars}>
        <caption id={captionId}>{caption}</caption>
        <thead>
          <tr>
            {headers.map((header) => (
              <th key={header} scope="col">
                {header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map(([head, col2, col3, col4]) => (
            <tr key={head}>
              <th scope="row">{head}</th>
              <td>{col2}</td>
              <td>{col3}</td>
              <td>{col4}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/**
 * `/privacy` — the public 24-article privacy policy aligned with the 2026 PIPC guideline and its Generative AI
 * appendix. Every sentence lives in `shared/locales` (`privacy.*`); company facts (controller, officer, contact, AI
 * provider, AI processing region, effective date), retention periods and session lifetime come from the server's live
 * settings through `GET /config/public`, so the page never states a number or fact by itself. Until the server answers,
 * sentences needing live values are left out; if it cannot be reached, the page announces the failure and offers retry.
 * All 24 articles (`제1조`–`제24조`) stay numbered continuously: Article 10 publishes full statutory cross-border
 * details whenever external AI is enabled and configured abroad, and otherwise states the live non-overseas status.
 */
export function PrivacyView() {
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("privacy.title"));
  const { config, publicConfig, status, refresh } = useConfig();
  // The policy speaks under the service's own name (the live `brandName`).
  const brand = brandReplacements(config);
  const facts = publicConfig ? privacyFacts(publicConfig) : null;
  const failed = !facts && status === "error";
  const incomplete = facts !== null && missingLiveNumbers(facts);
  const notPublished = t("privacy.notPublished");
  // Earlier versions of these sentences are in the published source: the last article says so where there is one.
  const source = sourceUrl(publicConfig);
  const live = (key: TranslationKey, values: Record<string, string | null | undefined>) =>
    facts ? liveSentence(t, key, values) : null;

  const effectiveDate = facts ? (
    <p className="text-sm font-medium text-foreground">
      {facts.effectiveDate ? (
        <time dateTime={facts.effectiveDate}>{t("privacy.effectiveDate", { date: formatPolicyDate(facts.effectiveDate, locale) })}</time>
      ) : (
        t("privacy.effectiveDate", { date: notPublished })
      )}
    </p>
  ) : null;

  const basis: Array<[TranslationKey, boolean]> = [
    ["privacy.basisService", false],
    ["privacy.basisSensitive", false],
    ["privacy.basisOrigin", true],
    ["privacy.basisTroubling", true],
    ["privacy.basisStaffLog", true],
    ["privacy.basisProvide", true]
  ];

  const deviceSentence = live("privacy.collectDevice", { cookieDays: facts?.cookieDays });
  const staffAddressSentence = live("privacy.collectAddressStaff", { staffCodeDays: facts?.staffCodeDays });

  const overseasActive = facts !== null && facts.aiEnabled && facts.aiRegion === "OVERSEAS";

  const factsRestated = POLICY_DATE.test(facts?.effectiveDate ?? "") && (facts?.effectiveDate ?? "") >= WORDING_DATE;

  // Processing abroad is told here only where Article 10 then gives the details.
  const aiRegionSentence = !facts
    ? null
    : facts.aiRegion === "DOMESTIC"
      ? t("privacy.aiDomestic")
      : facts.aiRegion !== "OVERSEAS"
        ? t("privacy.aiRegionUnpublished")
        : overseasActive
          ? t("privacy.aiOverseas", { country: facts.aiCountry ?? notPublished })
          : null;

  const overseasBody = !facts ? (
    <p>{t("privacy.overseasLoadingNote")}</p>
  ) : overseasActive ? (
    <Bullets
      items={[
        t("privacy.overseasRecipient", { processor: facts.aiProcessorName ?? notPublished }),
        t("privacy.overseasCountry", { country: facts.aiCountry ?? notPublished }),
        t("privacy.overseasItems"),
        t("privacy.overseasWhen"),
        t("privacy.overseasPurpose"),
        t("privacy.overseasRefuse"),
        t("privacy.overseasBasis")
      ]}
    />
  ) : !facts.aiEnabled ? (
    <p>{t("privacy.overseasNoneDisabled")}</p>
  ) : facts.aiRegion === "DOMESTIC" ? (
    <p>{t("privacy.overseasNoneDomestic")}</p>
  ) : (
    <p>{t("privacy.overseasNoneUnpublished")}</p>
  );

  const sections: PolicySectionSpec[] = [
    {
      id: "privacy-purpose",
      titleKey: "privacy.purposeTitle",
      body: (
        <>
          <p>{t("privacy.purposeLead", brand)}</p>
          <Bullets items={[t("privacy.purposeService"), t("privacy.purposeSafety"), t("privacy.purposeLaw")]} />
          <p>{t("privacy.purposeNoTraining")}</p>
        </>
      )
    },
    {
      id: "privacy-collect",
      titleKey: "privacy.collectTitle",
      body: (
        <>
          <p>{t("privacy.collectLead", brand)}</p>
          <PolicyTable
            captionId="privacy-collect-table-caption"
            caption={t("privacy.collectTableCaption")}
            headers={[
              t("privacy.collectColCategory"),
              t("privacy.collectColConsent"),
              t("privacy.collectColItems"),
              t("privacy.collectColPath")
            ]}
            rows={[
              [
                t("privacy.collectAccountTitle"),
                t("privacy.consentContract"),
                t("privacy.collectRowAccountItems"),
                t("privacy.collectRowAccountPath")
              ],
              [
                t("privacy.collectContentTitle"),
                t("privacy.consentSeparate"),
                t("privacy.collectRowContentItems"),
                t("privacy.collectRowContentPath")
              ],
              [
                t("privacy.collectOriginTitle"),
                t("privacy.consentLegal"),
                t("privacy.collectRowOriginItems"),
                t("privacy.collectRowOriginPath")
              ],
              [
                t("privacy.collectDeviceTitle"),
                t("privacy.consentContract"),
                t("privacy.collectRowDeviceItems"),
                t("privacy.collectRowDevicePath")
              ],
              [
                t("privacy.collectStaffTitle"),
                t("privacy.consentLegal"),
                t("privacy.collectRowStaffItems"),
                t("privacy.collectRowStaffPath")
              ]
            ]}
          />
          <SubHeading>{t("privacy.collectAccountTitle")}</SubHeading>
          <Bullets items={[t("privacy.collectAccount"), t("privacy.collectCredentials"), t("privacy.collectTrustScore")]} />
          <SubHeading>{t("privacy.collectContentTitle")}</SubHeading>
          <p>{t("privacy.collectContent")}</p>
          <p className="rounded-xl border border-border/70 bg-background/60 p-3.5 text-foreground">{t("privacy.collectContentCaution")}</p>
          <SubHeading>{t("privacy.collectOriginTitle")}</SubHeading>
          <p>{t("privacy.collectOriginWhen")}</p>
          <Bullets items={[t("privacy.collectOriginSealed"), t("privacy.collectOriginClear")]} />
          <p>{t("privacy.collectSelfReported")}</p>
          <p>{t("privacy.collectAddressNote")}</p>
          {staffAddressSentence ? <p>{staffAddressSentence}</p> : null}
          <p>{t("privacy.collectDiagnosis")}</p>
          <div>
            <Link href="/diagnosis" className={buttonVariants("secondary")}>
              <span>{t("diagnosis.privacyLink")}</span>
              <ArrowRight className="h-4 w-4" aria-hidden="true" />
            </Link>
          </div>
          <SubHeading>{t("privacy.collectDeviceTitle")}</SubHeading>
          {deviceSentence ? <p>{deviceSentence}</p> : null}
          <p>{t("privacy.collectDeviceChoices")}</p>
          <SubHeading>{t("privacy.collectStaffTitle")}</SubHeading>
          <p>{t("privacy.collectStaff")}</p>
        </>
      )
    },
    {
      id: "privacy-basis",
      titleKey: "privacy.basisTitle",
      body: (
        <>
          <ul className="space-y-3">
            {basis.map(([key, withoutConsent]) => (
              <li key={key} className="rounded-xl border border-border/70 bg-background/60 p-3.5">
                {withoutConsent ? (
                  <StatusBadge tone="warning" className="mb-1.5">
                    {t("privacy.noConsentBadge")}
                  </StatusBadge>
                ) : null}
                <p>{t(key)}</p>
              </li>
            ))}
          </ul>
          <p>{t("privacy.basisNoConsentNote")}</p>
        </>
      )
    },
    {
      id: "privacy-children",
      titleKey: "privacy.childrenTitle",
      body: (
        <>
          <p>{t("privacy.childrenBody")}</p>
          <p>{t("privacy.childrenTeens")}</p>
        </>
      )
    },
    {
      id: "privacy-retention",
      titleKey: "privacy.retentionTitle",
      body: (
        <>
          <p>{t("privacy.retentionLead", brand)}</p>
          {facts ? (
            <Bullets
              items={[
                t("privacy.retentionContent"),
                live("privacy.retentionDraft", { draftDays: facts.draftDays }),
                live("privacy.retentionAccount", { cookieDays: facts.cookieDays, mailboxMonths: facts.mailboxMonths }),
                live("privacy.retentionExpiredMailbox", { expiredMailboxDays: facts.expiredMailboxDays }),
                live("privacy.retentionOrigin", { originMonths: facts.originMonths }),
                live("privacy.retentionTroubling", { troublingMonths: facts.troublingMonths }),
                live("privacy.retentionSealedCopy", { troublingMonths: facts.troublingMonths }),
                live("privacy.retentionStaffLog", { staffLogMonths: facts.staffLogMonths }),
                live("privacy.retentionReviewLog", { reviewLogMonths: facts.reviewLogMonths }),
                live("privacy.retentionBackup", { backupDays: facts.backupDays }),
                live("privacy.retentionHold", { holdDays: facts.holdDays, extensionDays: facts.extensionDays }),
                t("privacy.retentionRegister")
              ]}
            />
          ) : (
            <Bullets items={[t("privacy.retentionContent"), t("privacy.retentionRegister")]} />
          )}
        </>
      )
    },
    {
      id: "privacy-destroy",
      titleKey: "privacy.destroyTitle",
      body: (
        <>
          <p>{t("privacy.destroyProcess")}</p>
          <p>{t("privacy.destroyMethod")}</p>
        </>
      )
    },
    {
      id: "privacy-provide",
      titleKey: "privacy.provideTitle",
      body: (
        <>
          <p>{t("privacy.provideNone")}</p>
          <Bullets
            items={[
              t("privacy.provideCourt"),
              t("privacy.provideEmergency"),
              t("privacy.provideLimits"),
              t("privacy.provideServer"),
              t("privacy.provideNotice")
            ]}
          />
        </>
      )
    },
    {
      id: "privacy-additional",
      titleKey: "privacy.additionalTitle",
      body: (
        <>
          <p>{t("privacy.additionalBody", brand)}</p>
          <p>{t("privacy.additionalCriteriaLead")}</p>
          <Bullets
            items={[
              t("privacy.additionalCriteria1"),
              t("privacy.additionalCriteria2"),
              t("privacy.additionalCriteria3"),
              t("privacy.additionalCriteria4")
            ]}
          />
        </>
      )
    },
    {
      id: "privacy-ai",
      titleKey: "privacy.aiTitle",
      body: (
        <>
          <PolicyTable
            captionId="privacy-ai-table-caption"
            caption={t("privacy.aiTableCaption")}
            headers={[t("privacy.aiColStage"), t("privacy.aiColActor"), t("privacy.aiColInput"), t("privacy.aiColTraining")]}
            rows={[
              [
                t("privacy.aiRowLocalStage"),
                t("privacy.aiRowLocalActor"),
                t("privacy.aiRowLocalInput"),
                t("privacy.aiRowTrainingNever")
              ],
              [
                t("privacy.aiRowExternalStage"),
                t("privacy.aiRowExternalActor"),
                t("privacy.aiRowExternalInput"),
                t("privacy.aiRowTrainingNever")
              ]
            ]}
          />
          <SubHeading>{t("privacy.aiLocalTitle")}</SubHeading>
          <p>{t("privacy.aiLocalBody")}</p>
          <SubHeading>{t("privacy.aiExternalTitle")}</SubHeading>
          {facts ? <FactList rows={[[t("privacy.aiProcessorLabel"), facts.aiProcessorName ?? notPublished]]} /> : null}
          {facts ? <p>{t(facts.aiEnabled ? "privacy.aiWhat" : "privacy.aiDisabled")}</p> : null}
          {aiRegionSentence ? <p>{aiRegionSentence}</p> : null}
          <p>{t("privacy.aiFailsafe")}</p>
          <p>{t("privacy.aiSupervision")}</p>
        </>
      )
    },
    {
      id: "privacy-overseas",
      titleKey: "privacy.overseasTitle",
      body: overseasBody
    },
    {
      id: "privacy-security",
      titleKey: "privacy.securityTitle",
      body: (
        <Bullets
          items={[
            t("privacy.securitySeal"),
            t(facts?.staffCodeAlone === false ? "privacy.securityStaff" : "privacy.securityStaffCode"),
            t("privacy.securityTransport"),
            t("privacy.securityBreach")
          ]}
        />
      )
    },
    {
      id: "privacy-sensitive",
      titleKey: "privacy.sensitiveTitle",
      body: (
        <>
          <p>{t("privacy.sensitiveBody")}</p>
          <p>{t("privacy.sensitiveVisibility")}</p>
        </>
      )
    },
    {
      id: "privacy-pseudonym",
      titleKey: "privacy.pseudonymTitle",
      body: <p>{t("privacy.pseudonymBody", brand)}</p>
    },
    {
      id: "privacy-cookies",
      titleKey: "privacy.cookiesTitle",
      body: (
        <>
          <p>{t("privacy.cookiesPurpose", brand)}</p>
          <p>{t("privacy.cookiesRefuse")}</p>
          <Bullets items={[t("privacy.cookiesStepsWeb"), t("privacy.cookiesStepsMobile")]} />
        </>
      )
    },
    {
      id: "privacy-behavioral",
      titleKey: "privacy.behavioralTitle",
      body: <p>{t("privacy.behavioralBody", brand)}</p>
    },
    {
      id: "privacy-rights",
      titleKey: "privacy.rightsTitle",
      body: (
        <>
          <p>{t("privacy.rightsList")}</p>
          <p>{t("privacy.rightsRecords")}</p>
          <div className="flex flex-wrap gap-3">
            <Link href="/settings/records" className={buttonVariants("secondary")}>
              <span>{t("records.settingsLink")}</span>
              <ArrowRight className="h-4 w-4" aria-hidden="true" />
            </Link>
            <Link href="/settings/delete" className={buttonVariants("secondary")}>
              <span>{t("mailbox.delete")}</span>
              <ArrowRight className="h-4 w-4" aria-hidden="true" />
            </Link>
          </div>
          <Bullets
            items={[
              t("privacy.rightsSealed"),
              t("privacy.rightsErase"),
              t("privacy.rightsLimits"),
              facts
                ? facts.appealContact
                  ? t("privacy.rightsObjection", { contact: facts.appealContact })
                  : t("privacy.rightsObjectionFallback")
                : null,
              t("privacy.rightsAnonymous", brand),
              t("privacy.rightsProcess")
            ]}
          />
        </>
      )
    },
    {
      id: "privacy-review",
      titleKey: "privacy.reviewTitle",
      body: (
        <>
          <p>{t("privacy.reviewAutomatedIntro", brand)}</p>
          <Bullets
            items={[
              t("privacy.reviewAll"),
              t("privacy.reviewMinors"),
              t("privacy.reviewSensitive"),
              t("privacy.reviewHigh"),
              t("privacy.reviewFailsafe"),
              t("privacy.reviewTroubling")
            ]}
          />
          <SubHeading>{t("privacy.reviewAutomaticTitle")}</SubHeading>
          <Bullets
            items={[
              t("privacy.reviewBlocked"),
              t("privacy.reviewTrust"),
              t("privacy.reviewSpam"),
              t("privacy.reviewComments")
            ]}
          />
          <p>{t("privacy.reviewAppeal")}</p>
        </>
      )
    },
    {
      id: "privacy-operator",
      titleKey: "privacy.operatorTitle",
      body: (
        <>
          {facts ? (
            <FactList
              rows={[
                [t("privacy.operatorLabel"), facts.operatorName ?? notPublished],
                [t("privacy.officerLabel"), facts.officerName ?? notPublished],
                [t("privacy.contactLabel"), facts.contact ?? notPublished]
              ]}
            />
          ) : null}
          <p>{t("privacy.officerDesc")}</p>
        </>
      )
    },
    {
      id: "privacy-domestic-rep",
      titleKey: "privacy.domesticRepTitle",
      body: <p>{t("privacy.domesticRepBody", brand)}</p>
    },
    {
      id: "privacy-remedy",
      titleKey: "privacy.remedyTitle",
      body: (
        <>
          <p>{t("privacy.remedyBody")}</p>
          <Bullets items={[t("privacy.remedyKopico"), t("privacy.remedyKisa"), t("privacy.remedySpo"), t("privacy.remedyPolice")]} />
        </>
      )
    },
    {
      id: "privacy-fixed-video",
      titleKey: "privacy.fixedVideoTitle",
      body: <p>{t("privacy.fixedVideoBody", brand)}</p>
    },
    {
      id: "privacy-mobile-video",
      titleKey: "privacy.mobileVideoTitle",
      body: <p>{t("privacy.mobileVideoBody", brand)}</p>
    },
    {
      id: "privacy-voluntary",
      titleKey: "privacy.voluntaryTitle",
      body: (
        <Bullets
          items={[
            t("privacy.voluntaryOpenSource", brand),
            t("privacy.voluntaryReceiptSeal"),
            t("privacy.voluntarySelfService"),
            t("privacy.voluntaryNoAds")
          ]}
        />
      )
    },
    {
      id: "privacy-changes",
      titleKey: "privacy.changesTitle",
      body: (
        <>
          <p>{t("privacy.changesBody")}</p>
          {effectiveDate}
          <SubHeading>{t("privacy.changesStaffTitle")}</SubHeading>
          <p>{t("privacy.changesStaffLead")}</p>
          <Bullets items={[t("privacy.changesStaffSignIn"), t("privacy.changesStaffWrongCode"), t("privacy.changesStaffCookie")]} />
          <SubHeading>{t("privacy.changesListTitle")}</SubHeading>
          <p>{t("privacy.changesListLead")}</p>
          <Bullets
            items={[
              t("privacy.changesCookies"),
              t("privacy.changesAi"),
              overseasActive && factsRestated && t("privacy.changesCountry"),
              t("privacy.changesRefuse"),
              t("privacy.changesAutomatic"),
              t("privacy.changesTrust"),
              t("privacy.changesReport"),
              t("privacy.changesMinors"),
              t("privacy.changesSealedCopy"),
              t("privacy.changesQueue")
            ]}
          />
          {source ? (
            <>
              <p>{t("privacy.changesOlder")}</p>
              <a href={source} target="_blank" rel="noopener noreferrer" className={buttonVariants("secondary")}>
                {t("shell.sourceLink")}
              </a>
            </>
          ) : null}
        </>
      )
    }
  ];

  return (
    <div className="mx-auto max-w-3xl space-y-6 py-2">
      <header className="stationery-paper animate-entry p-6 sm:p-10">
        <Link
          href="/"
          className="mb-4 inline-flex min-h-[44px] items-center gap-1.5 text-xs font-medium text-muted-foreground transition-colors hover:text-foreground"
        >
          <ArrowLeft className="h-3.5 w-3.5" aria-hidden="true" />
          <span>{t("common.returnHome")}</span>
        </Link>
        <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-extrabold tracking-tight text-foreground sm:text-4xl">
          {t("privacy.title")}
        </h1>
        <p className="mt-3 text-sm leading-relaxed text-muted-foreground sm:text-base">{t("privacy.subtitle", brand)}</p>
        {effectiveDate ? <div className="mt-3">{effectiveDate}</div> : null}
        <p className="mt-5 rounded-xl border border-accent/25 bg-accent/5 p-4 text-sm leading-relaxed text-foreground">
          {t("privacy.aim", brand)}
        </p>
      </header>

      {/* "Loading" is not announced (it would only be noise); a failure is, with the way to try again. */}
      {!facts && !failed ? <p className="px-1 text-xs text-muted-foreground">{t("privacy.loading")}</p> : null}
      {failed || incomplete ? (
        <div
          role="alert"
          className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-amber-500/30 bg-amber-500/10 p-4 text-sm text-foreground"
        >
          <p className="leading-relaxed">{t("privacy.loadError")}</p>
          <button type="button" onClick={() => void refresh()} className={buttonVariants("secondary")}>
            <RotateCcw className="h-4 w-4" aria-hidden="true" />
            <span>{t("common.retry")}</span>
          </button>
        </div>
      ) : null}

      <nav aria-label={t("privacy.tocLabel")} className="stationery-paper animate-entry p-6 sm:p-8">
        <ol className="grid list-none gap-x-6 gap-y-0.5 text-sm sm:grid-cols-2">
          {sections.map((section) => (
            <li key={section.id}>
              <a
                href={`#${section.id}`}
                className="inline-flex min-h-[44px] items-center font-medium text-foreground underline-offset-4 transition-colors hover:text-accent hover:underline"
              >
                {t(section.titleKey)}
              </a>
            </li>
          ))}
        </ol>
      </nav>

      {sections.map((section) => (
        <PolicySection key={section.id} id={section.id} title={t(section.titleKey)}>
          {section.body}
        </PolicySection>
      ))}
    </div>
  );
}
