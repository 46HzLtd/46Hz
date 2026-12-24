// @vitest-environment jsdom
// Staff views of the automatic reply screen: the risk badge and filter on /admin/replies (refetched on a crisis
// alert), and on /admin/replies/[id] the screening result, the approve-with-lower-risk control for a HIGH reply and
// the server's 422 for an approval without one.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const nav = vi.hoisted(() => ({ search: new URLSearchParams(), pathname: "/admin/replies" }));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => nav.search,
  usePathname: () => nav.pathname
}));
vi.mock("@/lib/api/endpoints", () => ({
  correctTrustScore: vi.fn(),
  getAdminReply: vi.fn(),
  getPublicConfig: vi.fn(),
  listAdminReplies: vi.fn(),
  moderate: vi.fn()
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

import { AdminRepliesView, replyRiskParam, riskLabelKey } from "@/components/views/AdminRepliesView";
import { riskTone } from "@/lib/routing";
import { AdminReplyDetailView } from "@/components/views/AdminReplyDetailView";
import { ApiError } from "@/lib/api/client";
import { correctTrustScore, getAdminReply, listAdminReplies, moderate } from "@/lib/api/endpoints";
import type { AdminReplyDetail, AdminReplyItem, AdminReplyListResponse } from "@/lib/api/types.gen";
import { useHzEvent } from "@/lib/events/provider";
import { I18nProvider, translate } from "@/lib/i18n";

const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);

const ITEM: AdminReplyItem = {
  coachedText: "A coached reply that is long enough.",
  createdAt: "2026-11-22T00:00:00Z",
  deliveredAt: null,
  id: "r-1",
  letterId: "l-1",
  letterProcessedText: "the letter",
  responderHandle: "Letter ABCDE",
  responderTrustScore: 50,
  status: "PENDING"
};

function listResponse(items: AdminReplyItem[]): AdminReplyListResponse {
  return {
    appliedFilters: { date: null, month: "2026-11", sort: "desc", status: null, timeZone: "UTC", today: false },
    calendar: {
      daysInMonth: 30,
      firstWeekday: 0,
      key: "2026-11",
      month: 11,
      nextMonth: "2026-12",
      previousMonth: "2026-10",
      statsByDate: {},
      timeZone: "UTC",
      truncated: false,
      year: 2026
    },
    filteredCount: items.length,
    items,
    page: 1,
    pageSize: 50,
    statusCounts: { ALL: items.length, APPROVED: 0, PENDING: items.length, REJECTED: 0 },
    totalCount: items.length,
    totalPages: 1
  };
}

const DETAIL: AdminReplyDetail = {
  allowedStatusTransitions: ["APPROVED", "REJECTED"],
  coachedText: "A coached reply that is long enough.",
  createdAt: "2026-11-22T00:00:00Z",
  deliveredAt: null,
  dispatchedAt: null,
  id: "r-1",
  letterId: "l-1",
  letterProcessedText: "the letter",
  rawText: "A raw reply that is long enough.",
  responderHandle: "Letter ABCDE",
  responderTrustScore: 50,
  riskLevel: "HIGH",
  status: "PENDING",
  updatedAt: "2026-11-22T00:00:00Z"
};

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let turn = 0; turn < 4; turn++) {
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

/** Picks `value` in the ModerationSelect named `name` (whose trigger has the same id) by clicking its options. */
async function choose(name: string, value: string) {
  const hidden = () => container.querySelector<HTMLInputElement>(`input[type="hidden"][name="${name}"]`);
  const count = async () => {
    await act(async () => container.querySelector<HTMLButtonElement>(`#${name}`)?.click());
    return container.querySelectorAll(`#${name}-listbox [role="option"]`).length;
  };
  const total = await count();
  for (let index = 0; index < total; index++) {
    if (index > 0) await count();
    const option = container.querySelectorAll<HTMLButtonElement>(`#${name}-listbox [role="option"]`)[index];
    await act(async () => option.click());
    if (hidden()?.value === value) return;
  }
  throw new Error(`no option ${value} in ${name}`);
}

async function save() {
  const form = container.querySelector("form") as HTMLFormElement;
  await act(async () => form.requestSubmit());
  await settle();
}

beforeEach(() => {
  nav.search = new URLSearchParams();
  nav.pathname = "/admin/replies";
  window.history.replaceState({}, "", "/admin/replies");
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

describe("reply risk helpers", () => {
  it("label and colour every screening result, and drop a risk filter the server would refuse", () => {
    expect(riskTone("NORMAL")).toBe("good");
    expect(riskTone("SENSITIVE")).toBe("warning");
    expect(riskTone("HIGH")).toBe("danger");
    expect(riskTone("BLOCKED")).toBe("danger");
    expect(riskTone(null)).toBe("neutral");
    expect(riskLabelKey("HIGH")).toBe("status.HIGH");
    expect(riskLabelKey("SEVERE")).toBe("status.unrecognized");
    expect(replyRiskParam("BLOCKED")).toBe("BLOCKED");
    expect(replyRiskParam("ALL")).toBeUndefined();
    expect(replyRiskParam("high")).toBeUndefined();
    expect(replyRiskParam(undefined)).toBeUndefined();
  });
});

describe("AdminRepliesView", () => {
  it("shows each reply's screening result and refetches on a crisis alert", async () => {
    vi.mocked(listAdminReplies).mockResolvedValue(
      listResponse([
        { ...ITEM, id: "r-high", riskLevel: "HIGH" },
        { ...ITEM, id: "r-old" }
      ])
    );
    await render(<AdminRepliesView />);
    const text = container.textContent ?? "";
    expect(text).toContain(`${en("admin.filterRiskLabel")}: ${en("status.HIGH")}`);
    // A reply from before screening has no badge.
    expect(text.split(`${en("admin.filterRiskLabel")}: `).length - 1).toBe(1);

    const alertCalls = vi.mocked(useHzEvent).mock.calls.filter(([name]) => name === "moderation.alert");
    expect(alertCalls.at(-1)?.[2]).toEqual({ enabled: true });
    expect(listAdminReplies).toHaveBeenCalledTimes(1);
    await act(async () => (alertCalls.at(-1)?.[1] as () => void)());
    expect(listAdminReplies).toHaveBeenCalledTimes(2);
  });

  it("filters by risk from the URL and offers risk chips", async () => {
    nav.search = new URLSearchParams("risk=HIGH");
    vi.mocked(listAdminReplies).mockResolvedValue(listResponse([{ ...ITEM, riskLevel: "HIGH" }]));
    await render(<AdminRepliesView />);
    expect(vi.mocked(listAdminReplies).mock.calls[0][0]).toMatchObject({ risk: "HIGH" });
    const chips = Array.from(container.querySelectorAll<HTMLAnchorElement>("a[href]"))
      .map((a) => a.getAttribute("href"))
      .filter((href) => href?.includes("risk="));
    expect(chips).toEqual(expect.arrayContaining(["/admin/replies?risk=BLOCKED", "/admin/replies?risk=NORMAL"]));
    expect(container.querySelector('a[aria-current="true"][href="/admin/replies?risk=HIGH"]')).not.toBeNull();
    // The active filter bar names it.
    expect(container.textContent).toContain(`${en("admin.filterRiskLabel")}: ${en("status.HIGH")}`);
  });

  it("asks the server without a risk it does not know", async () => {
    nav.search = new URLSearchParams("risk=SEVERE");
    vi.mocked(listAdminReplies).mockResolvedValue(listResponse([]));
    await render(<AdminRepliesView />);
    expect(vi.mocked(listAdminReplies).mock.calls[0][0]?.risk).toBeUndefined();
  });
});

describe("AdminReplyDetailView", () => {
  beforeEach(() => {
    window.history.replaceState({}, "", "/admin/replies/r-1");
    nav.pathname = "/admin/replies/r-1";
  });

  it("approves a HIGH reply only with the lower risk the moderator chose", async () => {
    vi.mocked(getAdminReply).mockResolvedValue(DETAIL);
    vi.mocked(moderate).mockResolvedValue({ status: "APPROVED" } as never);
    await render(<AdminReplyDetailView />);
    expect(container.textContent).toContain(`${en("admin.replyRiskLabel")}: ${en("status.HIGH")}`);
    expect(container.textContent).toContain(en("admin.replyHighRiskNotice"));
    expect(container.querySelector("#riskLevel")).not.toBeNull();

    await choose("status", "APPROVED");
    await choose("riskLevel", "SENSITIVE");
    await save();
    expect(moderate).toHaveBeenCalledWith({
      targetType: "REPLY",
      targetId: "r-1",
      status: "APPROVED",
      riskLevel: "SENSITIVE",
      reason: null
    });
  });

  it("never sends a lower risk with a rejection, so a rejected reply keeps the screen's risk", async () => {
    vi.mocked(getAdminReply).mockResolvedValue(DETAIL);
    vi.mocked(moderate).mockResolvedValue({ status: "REJECTED" } as never);
    await render(<AdminReplyDetailView />);
    // The moderator first lowers the risk, then rejects after all.
    await choose("riskLevel", "NORMAL");
    await choose("status", "REJECTED");
    await save();
    expect(moderate).toHaveBeenCalledWith({ targetType: "REPLY", targetId: "r-1", status: "REJECTED", reason: null });
    expect(vi.mocked(moderate).mock.calls[0][0]).not.toHaveProperty("riskLevel");
  });

  it("says why the server refused an approval that kept the risk high", async () => {
    vi.mocked(getAdminReply).mockResolvedValue(DETAIL);
    vi.mocked(moderate).mockRejectedValue(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "riskLevel", code: "required" }] as never)
    );
    await render(<AdminReplyDetailView />);
    await choose("status", "APPROVED");
    await save();
    expect(vi.mocked(moderate).mock.calls[0][0]).not.toHaveProperty("riskLevel");
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(en("admin.replyLowerRiskRequired"));
  });

  it("moderates a normal reply exactly as before, without a risk", async () => {
    vi.mocked(getAdminReply).mockResolvedValue({ ...DETAIL, riskLevel: "SENSITIVE" });
    vi.mocked(moderate).mockResolvedValue({ status: "APPROVED" } as never);
    await render(<AdminReplyDetailView />);
    expect(container.querySelector("#riskLevel")).toBeNull();
    expect(container.textContent).not.toContain(en("admin.replyHighRiskNotice"));
    await choose("status", "APPROVED");
    await save();
    expect(moderate).toHaveBeenCalledWith({ targetType: "REPLY", targetId: "r-1", status: "APPROVED", reason: null });
  });

  const restoreForm = () => container.querySelector<HTMLFormElement>('[data-testid="restore-false-positive-form"]');
  const trustForm = () => container.querySelector<HTMLFormElement>('[data-testid="trust-score-form"]');
  const submit = async (form: HTMLFormElement) => {
    await act(async () => form.requestSubmit());
    await settle();
  };
  const fill = async (field: Element | null, value: string) => {
    const prototype = field instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    await act(async () => {
      Object.getOwnPropertyDescriptor(prototype, "value")?.set?.call(field, value);
      field?.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };

  it("restores a reply the screen blocked, with a reason and a risk, and says when it is delivered", async () => {
    vi.mocked(getAdminReply).mockResolvedValueOnce({ ...DETAIL, riskLevel: "BLOCKED", status: "REJECTED", allowedStatusTransitions: [] });
    vi.mocked(moderate).mockResolvedValue({ status: "APPROVED", deliveredAt: "2026-11-22T00:10:00Z" } as never);
    await render(<AdminReplyDetailView />);
    const form = restoreForm() as HTMLFormElement;
    expect(form.textContent).toContain(en("admin.restoreFalsePositiveReplyDesc"));
    await submit(form);
    const reason = form.querySelector("textarea");
    expect(form.querySelector('[role="alert"]')?.textContent).toBe(en("admin.restoreFalsePositiveReasonRequired"));
    expect(document.activeElement).toBe(reason);
    expect(moderate).not.toHaveBeenCalled();

    await fill(reason, " It quotes a film ");
    vi.mocked(getAdminReply).mockResolvedValue({ ...DETAIL, riskLevel: "NORMAL", status: "APPROVED", allowedStatusTransitions: ["REJECTED"] });
    await submit(form);
    expect(moderate).toHaveBeenCalledWith({
      targetType: "REPLY",
      targetId: "r-1",
      action: "RESTORE_FALSE_POSITIVE",
      riskLevel: "NORMAL",
      reason: "It quotes a film"
    });
    expect(restoreForm()).toBeNull();
    expect(container.querySelector('[data-testid="reply-outcome"]')?.textContent).toContain(
      en("admin.replyOutcomeRestored", { time: "" }).split(".")[0]
    );
  });

  it("offers the restore only for an automatic block", async () => {
    vi.mocked(getAdminReply).mockResolvedValue({ ...DETAIL, riskLevel: "HIGH", status: "REJECTED", allowedStatusTransitions: [] });
    await render(<AdminReplyDetailView />);
    expect(restoreForm()).toBeNull();
    expect(trustForm()).not.toBeNull();
  });

  it("corrects the writer's trust score: a whole number, a reason, and both scores in words", async () => {
    vi.mocked(getAdminReply).mockResolvedValue({ ...DETAIL, responderTrustScore: 35 });
    vi.mocked(correctTrustScore).mockResolvedValueOnce({ previousTrustScore: 35, trustScore: 50 });
    await render(<AdminReplyDetailView />);
    const form = trustForm() as HTMLFormElement;
    const [score, reason] = Array.from(form.querySelectorAll("input"));
    const described = (field: HTMLInputElement) =>
      (field.getAttribute("aria-describedby") ?? "").split(" ").map((id) => document.getElementById(id)?.textContent);
    expect(described(score)).toEqual([en("admin.trustCorrectNow", { score: "35" })]);
    for (const wrong of ["", "101", "-1", "5.5", "abc"]) {
      await fill(score, wrong);
      await submit(form);
      expect(described(score)).toContain(en("admin.trustCorrectInvalid", { min: "0", max: "100" }));
      expect(document.activeElement).toBe(score);
    }
    await fill(score, "50");
    await submit(form);
    expect(described(reason)).toContain(en("admin.trustCorrectReasonRequired"));
    expect(correctTrustScore).not.toHaveBeenCalled();

    await fill(reason, " blocked by mistake ");
    vi.mocked(getAdminReply).mockResolvedValue({ ...DETAIL, responderTrustScore: 50 });
    await submit(form);
    expect(correctTrustScore).toHaveBeenCalledWith({
      targetType: "REPLY",
      targetId: "r-1",
      trustScore: 50,
      reason: "blocked by mistake"
    });
    expect(form.querySelector('[role="status"]')?.textContent).toBe(en("admin.trustCorrectDone", { previous: "35", score: "50" }));
    expect(described(score)).toEqual([en("admin.trustCorrectNow", { score: "50" })]);
    expect([score.value, reason.value]).toEqual(["", ""]);
  });

  it("has no trust score to correct on a counselor's reply", async () => {
    vi.mocked(getAdminReply).mockResolvedValue({ ...DETAIL, riskLevel: undefined, status: "APPROVED", fromCounselor: true });
    await render(<AdminReplyDetailView />);
    expect(trustForm()).toBeNull();
  });

  it("says a blocked reply does not go out, and names replies from before screening", async () => {
    vi.mocked(getAdminReply).mockResolvedValue({ ...DETAIL, riskLevel: "BLOCKED", status: "REJECTED", allowedStatusTransitions: [] });
    await render(<AdminReplyDetailView />);
    expect(container.textContent).toContain(en("admin.replyBlockedNotice"));
    expect(container.querySelector("#riskLevel")).toBeNull();
    act(() => root?.unmount());
    container.remove();

    vi.mocked(getAdminReply).mockResolvedValue({ ...DETAIL, riskLevel: undefined });
    await render(<AdminReplyDetailView />);
    expect(container.textContent).toContain(`${en("admin.replyRiskLabel")}: ${en("admin.replyRiskNone")}`);
    expect(container.querySelector("#riskLevel")).toBeNull();
  });
});
