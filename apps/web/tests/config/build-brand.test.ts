// The brand a build states for itself (lib/config/defaults.ts): the prerendered pages carry it, so a service that runs
// under its own name never shows the software's name while the live settings load.
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PublicConfig } from "@/lib/api/types.gen";

afterEach(() => {
  vi.unstubAllEnvs();
  vi.resetModules();
});

describe("build brand", () => {
  it("is the generated default when the build states none", async () => {
    vi.resetModules();
    for (const name of ["NAME", "TITLE", "TAGLINE", "READING"]) vi.stubEnv(`NEXT_PUBLIC_HZ_BRAND_${name}`, "   ");
    const stated = await import("@/lib/config/defaults");
    const generated = await import("@/lib/config/defaults.gen");
    expect(stated.BUILD_DEFAULTS).toEqual(generated.BUILD_DEFAULTS);
    expect(stated.BUILD_BRAND_READING).toBe("");
  });

  it("takes the name, title, tagline and Korean reading the build states, and nothing else", async () => {
    vi.resetModules();
    vi.stubEnv("NEXT_PUBLIC_HZ_BRAND_NAME", " Maeum ");
    vi.stubEnv("NEXT_PUBLIC_HZ_BRAND_TITLE", "Maeum letters");
    vi.stubEnv("NEXT_PUBLIC_HZ_BRAND_TAGLINE", "");
    vi.stubEnv("NEXT_PUBLIC_HZ_BRAND_READING", "마음");
    const stated = await import("@/lib/config/defaults");
    const generated = await import("@/lib/config/defaults.gen");
    expect(stated.BUILD_DEFAULTS.brand).toEqual({
      name: "Maeum",
      title: "Maeum letters",
      tagline: generated.BUILD_DEFAULTS.brand.tagline
    });
    expect(stated.BUILD_BRAND_READING).toBe("마음");
    expect({ ...stated.BUILD_DEFAULTS, brand: undefined }).toEqual({ ...generated.BUILD_DEFAULTS, brand: undefined });

    const { BUILD_CONFIG, toEffectiveConfig } = await import("@/lib/config/provider");
    expect(BUILD_CONFIG.brand.reading).toBe("마음");
    const live = (brand: Record<string, unknown>) => toEffectiveConfig({ brand } as unknown as PublicConfig).brand;
    // A server that states no reading for the same name (an older one, say) keeps the build's.
    expect(live({ name: "Maeum" }).reading).toBe("마음");
    // The live reading wins, and the build's never follows another name.
    expect(live({ name: "Maeum", reading: "마 음" }).reading).toBe("마 음");
    expect(live({ name: "Other" }).reading).toBe("");
  });
});
