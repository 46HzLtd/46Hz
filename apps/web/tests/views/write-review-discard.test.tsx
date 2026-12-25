// @vitest-environment jsdom
// The check before sending holds the only copy of what someone wrote: it is discarded after a question, never by a
// button that only says "cancel".
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => new URLSearchParams("id=d1"),
  usePathname: () => "/write/review/"
}));
vi.mock("@/lib/api/endpoints", () => ({ cancelLetterDraft: vi.fn(), confirmLetter: vi.fn(), getLetterDraft: vi.fn() }));
const session = {
  status: "ready",
  me: null,
  user: { id: "u1", suspended: false },
  staffRole: null,
  isSysAdmin: false,
  localeOptions: [{ value: "en_US", label: "English" }],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { WriteReviewView } from "@/components/views/WriteReviewView";
import { ApiError } from "@/lib/api/client";
import { cancelLetterDraft, confirmLetter, getLetterDraft } from "@/lib/api/endpoints";
import type { LetterDraft } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";
import { checkedUnsentLetter, forgetUnsentLetter, unsentLetter } from "@/lib/unsent-letter";
import { clickDialogButton, installDialogPolyfill, pressEscape } from "../ui/dialog-polyfill";

installDialogPolyfill();

const en = (key: string) => translate("en_US", key);
const DRAFT = {
  createdAt: "2026-12-25T05:00:00Z",
  desiredReplyType: "COMFORT",
  emotionTags: [],
  id: "d1",
  language: "en_US",
  maxReplies: 7,
  processedText: "I moved last month, and the evenings feel long in a street I do not know yet.",
  rawText: "I moved last month, and the evenings feel long in a street I do not know yet.",
  riskLevel: "NORMAL",
  safetyRouted: false,
  situationTags: [],
  status: "DRAFT"
} as unknown as LetterDraft;

let root: Root | undefined;
let container: HTMLDivElement;
const settle = () => act(async () => void (await Promise.resolve()));
const discardButton = () =>
  [...container.querySelectorAll("button")].find((b) => b.textContent === en("review.discard")) as HTMLButtonElement;
const dialog = () => container.querySelector("dialog");

beforeEach(async () => {
  checkedUnsentLetter(DRAFT.rawText, "d1");
  vi.mocked(getLetterDraft).mockResolvedValue(DRAFT);
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => root?.render(<I18nProvider locale="en_US"><WriteReviewView /></I18nProvider>));
  await settle();
});

afterEach(() => {
  act(() => root?.unmount());
  container.remove();
  vi.clearAllMocks();
  forgetUnsentLetter();
});

describe("discarding the letter on the check page", () => {
  it("asks first and says what is lost", async () => {
    await act(async () => discardButton().click());
    expect(dialog()?.textContent).toContain(en("review.discardConfirmTitle"));
    expect(dialog()?.textContent).toContain(en("review.discardConfirmDesc"));
    expect(cancelLetterDraft).not.toHaveBeenCalled();
  });

  it("keeps the letter when the question is closed", async () => {
    await act(async () => discardButton().click());
    await act(async () => pressEscape(dialog() as HTMLDialogElement));
    await settle();
    expect(cancelLetterDraft).not.toHaveBeenCalled();
    expect(router.replace).not.toHaveBeenCalled();
    expect(container.querySelector("textarea")?.value).toBe(DRAFT.processedText);
    expect(unsentLetter()?.text).toBe(DRAFT.rawText);
  });

  it("discards it and goes back to the empty page once that is confirmed", async () => {
    vi.mocked(cancelLetterDraft).mockResolvedValue(undefined as never);
    await act(async () => discardButton().click());
    await act(async () => clickDialogButton(dialog() as HTMLDialogElement, "confirm"));
    await settle();
    expect(cancelLetterDraft).toHaveBeenCalledWith("d1");
    expect(router.replace).toHaveBeenCalledWith("/write");
    expect(unsentLetter()).toBeNull();
  });

  it("forgets what was typed once the letter is sent", async () => {
    vi.mocked(confirmLetter).mockResolvedValue({ letter: { id: "d1", pool: "PEER" }, routedToSupport: false } as never);
    await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
    await settle();
    expect(router.push).toHaveBeenCalledWith("/inbox?submitted=1");
    expect(unsentLetter()).toBeNull();
  });

  it("keeps the letter on the page when it could not be discarded", async () => {
    vi.mocked(cancelLetterDraft).mockRejectedValue(new ApiError(500, "INTERNAL"));
    await act(async () => discardButton().click());
    await act(async () => clickDialogButton(dialog() as HTMLDialogElement, "confirm"));
    await settle();
    expect(router.replace).not.toHaveBeenCalled();
    expect(container.querySelector("[role=alert]")).not.toBeNull();
    expect(container.querySelector("textarea")?.value).toBe(DRAFT.processedText);
  });
});
