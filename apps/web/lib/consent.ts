// The separate consent to the processing of sensitive information asked at onboarding (compliance P10).
import type { PublicConfig } from "@/lib/api/types.gen";
import { DEBUG_LOCALE, defaultLocale } from "@/lib/i18n/config";
import { translate } from "@/lib/i18n/translator";
import type { Locale } from "@/lib/i18n/types";
import { normalizePathname } from "@/lib/routing";

/** The locale key that names the version of the consent wording in a bundle (the same value in every locale). */
export const CONSENT_VERSION_KEY = "onboarding.consentVersion";

/**
 * The version of the consent wording shown in `locale`, sent as `consentVersion` and stored with the consent time.
 * The admin-only `debug` locale renders keys, so it reads the default locale's bundle.
 */
export function consentVersion(locale: Locale): string {
  return translate(locale === DEBUG_LOCALE ? defaultLocale : locale, CONSENT_VERSION_KEY);
}

/** The points of `consent.changes`, one per line: what the wording asked for changed from the ones before it. */
export const consentChanges = (text: string): string[] =>
  text
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);

/** `{originMonths}` and `{troublingMonths}` of `onboarding.consentRetention`. */
export type ConsentRetention = { originMonths: string; troublingMonths: string };

/**
 * The retention months the consent states, or null until `GET /config/public` answered with both. The consent names
 * what the server really does, so it is never filled from a build default: without the live months no consent can be
 * given.
 */
export function consentRetention(publicConfig: PublicConfig | null | undefined): ConsentRetention | null {
  const months = (value: unknown): string | null =>
    typeof value === "number" && Number.isInteger(value) && value > 0 ? String(value) : null;
  const originMonths = months(publicConfig?.privacy?.originRetentionMonths);
  const troublingMonths = months(publicConfig?.privacy?.troublingRetentionMonths);
  return originMonths && troublingMonths ? { originMonths, troublingMonths } : null;
}

export const CONSENT_PATH = "/settings/consent";

/** Where to go on after the consent: only the two places it interrupts (`?next=`), never an address from outside. */
export function consentNextPath(next: string | null): string | null {
  const path = next === null ? "" : normalizePathname(next);
  return /^\/(write|reply\/[A-Za-z0-9_-]{1,64})$/.test(path) ? path : null;
}

/** Pages where something may be typed already: the way to the consent opens beside them, so that nothing is lost. */
export const mayHoldDraft = (pathname: string | null): boolean =>
  /^\/(write|reply|letters)(\/|$)/.test(normalizePathname(pathname));
