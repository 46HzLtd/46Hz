// @vitest-environment jsdom
// The counselor pool on the user side (people aged 14 to 17): no way into the peer pool, a counselor panel where it
// would be (also on a `403 MINOR_PEER_REPLY`), notes that a counselor answers, and counselors' replies marked and
// readable in the inbox even while the letter page masks them. Older servers send none of the flags: today's screens.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
const nav = vi.hoisted(() => ({ pathname: "/", search: new URLSearchParams() }));
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => nav.search,
  usePathname: () => nav.pathname
}));
vi.mock("@/lib/api/endpoints", () => ({
  claimLetter: vi.fn(),
  confirmLetter: vi.fn(),
  cancelLetterDraft: vi.fn(),
  getInbox: vi.fn(),
  getLetter: vi.fn(),
  getLetterDraft: vi.fn(),
  getPublicConfig: vi.fn(),
  getReplyPool: vi.fn(),
  onboard: vi.fn(),
  recoverSession: vi.fn(),
  releaseLetter: vi.fn(),
  submitFeedback: vi.fn(),
  submitSatisfaction: vi.fn(),
  updatePreferences: vi.fn(() => Promise.resolve({}))
}));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: vi.fn() }));

const MINOR = { id: "u-minor", suspended: false, ageRange: "UNDER_18", counselorOnly: true };
const ADULT = { id: "u-adult", suspended: false, ageRange: "ADULT", counselorOnly: false };
const session = {
  status: "ready" as const,
  me: null,
  user: MINOR as Record<string, unknown> | null,
  staffRole: null,
  staff: null,
  staffCapabilities: null,
  isSysAdmin: false,
  localeOptions: [{ value: "en_US", label: "English" }],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { MobileBottomNav } from "@/components/mobile-bottom-nav";
import { HomeView } from "@/components/views/HomeView";
import { InboxView, bannerKey } from "@/components/views/InboxView";
import { LetterDetailView } from "@/components/views/LetterDetailView";
import { OnboardingView } from "@/components/views/OnboardingView";
import { ReplyComposeView } from "@/components/views/ReplyComposeView";
import { ReplyPoolView } from "@/components/views/ReplyPoolView";
import { WriteReviewView } from "@/components/views/WriteReviewView";
import { ApiError } from "@/lib/api/client";
import {
  claimLetter,
  confirmLetter,
  getInbox,
  getLetter,
  getLetterDraft,
  getPublicConfig,
  getReplyPool
} from "@/lib/api/endpoints";
import type { InboxResponse, LetterDetailResponse, PoolResponse, PublicConfig } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, translate } from "@/lib/i18n";

const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);

let root: Root | undefined;
let container: HTMLDivElement;

async function render(node: React.ReactNode, { config = false } = {}) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  const tree = <I18nProvider locale="en_US">{node}</I18nProvider>;
  await act(async () => {
    root?.render(config ? <ConfigProvider>{tree}</ConfigProvider> : tree);
  });
  for (let turn = 0; turn < 4; turn++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
  return container.textContent ?? "";
}

const panel = () => container.querySelector('[data-testid="counselor-only-panel"]');

const POOL: PoolResponse = { aiRanked: false, leaseDurationMinutes: 46, letters: [], matchReasons: {}, recommendedIds: [] };

beforeEach(() => {
  session.user = MINOR;
  nav.pathname = "/";
  nav.search = new URLSearchParams();
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

describe("the peer pool for someone aged 14 to 17", () => {
  it("shows the counselor panel without asking for the pool when the profile says so", async () => {
    const text = await render(<ReplyPoolView />);
    expect(panel()).not.toBeNull();
    expect(text).toContain(en("reply.counselorOnlyTitle"));
    expect(text).toContain(en("reply.counselorOnlyBody"));
    expect(getReplyPool).not.toHaveBeenCalled();
    // Ways on: writing a letter and the inbox, never the pool.
    const hrefs = Array.from(container.querySelectorAll("a")).map((a) => a.getAttribute("href"));
    expect(hrefs).toEqual(["/write", "/inbox"]);
  });

  it("follows the pool's own answer and the refusal code when the profile is older", async () => {
    session.user = { ...MINOR, counselorOnly: undefined };
    vi.mocked(getReplyPool).mockResolvedValueOnce({ ...POOL, counselorOnly: true });
    await render(<ReplyPoolView />);
    expect(getReplyPool).toHaveBeenCalledTimes(1);
    expect(panel()).not.toBeNull();
    act(() => root?.unmount());
    container.remove();

    vi.mocked(getReplyPool).mockRejectedValueOnce(new ApiError(403, "MINOR_PEER_REPLY"));
    await render(<ReplyPoolView />);
    expect(panel()).not.toBeNull();
  });

  it("keeps the pool for adults and for servers that send no flag", async () => {
    session.user = ADULT;
    vi.mocked(getReplyPool).mockResolvedValueOnce(POOL);
    const text = await render(<ReplyPoolView />);
    expect(panel()).toBeNull();
    expect(text).toContain(en("reply.noLettersTitle"));
  });

  it("claims nothing on a reply page and shows the panel for the refusal code", async () => {
    nav.pathname = "/reply/l-1/";
    window.history.pushState({}, "", "/reply/l-1/");
    await render(<ReplyComposeView />);
    expect(panel()).not.toBeNull();
    expect(claimLetter).not.toHaveBeenCalled();
    act(() => root?.unmount());
    container.remove();

    session.user = { ...MINOR, counselorOnly: undefined };
    vi.mocked(claimLetter).mockRejectedValueOnce(new ApiError(403, "MINOR_PEER_REPLY"));
    await render(<ReplyComposeView />);
    expect(claimLetter).toHaveBeenCalledWith("l-1");
    expect(panel()).not.toBeNull();
    window.history.pushState({}, "", "/");
  });

  it("leaves the pool out of the navigation and the home page", async () => {
    await render(<MobileBottomNav />);
    expect(container.querySelector('a[href="/reply"]')).toBeNull();
    expect(container.querySelector('a[href="/write"]')).not.toBeNull();
    act(() => root?.unmount());
    container.remove();

    await render(<HomeView />);
    expect(container.querySelector('a[href="/reply"]')).toBeNull();
    act(() => root?.unmount());
    container.remove();

    session.user = ADULT;
    await render(<MobileBottomNav />);
    expect(container.querySelector('a[href="/reply"]')).not.toBeNull();
  });
});

describe("letters answered by counselors", () => {
  const inbox = (overrides: Partial<InboxResponse> = {}): InboxResponse => ({
    letters: [
      {
        createdAt: "2026-11-20T00:00:00Z",
        desiredReplyType: "COMFORT",
        emotionTags: [],
        id: "l-1",
        masked: true,
        maxReplies: 7,
        pool: "COUNSELOR",
        processedText: null,
        replyCount: 0,
        riskLevel: "SENSITIVE",
        situationTags: [],
        status: "APPROVED"
      } as InboxResponse["letters"][number]
    ],
    receivedReplies: [
      {
        coachedText: "Thank you for trusting us with this. You are not alone.",
        createdAt: "2026-11-21T00:00:00Z",
        deliveredAt: "2026-11-21T00:46:00Z",
        feedbackGiven: false,
        fromCounselor: true,
        id: "r-c",
        letterId: "l-1"
      },
      {
        coachedText: "A peer's words that belong on the letter page",
        createdAt: "2026-11-21T00:00:00Z",
        deliveredAt: "2026-11-21T00:46:00Z",
        feedbackGiven: false,
        id: "r-p",
        letterId: "l-2"
      }
    ],
    sentReplies: [],
    ...overrides
  });

  it("marks the letter a counselor answered in the inbox and leaves the reading to the letter page", async () => {
    vi.mocked(getInbox).mockResolvedValueOnce(inbox());
    const text = await render(<InboxView />);
    // The letter card says a counselor answers it, and that one did; it opens the letter page, where the answer is.
    expect(text).toContain(en("letter.counselorPoolBadge"));
    expect(text).toContain(en("letter.counselorReplyBadge"));
    expect(container.querySelector('a[href="/letters/l-1"]')).not.toBeNull();
    // No reply text is repeated in the inbox (the letter page shows it, masked letter or not).
    expect(text).not.toContain("You are not alone.");
    expect(text).not.toContain("A peer's words");
    expect(container.querySelector('[data-testid="inbox-counselor-reply"]')).toBeNull();
    // No way into the pool from the empty "sent replies" column.
    expect(container.querySelector('a[href="/reply"]')).toBeNull();
    expect(text).toContain(en("reply.counselorOnlyBody"));
  });

  it("says nothing about a counselor's answer on a letter no counselor has answered", async () => {
    vi.mocked(getInbox).mockResolvedValueOnce(inbox({ receivedReplies: [] }));
    const text = await render(<InboxView />);
    expect(text).toContain(en("letter.counselorPoolBadge"));
    expect(text).not.toContain(en("letter.counselorReplyBadge"));
  });

  it("says a counselor will answer after a counselor-pool letter was sent", async () => {
    expect(bannerKey("submitted", new URLSearchParams("submitted=1&counselor=1"))).toBe("letter.counselorSubmitSuccess");
    expect(bannerKey("submitted", new URLSearchParams("submitted=1"))).toBe("letter.submitSuccess");
    nav.search = new URLSearchParams("submitted=1&counselor=1");
    vi.mocked(getInbox).mockResolvedValueOnce(inbox({ receivedReplies: [] }));
    const text = await render(<InboxView />);
    expect(text).toContain(en("letter.counselorSubmitSuccess"));
    expect(text).not.toContain(en("letter.submitSuccess"));
  });

  it("keeps today's inbox for adults", async () => {
    session.user = ADULT;
    vi.mocked(getInbox).mockResolvedValueOnce(inbox({ letters: [], receivedReplies: [] }));
    await render(<InboxView />);
    expect(container.querySelector('[data-testid="inbox-counselor-reply"]')).toBeNull();
    expect(container.querySelector('a[href="/reply"]')).not.toBeNull();
  });

  const detail = (overrides: Partial<LetterDetailResponse> = {}): LetterDetailResponse => ({
    availableAt: "2026-11-20T00:00:00Z",
    comments: [],
    createdAt: "2026-11-20T00:00:00Z",
    desiredReplyType: "COMFORT",
    emotionTags: [],
    id: "l-1",
    isAuthor: true,
    language: "en_US",
    masked: false,
    maxReplies: 7,
    pool: "COUNSELOR",
    processedText: "A letter written at fifteen.",
    rawText: "A letter written at fifteen.",
    replies: [
      {
        coachedText: "A counselor's careful answer.",
        createdAt: "2026-11-21T00:00:00Z",
        deliveredAt: "2026-11-21T00:46:00Z",
        feedbackGiven: false,
        fromCounselor: true,
        id: "r-c",
        isMine: false,
        status: "APPROVED"
      }
    ],
    resonance: {
      canExpand: false,
      current: 1,
      defaultMaxReplies: 7,
      expanded: false,
      expandedMaxReplies: 15,
      fulfilled: false,
      max: 7,
      nodeLabels: []
    },
    riskLevel: "NORMAL",
    situationTags: [],
    status: "APPROVED",
    ...overrides
  });

  /** What stands above a reply, before its time. */
  const from = (key: string) => en(key).split("{time}")[0];
  const unfold = () =>
    act(async () => {
      [...container.querySelectorAll("button")].find((b) => b.textContent === en("letter.unfold"))?.click();
    });

  it("marks a counselor's reply on the letter page and shows no resonance meter", async () => {
    window.history.pushState({}, "", "/letters/l-1/");
    vi.mocked(getLetter).mockResolvedValueOnce(detail());
    const text = await render(<LetterDetailView />);
    expect(text).toContain("A counselor's careful answer.");
    expect(text).toContain(from("letter.replyFromStaff"));
    expect(text).not.toContain(from("letter.replyFromOther"));
    await unfold();
    expect(container.textContent).toContain("A letter written at fifteen.");
    expect(container.querySelector(`[aria-label="${en("resonance.title")}"]`)).toBeNull();
    window.history.pushState({}, "", "/");
  });

  it.each([
    ["SENSITIVE", "APPROVED"],
    ["HIGH", "ROUTED_TO_SUPPORT"]
  ] as const)("shows a %s counselor-pool letter's counselor reply while the letter stays masked", async (riskLevel, status) => {
    window.history.pushState({}, "", "/letters/l-1/");
    const masked = detail({ masked: true, processedText: null, rawText: null, riskLevel, status });
    // A peer reply never belongs on a masked letter's page, even if one were sent along.
    masked.replies = [
      ...masked.replies,
      { ...masked.replies[0], id: "r-p", fromCounselor: false, coachedText: "A peer's words that stay hidden." }
    ];
    vi.mocked(getLetter).mockResolvedValueOnce(masked);
    const text = await render(<LetterDetailView />);
    expect(text).toContain("A counselor's careful answer.");
    expect(text).toContain(from("letter.replyFromStaff"));
    expect(text).not.toContain("A peer's words that stay hidden.");
    expect(text).not.toContain(from("letter.replyFromOther"));
    // The writer can still tell the counselor how the reply felt.
    expect(text).toContain(en("letter.replyFeedbackTitle"));
    // The answer is here, so neither the waiting note nor peer wording is shown; the letter text stays hidden.
    expect(text).not.toContain(en("letter.counselorPoolNote"));
    expect(text).not.toContain(en("letter.noPeerRepliesTitle"));
    expect(text).not.toContain("A letter written at fifteen.");
    expect(container.querySelector(`[aria-label="${en("resonance.title")}"]`)).toBeNull();
    window.history.pushState({}, "", "/");
  });

  it("says a counselor answers a masked counselor-pool letter until the answer arrives", async () => {
    window.history.pushState({}, "", "/letters/l-1/");
    vi.mocked(getLetter).mockResolvedValueOnce(
      detail({ masked: true, processedText: null, rawText: null, replies: [], riskLevel: "HIGH", status: "ROUTED_TO_SUPPORT" })
    );
    const text = await render(<LetterDetailView />);
    expect(text).toContain(en("letter.counselorPoolNote"));
    expect(text).not.toContain(en("letter.noPeerRepliesTitle"));
    window.history.pushState({}, "", "/");
  });

  it("keeps the meter and the peer wording for a peer letter (or an older server)", async () => {
    window.history.pushState({}, "", "/letters/l-1/");
    session.user = ADULT;
    const peer = detail({ pool: undefined });
    peer.replies = [{ ...peer.replies[0], fromCounselor: undefined }];
    vi.mocked(getLetter).mockResolvedValueOnce(peer);
    const text = await render(<LetterDetailView />);
    expect(text).toContain(from("letter.replyFromOther"));
    expect(text).not.toContain(from("letter.replyFromStaff"));
    await unfold();
    expect(container.querySelector(`[aria-label="${en("resonance.title")}"]`)).not.toBeNull();
    window.history.pushState({}, "", "/");
  });
});

describe("writing as someone aged 14 to 17", () => {
  it("notes on the review page that a counselor answers, and says it again on the inbox", async () => {
    nav.search = new URLSearchParams("id=l-1");
    vi.mocked(getLetterDraft).mockResolvedValueOnce({
      createdAt: "2026-11-20T00:00:00Z",
      desiredReplyType: "COMFORT",
      emotionTags: [],
      id: "l-1",
      processedText: "A letter written at fifteen, long enough to send.",
      rawText: "A letter written at fifteen, long enough to send.",
      riskLevel: "SENSITIVE",
      safetyRouted: false,
      situationTags: [],
      status: "DRAFT"
    } as never);
    vi.mocked(confirmLetter).mockResolvedValueOnce({
      letter: { id: "l-1", masked: true, pool: "COUNSELOR", processedText: "x", riskLevel: "SENSITIVE", status: "PENDING" },
      reprocessed: false,
      routedToSupport: false
    });
    const text = await render(<WriteReviewView />);
    expect(container.querySelector('[data-testid="review-counselor-note"]')).not.toBeNull();
    expect(text).toContain(en("letter.counselorPoolNote"));
    const form = container.querySelector("form") as HTMLFormElement;
    await act(async () => form.requestSubmit());
    for (let turn = 0; turn < 4; turn++) {
      await act(async () => Promise.resolve());
    }
    expect(router.push).toHaveBeenCalledWith("/inbox?submitted=1&counselor=1");
  });

  it("explains the counselor pool at onboarding only for under 18 on a server that has it", async () => {
    session.user = null;
    vi.mocked(getPublicConfig).mockResolvedValue({
      counselorPool: true,
      privacy: { originRetentionMonths: 3, troublingRetentionMonths: 12 }
    } as unknown as PublicConfig);
    await render(<OnboardingView />, { config: true });
    const note = () => container.querySelector('[data-testid="onboarding-under18-note"]');
    expect(note()).toBeNull();
    const under18 = container.querySelector('input[name="ageRange"][value="UNDER_18"]') as HTMLInputElement;
    await act(async () => under18.click());
    expect(note()?.textContent).toBe(en("onboarding.under18CounselorNote"));
    act(() => root?.unmount());
    container.remove();

    // An older server has no counselor pool: nothing is said about counselors.
    vi.mocked(getPublicConfig).mockResolvedValue({
      privacy: { originRetentionMonths: 3, troublingRetentionMonths: 12 }
    } as unknown as PublicConfig);
    await render(<OnboardingView />, { config: true });
    await act(async () => (container.querySelector('input[name="ageRange"][value="UNDER_18"]') as HTMLInputElement).click());
    expect(note()).toBeNull();
  });
});
