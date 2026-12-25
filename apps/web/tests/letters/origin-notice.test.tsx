// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams("id=l1"),
  usePathname: () => "/write/review"
}));
vi.mock("@/lib/api/endpoints", () => ({
  cancelLetterDraft: vi.fn(),
  coachReply: vi.fn(),
  confirmLetter: vi.fn(),
  createComment: vi.fn(),
  deleteComment: vi.fn(),
  getLetterDraft: vi.fn(),
  getPublicConfig: vi.fn(),
  submitReply: vi.fn()
}));
const session = {
  status: "ready",
  me: null,
  user: { id: "u1", suspended: false },
  staffRole: null,
  isSysAdmin: false,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { LetterPassageComments } from "@/components/letter-passage-comments";
import { ReplyComposer } from "@/components/reply-composer";
import { WriteReviewView } from "@/components/views/WriteReviewView";
import { coachReply, getLetterDraft, getPublicConfig } from "@/lib/api/endpoints";
import { ConfigValidationDefaults, type LetterDraft, type PublicConfig } from "@/lib/api/types.gen";
import { BUILD_CONFIG, ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, createTranslator, locales, translate, type StandardLocale } from "@/lib/i18n";

/** Unlike the factory retention, so the number in the notice visibly comes from `/config/public`. */
const LIVE_MONTHS = BUILD_CONFIG.privacy.originRetentionMonths + 4;
const LIVE = {
  privacy: { originRetentionMonths: LIVE_MONTHS },
  validation: ConfigValidationDefaults
} as unknown as PublicConfig;

const DRAFT: LetterDraft = {
  createdAt: "2026-11-15T00:00:00Z",
  desiredReplyType: "COMFORT",
  emotionTags: [],
  id: "l1",
  language: "en_US",
  maxReplies: 7,
  processedText: "A letter that is long enough to be confirmed.",
  rawText: "A letter that is long enough to be confirmed.",
  riskLevel: "NORMAL",
  safetyRouted: false,
  situationTags: [],
  status: "DRAFT"
};

const REPLY_LABELS = {
  coach: "coach",
  coachSuggestions: "suggestions",
  finalReply: "final",
  flags: "flags: {flags}",
  placeholder: "placeholder",
  send: "send",
  startOver: "start over",
  yourReply: "your reply"
};

let root: Root | undefined;
let container: HTMLDivElement;

/** Renders under `/config/public` answering LIVE (`live`), else under the build defaults. */
async function render(node: React.ReactNode, { live = true, locale = "en_US" as StandardLocale, config = LIVE } = {}) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  vi.mocked(getPublicConfig).mockResolvedValue(config);
  const tree = <I18nProvider locale={locale}>{node}</I18nProvider>;
  await act(async () => {
    root?.render(live ? <ConfigProvider>{tree}</ConfigProvider> : tree);
  });
  await act(async () => {
    await Promise.resolve();
  });
}

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

/**
 * The notice is one plain paragraph that states `months`, is announced as no alert or status, comes before the submit
 * control in the reading order and is named as that control's description.
 */
function expectNotice(id: string, months: number, locale: StandardLocale = "en_US") {
  const notice = container.querySelector(`#${id}`) as HTMLElement | null;
  expect(notice, id).not.toBeNull();
  if (!notice) return;
  expect(notice.textContent).toBe(translate(locale, "privacy.originNotice", { months: String(months) }));
  expect(notice.tagName).toBe("P");
  expect(notice.closest('[role="alert"], [role="status"], [aria-live]')).toBeNull();
  const button = container.querySelector(`button[type="submit"][aria-describedby="${id}"]`);
  expect(button, `${id}: submit control described by the notice`).not.toBeNull();
  if (!button) return;
  expect(notice.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
}

async function setValue(element: HTMLTextAreaElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, "value")?.set;
  await act(async () => {
    setter?.call(element, value);
    element.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

describe("privacy.originNotice", () => {
  it("states the retention only through {months}", () => {
    for (const locale of locales) {
      const template = translate(locale, "privacy.originNotice");
      expect(template, locale).toContain("{months}");
      expect(template.replace(/\{\w+\}/g, ""), `${locale}: a number by hand`).not.toMatch(/\d/);
    }
  });

  it("stands before the confirm button of the letter review, with the retention of /config/public", async () => {
    vi.mocked(getLetterDraft).mockResolvedValue(DRAFT);
    await render(<WriteReviewView />);
    expect(container.textContent).toContain(translate("en_US", "review.submit"));
    expectNotice("letter-origin-notice", LIVE_MONTHS);
  });

  it("is also shown when the letter will be routed to support, in the page's language", async () => {
    vi.mocked(getLetterDraft).mockResolvedValue({ ...DRAFT, riskLevel: "HIGH", safetyRouted: true });
    await render(<WriteReviewView />, { locale: "ko_KR" });
    // The button sends the letter, and says so; the support page follows, as the line next to it tells.
    const submit = container.querySelector<HTMLButtonElement>("button[type=submit]");
    expect(submit?.textContent).toContain(translate("ko_KR", "review.submit"));
    expect(container.textContent).toContain(translate("ko_KR", "review.supportConnected"));
    expect(container.textContent).not.toContain(translate("ko_KR", "review.routeSupport"));
    expectNotice("letter-origin-notice", LIVE_MONTHS, "ko_KR");
  });

  it("comes with what happens to an unsent letter, only when the server says how long it is kept", async () => {
    vi.mocked(getLetterDraft).mockResolvedValue(DRAFT);
    const note = () => container.querySelector('[data-testid="review-unsent-note"]');
    await render(<WriteReviewView />);
    expect(note(), "an older server").toBeNull();
    act(() => root?.unmount());
    container.remove();
    for (const locale of locales) {
      const live = { ...LIVE, privacy: { ...LIVE.privacy, draftRetentionDays: 9 } };
      await render(<WriteReviewView />, { locale, config: live });
      expect(note()?.textContent, locale).toBe(translate(locale, "review.unsentNote", { draftDays: "9" }));
      expect(note()?.textContent, locale).toContain("9");
      act(() => root?.unmount());
      container.remove();
    }
  });

  it("stands before the send button of a coached reply", async () => {
    vi.mocked(coachReply).mockResolvedValueOnce({
      aiMode: "ONLINE",
      coachedText: "A coached reply that is long enough.",
      flags: [],
      letterId: "l1",
      metrics: { empathy: 80, gentleness: 70, nonJudgmental: 90 },
      rawText: "A raw reply that is long enough.",
      reframings: [],
      suggestions: ["keep it gentle"]
    });
    await render(<ReplyComposer letterId="l1" locale="en_US" labels={REPLY_LABELS} />);
    // Asking for coaching records nothing: the notice belongs to the send step only.
    expect(container.querySelector("#reply-origin-notice")).toBeNull();
    const draft = container.querySelector("textarea#replyText") as HTMLTextAreaElement;
    await setValue(draft, "A raw reply that is long enough.");
    await act(async () => (draft.form as HTMLFormElement).requestSubmit());
    await act(async () => {
      await Promise.resolve();
    });
    expect(container.querySelector("textarea#coachedText")).not.toBeNull();
    expectNotice("reply-origin-notice", LIVE_MONTHS);
  });

  it("stands before the save button of the passage comment form, in the form's own language", async () => {
    await render(<LetterPassageComments letterId="l1" comments={[]} t={createTranslator("zh_CN")} />);
    expect(container.querySelector("#comment-origin-notice")).toBeNull();
    const add = [...container.querySelectorAll("button")].find(
      (button) => button.textContent === translate("zh_CN", "comment.add")
    );
    await act(async () => add?.click());
    expectNotice("comment-origin-notice", LIVE_MONTHS, "zh_CN");
  });

  it("states the build default until /config/public answers", async () => {
    await render(<LetterPassageComments letterId="l1" comments={[]} prefilledSelectedText="quoted" />, { live: false });
    expect(getPublicConfig).not.toHaveBeenCalled();
    expectNotice("comment-origin-notice", BUILD_CONFIG.privacy.originRetentionMonths);
  });
});
