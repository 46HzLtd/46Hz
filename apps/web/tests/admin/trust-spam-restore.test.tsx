// @vitest-environment jsdom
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
  getReplyPool: vi.fn(),
  moderate: vi.fn(),
  overrideLetterRisk: vi.fn()
}));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: vi.fn() }));

const session = {
  status: "ready",
  me: null,
  user: {
    id: "u1",
    anonymousHandle: "Letter ABCDE",
    ageRange: "ADULT",
    counselorOnly: false,
    preferredReplyType: "COMFORT",
    language: "ko_KR",
    themePreference: "system",
    trustScore: 10,
    suspended: false,
    suspendedAt: null,
    createdAt: "2026-12-01T00:00:00Z",
    hasMigrationCode: true
  },
  staffRole: "ADMIN",
  staff: null,
  staffCapabilities: null,
  isSysAdmin: true,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminLetterDetailView } from "@/components/views/AdminLetterDetailView";
import { ReplyPoolView } from "@/components/views/ReplyPoolView";
import { getAdminLetter, getReplyPool, moderate } from "@/lib/api/endpoints";
import type { AdminLetterDetail } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";

const BASE_LETTER: AdminLetterDetail = {
  allowedStatusTransitions: ["APPROVED", "REJECTED", "ROUTED_TO_SUPPORT"],
  authorHandle: "Letter LOW01",
  authorTrustScore: 22,
  availableAt: "2026-12-08T00:00:00Z",
  createdAt: "2026-12-08T00:00:00Z",
  desiredReplyType: "COMFORT",
  dispatchedAt: null,
  emotionTags: ["lonely"],
  id: "l-1",
  language: "ko_KR",
  maxReplies: 7,
  processedText: "Processed letter text",
  rawText: "Raw letter text",
  replyCount: 0,
  riskLevel: "NORMAL",
  situationTags: ["work"],
  status: "PENDING",
  updatedAt: "2026-12-08T00:00:00Z"
};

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
    root?.render(<I18nProvider locale="ko_KR">{node}</I18nProvider>);
  });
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

describe("AdminLetterDetailView spam reject, low-trust badge, and false-positive restore", () => {
  it("shows low-trust badge and sends spam: true when clicking Reject as spam", async () => {
    vi.mocked(getAdminLetter).mockResolvedValue(BASE_LETTER);
    vi.mocked(moderate).mockResolvedValue({
      event: null,
      status: "REJECTED",
      targetId: "l-1",
      targetType: "LETTER"
    });

    await render(<AdminLetterDetailView />);

    expect(container.querySelector('[data-testid="low-trust-badge"]')?.textContent).toContain("22");
    expect(container.querySelector('[data-testid="restore-false-positive-form"]')).toBeNull();

    const spamBtn = container.querySelector('[data-testid="reject-as-spam-button"]') as HTMLButtonElement;
    expect(spamBtn).not.toBeNull();
    await act(async () => {
      spamBtn.click();
    });
    await settle();

    expect(moderate).toHaveBeenCalledWith({
      targetType: "LETTER",
      targetId: "l-1",
      action: "MODERATE",
      status: "REJECTED",
      riskLevel: "NORMAL",
      spam: true
    });
  });

  it("renders false-positive restore form on REJECTED/BLOCKED letters, validates reason, and submits RESTORE_FALSE_POSITIVE", async () => {
    vi.mocked(getAdminLetter).mockResolvedValue({
      ...BASE_LETTER,
      allowedStatusTransitions: [],
      riskLevel: "BLOCKED",
      status: "REJECTED"
    });
    vi.mocked(moderate).mockResolvedValue({
      event: null,
      status: "APPROVED",
      targetId: "l-1",
      targetType: "LETTER"
    });

    await render(<AdminLetterDetailView />);

    const form = container.querySelector('[data-testid="restore-false-positive-form"]') as HTMLFormElement;
    expect(form).not.toBeNull();
    expect(container.querySelector('[data-testid="reject-as-spam-button"]')).toBeNull();

    // Empty reason stays blocked inline.
    await act(async () => {
      form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });
    expect(moderate).not.toHaveBeenCalled();
    expect(form.textContent).toContain(translate("ko_KR", "admin.restoreFalsePositiveReasonRequired"));

    // Filling a clear reason submits RESTORE_FALSE_POSITIVE with NORMAL risk.
    const reasonBox = form.querySelector('textarea[name="reason"]') as HTMLTextAreaElement;
    const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, "value")?.set;
    await act(async () => {
      setter?.call(reasonBox, "비유적 표현으로 확인되어 오탐 복구합니다.");
      reasonBox.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    });
    await settle();

    expect(moderate).toHaveBeenCalledWith({
      targetType: "LETTER",
      targetId: "l-1",
      action: "RESTORE_FALSE_POSITIVE",
      riskLevel: "NORMAL",
      reason: "비유적 표현으로 확인되어 오탐 복구합니다."
    });
  });
});

describe("ReplyPoolView trust-restricted panel", () => {
  it("shows calm trust-restricted notice with own write/inbox/EXIT links when pool returns trustRestricted: true", async () => {
    nav.pathname = "/reply";
    vi.mocked(getReplyPool).mockResolvedValue({
      aiRanked: false,
      counselorOnly: false,
      leaseDurationMinutes: 15,
      letters: [],
      matchReasons: {},
      recommendedIds: [],
      trustRestricted: true
    });

    await render(<ReplyPoolView />);

    const panel = container.querySelector('[data-testid="trust-restricted-panel"]');
    expect(panel).not.toBeNull();
    expect(panel?.textContent).toContain(translate("ko_KR", "reply.trustRestrictedTitle"));
    const hrefs = Array.from(panel?.querySelectorAll("a") ?? []).map((a) => a.getAttribute("href"));
    expect(hrefs).toEqual(["/write", "/inbox", "/support-resources"]);
  });
});
