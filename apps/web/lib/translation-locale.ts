/**
 * Lightweight script-based locale detection mirroring `hz_core::text::detect_text_locale`.
 * Used strictly as a UI hint (whether to offer an on-demand "Translate" button and which
 * BCP 47 `lang` attribute to attach to multilingual blocks); the server remains authoritative.
 */

export const SUPPORTED_TRANSLATION_LOCALES = ["ko_KR", "en_US", "zh_CN"] as const;
export type SupportedTranslationLocale = (typeof SUPPORTED_TRANSLATION_LOCALES)[number];

const REDACTION_TOKEN_RE = /\[[^\[\]\r\n]{1,32}\]/g;

function isHangul(code: number): boolean {
  return (
    (code >= 0xac00 && code <= 0xd7a3) ||
    (code >= 0x1100 && code <= 0x11ff) ||
    (code >= 0x3130 && code <= 0x318f)
  );
}

function isHan(code: number): boolean {
  return (
    (code >= 0x4e00 && code <= 0x9fff) ||
    (code >= 0x3400 && code <= 0x4dbf) ||
    (code >= 0xf900 && code <= 0xfaff)
  );
}

function isKana(code: number): boolean {
  return (code >= 0x3040 && code <= 0x309f) || (code >= 0x30a0 && code <= 0x30ff);
}

function isLatinLetter(code: number): boolean {
  return (
    (code >= 0x0041 && code <= 0x005a) ||
    (code >= 0x0061 && code <= 0x007a) ||
    (code >= 0x00c0 && code <= 0x024f)
  );
}

/**
 * Infers the primary script locale of `text` after stripping `[...]` PII redaction tokens
 * (so Korean tokens such as `[이름]` inside an English letter never misclassify it).
 */
export function detectTextLocale(text: string): string | null {
  const cleaned = text.replace(REDACTION_TOKEN_RE, " ");
  let hangul = 0;
  let han = 0;
  let kana = 0;
  let latin = 0;

  for (const ch of cleaned) {
    const code = ch.codePointAt(0);
    if (code === undefined) continue;
    if (isHangul(code)) hangul += 1;
    else if (isKana(code)) kana += 1;
    else if (isHan(code)) han += 1;
    else if (isLatinLetter(code)) latin += 1;
  }

  const total = hangul + han + kana + latin;
  if (total === 0) return null;

  if (hangul >= 4 || (hangul > 0 && hangul >= latin && hangul >= han && hangul >= kana)) {
    return "ko_KR";
  }
  if (kana >= 3 && kana >= hangul) {
    return "ja_JP";
  }
  if (han >= 3 && hangul === 0 && kana === 0) {
    return "zh_CN";
  }
  if (latin >= 4 && hangul === 0 && han === 0 && kana === 0) {
    return "en_US";
  }

  if (total < 3) return null;
  if (hangul >= han && hangul >= latin && hangul >= kana && hangul > 0) return "ko_KR";
  if (kana >= han && kana >= latin && kana > 0) return "ja_JP";
  if (han >= latin && han > 0) return "zh_CN";
  if (latin > 0) return "en_US";
  return null;
}

/** True when `locale` is one of the supported target locales (`ko_KR`, `en_US`, `zh_CN`). */
export function isSupportedTranslationLocale(locale: string | null | undefined): locale is SupportedTranslationLocale {
  return locale === "ko_KR" || locale === "en_US" || locale === "zh_CN";
}

/**
 * Whether `text` appears to be written in a language other than `targetLocale` and would
 * benefit from an on-demand translation button.
 */
export function needsTranslationClient(text: string, targetLocale: string): boolean {
  if (!isSupportedTranslationLocale(targetLocale)) return false;
  if (text.trim().length === 0) return false;
  const detected = detectTextLocale(text);
  if (!detected) return false;
  return detected !== targetLocale;
}

/** Maps a 46Hz locale code to its BCP 47 `lang` attribute value. */
export function toBcp47(locale: string | null | undefined): string | undefined {
  switch (locale) {
    case "ko_KR":
      return "ko";
    case "en_US":
      return "en";
    case "zh_CN":
      return "zh-Hans";
    case "ja_JP":
      return "ja";
    default:
      return undefined;
  }
}

/** Localized display name for a known locale code, or `null` when unknown. */
export function translationLanguageLabel(
  locale: string | null | undefined,
  t: (key: string, values?: Record<string, string>) => string
): string | null {
  if (isSupportedTranslationLocale(locale)) {
    return t(`translation.language.${locale}`);
  }
  return null;
}
