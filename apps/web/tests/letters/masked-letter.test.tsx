// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/letters/l1/"
}));
vi.mock("@/lib/api/endpoints", () => ({ getLetter: vi.fn(), submitFeedback: vi.fn() }));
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

import { LetterCard } from "@/components/letter-card";
import { LetterDetailView } from "@/components/views/LetterDetailView";
import { getLetter } from "@/lib/api/endpoints";
import type { LetterDetailResponse, LetterStatus, RiskLevel } from "@/lib/api/types.gen";
import { I18nProvider, createTranslator } from "@/lib/i18n";
import { maskedNoticeKey } from "@/lib/routing";

const t = createTranslator("en_US");

/** The author's own letter as the server sends it masked: no text, no replies, no comments. */
function maskedDetail(status: LetterStatus, riskLevel: RiskLevel): LetterDetailResponse {
  return {
    availableAt: "2026-11-05T00:00:00Z",
    comments: [],
    createdAt: "2026-11-05T00:00:00Z",
    desiredReplyType: "COMFORT",
    emotionTags: [],
    id: "l1",
    isAuthor: true,
    language: "en_US",
    masked: true,
    maxReplies: 7,
    processedText: null,
    rawText: null,
    replies: [],
    resonance: {
      canExpand: false,
      current: 0,
      defaultMaxReplies: 7,
      expanded: false,
      expandedMaxReplies: 15,
      fulfilled: false,
      max: 7,
      nodeLabels: []
    },
    riskLevel,
    situationTags: [],
    status
  };
}

let root: Root | undefined;
let container: HTMLDivElement;

async function render(node: React.ReactNode) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(<I18nProvider locale="en_US">{node}</I18nProvider>);
  });
  await act(async () => {
    await Promise.resolve();
  });
  return container.textContent ?? "";
}

beforeEach(() => window.history.pushState({}, "", "/letters/l1/"));

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

// Under the AI fail-safe every letter is held SENSITIVE and PENDING for a moderator: it waits, it was not routed away.
describe("a masked letter", () => {
  it("says on its page that it waits for review while pending, and does not close peer replies", async () => {
    vi.mocked(getLetter).mockResolvedValue(maskedDetail("PENDING", "SENSITIVE"));
    const text = await render(<LetterDetailView />);
    expect(getLetter).toHaveBeenCalledWith("l1", expect.anything());
    expect(text).toContain(t("letter.maskedPending"));
    expect(text).not.toContain(t("letter.masked"));
    expect(text).not.toContain(t("letter.noPeerRepliesTitle"));
    expect(text).toContain(t("letter.noRepliesTitle"));
    expect(text).toContain(t("letter.hopedReply"));
  });

  it("keeps the routed-away notice and closed peer replies once routed to support", async () => {
    vi.mocked(getLetter).mockResolvedValue(maskedDetail("ROUTED_TO_SUPPORT", "HIGH"));
    const text = await render(<LetterDetailView />);
    expect(text).toContain(t("letter.masked"));
    expect(text).not.toContain(t("letter.maskedPending"));
    expect(text).toContain(t("letter.noPeerRepliesTitle"));
    expect(text).not.toContain(t("letter.noRepliesTitle"));
    // The notice speaks of the support resources: the way there is on the page.
    expect(container.querySelector('a[href="/support-resources"]')?.textContent).toBe(t("home.crisisButton"));
    // No reply will come, so nobody is asked which one they hope for.
    expect(text).not.toContain(t("letter.hopedReply"));
  });

  it("says the same on its inbox card", async () => {
    const card = {
      id: "l1",
      processedText: null,
      emotionTags: [],
      situationTags: [],
      desiredReplyType: "COMFORT",
      createdAt: "2026-11-05T00:00:00Z",
      masked: true
    } as const;
    const pending = await render(
      <LetterCard letter={{ ...card, status: "PENDING", riskLevel: "SENSITIVE" }} href="/letters/l1" locale="en_US" t={t} />
    );
    expect(pending).toContain(t("letter.maskedPending"));
    expect(pending).not.toContain(t("letter.masked"));
    act(() => root?.unmount());
    container.remove();

    const rejected = await render(
      <LetterCard letter={{ ...card, status: "REJECTED", riskLevel: "BLOCKED" }} href="/letters/l1" locale="en_US" t={t} />
    );
    expect(rejected).toContain(t("letter.masked"));
    expect(rejected).not.toContain(t("letter.maskedPending"));
  });
});

const PEER_WORDING = ["letter.maskedPending", "letter.masked"] as const;

// A letter of someone aged 14 to 17 (pool COUNSELOR) waits for a counselor, not for moderation, and its notice never
// says it was routed away from peers: that line would sit right below the counselor's reply.
describe("a masked counselor-pool letter", () => {
  it("picks the notice by pool and status, and an absent pool is the peer pool", () => {
    expect(maskedNoticeKey("PENDING", "COUNSELOR")).toBe("letter.maskedCounselorPending");
    for (const status of ["APPROVED", "ROUTED_TO_SUPPORT", "REJECTED"] as const) {
      expect(maskedNoticeKey(status, "COUNSELOR")).toBe("letter.maskedCounselor");
    }
    expect(maskedNoticeKey("PENDING", "PEER")).toBe("letter.maskedPending");
    expect(maskedNoticeKey("PENDING", undefined)).toBe("letter.maskedPending");
    expect(maskedNoticeKey("ROUTED_TO_SUPPORT", null)).toBe("letter.masked");
  });

  it("says on its page that a counselor will read it while it waits", async () => {
    vi.mocked(getLetter).mockResolvedValue({ ...maskedDetail("PENDING", "SENSITIVE"), pool: "COUNSELOR" });
    const text = await render(<LetterDetailView />);
    expect(text).toContain(t("letter.maskedCounselorPending"));
    for (const key of PEER_WORDING) expect(text).not.toContain(t(key));
  });

  it("shows the counselor's reply first and keeps the notice with the way to help in sight, in no peer wording", async () => {
    vi.mocked(getLetter).mockResolvedValue({
      ...maskedDetail("APPROVED", "SENSITIVE"),
      pool: "COUNSELOR",
      replies: [
        {
          id: "r1",
          isMine: false,
          status: "APPROVED",
          coachedText: "Thank you for writing. Take your time.",
          createdAt: "2026-11-05T00:00:00Z",
          deliveredAt: "2026-11-05T00:01:00Z",
          feedbackGiven: false,
          fromCounselor: true
        }
      ]
    });
    const text = await render(<LetterDetailView />);
    expect(text).toContain(t("letter.maskedCounselor"));
    expect(text).toContain("Thank you for writing. Take your time.");
    for (const key of PEER_WORDING) expect(text).not.toContain(t(key));
    expect(text.indexOf("Thank you for writing.")).toBeLessThan(text.indexOf(t("letter.maskedCounselor")));
    expect(container.querySelector('a[href="/support-resources"]')).not.toBeNull();
  });

  it("says the same on its inbox card", async () => {
    const card = {
      id: "l1",
      processedText: null,
      emotionTags: [],
      situationTags: [],
      desiredReplyType: "COMFORT",
      createdAt: "2026-11-05T00:00:00Z",
      masked: true,
      pool: "COUNSELOR"
    } as const;
    const pending = await render(
      <LetterCard letter={{ ...card, status: "PENDING", riskLevel: "SENSITIVE" }} href="/letters/l1" locale="en_US" t={t} />
    );
    expect(pending).toContain(t("letter.maskedCounselorPending"));
    for (const key of PEER_WORDING) expect(pending).not.toContain(t(key));
    act(() => root?.unmount());
    container.remove();

    const answered = await render(
      <LetterCard
        letter={{ ...card, status: "APPROVED", riskLevel: "SENSITIVE" }}
        counselorReplied
        href="/letters/l1"
        locale="en_US"
        t={t}
      />
    );
    expect(answered).toContain(t("letter.maskedCounselor"));
    for (const key of PEER_WORDING) expect(answered).not.toContain(t(key));
  });
});

describe("a pending-masking letter", () => {
  it("says that it is being masked on the detail view and on the inbox card", async () => {
    vi.mocked(getLetter).mockResolvedValue({
      ...maskedDetail("PENDING", "NORMAL"),
      masked: false,
      maskState: "PENDING"
    });
    const detailText = await render(<LetterDetailView />);
    expect(detailText).toContain(t("letter.maskingPendingNotice"));
    act(() => root?.unmount());
    container.remove();

    const cardText = await render(
      <LetterCard
        letter={{
          id: "l1",
          processedText: null,
          emotionTags: [],
          situationTags: [],
          desiredReplyType: "COMFORT",
          riskLevel: "NORMAL",
          status: "PENDING",
          createdAt: "2026-11-05T00:00:00Z",
          masked: false,
          maskState: "PENDING"
        }}
        href="/letters/l1"
        locale="en_US"
        t={t}
      />
    );
    expect(cardText).toContain(t("letter.maskingPending"));
    expect(cardText).toContain(t("letter.maskingPendingNotice"));
  });
});
