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
  adminLoginOptions: vi.fn(async () => new Promise(() => undefined)),
  staffEnroll: vi.fn(),
  staffEnrollOptions: vi.fn(),
  adminLogout: vi.fn(),
  getAdminDashboard: vi.fn()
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
import { getAdminDashboard } from "@/lib/api/endpoints";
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
    items: [
      { key: "lonely", count: 0, percent: 0 },
      { key: "anxious", count: 0, percent: 0 },
      { key: "overwhelmed", count: 0, percent: 0 },
      { key: "sad", count: 0, percent: 0 }
    ],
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

  it("names the kind of a live alert (letter, reply or other) with its risk level and nothing else", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue(BASE_DASHBOARD);
    await renderAdmin("en_US");
    const status = () => container.querySelector('[role="status"][aria-live="polite"]')?.textContent ?? "";
    const high = translate("en_US", "status.HIGH");
    const blocked = translate("en_US", "status.BLOCKED");

    await act(async () => alertHandler()({ targetType: "LETTER", targetId: "l1", riskLevel: "HIGH", action: "SAFETY_ROUTED", at: "2026-11-22T00:00:00Z" }));
    expect(status()).toBe(translate("en_US", "admin.liveAlertHighRisk", { riskLevel: high }));

    await act(async () => alertHandler()({ targetType: "REPLY", targetId: "r1", riskLevel: "BLOCKED", action: "SAFETY_ROUTED", at: "2026-11-22T00:00:00Z" }));
    expect(status()).toBe(translate("en_US", "admin.liveAlertReply", { riskLevel: blocked }));

    await act(async () =>
      alertHandler()({ targetType: "COMMENT", targetId: "c1", riskLevel: "SEVERE" as never, action: "SAFETY_ROUTED", at: "2026-11-22T00:00:00Z" })
    );
    expect(status()).toBe(translate("en_US", "admin.liveAlertOther", { riskLevel: translate("en_US", "status.unrecognized") }));
    expect(status()).not.toContain("SEVERE");
    expect(getAdminDashboard).toHaveBeenCalledTimes(4);
  });

  it("puts the crisis alert switch in the header for staff who can moderate", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue(BASE_DASHBOARD);
    await renderAdmin("en_US");
    expect(container.querySelector('[role="switch"]')).toBeNull();
    act(() => root?.unmount());
    root = undefined;
    container?.remove();

    session.staffRole = "MODERATOR";
    session.staffCapabilities = CAN_MODERATE;
    await renderAdmin("en_US");
    const toggle = container.querySelector('[role="switch"]');
    expect(toggle?.textContent).toContain(translate("en_US", "admin.alertNotifyLabel"));
    // jsdom has no Notification API: the switch says so and stays off.
    expect(toggle?.getAttribute("aria-checked")).toBe("false");
    expect(toggle?.getAttribute("aria-disabled")).toBe("true");
    expect(container.textContent).toContain(translate("en_US", "admin.alertNotifyUnsupported"));
  });

  it("shows a pending-masking warning banner only when pendingMaskingCount > 0", async () => {
    vi.mocked(getAdminDashboard).mockResolvedValue({ ...BASE_DASHBOARD, pendingMaskingCount: 0 });
    await renderAdmin("en_US");
    expect(container.querySelector('[data-testid="pending-masking-warning"]')).toBeNull();
    act(() => root?.unmount());
    root = undefined;
    container?.remove();

    vi.mocked(getAdminDashboard).mockResolvedValue({ ...BASE_DASHBOARD, pendingMaskingCount: 4 });
    await renderAdmin("en_US");
    const warning = container.querySelector('[data-testid="pending-masking-warning"]');
    expect(warning?.textContent).toBe(translate("en_US", "admin.pendingMaskingWarning", { count: "4" }));
  });
});
