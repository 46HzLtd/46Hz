// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
let search = new URLSearchParams();
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => search,
  usePathname: () => "/inbox"
}));
vi.mock("@/lib/route-param", () => ({ useRouteParam: () => ({ status: "ready", value: "l1" }) }));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: () => {} }));
vi.mock("@/lib/guards", () => ({
  useRequireUser: () => ({ status: "ready", user: { counselorOnly: false } }),
  useConsentGiven: () => undefined,
  useAuthErrorHandler: () => () => false
}));
vi.mock("@/lib/api/endpoints", () => ({
  deleteLetter: vi.fn(),
  deleteReply: vi.fn(),
  getInbox: vi.fn(),
  getLetter: vi.fn(),
  submitFeedback: vi.fn(),
  submitSatisfaction: vi.fn()
}));

import { InboxView } from "@/components/views/InboxView";
import { LetterDetailView } from "@/components/views/LetterDetailView";
import { ApiError } from "@/lib/api/client";
import { deleteReply, getInbox, getLetter, submitFeedback } from "@/lib/api/endpoints";
import type { InboxResponse, LetterDetailResponse, ReplyView, SentReplyDto } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";
import { clickDialogButton, installDialogPolyfill } from "../ui/dialog-polyfill";

installDialogPolyfill();

const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);

const SENT: SentReplyDto = {
  id: "r1",
  letterId: "l1",
  coachedText: "You are not alone tonight.",
  status: "APPROVED",
  createdAt: "2026-11-04T00:00:00Z",
  deliveredAt: null,
  letterDesiredReplyType: "COMFORT"
} as unknown as SentReplyDto;
const INBOX = { letters: [], receivedReplies: [], sentReplies: [SENT] } as unknown as InboxResponse;

function reply(overrides: Partial<ReplyView>): ReplyView {
  return {
    id: "r1",
    coachedText: "You are not alone tonight.",
    status: "APPROVED",
    createdAt: "2026-11-04T00:00:00Z",
    deliveredAt: "2026-11-04T00:30:00Z",
    isMine: false,
    feedbackGiven: false,
    satisfactionGiven: false,
    ...overrides
  } as unknown as ReplyView;
}

function letter(isAuthor: boolean, replies: ReplyView[]): LetterDetailResponse {
  return {
    id: "l1",
    isAuthor,
    masked: false,
    processedText: "A quiet letter.",
    language: "en_US",
    status: "APPROVED",
    riskLevel: "NORMAL",
    createdAt: "2026-11-03T00:00:00Z",
    desiredReplyType: "COMFORT",
    emotionTags: [],
    situationTags: [],
    pool: "PEER",
    comments: [],
    replies,
    resonance: { current: replies.length, max: 7, canExpand: false, expanded: false, fulfilled: false, expandedMaxReplies: 15, nodeLabels: [] }
  } as unknown as LetterDetailResponse;
}

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let turn = 0; turn < 4; turn++) await act(async () => Promise.resolve());
}

async function render(node: React.ReactNode) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => root?.render(<I18nProvider locale="en_US">{node}</I18nProvider>));
  await settle();
}

const buttons = (label: string) =>
  Array.from(container.querySelectorAll("button")).filter((button) => button.textContent?.trim() === label);

/** Opens the dialog of the delete button and answers it. */
async function answer(confirm: boolean) {
  await act(async () => buttons(en("reply.delete"))[0].click());
  const dialog = container.querySelector("dialog") as HTMLDialogElement;
  expect(dialog.textContent).toContain(en("reply.deleteConfirmDesc"));
  await act(async () => clickDialogButton(dialog, confirm ? "confirm" : "cancel"));
  await settle();
}

beforeEach(() => {
  vi.mocked(getInbox).mockResolvedValue(INBOX);
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  search = new URLSearchParams();
  vi.clearAllMocks();
});

describe("deleting a reply in the inbox", () => {
  it("asks first, then reads the list again and moves the focus to its heading", async () => {
    await render(<InboxView />);
    const button = buttons(en("reply.delete"))[0];
    // Beside the link to the letter, never inside it, and named by the reply it is about.
    expect(button.closest("a")).toBeNull();
    expect(container.querySelector(`#${button.getAttribute("aria-describedby")}`)?.textContent).toBe(SENT.coachedText);
    await answer(false);
    expect(deleteReply).not.toHaveBeenCalled();

    vi.mocked(deleteReply).mockResolvedValue(undefined);
    vi.mocked(getInbox).mockResolvedValue({ ...INBOX, sentReplies: [] });
    await answer(true);
    expect(deleteReply).toHaveBeenCalledWith("r1");
    expect(container.textContent).toContain(en("reply.deleted"));
    expect(container.textContent).toContain(en("inbox.emptyRepliesTitle"));
    expect(document.activeElement?.textContent).toBe(en("inbox.sentReplies"));
  });

  it("says why it failed, and counts a reply that is already gone as deleted", async () => {
    await render(<InboxView />);
    vi.mocked(deleteReply).mockRejectedValueOnce(new ApiError(500, "INTERNAL"));
    await answer(true);
    expect(container.querySelector(`li [role="alert"]`)?.textContent).toBe(en("error.INTERNAL"));
    expect(getInbox).toHaveBeenCalledTimes(1);
    vi.mocked(deleteReply).mockRejectedValueOnce(new ApiError(404, "NOT_FOUND"));
    await answer(true);
    expect(getInbox).toHaveBeenCalledTimes(2);
  });

  it("takes the card away even when the list cannot be read again, and says each deletion", async () => {
    vi.mocked(getInbox).mockResolvedValueOnce({ ...INBOX, sentReplies: [SENT, { ...SENT, id: "r2", letterId: "l2" }] });
    vi.mocked(getInbox).mockRejectedValue(new ApiError(500, "INTERNAL"));
    vi.mocked(deleteReply).mockResolvedValue(undefined);
    await render(<InboxView />);
    await answer(true);
    expect(buttons(en("reply.delete"))).toHaveLength(1);
    const said = container.querySelector(".sr-only[role='status'] span");
    expect(said?.textContent).toBe(en("reply.deleted"));
    await answer(true);
    expect(deleteReply).toHaveBeenLastCalledWith("r2");
    expect(buttons(en("reply.delete"))).toHaveLength(0);
    // The same words again, in a new node: a live region is silent about text that did not change.
    const saidAgain = container.querySelector(".sr-only[role='status'] span");
    expect(saidAgain?.textContent).toBe(en("reply.deleted"));
    expect(saidAgain).not.toBe(said);
  });

  it("reaches every reply: older ones follow on request, and the focus goes on to the first of them", async () => {
    const many = (count: number) =>
      Array.from({ length: count }, (_, n) => ({ ...SENT, id: `r${n}`, letterId: `l${n}` })) as SentReplyDto[];
    vi.mocked(getInbox).mockResolvedValueOnce({ ...INBOX, sentReplies: many(50) });
    await render(<InboxView />);
    expect(getInbox).toHaveBeenLastCalledWith({ sentLimit: 50 }, expect.anything());

    vi.mocked(getInbox).mockRejectedValueOnce(new ApiError(500, "INTERNAL"));
    await act(async () => buttons(en("inbox.olderReplies"))[0].click());
    await settle();
    expect(container.querySelector(`aside [role="alert"]`)?.textContent).toBe(en("error.INTERNAL"));

    vi.mocked(getInbox).mockResolvedValueOnce({ ...INBOX, sentReplies: many(51) });
    await act(async () => buttons(en("inbox.olderReplies"))[0].click());
    await settle();
    expect(getInbox).toHaveBeenLastCalledWith({ sentLimit: 100 }, expect.anything());
    expect(document.activeElement?.getAttribute("href")).toBe("/letters/l50");
    expect(buttons(en("inbox.olderReplies"))).toHaveLength(0);
    expect(container.querySelector(`aside [role="alert"]`)).toBeNull();
  });

  it("shows the notice of a deletion on the letter's page", async () => {
    search = new URLSearchParams("replyDeleted=1");
    await render(<InboxView />);
    expect(container.querySelector(`.animate-entry[role="status"]`)?.textContent).toBe(en("reply.deleted"));
  });
});

describe("a reply on the letter's page", () => {
  it("can be deleted by the person who wrote it, who then leaves the page", async () => {
    vi.mocked(getLetter).mockResolvedValue(letter(false, [reply({ isMine: true }), reply({ id: "r2" })]));
    vi.mocked(deleteReply).mockResolvedValue(undefined);
    await render(<LetterDetailView />);
    expect(buttons(en("reply.delete"))).toHaveLength(1);
    await answer(true);
    expect(deleteReply).toHaveBeenCalledWith("r1");
    expect(router.push).toHaveBeenCalledWith("/inbox?replyDeleted=1");
  });

  it("offers nothing to the author, and reads the letter again when the reply is gone", async () => {
    vi.mocked(getLetter).mockResolvedValue(letter(true, [reply({})]));
    vi.mocked(submitFeedback).mockRejectedValue(new ApiError(404, "NOT_FOUND"));
    await render(<LetterDetailView />);
    expect(buttons(en("reply.delete"))).toHaveLength(0);
    vi.mocked(getLetter).mockResolvedValue(letter(true, []));
    await act(async () => buttons(en("letter.replyFeedbackTitle"))[0].click());
    await act(async () => buttons(en("feedback.save"))[0].click());
    await settle();
    expect(getLetter).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain(en("letter.noRepliesTitle"));
    expect(container.querySelector(`[role="alert"]`)).toBeNull();
  });
});
