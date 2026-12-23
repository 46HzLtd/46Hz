// @vitest-environment jsdom
// The decision about a letter: approving one means that the people who reply will see it. Without an AI every letter is
// held at SENSITIVE, and an approval at that risk used to leave it approved and seen by nobody, without a word.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const nav = vi.hoisted(() => ({ search: new URLSearchParams(), pathname: "/admin/letters/l-1" }));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => nav.search,
  usePathname: () => nav.pathname
}));
vi.mock("@/lib/api/endpoints", () => ({
  getAdminLetter: vi.fn(),
  getPublicConfig: vi.fn(),
  listAdminLetters: vi.fn(),
  moderate: vi.fn(),
  overrideLetterRisk: vi.fn()
}));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: vi.fn() }));
const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: "MODERATOR",
  staff: null,
  staffCapabilities: null,
  isSysAdmin: false,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminLetterDetailView } from "@/components/views/AdminLetterDetailView";
import { AdminLettersView } from "@/components/views/AdminLettersView";
import { ApiError } from "@/lib/api/client";
import { getAdminLetter, listAdminLetters, moderate } from "@/lib/api/endpoints";
import type { AdminLetterDetail, AdminLetterItem, AdminLetterListResponse, ModerateResponse } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";
import { letterApprovalNeedsNormalRisk, isWithheldFromPeers } from "@/lib/routing";
import { formatDate } from "@/lib/utils";

const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);

/** A letter as it waits while no AI is configured. */
const HELD: AdminLetterDetail = {
  allowedStatusTransitions: ["APPROVED", "REJECTED", "ROUTED_TO_SUPPORT"],
  authorHandle: "Letter ABCDE",
  authorTrustScore: 50,
  availableAt: "2026-12-08T00:00:00Z",
  createdAt: "2026-12-08T00:00:00Z",
  desiredReplyType: "COMFORT",
  dispatchedAt: null,
  emotionTags: [],
  id: "l-1",
  language: "en_US",
  maxReplies: 7,
  needsReview: false,
  pool: "PEER",
  processedText: "Processed letter text",
  rawText: "Raw letter text",
  replyCount: 0,
  riskLevel: "SENSITIVE",
  situationTags: [],
  status: "PENDING",
  updatedAt: "2026-12-08T00:00:00Z"
};
const result = (overrides: Partial<ModerateResponse>): ModerateResponse => ({
  availableAt: "2026-12-08T01:46:00Z",
  event: null,
  riskLevel: "NORMAL",
  status: "APPROVED",
  targetId: "l-1",
  targetType: "LETTER",
  ...overrides
});

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let i = 0; i < 4; i++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

async function render(node: React.ReactNode) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(<I18nProvider locale="en_US">{node}</I18nProvider>);
  });
  await settle();
}

const select = (id: string) => container.querySelector(`#${id}`) as HTMLButtonElement;
async function pick(id: string, label: string) {
  await act(async () => select(id).click());
  const option = Array.from(container.querySelectorAll('[role="option"]')).find((node) => node.textContent === label);
  if (!option) throw new Error(`no option ${label}`);
  await act(async () => (option as HTMLButtonElement).click());
}
const riskNote = () => container.querySelector('[data-testid="letter-risk-note"]') as HTMLElement;
async function save() {
  const button = Array.from(container.querySelectorAll("button")).find((node) => node.textContent === en("admin.saveModeration"));
  await act(async () => button?.click());
  await settle();
}

beforeEach(() => {
  nav.search = new URLSearchParams();
  nav.pathname = "/admin/letters/l-1";
  window.history.replaceState({}, "", "/admin/letters/l-1");
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

describe("the decision about a letter", () => {
  it("approves a held letter at NORMAL, says so before saving and says from when it is seen", async () => {
    vi.mocked(getAdminLetter).mockResolvedValue(HELD);
    vi.mocked(moderate).mockResolvedValue(result({}));
    await render(<AdminLetterDetailView />);
    expect(riskNote().textContent).toBe("");

    await pick("status", en("admin.statusApproved"));
    expect(select("riskLevel").textContent).toContain(en("admin.riskNormal"));
    expect(riskNote().textContent).toBe(en("admin.letterApproveLoweredNote"));
    expect(select("riskLevel").getAttribute("aria-describedby")).toBe(riskNote().id);

    // Another decision takes the risk back to what the letter has.
    await pick("status", en("admin.statusRejected"));
    expect(select("riskLevel").textContent).toContain(en("admin.riskSensitive"));
    expect(riskNote().textContent).toBe("");
    await pick("status", en("admin.statusApproved"));

    vi.mocked(getAdminLetter).mockResolvedValue({ ...HELD, riskLevel: "NORMAL", status: "APPROVED" });
    await save();
    expect(moderate).toHaveBeenCalledWith({
      targetType: "LETTER",
      targetId: "l-1",
      action: "MODERATE",
      status: "APPROVED",
      riskLevel: "NORMAL",
      reason: null
    });
    const outcome = container.querySelector('[data-testid="letter-outcome"]');
    expect(outcome?.textContent).toBe(en("admin.letterOutcomeSeen", { time: formatDate("2026-12-08T01:46:00Z", "en_US") }));
    expect(outcome?.getAttribute("role")).toBe("status");
    expect(container.querySelector('a[href="/admin/letters"]')).not.toBeNull();
  });

  it("never lowers a crisis letter on its own: approving it needs NORMAL named by the moderator", async () => {
    vi.mocked(getAdminLetter).mockResolvedValue({ ...HELD, needsReview: true, riskLevel: "HIGH", status: "ROUTED_TO_SUPPORT" });
    vi.mocked(moderate).mockResolvedValue(result({}));
    await render(<AdminLetterDetailView />);
    expect(container.querySelector('[data-testid="letter-needs-review"]')?.textContent).toBe(en("admin.letterNeedsReviewNote"));

    await pick("status", en("admin.statusApproved"));
    expect(select("riskLevel").textContent).toContain(en("admin.riskHigh"));
    expect(riskNote().textContent).toBe(en("admin.letterApproveNeedsNormal"));
    await save();
    expect(moderate).not.toHaveBeenCalled();
    expect(riskNote().getAttribute("role")).toBe("alert");
    expect(select("riskLevel").getAttribute("aria-invalid")).toBe("true");
    expect(document.activeElement).toBe(select("riskLevel"));

    await pick("riskLevel", en("admin.riskNormal"));
    expect(select("riskLevel").hasAttribute("aria-invalid")).toBe(false);
    await save();
    expect(moderate).toHaveBeenCalledWith(expect.objectContaining({ status: "APPROVED", riskLevel: "NORMAL" }));
  });

  it("saves a crisis letter without a change, which marks it as reviewed", async () => {
    vi.mocked(getAdminLetter).mockResolvedValue({ ...HELD, needsReview: true, riskLevel: "HIGH", status: "ROUTED_TO_SUPPORT" });
    vi.mocked(moderate).mockResolvedValue(result({ riskLevel: "HIGH", status: "ROUTED_TO_SUPPORT" }));
    await render(<AdminLetterDetailView />);
    vi.mocked(getAdminLetter).mockResolvedValue({ ...HELD, riskLevel: "HIGH", status: "ROUTED_TO_SUPPORT" });
    await save();
    expect(moderate).toHaveBeenCalledWith(expect.objectContaining({ status: "ROUTED_TO_SUPPORT", riskLevel: "HIGH" }));
    expect(container.querySelector('[data-testid="letter-needs-review"]')).toBeNull();
    expect(container.querySelector('[data-testid="letter-outcome"]')?.textContent).toBe(en("admin.letterOutcomeSaved"));
  });

  it("says that an approved letter at another risk is seen by nobody, and what a change would do", async () => {
    vi.mocked(getAdminLetter).mockResolvedValue({ ...HELD, allowedStatusTransitions: ["REJECTED"], status: "APPROVED" });
    vi.mocked(moderate).mockResolvedValue(result({ riskLevel: "HIGH" }));
    await render(<AdminLetterDetailView />);
    expect(container.querySelector('[data-testid="letter-withheld"]')?.textContent).toBe(en("admin.letterWithheldNote"));
    expect(container.textContent).toContain(en("admin.badgeWithheld"));

    // Taking a letter out of the pool stays possible, and is said.
    await pick("riskLevel", en("admin.riskHigh"));
    expect(riskNote().textContent).toBe(en("admin.letterWillBeWithheldNote"));
    await save();
    expect(moderate).toHaveBeenCalledWith(expect.objectContaining({ status: "APPROVED", riskLevel: "HIGH" }));
    expect(container.querySelector('[data-testid="letter-outcome"]')?.textContent).toBe(en("admin.letterOutcomeWithheld"));
  });

  it("keeps the choices and the typed reason when the save fails, and explains the server's own refusal", async () => {
    vi.mocked(getAdminLetter).mockResolvedValue(HELD);
    vi.mocked(moderate).mockRejectedValueOnce(new ApiError(0, "INTERNAL"));
    await render(<AdminLetterDetailView />);
    await pick("status", en("admin.statusApproved"));
    const reason = container.querySelector("#reason") as HTMLTextAreaElement;
    const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, "value")?.set;
    await act(async () => {
      setter?.call(reason, "Read twice, kind and calm.");
      reason.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await save();
    expect(container.querySelector('p[role="alert"]')?.textContent).toBe(en("error.INTERNAL"));
    expect((container.querySelector("#reason") as HTMLTextAreaElement).value).toBe("Read twice, kind and calm.");
    expect(select("status").textContent).toContain(en("admin.statusApproved"));

    vi.mocked(moderate).mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "riskLevel", code: "required" }])
    );
    await save();
    expect(select("riskLevel").getAttribute("aria-invalid")).toBe("true");
  });

  it("leaves a counselor-pool letter's risk alone: counselors answer at every risk", async () => {
    vi.mocked(getAdminLetter).mockResolvedValue({ ...HELD, pool: "COUNSELOR" });
    vi.mocked(moderate).mockResolvedValue(result({ riskLevel: "SENSITIVE" }));
    await render(<AdminLetterDetailView />);
    await pick("status", en("admin.statusApproved"));
    expect(riskNote().textContent).toBe("");
    await save();
    expect(moderate).toHaveBeenCalledWith(expect.objectContaining({ status: "APPROVED", riskLevel: "SENSITIVE" }));
    expect(container.querySelector('[data-testid="letter-outcome"]')?.textContent).toBe(en("admin.letterOutcomeSaved"));
  });

  it("uses the same rule as the server", () => {
    for (const risk of ["SENSITIVE", "HIGH", "BLOCKED"] as const) {
      expect(letterApprovalNeedsNormalRisk("PEER", risk)).toBe(true);
      expect(letterApprovalNeedsNormalRisk(undefined, risk), "an older server names no pool").toBe(true);
      expect(letterApprovalNeedsNormalRisk("COUNSELOR", risk)).toBe(false);
      expect(isWithheldFromPeers({ status: "APPROVED", riskLevel: risk })).toBe(true);
      expect(isWithheldFromPeers({ status: "PENDING", riskLevel: risk })).toBe(false);
    }
    expect(letterApprovalNeedsNormalRisk("PEER", "NORMAL")).toBe(false);
  });
});

describe("the letter list", () => {
  const item = (overrides: Partial<AdminLetterItem>): AdminLetterItem => ({
    activeReplyCount: 0,
    authorHandle: "Letter ABCDE",
    authorTrustScore: 50,
    availableAt: "2026-12-08T00:00:00Z",
    createdAt: "2026-12-08T00:00:00Z",
    desiredReplyType: "COMFORT",
    emotionTags: [],
    id: "l-1",
    language: "en_US",
    maxReplies: 7,
    needsReview: false,
    pool: "PEER",
    processedText: "text",
    replyCount: 0,
    riskLevel: "SENSITIVE",
    situationTags: [],
    status: "PENDING",
    ...overrides
  });
  const page = (items: AdminLetterItem[], filteredCount = items.length): AdminLetterListResponse => ({
    appliedFilters: { date: null, month: "2026-12", risk: null, sort: "attention", status: null, tag: null, timeZone: "UTC", today: false },
    calendar: {
      daysInMonth: 31,
      firstWeekday: 2,
      key: "2026-12",
      month: 12,
      nextMonth: "2027-01",
      previousMonth: "2026-11",
      statsByDate: {},
      timeZone: "UTC",
      truncated: false,
      year: 2026
    },
    filteredCount,
    items,
    page: 1,
    pageSize: 50,
    statusCounts: { ALL: 3, APPROVED: 1, DRAFT: 0, PENDING: 1, REJECTED: 0, ROUTED_TO_SUPPORT: 1 },
    totalCount: 3,
    totalPages: 1
  });

  it("asks for what needs a person first and marks undecided crisis letters and hidden approved ones", async () => {
    vi.mocked(listAdminLetters).mockResolvedValue(
      page([
        item({ id: "l-1", needsReview: true, riskLevel: "HIGH", status: "ROUTED_TO_SUPPORT" }),
        item({ id: "l-2" }),
        item({ id: "l-3", status: "APPROVED" })
      ])
    );
    await render(<AdminLettersView />);
    expect(vi.mocked(listAdminLetters).mock.calls[0][0]).toMatchObject({ sort: "attention", filter: undefined });
    const card = (id: string) => container.querySelector(`a[href="/admin/letters/${id}"]`)?.textContent ?? "";
    expect(card("l-1")).toContain(en("admin.badgeUnreviewed"));
    expect(card("l-2")).not.toContain(en("admin.badgeUnreviewed"));
    expect(card("l-2")).not.toContain(en("admin.badgeWithheld"));
    expect(card("l-3")).toContain(en("admin.badgeWithheld"));
    for (const filter of ["unreviewed", "withheld"]) {
      expect(container.querySelector(`a[href="/admin/letters?filter=${filter}"]`), filter).not.toBeNull();
    }
  });

  it("does not say that nothing waits when only this page is empty", async () => {
    nav.search = new URLSearchParams("status=PENDING&page=3");
    vi.mocked(listAdminLetters).mockResolvedValue(page([], 12));
    await render(<AdminLettersView />);
    expect(container.textContent).not.toContain(en("admin.noPendingLetters"));
    expect(container.textContent).toContain(en("admin.emptyPageNotice", { count: "12" }));
    const back = Array.from(container.querySelectorAll("a")).find((a) => a.textContent === en("admin.goFirstPage"));
    expect(back?.getAttribute("href")).toBe("/admin/letters?status=PENDING");
  });
});
