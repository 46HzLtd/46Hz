// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/admin"
}));
vi.mock("@/lib/api/endpoints", () => ({
  adminLogin: vi.fn(),
  adminLogout: vi.fn(),
  getAdminDashboard: vi.fn(),
  getAdminOperationsReport: vi.fn(),
  getAdminSession: vi.fn(async () => ({ codeAlone: "OFF" }))
}));
vi.mock("@/lib/events/provider", () => ({
  useHzEvent: vi.fn()
}));

const CAN_MODERATE = {
  canExportCompliancePacket: false,
  canManageResources: false,
  canManageSettings: false,
  canManageUsers: false,
  canModerateContent: true
};

const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: "ADMIN" as "ADMIN" | "MODERATOR" | null,
  staff: { id: "acc-admin", loginId: "admin", displayName: "Admin", role: "ADMIN" as const },
  staffCapabilities: null as typeof CAN_MODERATE | null,
  isSysAdmin: true,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminView } from "@/components/views/AdminView";
import { getAdminDashboard, getAdminOperationsReport } from "@/lib/api/endpoints";
import type { DashboardResponse, ModerationAlert } from "@/lib/api/types.gen";
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { useHzEvent } from "@/lib/events/provider";
import { I18nProvider, translate } from "@/lib/i18n";

const BASE_DASHBOARD: DashboardResponse = {
  calendar: {
    daysInMonth: 30,
    firstWeekday: 0,
    key: "2026-11",
    month: 11,
    nextMonth: "2026-12",
    previousMonth: "2026-10",
    statsByDate: {},
    timeZone: "Asia/Seoul",
    truncated: false,
    year: 2026
  },
  emotionRadar: {
    items: [],
    sampleSize: 0
  },
  feedback: {
    feedbackCount: 0,
    reports: 0,
    understoodCount: 0
  },
  generatedAt: "2026-11-15T01:00:00.000Z",
  letters: {
    highRisk: 0,
    lettersToday: 0,
    pendingLetters: 0
  },
  pendingModeration: 0,
  rates: {
    rejectedPercent: null,
    understoodPercent: null
  },
  replies: {
    pendingReplies: 0,
    rejectedReplyCount: 0,
    repliesToday: 0,
    replyCount: 0
  },
  role: "ADMIN",
  timeZone: "Asia/Seoul",
  todayStart: "2026-11-14T15:00:00.000Z",
  totalUsers: 0
};

let root: Root | undefined;
let container: HTMLDivElement;

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
  session.staffRole = "ADMIN";
  session.staffCapabilities = null;
});

async function renderAdmin(locale: "ko_KR" | "en_US" | "zh_CN" = "en_US") {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <I18nProvider locale={locale}>
        <AdminView />
      </I18nProvider>
    );
  });
  await act(async () => {
    await Promise.resolve();
  });
}

/** The latest handler the dashboard registered for `moderation.alert`. */
function alertHandler(): (alert: ModerationAlert) => void {
  const calls = vi.mocked(useHzEvent).mock.calls.filter(([name]) => name === "moderation.alert");
  const handler = calls.at(-1)?.[1];
  if (!handler) throw new Error("no moderation.alert subscription");
  return handler as (alert: ModerationAlert) => void;
}

describe("AdminView dashboard notices", () => {
  it("requests the report on demand and prints only counts with small participation suppressed", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue(BASE_DASHBOARD);
    vi.mocked(getAdminOperationsReport).mockResolvedValue({
      brandName: "Demo", fromDate: "2026-01-01", toDate: "2026-01-04", timeZone: "Asia/Seoul",
      generatedAt: "2026-01-05T00:00:00Z", activeParticipants: null, participantsSuppressed: true,
      participantSuppressionFloor: 5, submittedLetters: 4, peerPoolLetters: 3, counselorPoolLetters: 1,
      approvedLetters: 2, routedToSupportLetters: 0, rejectedLetters: 0, pendingLetters: 2,
      answeredLetters: 1, submittedReplies: 1, approvedPeerReplies: 1, counselorReplies: 0,
      deliveredReplies: 1, rejectedReplies: 0, moderationActions: 4, createdMailboxes: 0
    });
    await renderAdmin();
    expect(getAdminOperationsReport).not.toHaveBeenCalled();
    const form = container.querySelector("details form")!;
    await act(async () => { form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })); });
    expect(getAdminOperationsReport).toHaveBeenCalledWith(expect.objectContaining({ tz: "Asia/Seoul" }));
    expect(container.querySelector(".ops-sheet tbody tr:last-child td")?.textContent)
      .toBe(translate("en_US", "admin.opsReportSuppressed", { floor: "5" }));
    expect(container.querySelector("input[type=date]")?.getAttribute("value")).toBe("2026-01-01");
    expect(container.querySelectorAll(".ops-sheet th[scope=row]")).toHaveLength(16);
  });

  it("renders satisfaction, latency, and audit sections inside a keyboard-scrollable table region", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue(BASE_DASHBOARD);
    vi.mocked(getAdminOperationsReport).mockResolvedValue({
      brandName: "Demo", fromDate: "2026-01-01", toDate: "2026-01-31", timeZone: "Asia/Seoul",
      generatedAt: "2026-02-01T00:00:00Z", activeParticipants: 8, participantsSuppressed: false,
      participantSuppressionFloor: 5, submittedLetters: 10, peerPoolLetters: 8, counselorPoolLetters: 2,
      approvedLetters: 9, routedToSupportLetters: 0, rejectedLetters: 1, pendingLetters: 0,
      answeredLetters: 6, submittedReplies: 6, approvedPeerReplies: 4, counselorReplies: 2,
      deliveredReplies: 6, rejectedReplies: 0, moderationActions: 12, createdMailboxes: 5,
      satisfaction: { responseCount: 5, averageScore: 4.4, scoreCounts: [0, 0, 1, 1, 3], suppressed: false, suppressionFloor: 5 },
      firstReplyLatency: { sampleCount: null, averageMinutes: null, medianMinutes: null, suppressed: true, suppressionFloor: 5 },
      auditSummary: {
        moderationTotal: 12, moderationStaffActions: 4, moderationSystemActions: 8,
        moderationLetterActions: 6, moderationReplyActions: 6,
        accessLogTotal: 7, accessLogAllowed: 6, accessLogDenied: 1, accessLogReviews: 2
      }
    });
    await renderAdmin("en_US");
    const form = container.querySelector("details form")!;
    await act(async () => { form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })); });
    const region = container.querySelector('.ops-sheet[role="region"]');
    expect(region?.getAttribute("tabindex")).toBe("0");
    expect(region?.getAttribute("aria-labelledby")).toBeTruthy();
    expect(container.querySelectorAll(".ops-sheet tbody")).toHaveLength(4);
    expect(container.querySelectorAll(".ops-sheet th[scope=row]")).toHaveLength(30);
    expect(region?.textContent).toContain("4.40");
    expect(region?.textContent).toContain(translate("en_US", "admin.opsReportSuppressedCount", { floor: "5" }));
  });

  it("no longer shows an ASN table line (the table serves /diagnosis only)", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue(BASE_DASHBOARD);
    await renderAdmin("en_US");
    expect(container.textContent).toContain(translate("en_US", "admin.dashboardTitle", { brand: BUILD_DEFAULTS.brand.name }));
    expect(container.textContent).not.toMatch(/\bASN\b/);
  });

  it("displays the staff access accountability notice on both the login screen and console nav", async () => {
    session.staffRole = null;
    await renderAdmin("ko_KR");
    expect(container.textContent).toContain(translate("ko_KR", "admin.staffAccessNotice"));
    act(() => root?.unmount());
    root = undefined;
    container?.remove();

    session.staffRole = "MODERATOR";
    vi.mocked(getAdminDashboard).mockResolvedValue(BASE_DASHBOARD);
    await renderAdmin("en_US");
    expect(container.textContent).toContain(translate("en_US", "admin.staffAccessNotice"));
  });

  // What an alert says and where it leads: staff-alert-bar.test.tsx.
  it("asks for the numbers again when an alert comes", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue(BASE_DASHBOARD);
    await renderAdmin("en_US");
    expect(getAdminDashboard).toHaveBeenCalledTimes(1);
    await act(async () => alertHandler()({ targetType: "LETTER", targetId: "l1", riskLevel: "HIGH", action: "SAFETY_ROUTED", at: "2026-11-22T00:00:00Z" }));
    expect(getAdminDashboard).toHaveBeenCalledTimes(2);
  });

  it("puts the crisis letters nobody has decided on first and opens exactly those", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue({
      ...BASE_DASHBOARD,
      letters: { ...BASE_DASHBOARD.letters, highRisk: 41, unreviewed: 2, withheld: 0 }
    });
    await renderAdmin("en_US");
    const card = container.querySelector('a[href="/admin/letters?filter=unreviewed"]');
    expect(card?.textContent).toContain(translate("en_US", "admin.metricsUnreviewed"));
    expect(card?.textContent).toContain("2");
    expect(card?.textContent, "not every crisis letter there ever was").not.toContain("41");
    expect(card?.parentElement?.firstElementChild).toBe(card);
    expect(container.querySelector('[data-testid="withheld-letters-notice"]')).toBeNull();
  });

  it("tells about approved letters nobody who replies can see, with the way to them", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue({
      ...BASE_DASHBOARD,
      letters: { ...BASE_DASHBOARD.letters, unreviewed: 0, withheld: 5 }
    });
    await renderAdmin("en_US");
    const notice = container.querySelector('[data-testid="withheld-letters-notice"]');
    expect(notice?.textContent).toContain(translate("en_US", "admin.withheldNotice", { count: "5" }));
    expect(notice?.querySelector("a")?.getAttribute("href")).toBe("/admin/letters?filter=withheld");
  });

  it("keeps the old crisis card for a server that does not say what was decided", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue({ ...BASE_DASHBOARD, letters: { ...BASE_DASHBOARD.letters, highRisk: 3 } });
    await renderAdmin("en_US");
    expect(container.querySelector('a[href="/admin/letters?risk=HIGH"]')?.textContent).toContain("3");
    expect(container.querySelector('a[href="/admin/letters?filter=unreviewed"]')).toBeNull();
  });

  it("hides logout, the browser alert switch, and the retired emotion radar on /admin", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue(BASE_DASHBOARD);
    await renderAdmin("en_US");
    expect(container.querySelector('[role="switch"]')).toBeNull();
    expect(container.textContent).not.toContain(translate("en_US", "admin.logout"));
    expect(container.textContent).not.toContain("Emotion Climate Radar");
    act(() => root?.unmount());
    root = undefined;
    container?.remove();

    session.staffRole = "MODERATOR";
    session.staffCapabilities = CAN_MODERATE;
    await renderAdmin("en_US");
    expect(container.querySelector('[role="switch"]')).toBeNull();
    expect(container.textContent).not.toContain(translate("en_US", "admin.logout"));
    expect(container.textContent).not.toContain(translate("en_US", "admin.alertNotifyLabel"));
    expect(container.textContent).not.toContain("Emotion Climate Radar");
  });

  it("shows a pending-masking warning banner only when pendingMaskingCount > 0", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue({ ...BASE_DASHBOARD, pendingMaskingCount: 0 });
    await renderAdmin("en_US");
    expect(container.querySelector('[data-testid="pending-masking-warning"]')).toBeNull();
    act(() => root?.unmount());
    root = undefined;
    container?.remove();

    vi.mocked(getAdminDashboard).mockResolvedValue({ ...BASE_DASHBOARD, pendingMaskingCount: 4, pendingMaskingCrisis: 0 });
    await renderAdmin("en_US");
    const warning = container.querySelector('[data-testid="pending-masking-warning"]');
    expect(warning?.textContent).toBe(translate("en_US", "admin.pendingMaskingWarning", { count: "4" }));
  });

  it("says how many of the waiting texts read as a crisis", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue({ ...BASE_DASHBOARD, pendingMaskingCount: 4, pendingMaskingCrisis: 2 });
    await renderAdmin("ko_KR");
    const warning = container.querySelector('[data-testid="pending-masking-warning"]');
    expect(warning?.querySelector("strong")?.textContent).toBe(translate("ko_KR", "admin.pendingMaskingCrisis", { count: "2" }));
  });

  it("says until when the AI rests once the month's limit is used up, and shows an ADMIN where it is set", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue({ ...BASE_DASHBOARD, aiPausedUntil: "2027-01-01T00:00:00.000Z" });
    const notice = () => container.querySelector('[data-testid="ai-paused-notice"]');
    await renderAdmin("en_US");
    expect(notice()?.textContent).toMatch(/rests until (Jan 1, 2027|Dec 31, 2026)/);
    expect(notice()?.querySelector("a")?.getAttribute("href")).toBe("/admin/settings?tab=ai");

    act(() => root?.unmount());
    container.remove();
    session.staffRole = "MODERATOR";
    try {
      await renderAdmin("en_US");
      expect(notice()?.textContent).toMatch(/rests until/);
      expect(notice()?.querySelector("a")).toBeNull();
    } finally {
      session.staffRole = "ADMIN";
    }
  });
});
