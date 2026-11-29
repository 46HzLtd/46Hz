// Build-time defaults (generated from the root settings.toml by `node shared/scripts/sync-contracts.ts`).
// They are rendered until GET /api/v1/config/public answers; the server's live settings always win.
//
// The brand is the one part a build may state for itself. The pages are prerendered, so their title, description and
// the name in the header come from the build: a service that runs under its own name sets NEXT_PUBLIC_HZ_BRAND_NAME,
// NEXT_PUBLIC_HZ_BRAND_TITLE and NEXT_PUBLIC_HZ_BRAND_TAGLINE when it builds, and its pages never show the software's
// own name while the live settings load. NEXT_PUBLIC_HZ_BRAND_READING is the name's Korean reading. Unset or empty:
// the generated defaults (no reading).
import { BUILD_DEFAULTS as GENERATED_DEFAULTS, type BuildDefaults } from "./defaults.gen";

export type { BuildDefaults, BuildLocale, BuildTheme } from "./defaults.gen";

const stated = (value: string | undefined): string | undefined => {
  const trimmed = value?.trim();
  return trimmed ? trimmed : undefined;
};

export const BUILD_DEFAULTS: BuildDefaults = {
  ...GENERATED_DEFAULTS,
  brand: {
    name: stated(process.env.NEXT_PUBLIC_HZ_BRAND_NAME) ?? GENERATED_DEFAULTS.brand.name,
    title: stated(process.env.NEXT_PUBLIC_HZ_BRAND_TITLE) ?? GENERATED_DEFAULTS.brand.title,
    tagline: stated(process.env.NEXT_PUBLIC_HZ_BRAND_TAGLINE) ?? GENERATED_DEFAULTS.brand.tagline
  }
};

/** How the build's brand name is read in Korean (`""` when the build states none). */
export const BUILD_BRAND_READING: string = stated(process.env.NEXT_PUBLIC_HZ_BRAND_READING) ?? "";
