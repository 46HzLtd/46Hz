// @vitest-environment jsdom
// What the people who write letters are told: no safety level, no score, no "original" that nobody has.
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

let search = new URLSearchParams();
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => search,
  usePathname: () => window.location.pathname
}));
vi.mock("@/lib/api/endpoints", () => ({
  getLetter: vi.fn(),
  getLetterDraft: vi.fn(),
  getPublicConfig: vi.fn(),
  updatePreferences: vi.fn(() => Promise.resolve({}))
}));
// The score is not part of the profile a browser gets; one sent by an older server is not shown either.
const user = {
  id: "u1",
  ageRange: "ADULT",
  anonymousHandle: "Letter ABCDE",
  createdAt: "2026-11-03T00:00:00Z",
  hasMigrationCode: true,
  language: "en_US",
  preferredReplyType: "COMFORT",
  suspended: false,
  suspendedAt: null,
  themePreference: "system",
  trustScore: 37
};
const session = {
  status: "ready",
  me: null,
  user,
  staffRole: null,
  isSysAdmin: false,
  localeOptions: [{ value: "en_US", label: "English" }],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { LetterCard } from "@/components/letter-card";
import { LetterEditor } from "@/components/letter-editor";
import { LetterDetailView } from "@/components/views/LetterDetailView";
import { SettingsView } from "@/components/views/SettingsView";
import { WriteReviewView } from "@/components/views/WriteReviewView";
import { getLetter, getLetterDraft, getPublicConfig } from "@/lib/api/endpoints";
import type { LetterDetailResponse, LetterDraft, PublicConfig, RiskLevel } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, createTranslator } from "@/lib/i18n";
import { dictionaries } from "@/locales";

const t = createTranslator("en_US");
const RISKS = ["NORMAL", "SENSITIVE", "HIGH", "BLOCKED"] as const;

function letter(riskLevel: RiskLevel): LetterDetailResponse {
  return {
    availableAt: "2026-11-05T00:00:00Z",
    comments: [],
    createdAt: "2026-11-05T00:00:00Z",
    desiredReplyType: "COMFORT",
    emotionTags: [],
    id: "l1",
    isAuthor: true,
    language: "en_US",
    masked: false,
    maxReplies: 7,
    processedText: "My library moved. Call me at [phone removed].",
    rawText: "Something else an older server may send.",
    replies: [],
    resonance: {
      canExpand: false,
      current: 0,
      defaultMaxReplies: 7,
      expanded: false,
      expandedMaxReplies: 15,
      fulfilled: false,
      max: 7,
      nodeLabels: ["7.8Hz"]
    },
    riskLevel,
    situationTags: [],
    status: "APPROVED"
  };
}

let root: Root | undefined;
let container: HTMLDivElement;

async function render(node: React.ReactNode, config?: Partial<PublicConfig>) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  if (config) vi.mocked(getPublicConfig).mockResolvedValue(config as PublicConfig);
  const tree = <I18nProvider locale="en_US">{node}</I18nProvider>;
  await act(async () => {
    root?.render(config ? <ConfigProvider>{tree}</ConfigProvider> : tree);
  });
  for (let turn = 0; turn < 3; turn++) await act(async () => void (await Promise.resolve()));
  return container.textContent ?? "";
}

const button = (name: string) =>
  [...container.querySelectorAll("button")].find((candidate) => candidate.textContent?.includes(name));

/** The badges of a view: a text that stands alone in one element. */
const standsAlone = (text: string) =>
  [...container.querySelectorAll("span, dd")].some((element) => element.textContent === text);

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
  search = new URLSearchParams();
});

describe("the safety level of a letter", () => {
  it("is on the staff's card, never on its writer's or a replier's", async () => {
    const card = {
      id: "l1",
      processedText: "A letter.",
      emotionTags: [],
      situationTags: [],
      desiredReplyType: "COMFORT",
      createdAt: "2026-11-05T00:00:00Z",
      status: "PENDING"
    } as const;
    for (const riskLevel of RISKS) {
      for (const mode of ["writer", "responder", "admin"] as const) {
        await render(<LetterCard letter={{ ...card, riskLevel }} href="/letters/l1" mode={mode} locale="en_US" t={t} />);
        expect(standsAlone(t(`status.${riskLevel}`)), `${mode} ${riskLevel}`).toBe(mode === "admin");
        expect(standsAlone(t(mode === "admin" ? "status.PENDING" : "letter.status.PENDING")), `${mode} status`).toBe(true);
        act(() => root?.unmount());
        container.remove();
      }
    }
  });

  it("is not on the writer's own letter page", async () => {
    window.history.pushState({}, "", "/letters/l1/");
    for (const riskLevel of ["NORMAL", "SENSITIVE"] as const) {
      vi.mocked(getLetter).mockResolvedValue(letter(riskLevel));
      await render(<LetterDetailView />);
      expect(standsAlone(t("letter.status.APPROVED"))).toBe(true);
      expect(standsAlone(t(`status.${riskLevel}`)), riskLevel).toBe(false);
      act(() => root?.unmount());
      container.remove();
    }
  });
});

describe("the one text of a letter", () => {
  it("has no tabs on its page, and its writer copies what everyone reads", async () => {
    window.history.pushState({}, "", "/letters/l1/");
    vi.mocked(getLetter).mockResolvedValue(letter("NORMAL"));
    const writeText = vi.fn(async () => undefined);
    vi.stubGlobal("navigator", Object.assign(Object.create(window.navigator), { clipboard: { writeText } }));
    const text = await render(<LetterDetailView />);
    expect(text).toContain("My library moved. Call me at [phone removed].");
    expect(text).not.toContain("Something else an older server may send.");
    expect(container.querySelector("[role=tablist]")).toBeNull();
    expect(text).not.toMatch(/Hz/);
    await act(async () => button(t("letter.copy"))!.click());
    expect(writeText).toHaveBeenCalledWith("My library moved. Call me at [phone removed].");
    vi.unstubAllGlobals();
  });

  it("carries no words about where it is for someone who only replied to it", async () => {
    window.history.pushState({}, "", "/letters/l1/");
    vi.mocked(getLetter).mockResolvedValue({ ...letter("NORMAL"), isAuthor: false, masked: true, status: "REJECTED" });
    await render(<LetterDetailView />);
    expect(standsAlone(t("letter.status.REJECTED"))).toBe(false);
  });

  it("is checked and edited before it is sent, and edits can be taken back", async () => {
    search = new URLSearchParams({ id: "l1" });
    vi.mocked(getLetterDraft).mockResolvedValue({
      ...letter("SENSITIVE"),
      status: "DRAFT",
      safetyRouted: false,
      rawText: "Something only the server ever had."
    } as unknown as LetterDraft);
    const text = await render(<WriteReviewView />);
    expect(container.querySelector("[role=tablist]")).toBeNull();
    expect(text).not.toContain("Something only the server ever had.");
    expect(standsAlone(t("status.SENSITIVE"))).toBe(false);
    expect(button(t("review.submit"))).toBeDefined();

    const editor = container.querySelector<HTMLTextAreaElement>("#processedText")!;
    expect(editor.value).toBe("My library moved. Call me at [phone removed].");
    expect(button(t("review.resetEdits"))).toBeUndefined();
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(editor, "Changed.");
      editor.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(editor.value).toBe("Changed.");
    await act(async () => button(t("review.resetEdits"))!.click());
    expect(editor.value).toBe("My library moved. Call me at [phone removed].");
    expect(button(t("review.resetEdits"))).toBeUndefined();
    expect(document.activeElement).toBe(editor);
  });
});

describe("what the writer is told about AI", () => {
  const labels = { title: "", subtitle: "", label: "Letter", placeholder: "", review: t("write.review") };

  // First: a config that was read once stays known in the tab.
  it("says it also when the server could not be asked", async () => {
    vi.mocked(getPublicConfig).mockRejectedValue(new Error("offline"));
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await act(async () =>
      root?.render(
        <ConfigProvider>
          <I18nProvider locale="en_US">
            <LetterEditor locale="en_US" labels={labels} />
          </I18nProvider>
        </ConfigProvider>
      )
    );
    for (let turn = 0; turn < 3; turn++) await act(async () => void (await Promise.resolve()));
    expect(container.textContent).toContain(t("write.privacyAssuranceAi"));
  });

  it("says that an AI company reads the masked text unless the server says that AI is off", async () => {
    for (const enabled of [true, false]) {
      const text = await render(<LetterEditor locale="en_US" labels={labels} />, {
        ai: { enabled, replyCoach: false, resonanceMatch: false, writingSparks: false }
      } as unknown as Partial<PublicConfig>);
      expect(text).toContain(t("write.privacyAssurance"));
      expect(text.includes(t("write.privacyAssuranceAi")), String(enabled)).toBe(enabled);
      act(() => root?.unmount());
      container.remove();
    }
  });
});

describe("the settings", () => {
  it("name the letterbox key and show no score, whatever the server sends", async () => {
    const text = await render(<SettingsView />);
    expect(text).toContain("Letter ABCDE");
    expect(text).toContain(t("settings.migrationCode"));
    expect(text).not.toMatch(/trust|37/i);
  });
});

describe("the letterbox key", () => {
  it("has one name, except where its earlier name helps someone who wrote that down", () => {
    const earlier = { ko_KR: /이전 코드/, en_US: /migration code/i, zh_CN: /迁移码/ } as const;
    for (const [locale, name] of Object.entries(earlier)) {
      const keys = Object.entries(dictionaries[locale as keyof typeof earlier])
        .filter(([, value]) => name.test(value))
        .map(([key]) => key);
      expect(keys, locale).toEqual(["onboarding.restoreHelp"]);
    }
  });
});
