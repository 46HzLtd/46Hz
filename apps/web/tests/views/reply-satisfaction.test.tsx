// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const nav = vi.hoisted(() => ({ pathname: "/letters/let-1", search: new URLSearchParams() }));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => nav.search,
  usePathname: () => nav.pathname
}));
vi.mock("@/lib/api/endpoints", () => ({
  getLetter: vi.fn(),
  submitFeedback: vi.fn(),
  submitSatisfaction: vi.fn(),
  updatePreferences: vi.fn(() => Promise.resolve({}))
}));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: vi.fn() }));
vi.mock("@/lib/session/provider", () => ({
  useSession: () => ({
    status: "ready",
    me: null,
    user: { id: "u-author", suspended: false, ageRange: "ADULT", counselorOnly: false },
    staffRole: null,
    staff: null,
    staffCapabilities: null,
    isSysAdmin: false,
    localeOptions: [{ value: "en_US", label: "English" }],
    error: null,
    refresh: vi.fn(async () => null),
    clear: vi.fn(),
    setUser: vi.fn()
  })
}));

import { LetterDetailView } from "@/components/views/LetterDetailView";
import { ApiError } from "@/lib/api/client";
import { getLetter, submitSatisfaction } from "@/lib/api/endpoints";
import type { LetterDetailResponse } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";

let root: Root | undefined;
let container: HTMLDivElement;

function letterWithReply(satisfactionGiven = false): LetterDetailResponse {
  return {
    id: "let-1",
    isAuthor: true,
    masked: false,
    maskState: "FULL",
    pool: "PEER",
    status: "APPROVED",
    riskLevel: "NORMAL",
    desiredReplyType: "COMFORT",
    emotionTags: [],
    situationTags: [],
    processedText: "Hello from a quiet evening.",
    rawText: "Hello from a quiet evening.",
    availableAt: "2026-11-01T00:00:00Z",
    language: "en_US",
    maxReplies: 3,
    createdAt: "2026-11-01T00:00:00Z",
    retainedOnDelete: false,
    retainedUntil: null,
    appealContact: null,
    resonance: {
      current: 1,
      max: 3,
      canExpand: false,
      defaultMaxReplies: 3,
      expanded: false,
      expandedMaxReplies: 5,
      fulfilled: false,
      nodeLabels: []
    },
    comments: [],
    replies: [
      {
        id: "rep-1",
        status: "APPROVED",
        isMine: false,
        fromCounselor: false,
        coachedText: "Thank you for sharing your quiet evening.",
        createdAt: "2026-11-01T01:00:00Z",
        deliveredAt: "2026-11-01T01:00:00Z",
        feedbackGiven: false,
        satisfactionGiven,
        maskState: "FULL"
      }
    ]
  } as LetterDetailResponse;
}

async function renderView() {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <I18nProvider locale="en_US">
        <LetterDetailView />
      </I18nProvider>
    );
  });
  for (let turn = 0; turn < 4; turn++) {
    await act(async () => Promise.resolve());
  }
}

/** The form waits, closed, behind the question "How was this reply?". */
async function openFeedback() {
  const closed = () => container.querySelector('[data-testid="satisfaction-form-rep-1"]')?.closest("[hidden]");
  expect(closed()).toBeTruthy();
  await act(async () => {
    [...container.querySelectorAll("button")]
      .find((button) => button.textContent === translate("en_US", "letter.replyFeedbackTitle"))
      ?.click();
  });
  expect(closed()).toBeNull();
}

beforeEach(() => {
  nav.pathname = "/letters/let-1";
  window.history.pushState({}, "", "/letters/let-1/");
});

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  window.history.pushState({}, "", "/");
  vi.clearAllMocks();
});

describe("LetterDetailView anonymous reply satisfaction", () => {
  it("submits a 1..5 score via native range input without any free-text fields", async () => {
    vi.mocked(getLetter).mockResolvedValue(letterWithReply(false));
    vi.mocked(submitSatisfaction).mockResolvedValueOnce({ replyId: "rep-1", recorded: true });

    await renderView();
    await openFeedback();
    const form = container.querySelector('[data-testid="satisfaction-form-rep-1"]') as HTMLFormElement;
    expect(form).not.toBeNull();
    // Strictly zero free-text inputs inside the anonymous satisfaction form.
    expect(form.querySelector('textarea, input[type="text"], input[type="search"]')).toBeNull();

    const range = form.querySelector('input[type="range"].hz-rating') as HTMLInputElement;
    const submit = form.querySelector('button[type="submit"]') as HTMLButtonElement;
    expect(range).not.toBeNull();
    expect(submit.disabled).toBe(true);

    // Selecting score 4 enables submission and updates aria-valuetext.
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    await act(async () => {
      setter?.call(range, "4");
      range.dispatchEvent(new Event("input", { bubbles: true }));
      range.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(submit.disabled).toBe(false);
    expect(range.getAttribute("aria-valuetext")).toBe(translate("en_US", "satisfaction.valueText", { score: "4" }));

    await act(async () => {
      form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });
    expect(submitSatisfaction).toHaveBeenCalledWith("rep-1", { score: 4 });
    expect(container.textContent).toContain(translate("en_US", "satisfaction.saved"));
  });

  it("treats 409 FEEDBACK_EXISTS as already recorded", async () => {
    vi.mocked(getLetter).mockResolvedValue(letterWithReply(false));
    vi.mocked(submitSatisfaction).mockRejectedValueOnce(new ApiError(409, "FEEDBACK_EXISTS"));

    await renderView();
    await openFeedback();
    const form = container.querySelector('[data-testid="satisfaction-form-rep-1"]') as HTMLFormElement;
    const range = form.querySelector('input[type="range"].hz-rating') as HTMLInputElement;
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    await act(async () => {
      setter?.call(range, "5");
      range.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await act(async () => {
      form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });
    expect(container.textContent).toContain(translate("en_US", "satisfaction.saved"));
  });
});
