// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/"
}));
vi.mock("@/lib/api/endpoints", () => ({
  getPublicConfig: vi.fn()
}));

import { OperatorTrustCard } from "@/components/operator-trust-card";
import { getPublicConfig } from "@/lib/api/endpoints";
import type { PublicConfig } from "@/lib/api/types.gen";
import { BUILD_CONFIG, ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let turn = 0; turn < 3; turn++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

async function render(
  node: React.ReactNode,
  { locale = "ko_KR", liveConfig }: { locale?: StandardLocale; liveConfig?: PublicConfig } = {}
) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  if (liveConfig) vi.mocked(getPublicConfig).mockResolvedValue(liveConfig);
  const tree = <I18nProvider locale={locale}>{node}</I18nProvider>;
  await act(async () => {
    root?.render(liveConfig ? <ConfigProvider>{tree}</ConfigProvider> : tree);
  });
  await settle();
}

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

const UNFILLED = /\{[A-Za-z0-9_]+\}/;

describe("OperatorTrustCard", () => {
  // Runs before any ConfigProvider call caches a live response.
  it("renders a clean fallback with the brand name and no unfilled placeholders before /config/public loads", async () => {
    for (const locale of locales) {
      await render(<OperatorTrustCard variant="section" />, { locale });
      const text = container.textContent ?? "";
      expect(text, locale).toContain(translate(locale, "trust.title"));
      expect(text, locale).toContain(
        translate(locale, "trust.operatorFallback", { brand: BUILD_CONFIG.brand.name })
      );
      expect(text, locale).toContain(translate(locale, "trust.pointAuditBody"));
      expect(text, locale).not.toMatch(UNFILLED);
      const link = container.querySelector('a[href="/privacy#privacy-operator"]');
      expect(link?.textContent, locale).toContain(translate(locale, "trust.privacyLink"));
      act(() => root?.unmount());
      container.remove();
    }
  });

  it("renders a compact collapsible <details> disclosure closed by default for writing screens", async () => {
    await render(<OperatorTrustCard variant="compact" />, { locale: "ko_KR" });
    const details = container.querySelector('[data-testid="operator-trust-disclosure"]') as HTMLDetailsElement | null;
    expect(details).not.toBeNull();
    expect(details?.open).toBe(false);
    expect(details?.querySelector("summary")?.textContent).toContain(translate("ko_KR", "trust.compactSummary"));
  });

  it("publishes live operator/officer/contact facts and staff log retention months from /config/public", async () => {
    const liveConfig = {
      counselorPool: true,
      privacy: {
        originRetentionMonths: 3,
        staffAccessLogRetentionMonths: 36,
        operatorName: "Example Community Corp.",
        officerName: "Alex Kim",
        contact: "privacy@example.test"
      }
    } as unknown as PublicConfig;

    await render(<OperatorTrustCard variant="section" />, { locale: "en_US", liveConfig });
    const facts = container.querySelector('[data-testid="operator-trust-facts"]');
    expect(facts?.textContent).toContain("Example Community Corp.");
    expect(facts?.textContent).toContain("Alex Kim");
    expect(facts?.textContent).toContain("privacy@example.test");
    expect(container.textContent).toContain(
      translate("en_US", "trust.pointAuditBodyWithMonths", { months: "36" })
    );
    expect(container.textContent).toContain(translate("en_US", "trust.pointMinorsTitle"));
    expect(container.textContent).not.toMatch(UNFILLED);
  });

  it("omits the counselor-pool point when a server disables counselorPool", async () => {
    const liveConfig = {
      counselorPool: false,
      privacy: { originRetentionMonths: 3 }
    } as unknown as PublicConfig;

    await render(<OperatorTrustCard variant="section" />, { locale: "en_US", liveConfig });
    expect(container.textContent).not.toContain(translate("en_US", "trust.pointMinorsTitle"));
    expect(container.textContent).toContain(translate("en_US", "trust.pointWhoTitle"));
  });
});
