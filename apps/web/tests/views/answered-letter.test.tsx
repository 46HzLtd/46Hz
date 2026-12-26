// @vitest-environment jsdom
// Someone comes to an answered letter for the reply: it lies open on top, the other replies wait in their envelopes, and
// the letter itself is folded below with everything its writer decides about it.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const events = vi.hoisted(() => ({ handlers: new Map<string, () => void>() }));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/letters/l1"
}));
vi.mock("@/lib/api/endpoints", () => ({ getLetter: vi.fn(), submitFeedback: vi.fn(), submitSatisfaction: vi.fn() }));
vi.mock("@/lib/events/provider", () => ({
  useHzEvent: (name: string, handler: () => void) => void events.handlers.set(name, handler)
}));
vi.mock("@/lib/session/provider", () => ({
  useSession: () => ({ status: "ready", me: null, user: { id: "u1", suspended: false }, staffRole: null, localeOptions: [], error: null, refresh: vi.fn(), clear: vi.fn(), setUser: vi.fn() })
}));

import { LetterDetailView } from "@/components/views/LetterDetailView";
import { ApiError } from "@/lib/api/client";
import { getLetter, submitFeedback } from "@/lib/api/endpoints";
import type { LetterDetailResponse, ReplyView } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";

const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);

const reply = (id: string, hour: number, text: string): ReplyView =>
  ({
    id,
    coachedText: text,
    createdAt: `2026-12-25T0${hour}:00:00Z`,
    deliveredAt: `2026-12-25T0${hour}:46:00Z`,
    feedbackGiven: false,
    satisfactionGiven: false,
    isMine: false,
    status: "APPROVED"
  }) as ReplyView;

const letter = (replies: ReplyView[]) =>
  ({
    id: "l1",
    isAuthor: true,
    masked: false,
    status: "APPROVED",
    riskLevel: "NORMAL",
    desiredReplyType: "COMFORT",
    emotionTags: ["lonely"],
    situationTags: [],
    processedText: "My library moved, and I miss the window seat.",
    language: "en_US",
    maxReplies: 7,
    createdAt: "2026-12-24T09:00:00Z",
    comments: [],
    replies,
    resonance: { canExpand: true, current: replies.length, defaultMaxReplies: 7, expanded: false, expandedMaxReplies: 15, fulfilled: false, max: 7, nodeLabels: [] }
  }) as unknown as LetterDetailResponse;

const FIRST = reply("r1", 1, "The shop of my childhood closed too.");
const SECOND = reply("r2", 3, "I found another window in the end.");

let root: Root | undefined;
let container: HTMLDivElement;
const settle = async () => {
  for (let turn = 0; turn < 4; turn++) await act(async () => void (await Promise.resolve()));
};

async function open(replies: ReplyView[]) {
  vi.mocked(getLetter).mockResolvedValue(letter(replies));
  await act(async () => root?.render(<I18nProvider locale="en_US"><LetterDetailView /></I18nProvider>));
  await settle();
}

const button = (name: string) => [...container.querySelectorAll("button")].find((b) => b.textContent === name);
const sheets = () => [...container.querySelectorAll(".letter-sheet")].map((sheet) => sheet.querySelector(".letter-lines")?.textContent);

beforeEach(() => {
  window.history.pushState({}, "", "/letters/l1/");
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root?.unmount());
  container.remove();
  events.handlers.clear();
  vi.clearAllMocks();
  window.history.pushState({}, "", "/");
});

describe("the page of an answered letter", () => {
  it("opens the newest reply and leaves the other in its envelope", async () => {
    await open([FIRST, SECOND]);
    expect(container.querySelector("h1")?.textContent).toBe(en("letter.repliesArrived", { count: "2" }));
    expect(container.querySelector(".letter-opened .letter-lines")?.textContent).toBe(SECOND.coachedText);
    const other = container.querySelector("details") as HTMLDetailsElement;
    expect(other.open).toBe(false);
    expect(other.querySelector("summary")?.textContent).toContain(en("letter.oneMoreReply"));
    expect(other.querySelector(".letter-lines")?.textContent).toBe(FIRST.coachedText);
  });

  // globals.css draws the envelope around `.letter-opened > .letter-sheet`, down to the end of `.letter-opened`.
  it("lays only the letter on the envelope, and what can be done with it below", async () => {
    await open([FIRST, SECOND]);
    const envelopes = container.querySelectorAll(".letter-opened");
    expect(envelopes).toHaveLength(1);
    expect([...envelopes[0].children].map((child) => child.classList[0])).toEqual(["envelope", "letter-sheet"]);
    expect(container.querySelector("details .letter-opened")).toBeNull();
  });

  it("keeps the reply being read where it is when another arrives", async () => {
    await open([FIRST]);
    expect(container.querySelector(".letter-opened .letter-lines")?.textContent).toBe(FIRST.coachedText);
    vi.mocked(getLetter).mockResolvedValue(letter([FIRST, SECOND]));
    await act(async () => events.handlers.get("reply.delivered")?.());
    await settle();
    expect(container.querySelector(".letter-opened .letter-lines")?.textContent).toBe(FIRST.coachedText);
    expect(container.querySelector("details .letter-lines")?.textContent).toBe(SECOND.coachedText);
    expect(container.querySelector("[role=status].sr-only")?.textContent).toBe(en("letter.newReplyArrived"));
  });

  it("folds the writer's own letter, and unfolds it with what they decide about it", async () => {
    await open([FIRST]);
    expect(sheets()).toEqual([FIRST.coachedText]);
    expect(container.textContent).toContain("My library moved");
    expect(button(en("letter.delete"))).toBeUndefined();
    const unfold = button(en("letter.unfold")) as HTMLButtonElement;
    expect(unfold.getAttribute("aria-expanded")).toBe("false");
    await act(async () => unfold.click());
    expect(sheets()).toEqual([FIRST.coachedText, "My library moved, and I miss the window seat."]);
    const text = container.textContent ?? "";
    for (const key of ["letter.status.APPROVED", "letter.delete", "letter.copy", "comment.add"]) expect(text, key).toContain(en(key));
    expect(text).toContain(en("resonance.expandButton", { expandedMaxReplies: "15" }));
  });

});

describe("reporting a reply", () => {
  const REPORT = "It asked where I live.";
  const field = () => container.querySelector("#report-only-r1") as HTMLTextAreaElement;
  const panelOf = (name: string) => document.getElementById(button(name)?.getAttribute("aria-controls") ?? "") as HTMLElement;

  async function writeReport(words: string) {
    await open([FIRST]);
    await act(async () => button(en("common.report"))?.click());
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(field(), words);
      field().dispatchEvent(new Event("input", { bubbles: true }));
    });
  }
  const send = async () => {
    await act(async () => button(en("letter.reportSend"))?.click());
    await settle();
  };

  it("asks only for the words, sends them as a report and says that staff have it", async () => {
    vi.mocked(submitFeedback).mockResolvedValue({} as never);
    await writeReport(REPORT);
    expect(panelOf(en("common.report")).hidden).toBe(false);
    expect(panelOf(en("letter.replyFeedbackTitle")).hidden).toBe(true);
    expect(document.activeElement).toBe(field());
    expect(field().labels?.[0]?.textContent).toBe(en("letter.reportHint"));

    vi.mocked(getLetter).mockResolvedValue(letter([{ ...FIRST, feedbackGiven: true }]));
    await send();
    expect(submitFeedback).toHaveBeenCalledWith("r1", {
      feltUnderstood: false,
      helpful: false,
      tooJudgmental: false,
      tooMuchAdvice: false,
      reportReason: REPORT
    });
    expect(document.activeElement?.textContent).toBe(en("letter.reportSent"));
    // The server takes it once.
    expect(button(en("common.report"))).toBeUndefined();
  });

  it("keeps the words when they could not be sent, and never says they were", async () => {
    for (const failure of [new ApiError(0, "INTERNAL"), new ApiError(409, "FEEDBACK_EXISTS")]) {
      vi.mocked(submitFeedback).mockRejectedValueOnce(failure);
      await writeReport(REPORT);
      await send();
      expect(field().value, failure.code).toBe(REPORT);
      expect(container.querySelector("[role=alert]")?.textContent).toBeTruthy();
      expect(container.textContent).not.toContain(en("letter.reportSent"));
      act(() => root?.unmount());
      root = createRoot(container);
    }
  });

  it("never leaves the words behind for another reply when this one is gone", async () => {
    await writeReport(REPORT);
    vi.mocked(getLetter).mockResolvedValue(letter([FIRST, SECOND]));
    await act(async () => events.handlers.get("reply.delivered")?.());
    await settle();
    expect(field().value).toBe(REPORT);

    // Its writer took the reply back: the server no longer knows it.
    vi.mocked(submitFeedback).mockRejectedValueOnce(new ApiError(404, "NOT_FOUND"));
    vi.mocked(getLetter).mockResolvedValue(letter([SECOND]));
    await send();
    expect(container.querySelector(".letter-opened .letter-lines")?.textContent).toBe(SECOND.coachedText);
    expect((container.querySelector("#report-only-r2") as HTMLTextAreaElement).value).toBe("");
    expect(panelOf(en("common.report")).hidden).toBe(true);
  });

  it("does not send spaces", async () => {
    await writeReport("   ");
    await send();
    expect(submitFeedback).not.toHaveBeenCalled();
  });

  it("keeps what was written while the other part is open", async () => {
    await writeReport(REPORT);
    await act(async () => button(en("letter.replyFeedbackTitle"))?.click());
    expect(panelOf(en("common.report")).hidden).toBe(true);
    await act(async () => button(en("common.report"))?.click());
    expect(field().value).toBe(REPORT);
  });
});

describe("the page of a letter without a reply", () => {
  it("shows the letter first, then a closed envelope and no promise", async () => {
    await open([]);
    expect(container.querySelector("h1")?.textContent).toBe(en("letter.title"));
    expect(sheets()).toEqual(["My library moved, and I miss the window seat."]);
    expect(container.querySelector(".letter-opened")).toBeNull();
    expect(container.textContent).toContain(en("letter.noRepliesTitle"));
    expect(container.textContent).toContain(en("letter.delete"));
  });
});
