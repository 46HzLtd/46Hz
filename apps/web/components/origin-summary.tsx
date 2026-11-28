"use client";

import { StatusBadge } from "@/components/ui/status-badge";
import type { OriginSummary } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import type { TranslationKey } from "@/lib/i18n/keys.gen";
import { formatDate } from "@/lib/utils";

const CLIENT_KEYS = new Map<string, TranslationKey>([
  ["web", "admin.originClient.web"],
  ["maui", "admin.originClient.maui"],
  ["winui", "admin.originClient.winui"],
  ["other", "admin.originClient.other"]
]);

const OS_FAMILY_KEYS = new Map<string, TranslationKey>([
  ["android", "admin.originOsFamily.android"],
  ["ios", "admin.originOsFamily.ios"],
  ["windows", "admin.originOsFamily.windows"],
  ["macos", "admin.originOsFamily.macos"],
  ["linux", "admin.originOsFamily.linux"],
  ["chromeos", "admin.originOsFamily.chromeos"],
  ["other", "admin.originOsFamily.other"]
]);

const SEAL_KEYS = new Map<string, TranslationKey>([
  ["SEALED", "admin.originSeal.SEALED"],
  ["NO_KEY", "admin.originSeal.NO_KEY"],
  ["NO_ADDRESS", "admin.originSeal.NO_ADDRESS"],
  ["FAILED", "admin.originSeal.FAILED"]
]);

const TIER_KEYS = new Map<string, TranslationKey>([
  ["ORDINARY", "admin.originTier.ORDINARY"],
  ["TROUBLING", "admin.originTier.TROUBLING"]
]);

const TROUBLING_REASON_KEYS = new Map<string, TranslationKey>([
  ["AUTHOR_SUSPENDED", "admin.originTroublingReason.AUTHOR_SUSPENDED"],
  ["LETTER_CONFIRMED_BLOCKED", "admin.originTroublingReason.LETTER_CONFIRMED_BLOCKED"],
  ["LETTER_CONFIRMED_HIGH_RISK", "admin.originTroublingReason.LETTER_CONFIRMED_HIGH_RISK"],
  ["LETTER_HIGH_RISK", "admin.originTroublingReason.LETTER_HIGH_RISK"],
  ["LETTER_REJECTED", "admin.originTroublingReason.LETTER_REJECTED"],
  ["LETTER_RISK_OVERRIDDEN", "admin.originTroublingReason.LETTER_RISK_OVERRIDDEN"],
  ["REPLY_REJECTED", "admin.originTroublingReason.REPLY_REJECTED"],
  ["REPLY_REPORTED", "admin.originTroublingReason.REPLY_REPORTED"],
  ["REPLY_SUBMITTED_BLOCKED", "admin.originTroublingReason.REPLY_SUBMITTED_BLOCKED"],
  ["REPLY_SUBMITTED_HIGH_RISK", "admin.originTroublingReason.REPLY_SUBMITTED_HIGH_RISK"]
]);

/** Maps a server `OriginTier` wire value onto a locale key; newer unknown values get `"status.unrecognized"`. */
export function originTierKey(tier: string | null | undefined): TranslationKey {
  return tier ? (TIER_KEYS.get(tier) ?? "status.unrecognized") : "status.unrecognized";
}

/** Maps a non-PII troubling escalation code onto a locale key; unknown codes fall back to policy copy. */
export function troublingReasonKey(reason: string | null | undefined): TranslationKey {
  if (!reason) return "admin.originTroublingReasonUnknown";
  return TROUBLING_REASON_KEYS.get(reason) ?? "admin.originTroublingReasonUnknown";
}

/**
 * The label of the OS family in an origin summary: unknown when the server sent none (`null`, or an older server that
 * has no such field), and the neutral "other" for a family a newer server adds.
 */
function osFamilyKey(osFamily: string | null | undefined): TranslationKey {
  if (!osFamily) return "admin.originOsFamilyUnknown";
  return OS_FAMILY_KEYS.get(osFamily) ?? "admin.originOsFamily.other";
}

/**
 * What staff may see of an origin record: when it was collected, from which client kind, the family of the OS the
 * client reported, whether it was sealed, and any retention tier metadata. The network origin itself, and the exact
 * device model and OS, are sealed to the representative's key and never reach the browser; the network operator (ASN)
 * is not recorded at all. Values a newer server adds get a neutral label.
 */
export function OriginSummaryText({
  origin,
  showKeepUntil = true
}: {
  origin: OriginSummary | null | undefined;
  showKeepUntil?: boolean;
}) {
  const { t, locale } = useI18n();
  if (!origin) return <>{t("admin.noOrigin")}</>;
  return (
    <>
      {origin.tier ? (
        <>
          <StatusBadge tone={origin.tier === "TROUBLING" ? "warning" : "neutral"} className="mr-1 align-middle">
            {t(originTierKey(origin.tier))}
          </StatusBadge>{" "}
        </>
      ) : null}
      <time dateTime={origin.collectedAt}>{formatDate(origin.collectedAt, locale)}</time>
      {" · "}
      {t(CLIENT_KEYS.get(origin.client) ?? "admin.originClient.other")}
      {" · "}
      <span title={t("admin.originDeviceHint")}>{t(osFamilyKey(origin.osFamily))}</span>
      {" · "}
      {t(SEAL_KEYS.get(origin.sealState) ?? "admin.originSealUnknown")}
      {showKeepUntil && origin.keepUntil ? (
        <>
          {" · "}
          <time dateTime={origin.keepUntil}>
            {t("admin.originKeepUntil", { date: formatDate(origin.keepUntil, locale) })}
          </time>
        </>
      ) : null}
      {origin.troublingSince ? (
        <>
          {" · "}
          <span>
            {t("admin.originTroublingSince")}{" "}
            <time dateTime={origin.troublingSince}>{formatDate(origin.troublingSince, locale)}</time>
          </span>
        </>
      ) : null}
      {origin.troublingReason ? (
        <>
          {" · "}
          <span>{t(troublingReasonKey(origin.troublingReason))}</span>
        </>
      ) : null}
    </>
  );
}
