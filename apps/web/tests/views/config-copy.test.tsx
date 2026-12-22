// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const navigation = vi.hoisted(() => ({ pathname: "/" }));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => navigation.pathname
}));
vi.mock("@/lib/api/endpoints", () => ({
  expandResonance: vi.fn(),
  getPublicConfig: vi.fn(),
  updatePreferences: vi.fn(() => Promise.resolve({}))
}));
const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: null,
  isSysAdmin: false,
  localeOptions: [{ value: "en_US", label: "English" }],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AppShell } from "@/components/app-shell";
import { LetterCard } from "@/components/letter-card";
import { ResonanceMeter } from "@/components/resonance-meter";
import { HomeView } from "@/components/views/HomeView";
import { getPublicConfig } from "@/lib/api/endpoints";
import type { PublicConfig } from "@/lib/api/types.gen";
import { BUILD_CONFIG, ConfigProvider, configReplacements } from "@/lib/config/provider";
import { I18nProvider, createTranslator } from "@/lib/i18n";

const t = createTranslator("en_US");

/** Caps, lease and origin retention unlike the factory 7 → 15, 15 minutes and 3 months, as an administrator may set them. */
const LIVE = {
  resonance: { defaultMaxReplies: 5, expandedMaxReplies: 9, harmonicLabels: [] },
  claiming: { leaseDurationMinutes: 11 },
  privacy: { originRetentionMonths: 6 }
} as unknown as PublicConfig;
const LIVE_VALUES = { defaultMaxReplies: "5", expandedMaxReplies: "9", leaseDurationMinutes: "11", originRetentionMonths: "6" };

let root: Root | undefined;
let container: HTMLDivElement;

/**
 * Renders under the en_US translator; `live` wraps it in a ConfigProvider that loads `config` (LIVE unless given; else
 * the build defaults).
 */
async function render(node: React.ReactNode, { live = false, config = LIVE }: { live?: boolean; config?: PublicConfig } = {}) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  if (live) vi.mocked(getPublicConfig).mockResolvedValue(config);
  const tree = <I18nProvider locale="en_US">{node}</I18nProvider>;
  await act(async () => {
    root?.render(live ? <ConfigProvider>{tree}</ConfigProvider> : tree);
  });
  await act(async () => {
    await Promise.resolve();
  });
  return container.textContent ?? "";
}

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
  navigation.pathname = "/";
});

const UNFILLED = /\{[A-Za-z0-9_]+\}/;

describe("home page", () => {
  const KEYS = ["home.pillar1Desc", "home.pillar2Title", "home.pillar2Desc", "home.pillar3Desc", "home.step4Desc"];

  it("states the caps, the lease and the origin retention from the build defaults until /config/public answers", async () => {
    const text = await render(<HomeView />);
    for (const key of KEYS) expect(text).toContain(t(key, configReplacements(BUILD_CONFIG)));
    expect(text).not.toMatch(UNFILLED);
  });

  it("speaks under the build's brand name, then under the live one, and never shows a name written into the text", async () => {
    const before = await render(<HomeView />);
    expect(before).toContain(t("home.crisisDesc", { brand: BUILD_CONFIG.brand.name }));
    expect(before).toContain(`${BUILD_CONFIG.brand.name} is not a medical service`);
    act(() => root?.unmount());
    container.remove();

    const config = {
      ...LIVE,
      brand: { name: "Maeum", title: "Maeum", tagline: "t", version: "1.0.0", reading: "마음" }
    } as unknown as PublicConfig;
    const text = await render(<HomeView />, { live: true, config });
    expect(text).toContain("Maeum is not a medical service");
    // The Korean reading belongs to Korean pages; this one is in English.
    expect(text).not.toContain("마음");
    expect(text).not.toMatch(UNFILLED);
  });

  it("then from /config/public", async () => {
    const text = await render(<HomeView />, { live: true });
    expect(getPublicConfig).toHaveBeenCalledTimes(1);
    for (const key of KEYS) expect(text).toContain(t(key, LIVE_VALUES));
    // The pillar title says what the cap does; its description states the live cap.
    expect(text).toContain("No flood of replies");
    expect(text).toContain("Replies to each letter are capped at 5 by default");
    expect(text).toContain("no one else can take it during a quiet 11-minute hold");
    // The privacy pillar states the live origin retention.
    expect(text).toContain("are normally deleted after 6 months");
    expect(text).not.toMatch(UNFILLED);
  });
});

describe("app shell footer", () => {
  it("says who writes and reads the replies and states the live default cap", async () => {
    const text = await render(<AppShell>page</AppShell>, { live: true });
    expect(text).toContain(t("shell.footerDesc", LIVE_VALUES));
    expect(text).toContain("staff read every letter and every reply first");
    expect(text).toContain("Replies to each letter are capped at 5 by default");
    expect(text).not.toMatch(UNFILLED);
  });

  it("links the privacy policy from every page", async () => {
    await render(<AppShell>page</AppShell>);
    const link = container.querySelector('footer a[href="/privacy"]');
    expect(link?.textContent).toBe(t("privacy.link"));
    // Set apart from the other footer links (bold, in the text colour), as Korean law asks of the policy link.
    expect(link?.className).toContain("font-bold");
  });

  it("links connection diagnosis from the footer without bold styling", async () => {
    await render(<AppShell>page</AppShell>);
    const link = container.querySelector('footer a[href="/diagnosis"]');
    expect(link?.textContent).toBe(t("shell.diagnosisLink"));
    expect(link?.className).not.toContain("font-bold");
  });

  it("places a round EXIT link immediately to the left of the language picker in the header", async () => {
    await render(<AppShell>page</AppShell>);
    const exitLink = container.querySelector('header [data-testid="header-exit-link"]') as HTMLAnchorElement | null;
    const langButton = container.querySelector(`header button[aria-label="${t("language.label")}"]`) as HTMLButtonElement | null;
    expect(exitLink).not.toBeNull();
    expect(langButton).not.toBeNull();
    expect(exitLink?.getAttribute("href")).toBe("/support-resources");
    // Same accessible name as the footer link pointing to /support-resources.
    expect(exitLink?.getAttribute("aria-label")).toBe(t("shell.crisisLink"));
    expect(exitLink?.className).toContain("rounded-full");
    expect(exitLink?.className).toContain("min-h-[44px]");
    expect(exitLink?.className).toContain("min-w-[44px]");
    expect(exitLink?.querySelector("svg")).not.toBeNull();
    expect(exitLink?.getAttribute("aria-current")).toBeNull();
    // Appears directly before the language button in DOM order.
    expect(exitLink!.compareDocumentPosition(langButton!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    act(() => root?.unmount());
    container.remove();
    navigation.pathname = "/support-resources";
    await render(<AppShell>page</AppShell>);
    const activeExitLink = container.querySelector('header [data-testid="header-exit-link"]');
    expect(activeExitLink?.getAttribute("aria-current")).toBe("page");
  });

  const withCommit = (commit: unknown) =>
    ({ ...LIVE, brand: { name: "Zetin", title: "Zetin", tagline: "t", version: "1.0.0", commit } }) as unknown as PublicConfig;
  const versionLine = () => container.querySelector('[data-testid="home-running-version"]');

  it("places the running commit inline at the end of the footer link row next to the source link on the home page", async () => {
    await render(<AppShell>page</AppShell>, {
      live: true,
      config: {
        ...LIVE,
        brand: {
          name: "Zetin",
          title: "Zetin",
          tagline: "t",
          version: "1.0.0",
          commit: "211b085",
          sourceUrl: "https://github.com/46HzLtd/46Hz/tree/211b085"
        }
      } as unknown as PublicConfig
    });
    const version = versionLine();
    const source = sourceLink();
    expect(version?.textContent).toBe(t("home.runningVersion", { commit: "211b085" }));
    expect(version?.textContent).toBe("Version 211b085 in service");
    expect(source).not.toBeNull();
    // Same inline flex container as the source link, right at the end of the footer row.
    expect(version?.parentElement).toBe(source?.parentElement);
    expect(version?.parentElement?.lastElementChild).toBe(version);
  });

  it("prefers the 4-part build version (v<major>.<minor>.<patch>.<n>) with the commit as tooltip", async () => {
    await render(<AppShell>page</AppShell>, {
      live: true,
      config: {
        ...LIVE,
        brand: {
          name: "Zetin",
          title: "Zetin",
          tagline: "t",
          version: "1.2.0.3",
          commit: "64f0ccd",
          sourceUrl: "https://github.com/46HzLtd/46Hz/tree/64f0ccd"
        }
      } as unknown as PublicConfig
    });
    const version = versionLine();
    expect(version?.textContent).toBe("Version v1.2.0.3 in service");
    expect(version?.getAttribute("title")).toBe("64f0ccd");
  });

  it("states the version on the home page only", async () => {
    navigation.pathname = "/inbox";
    await render(<AppShell>page</AppShell>, { live: true, config: withCommit("211b085") });
    expect(versionLine()).toBeNull();
  });

  it("states no version before /config/public answers", async () => {
    await render(<AppShell>page</AppShell>);
    expect(versionLine()).toBeNull();
  });

  it.each([undefined, null, "", "211B085", "211b08", "211b0855", "<b>211b085</b>", 211085])(
    "states no version for the commit %j",
    async (commit) => {
      await render(<AppShell>page</AppShell>, { live: true, config: withCommit(commit) });
      expect(versionLine()).toBeNull();
    }
  );

  const withSource = (sourceUrl: unknown) =>
    ({ ...LIVE, brand: { name: "Zetin", title: "Zetin", tagline: "t", version: "1.0.0", sourceUrl } }) as unknown as PublicConfig;
  const sourceLink = () => container.querySelector('[data-testid="footer-source-link"]');

  it("links the source of the running version from the footer of every page", async () => {
    navigation.pathname = "/inbox";
    await render(<AppShell>page</AppShell>, { live: true, config: withSource("https://github.com/46HzLtd/46Hz/tree/211b085") });
    expect(sourceLink()?.textContent).toBe(t("shell.sourceLink"));
    expect(sourceLink()?.getAttribute("href")).toBe("https://github.com/46HzLtd/46Hz/tree/211b085");
    expect(sourceLink()?.getAttribute("rel")).toBe("noopener noreferrer");
    // A touch target like the other footer links.
    expect(sourceLink()?.className).toContain("min-h-[44px]");
  });

  it.each([undefined, null, "", "http://example.org/source", "javascript:alert(1)", "not a url"])(
    "offers no source link for the address %j",
    async (address) => {
      await render(<AppShell>page</AppShell>, { live: true, config: withSource(address) });
      expect(sourceLink()).toBeNull();
    }
  );

  it("offers no source link before /config/public answers", async () => {
    await render(<AppShell>page</AppShell>);
    expect(sourceLink()).toBeNull();
  });
});

describe("resonance meter", () => {
  it("states this letter's cap and the live expanded cap before an expansion", async () => {
    const text = await render(<ResonanceMeter current={2} max={5} letterId="l1" isAuthor t={t} />, { live: true });
    const values = { ...LIVE_VALUES, max: "5" };
    for (const key of ["resonance.capBadge", "resonance.defaultDesc", "resonance.expandNote", "resonance.expandButton"]) {
      expect(text).toContain(t(key, values));
    }
    // The policy line takes the live default cap.
    expect(text).toContain(t("resonance.schumannNote", values));
    expect(text).toContain("each letter receives up to 5 by default");
    expect(text).toContain("Raise to 9 replies");
    expect(text).not.toMatch(UNFILLED);
  });

  it("states this letter's cap once expanded", async () => {
    const text = await render(<ResonanceMeter current={2} max={9} letterId="l1" t={t} />, { live: true });
    expect(text).toContain(t("resonance.expandedBadge", { max: "9" }));
    expect(text).toContain(t("resonance.expandedDesc", { max: "9" }));
    expect(text).toContain("chose to receive up to 9 replies");
    expect(text).not.toMatch(UNFILLED);
  });
});

describe("letter card", () => {
  const letter = {
    id: "l1",
    processedText: "A letter.",
    emotionTags: [],
    situationTags: [],
    desiredReplyType: "COMFORT",
    riskLevel: "NORMAL",
    status: "APPROVED",
    createdAt: "2026-11-05T00:00:00Z"
  } as const;

  it("badges the letter's own cap, default or expanded", async () => {
    const text = await render(
      <>
        <LetterCard letter={{ ...letter, maxReplies: 5 }} href="/letters/l1" expandedMaxReplies={9} locale="en_US" t={t} />
        <LetterCard letter={{ ...letter, id: "l2", maxReplies: 9 }} href="/letters/l2" expandedMaxReplies={9} locale="en_US" t={t} />
      </>
    );
    expect(text).toContain(t("resonance.seventhBadge", { max: "5" }));
    expect(text).toContain(t("resonance.expandedBadge", { max: "9" }));
    expect(text).not.toMatch(UNFILLED);
  });
});
