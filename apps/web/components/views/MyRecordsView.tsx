"use client";

import Link from "next/link";
import { ArrowLeft, ArrowRight, FileText, History, Lock, Mail, RotateCcw, Scale, ShieldCheck, Trash2 } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { isApiError } from "@/lib/api/client";
import { getMyRecords } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { MyOriginRecord, MyProvision, MySealedCopy } from "@/lib/api/types.gen";
import { isoDate } from "@/lib/dates";
import { useRequireUser } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import type { TranslationKey } from "@/lib/i18n/keys.gen";
import type { TranslateFn } from "@/lib/i18n/translator";
import { formatDateWithYear } from "@/lib/utils";

const TARGET_TYPE_KEYS = new Map<string, TranslationKey>([
  ["LETTER", "records.targetType.LETTER"],
  ["REPLY", "records.targetType.REPLY"],
  ["COMMENT", "records.targetType.COMMENT"]
]);

const CLIENT_KEYS = new Map<string, TranslationKey>([
  ["web", "records.client.web"],
  ["maui", "records.client.maui"],
  ["winui", "records.client.winui"],
  ["other", "records.client.other"]
]);

const OS_FAMILY_KEYS = new Map<string, TranslationKey>([
  ["android", "records.osFamily.android"],
  ["ios", "records.osFamily.ios"],
  ["windows", "records.osFamily.windows"],
  ["macos", "records.osFamily.macos"],
  ["linux", "records.osFamily.linux"],
  ["chromeos", "records.osFamily.chromeos"],
  ["other", "records.osFamily.other"]
]);

const TIER_KEYS = new Map<string, TranslationKey>([
  ["ORDINARY", "records.tier.ORDINARY"],
  ["TROUBLING", "records.tier.TROUBLING"]
]);

/** What a record was made for; a kind a newer server adds reads as the neutral "something you sent". */
export function recordTargetTypeKey(targetType: string | null | undefined): TranslationKey {
  return (targetType && TARGET_TYPE_KEYS.get(targetType)) || "records.targetTypeUnknown";
}

/** The client kind of a record; a kind a newer server adds reads as unknown. */
export function recordClientKey(client: string | null | undefined): TranslationKey {
  return (client && CLIENT_KEYS.get(client)) || "records.clientUnknown";
}

/** The OS family of a record: unknown when the server sent none, the neutral "other" for a family a newer server adds. */
export function recordOsFamilyKey(osFamily: string | null | undefined): TranslationKey {
  if (!osFamily) return "records.osFamilyUnknown";
  return OS_FAMILY_KEYS.get(osFamily) ?? "records.osFamily.other";
}

/** The retention tier of a record; a tier a newer server adds reads as unknown. */
export function recordTierKey(tier: string | null | undefined): TranslationKey {
  return (tier && TIER_KEYS.get(tier)) || "records.tierUnknown";
}

const PROVISION_BASIS_KEYS = new Map<string, TranslationKey>([
  ["WARRANT", "records.provisionBasis.WARRANT"],
  ["COURT_APPROVED_REQUEST", "records.provisionBasis.COURT_APPROVED_REQUEST"],
  ["COURT_ORDER", "records.provisionBasis.COURT_ORDER"],
  ["EMERGENCY", "records.provisionBasis.EMERGENCY"],
  ["SUBJECT_REQUEST", "records.provisionBasis.SUBJECT_REQUEST"]
]);

const PROVISION_ITEM_KEYS = new Map<string, TranslationKey>([
  ["ORIGIN", "records.provisionItemKind.ORIGIN"],
  ["TEXT", "records.provisionItemKind.TEXT"],
  ["SEALED_COPY", "records.provisionItemKind.SEALED_COPY"]
]);

/** The legal basis of a provision; a basis a newer server adds reads as the neutral "a request under the law". */
export function provisionBasisKey(basis: string | null | undefined): TranslationKey {
  return (basis && PROVISION_BASIS_KEYS.get(basis)) || "records.provisionBasisUnknown";
}

/** What of the person's was provided; a kind a newer server adds reads as the neutral "another record". */
export function provisionItemKindKey(kind: string | null | undefined): TranslationKey {
  return (kind && PROVISION_ITEM_KEYS.get(kind)) || "records.provisionItemKindUnknown";
}

const CARD = "rounded-2xl border border-border/85 bg-surface p-6 shadow-soft";

function CardHeading({ icon, children }: { icon: React.ReactNode; children: React.ReactNode }) {
  return (
    <div className="mb-4 flex items-center gap-2 border-b border-border/60 pb-3">
      {icon}
      <h2 className="text-base font-semibold tracking-tight text-foreground">{children}</h2>
    </div>
  );
}

/** A time in a sentence: the visible text is the sentence, `dateTime` the machine-readable value. */
function Dated({ value, children }: { value: string; children: React.ReactNode }) {
  return <time dateTime={isoDate(value)}>{children}</time>;
}

/**
 * `/settings/records` ("My records") — what hz-server keeps about this letterbox, read with `GET /session/records`:
 * the consent date, one record per letter, reply and passage comment the person sent (when, client kind, OS family,
 * retention tier, keep-until date; the network operator is not recorded), sealed copies of deleted letters and
 * provisions the person may be told about. Stored sealed records' contents (address, port, User-Agent, exact device model and OS, arrival address)
 * never reach the browser: the page only says that they are sealed and until when, and where to ask to see them,
 * while linking to `/diagnosis` for a live, unstored echo of what the current request carries. A suspended user can
 * open the page too (the server answers them), without the links into the letterbox.
 */
export function MyRecordsView() {
  const guard = useRequireUser({ allowSuspended: true });
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("records.title"));
  const ready = guard.status === "ready";
  const records = useApiQuery(ready ? "my-records" : null, (signal) => getMyRecords({ signal }), { auth: "user" });

  if (!ready || !guard.user) return <GuardFallback guard={guard} />;
  const suspended = guard.user.suspended;
  const backHref = suspended ? "/support-resources?suspended=1" : "/settings";
  const backLabel = suspended ? t("resources.title") : t("settings.title");

  if (records.error && !records.data) {
    return (
      <section role="alert" className="mx-auto max-w-xl rounded-3xl border border-border/80 bg-surface/90 p-8 text-center shadow-soft">
        <h1 ref={headingRef} tabIndex={-1} className="text-xl font-bold tracking-tight text-foreground">
          {t("records.title")}
        </h1>
        <p className="mt-2.5 text-sm leading-relaxed text-muted-foreground">
          {isApiError(records.error, "RATE_LIMITED") ? t("error.RATE_LIMITED") : t("records.loadError")}
        </p>
        <div className="mt-6 flex flex-wrap items-center justify-center gap-3">
          <button type="button" onClick={() => void records.refetch()} className={buttonVariants("primary")}>
            <RotateCcw className="h-4 w-4" aria-hidden="true" />
            <span>{t("records.retry")}</span>
          </button>
          <Link href={backHref} className={buttonVariants("secondary")}>
            {backLabel}
          </Link>
        </div>
      </section>
    );
  }
  if (!records.data) return <PageSkeleton label={t("records.loading")} />;

  const data = records.data;
  const origins = data.origins ?? [];
  const sealedCopies = data.sealedCopies ?? [];
  const provisions = data.provisions ?? [];
  const contact = data.contact?.trim() || "";
  const date = (value: string) => formatDateWithYear(value, locale);

  return (
    <section className="mx-auto max-w-2xl space-y-6 py-2">
      <div>
        <Link
          href={backHref}
          className="inline-flex min-h-[44px] items-center gap-1.5 text-sm font-semibold text-muted-foreground transition-colors hover:text-foreground"
        >
          <ArrowLeft className="h-4 w-4" aria-hidden="true" />
          <span>{backLabel}</span>
        </Link>
        <h1 ref={headingRef} tabIndex={-1} className="mt-1 text-3xl font-bold tracking-tight text-foreground">
          {t("records.title")}
        </h1>
        <p className="mt-1 text-sm leading-relaxed text-muted-foreground">{t("records.subtitle")}</p>
        <p className="mt-2 text-xs leading-relaxed text-muted-foreground">
          {t("records.retentionNote", {
            originMonths: String(data.originRetentionMonths),
            troublingMonths: String(data.troublingRetentionMonths)
          })}
        </p>
      </div>

      <div className={CARD}>
        <CardHeading icon={<ShieldCheck className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("records.consentTitle")}
        </CardHeading>
        {data.sensitiveConsentAt ? (
          <div className="space-y-1 text-sm leading-relaxed text-foreground">
            <p>
              <Dated value={data.sensitiveConsentAt}>{t("records.consentAt", { date: date(data.sensitiveConsentAt) })}</Dated>
            </p>
            {data.consentVersion ? (
              <p className="text-xs text-muted-foreground">{t("records.consentVersion", { version: data.consentVersion })}</p>
            ) : null}
          </div>
        ) : (
          <p className="text-sm leading-relaxed text-muted-foreground">{t("records.consentNone")}</p>
        )}
      </div>

      <div className={CARD}>
        <CardHeading icon={<History className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("records.originsTitle")}
        </CardHeading>
        <p className="text-sm leading-relaxed text-muted-foreground">{t("records.originsDesc")}</p>
        <div className="mt-3 space-y-1 rounded-xl border border-border/70 bg-muted/40 p-3 text-xs leading-relaxed text-muted-foreground">
          <p className="flex items-start gap-1.5 text-foreground">
            <Lock className="mt-0.5 h-3.5 w-3.5 shrink-0 text-accent" aria-hidden="true" />
            <span>{t("records.sealedItems")}</span>
          </p>
          <p>{t("records.sealedExplain")}</p>
          <div className="pt-1">
            <Link
              href="/diagnosis"
              className="inline-flex min-h-[44px] items-center gap-1 font-semibold text-accent underline-offset-4 hover:underline"
            >
              <span>{t("records.diagnosisLink")}</span>
              <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
            </Link>
          </div>
        </div>

        {origins.length === 0 ? (
          <p className="mt-4 rounded-xl border border-dashed border-border/80 p-4 text-center text-sm text-muted-foreground">
            {t("records.originsEmpty")}
          </p>
        ) : (
          <ul className="mt-4 space-y-3" aria-label={t("records.originsTitle")}>
            {origins.map((record) => (
              <OriginRecordItem key={record.id} record={record} date={date} t={t} linkLetter={!suspended} />
            ))}
          </ul>
        )}
        {data.originsTruncated ? (
          <p role="note" className="mt-4 text-xs leading-relaxed text-muted-foreground">
            {t("records.originsTruncated", { count: String(origins.length) })}
          </p>
        ) : null}
      </div>

      <div className={CARD}>
        <CardHeading icon={<Lock className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("records.sealedCopiesTitle")}
        </CardHeading>
        <p className="text-sm leading-relaxed text-muted-foreground">{t("records.sealedCopiesDesc")}</p>
        {sealedCopies.length === 0 ? (
          <p className="mt-4 rounded-xl border border-dashed border-border/80 p-4 text-center text-sm text-muted-foreground">
            {t("records.sealedCopiesEmpty")}
          </p>
        ) : (
          <ul className="mt-4 space-y-3" aria-label={t("records.sealedCopiesTitle")}>
            {sealedCopies.map((copy) => (
              <SealedCopyItem key={copy.id} copy={copy} date={date} t={t} />
            ))}
          </ul>
        )}
      </div>

      <div className={CARD}>
        <CardHeading icon={<Scale className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("records.provisionsTitle")}
        </CardHeading>
        {/* The same sentence whether or not anything exists that may not be shown yet. */}
        <p className="text-sm leading-relaxed text-muted-foreground">{t("records.provisionsNote")}</p>
        {provisions.length === 0 ? (
          <p className="mt-4 rounded-xl border border-dashed border-border/80 p-4 text-center text-sm text-muted-foreground">
            {t("records.provisionsEmpty")}
          </p>
        ) : (
          <ul className="mt-4 space-y-3" aria-label={t("records.provisionsTitle")}>
            {provisions.map((provision, index) => (
              <ProvisionItem key={`${provision.providedAt}-${index}`} provision={provision} date={date} t={t} />
            ))}
          </ul>
        )}
      </div>

      <div className={CARD}>
        <CardHeading icon={<Mail className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("records.contactTitle")}
        </CardHeading>
        <p className="text-sm leading-relaxed text-muted-foreground">{t("records.contactDesc")}</p>
        <p className="mt-3 break-words rounded-xl border border-border/70 bg-background/60 p-3 text-sm font-medium text-foreground">
          {contact ? t("records.contact", { contact }) : t("records.contactFallback")}
        </p>
        {contact ? null : (
          <Link
            href="/privacy"
            className="mt-2 inline-flex min-h-[44px] items-center gap-1 text-sm font-semibold text-accent underline-offset-4 hover:underline"
          >
            <span>{t("privacy.link")}</span>
            <ArrowRight className="h-4 w-4" aria-hidden="true" />
          </Link>
        )}
      </div>

      <div className={CARD}>
        <CardHeading icon={<Trash2 className="h-4.5 w-4.5 text-accent" aria-hidden="true" />}>
          {t("records.eraseTitle")}
        </CardHeading>
        <p className="text-sm leading-relaxed text-muted-foreground">{t("records.eraseDesc")}</p>
        <div className="mt-4 flex flex-wrap gap-3">
          {suspended ? null : (
            <Link href="/inbox" className={buttonVariants("secondary")}>
              <span>{t("records.eraseLink")}</span>
              <ArrowRight className="h-4 w-4" aria-hidden="true" />
            </Link>
          )}
          {/* Open to a suspended user too: hz-server deletes their letterbox as well. */}
          <Link href="/settings/delete" className={buttonVariants("secondary")}>
            <span>{t("mailbox.delete")}</span>
            <ArrowRight className="h-4 w-4" aria-hidden="true" />
          </Link>
        </div>
      </div>
    </section>
  );
}

function OriginRecordItem({
  record,
  date,
  t,
  linkLetter
}: {
  record: MyOriginRecord;
  date: (value: string) => string;
  t: TranslateFn;
  /** False for a suspended user, whom the letter pages turn away. */
  linkLetter: boolean;
}) {
  const troubling = record.tier === "TROUBLING";
  return (
    <li className="rounded-xl border border-border/70 bg-background/60 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/50 pb-2.5">
        <div className="flex flex-wrap items-center gap-1.5">
          <StatusBadge tone="neutral">{t(recordTargetTypeKey(record.targetType))}</StatusBadge>
          {troubling ? <StatusBadge tone="warning">{t(recordTierKey(record.tier))}</StatusBadge> : null}
          {record.letterId ? null : <StatusBadge tone="neutral">{t("records.targetDeleted")}</StatusBadge>}
        </div>
        <Dated value={record.collectedAt}>
          <span className="text-xs text-muted-foreground">{t("records.collectedAt", { date: date(record.collectedAt) })}</span>
        </Dated>
      </div>

      <ul className="mt-3 grid gap-x-6 gap-y-1 text-xs leading-relaxed text-foreground sm:grid-cols-2">
        <li>{t("records.clientLabel", { client: t(recordClientKey(record.client)) })}</li>
        <li>{t("records.osFamilyLabel", { os: t(recordOsFamilyKey(record.osFamily)) })}</li>
        <li>{t("records.tierLabel", { tier: t(recordTierKey(record.tier)) })}</li>
        <li>
          {record.keepUntil ? (
            <Dated value={record.keepUntil}>{t("records.keepUntil", { date: date(record.keepUntil) })}</Dated>
          ) : (
            t("records.keepUntilUnknown")
          )}
        </li>
        <li className="flex items-start gap-1.5">
          {record.sealed ? (
            <>
              <Lock className="mt-0.5 h-3.5 w-3.5 shrink-0 text-accent" aria-hidden="true" />
              <span>{record.keepUntil ? t("records.sealed", { date: date(record.keepUntil) }) : t("records.sealedItems")}</span>
            </>
          ) : (
            <span className="text-muted-foreground">{t("records.sealedNone")}</span>
          )}
        </li>
      </ul>

      <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-border/50 pt-2.5">
        <p className="break-all font-mono text-2xs text-muted-foreground select-all">{t("records.recordId", { id: record.id })}</p>
        {record.letterId && linkLetter ? (
          <Link
            href={`/letters/${encodeURIComponent(record.letterId)}`}
            className="inline-flex min-h-[44px] items-center gap-1 text-xs font-semibold text-accent hover:underline"
          >
            <FileText className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{t("records.openLetter")}</span>
          </Link>
        ) : null}
      </div>
    </li>
  );
}

function SealedCopyItem({ copy, date, t }: { copy: MySealedCopy; date: (value: string) => string; t: TranslateFn }) {
  return (
    <li className="rounded-xl border border-border/70 bg-background/60 p-4 text-xs leading-relaxed text-foreground">
      <p className="flex items-start gap-1.5">
        <Lock className="mt-0.5 h-3.5 w-3.5 shrink-0 text-accent" aria-hidden="true" />
        {copy.keepUntil ? (
          <span>{t("records.sealedCopyItem", { deletedAt: date(copy.deletedAt), date: date(copy.keepUntil) })}</span>
        ) : (
          <span>
            <Dated value={copy.deletedAt}>{date(copy.deletedAt)}</Dated>
            {" · "}
            {t("records.keepUntilUnknown")}
          </span>
        )}
      </p>
      <p className="mt-2 break-all font-mono text-2xs text-muted-foreground select-all">{t("records.recordId", { id: copy.id })}</p>
    </li>
  );
}

function ProvisionItem({ provision, date, t }: { provision: MyProvision; date: (value: string) => string; t: TranslateFn }) {
  // Each kind once, even when a newer server sends two kinds this build labels the same way.
  const items = [...new Set((provision.items ?? []).map((item) => t(provisionItemKindKey(item))))];
  return (
    <li className="rounded-xl border border-border/70 bg-background/60 p-4 text-xs leading-relaxed text-foreground">
      <p className="break-words font-medium">
        {t("records.provisionItem", {
          date: date(provision.providedAt),
          // Their own request went to nobody else: said in this page's language, as the note that asks to look for it is.
          authority: provision.basis === "SUBJECT_REQUEST" ? t("records.provisionSelf") : provision.authority,
          basis: t(provisionBasisKey(provision.basis))
        })}
      </p>
      {items.length > 0 ? (
        <p className="mt-1 break-words text-muted-foreground">{t("records.provisionItems", { items: items.join(", ") })}</p>
      ) : null}
    </li>
  );
}
