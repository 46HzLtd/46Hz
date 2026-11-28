import type { OnboardAgeRange } from "@/lib/api/types.gen";
import type { TranslationKey } from "@/lib/i18n/keys.gen";

/** Locale keys for the age range choices shown during onboarding and on the diagnosis profile card. */
export const AGE_LABEL_KEYS: Record<OnboardAgeRange, TranslationKey> = {
  UNDER_14: "age.under14",
  UNDER_18: "age.under18",
  ADULT: "age.adult"
};

/** Label key for a stored profile age band, falling back to `age.unknown` for unrecognized values. */
export function ageLabelKey(ageRange: string | null | undefined): TranslationKey {
  if (ageRange === "UNDER_14" || ageRange === "UNDER_18" || ageRange === "ADULT") {
    return AGE_LABEL_KEYS[ageRange];
  }
  return "age.unknown";
}
