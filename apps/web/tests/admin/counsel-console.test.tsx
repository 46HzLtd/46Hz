// @vitest-environment jsdom
// The counselor console and the counselor role in the web admin: the queue of letters of people aged 14 to 17 (masked
// text only), one letter with the reply form, the live `counsel.letter` event, the per-role navigation and guard, the
// counselor home at /admin, the dashboard's counselor numbers, and counselor alerts in the browser.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
const nav = vi.hoisted(() => ({ pathname: "/admin/counsel", search: new URLSearchParams() }));
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => nav.search,
  usePathname: () => nav.pathname
}));
vi.mock("@/lib/api/endpoints", () => ({
  adminLogin: vi.fn(),
  adminLogout: vi.fn(),
  getAdminDashboard: vi.fn(),
  getCounselLetter: vi.fn(),
  listAdminLetters: vi.fn(),
  listCounselLetters: vi.fn(),
  submitCounselReply: vi.fn()
}));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: vi.fn() }));

type Role = "ADMIN" | "MODERATOR";
const caps = (role: Role) => ({
  canCounsel: true,
  canExportCompliancePacket: false,
  canManageResources: role === "ADMIN",
  canManageSettings: role === "ADMIN",
  canManageUsers: role === "ADMIN",
  canModerateContent: true
});

const session = {
  status: "ready" as const,
  me: null,
  user: null,
  staffRole: "MODERATOR" as Role | null,
  staff: { id: "acc-sora", loginId: "sora", displayName: "Sora", role: "MODERATOR" as Role },
  staffCapabilities: caps("MODERATOR") as ReturnType<typeof caps> | null,
  isSysAdmin: false,
  localeOptions: [
    { value: "ko_KR", label: "한국어" },
    { value: "en_US", label: "English" }
  ],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminNav, visibleAdminNavLinks } from "@/components/admin-nav";
import { CrisisAlertNotifier } from "@/components/crisis-alert-notifier";
import { CrisisAlertToggle } from "@/components/crisis-alert-toggle";
import { AdminCounselView, counselHref, counselStateParam, counselTextFits } from "@/components/views/AdminCounselView";
import { AdminLettersView } from "@/components/views/AdminLettersView";
import { AdminView } from "@/components/views/AdminView";
import { ApiError } from "@/lib/api/client";
import {
  getAdminDashboard,
  getCounselLetter,
  listAdminLetters,
  listCounselLetters,
  submitCounselReply
} from "@/lib/api/endpoints";
import { HZ_EVENT_NAMES } from "@/lib/api/sse";
import type { CounselLetter, CounselLetterDetailResponse, CounselLetterItem, DashboardResponse } from "@/lib/api/types.gen";
import {
  alertNotificationTag,
  counselNotificationTag,
  counselNotificationText,
  counselTargetPath,
  setAlertsEnabled
} from "@/lib/crisis-alerts";
import { useHzEvent } from "@/lib/events/provider";
import { I18nProvider, createTranslator, translate } from "@/lib/i18n";
import { parseStaffRole, staffCanCounsel, staffCanModerate, staffRoleKey } from "@/lib/staff-roles";

const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const RAW_TEXT = "the raw words and the writer's real name";

let root: Root | undefined;
let container: HTMLDivElement;

async function render(node: React.ReactNode) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(<I18nProvider locale="en_US">{node}</I18nProvider>);
  });
  for (let turn = 0; turn < 3; turn++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
  return container.textContent ?? "";
}

function unmount() {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
}

function useRole(role: Role | null) {
  session.staffRole = role;
  session.staff = role ? { id: `acc-${role}`, loginId: role.toLowerCase(), displayName: role, role } : (null as never);
  session.staffCapabilities = role ? caps(role) : null;
}

/** The latest handler registered for an event name. */
function handlerFor<T>(name: string): (payload: T) => void {
  const call = vi.mocked(useHzEvent).mock.calls.filter(([event]) => event === name).at(-1);
  if (!call) throw new Error(`no ${name} subscription`);
  return call[1] as (payload: T) => void;
}

const ITEM = (overrides: Partial<CounselLetterItem> = {}): CounselLetterItem => ({
  answeredByMe: false,
  counselorReplyCount: 0,
  createdAt: "2026-11-20T00:00:00Z",
  excerpt: "I have nobody to talk to at school…",
  id: "l-high",
  language: "ko_KR",
  preferredReplyType: "COMFORT",
  riskLevel: "HIGH",
  status: "ROUTED_TO_SUPPORT",
  ...overrides
});

const DETAIL = (overrides: Partial<CounselLetterDetailResponse> = {}): CounselLetterDetailResponse => ({
  answeredByMe: false,
  createdAt: "2026-11-20T00:00:00Z",
  id: "l-1",
  language: "en_US",
  preferredReplyType: "ADVICE",
  processedText: "I have nobody to talk to at [school]. Everything feels heavy.",
  replies: [
    {
      createdAt: "2026-11-20T03:00:00Z",
      deliveredAt: "2026-11-20T03:46:00Z",
      id: "r-other",
      letterId: "l-1",
      mine: false,
      status: "APPROVED",
      text: "Another counselor's words."
    }
  ],
  riskLevel: "SENSITIVE",
  status: "PENDING",
  ...overrides
});

beforeEach(() => {
  useRole("MODERATOR");
  nav.pathname = "/admin/counsel";
  nav.search = new URLSearchParams();
});

afterEach(() => {
  unmount();
  setAlertsEnabled(false);
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("staff roles", () => {
  it("parses and labels every role, and reads a retired or newer one as unknown", () => {
    expect(parseStaffRole("MODERATOR")).toBe("MODERATOR");
    expect(parseStaffRole("ADMIN")).toBe("ADMIN");
    expect(parseStaffRole("COUNSELOR")).toBeNull();
    expect(parseStaffRole("SUPERVISOR")).toBeNull();
    expect(parseStaffRole(null)).toBeNull();
    expect(staffRoleKey("MODERATOR")).toBe("admin.roleModerator");
    expect(staffRoleKey("ADMIN")).toBe("admin.roleAdmin");
    expect(staffRoleKey("SUPERVISOR")).toBe("status.unrecognized");
  });

  it("lets both ADMIN and MODERATOR moderate and counsel", () => {
    expect(staffCanModerate("ADMIN", caps("ADMIN"))).toBe(true);
    expect(staffCanCounsel("ADMIN", caps("ADMIN"))).toBe(true);
    expect(staffCanModerate("MODERATOR", caps("MODERATOR"))).toBe(true);
    expect(staffCanCounsel("MODERATOR", caps("MODERATOR"))).toBe(true);
    // Without the capability read the role decides; an older server (no `canCounsel`) has no counselor console.
    expect(staffCanCounsel("MODERATOR", null)).toBe(true);
    expect(staffCanModerate("MODERATOR", null)).toBe(true);
    const { canCounsel: _absent, ...older } = caps("ADMIN");
    expect(staffCanCounsel("ADMIN", older as never)).toBe(false);
    // Explicit false from an older server where moderators could not counsel is still honored.
    expect(staffCanCounsel("MODERATOR", { ...caps("MODERATOR"), canCounsel: false })).toBe(false);
    expect(staffCanModerate(null, null)).toBe(false);
  });

  it("shows both ADMIN and MODERATOR the counsel and moderation links", () => {
    const hrefs = (role: Role) => visibleAdminNavLinks(role, caps(role), false).map((link) => link.href);
    expect(hrefs("MODERATOR")).toContain("/admin/counsel");
    expect(hrefs("MODERATOR")).toContain("/admin/letters");
    expect(hrefs("ADMIN")).toContain("/admin/counsel");
    expect(hrefs("ADMIN")).toContain("/admin/letters");
    expect(hrefs("ADMIN")).not.toContain("/admin/requests");
    expect(visibleAdminNavLinks("ADMIN", { ...caps("ADMIN"), canExportCompliancePacket: true }, true).map((l) => l.href)).toContain(
      "/admin/requests"
    );
  });

  it("renders a counsel-only older-server session without moderation links or admin badges", async () => {
    session.staffCapabilities = { ...caps("MODERATOR"), canModerateContent: false, canCounsel: true };
    await render(<AdminNav role="MODERATOR" />);
    const links = Array.from(container.querySelectorAll("nav a")).map((a) => a.getAttribute("href"));
    expect(links).toEqual(["/admin/counsel", "/admin/account"]);
    expect(container.textContent).not.toContain(en("admin.adminOnlyBadge"));
  });

  it("lists the counselor event on the shared stream", () => {
    expect(HZ_EVENT_NAMES).toContain("counsel.letter");
  });
});

describe("AdminCounselView", () => {
  it("lists the unanswered queue with risk, status, replies and the way into each letter", async () => {
    vi.mocked(listCounselLetters).mockResolvedValueOnce({
      items: [
        ITEM(),
        ITEM({ id: "l-2", riskLevel: "SENSITIVE", status: "PENDING", counselorReplyCount: 1, answeredByMe: true, language: "en_US" })
      ]
    });
    const text = await render(<AdminCounselView />);
    expect(listCounselLetters).toHaveBeenCalledWith({ state: "unanswered" }, expect.anything());
    expect(text).toContain(en("admin.counselTitle"));
    const items = container.querySelectorAll('[data-testid="counsel-queue-item"]');
    expect(items).toHaveLength(2);
    expect(items[0].getAttribute("href")).toBe("/admin/counsel?letter=l-high");
    expect(items[0].textContent).toContain(en("status.HIGH"));
    expect(items[0].textContent).toContain(en("status.ROUTED_TO_SUPPORT"));
    expect(items[0].textContent).toContain(en("admin.counselLanguage", { language: "한국어" }));
    expect(items[0].textContent).toContain("I have nobody to talk to at school…");
    expect(items[1].textContent).toContain(en("admin.counselAnsweredByMe"));
    expect(items[1].textContent).toContain(en("admin.counselReplyCount", { count: "1" }));
    // The state choices are links, the current one marked.
    const states = Array.from(container.querySelectorAll('nav[aria-label] a')).filter((a) => a.getAttribute("href")?.startsWith("/admin/counsel"));
    expect(states.map((a) => a.getAttribute("href"))).toEqual(
      expect.arrayContaining(["/admin/counsel", "/admin/counsel?state=answered", "/admin/counsel?state=all"])
    );
  });

  it("reads the queue part from the URL and refreshes live on counsel.letter", async () => {
    nav.search = new URLSearchParams("state=ALL");
    vi.mocked(listCounselLetters).mockResolvedValue({ items: [] });
    const text = await render(<AdminCounselView />);
    expect(listCounselLetters).toHaveBeenCalledWith({ state: "all" }, expect.anything());
    expect(text).toContain(en("admin.counselEmptyTitle"));
    await act(async () =>
      handlerFor<CounselLetter>("counsel.letter")({ letterId: "l-9", riskLevel: "HIGH", at: "2026-11-22T00:00:00Z" })
    );
    expect(listCounselLetters).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain(en("admin.counselLiveNew", { riskLevel: en("status.HIGH") }));
  });

  it("opens one letter: masked text only, the crisis note, earlier replies and the reply form", async () => {
    nav.search = new URLSearchParams("letter=l-1");
    vi.mocked(getCounselLetter).mockResolvedValueOnce(DETAIL({ riskLevel: "HIGH", status: "ROUTED_TO_SUPPORT" }));
    const text = await render(<AdminCounselView />);
    expect(getCounselLetter).toHaveBeenCalledWith("l-1", expect.anything());
    expect(listCounselLetters).not.toHaveBeenCalled();
    expect(text).toContain("Everything feels heavy.");
    expect(text).toContain(en("admin.counselMaskedNote"));
    expect(text).toContain(en("admin.counselHighRiskNote"));
    expect(text).toContain(en("admin.counselHopesFor", { type: en("replyType.ADVICE") }));
    expect(text).toContain("Another counselor's words.");
    expect(text).toContain(en("admin.counselOtherCounselor"));
    expect(text).not.toContain(RAW_TEXT);
    const back = Array.from(container.querySelectorAll('a[href="/admin/counsel"]')).find((a) => a.textContent?.includes(en("admin.counselBack")));
    expect(back).toBeDefined();
    expect(container.querySelector("textarea")).not.toBeNull();
  });

  it("sends a reply as written (trimmed), then says so and shows it", async () => {
    nav.search = new URLSearchParams("letter=l-1&state=answered");
    const mine = {
      createdAt: "2026-11-22T00:00:00Z",
      deliveredAt: "2026-11-22T00:46:00Z",
      id: "r-mine",
      letterId: "l-1",
      mine: true,
      status: "APPROVED" as const,
      text: "You reached out, and that matters. You are not alone in this."
    };
    vi.mocked(getCounselLetter)
      .mockResolvedValueOnce(DETAIL())
      .mockResolvedValueOnce(DETAIL({ answeredByMe: true, status: "APPROVED", replies: [...DETAIL().replies, mine] }));
    vi.mocked(submitCounselReply).mockResolvedValueOnce({ reply: mine });
    await render(<AdminCounselView />);
    expect(container.querySelector('a[href="/admin/counsel?state=answered"]')).not.toBeNull();

    const textarea = container.querySelector("textarea") as HTMLTextAreaElement;
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    await act(async () => {
      setter?.call(textarea, `  ${mine.text}  `);
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
    for (let turn = 0; turn < 3; turn++) {
      await act(async () => Promise.resolve());
    }
    expect(submitCounselReply).toHaveBeenCalledWith({ letterId: "l-1", text: mine.text });
    expect(getCounselLetter).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain(en("admin.counselSent"));
    expect(container.textContent).toContain(en("admin.counselMine"));
    // One reply per counselor: the form is gone once answered.
    expect(container.querySelector("textarea")).toBeNull();
  });

  it("says a too-short reply without a request, and the server's refusals next to the form", async () => {
    nav.search = new URLSearchParams("letter=l-1");
    vi.mocked(getCounselLetter).mockResolvedValue(DETAIL());
    await render(<AdminCounselView />);
    const textarea = () => container.querySelector("textarea") as HTMLTextAreaElement;
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    const write = async (value: string) =>
      act(async () => {
        setter?.call(textarea(), value);
        textarea().dispatchEvent(new Event("input", { bubbles: true }));
      });
    const submit = async () => {
      await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
      await act(async () => Promise.resolve());
    };
    const alert = () => container.querySelector('form [role="alert"]')?.textContent;

    await write("   too short   ");
    await submit();
    expect(submitCounselReply).not.toHaveBeenCalled();
    expect(alert()).toBe(en("admin.counselTextInvalid", { min: "20", max: "3000" }));
    expect(textarea().getAttribute("aria-invalid")).toBe("true");

    const long = "A reply long enough to be sent to the writer.";
    vi.mocked(submitCounselReply).mockRejectedValueOnce(new ApiError(409, "ALREADY_REPLIED"));
    await write(long);
    await submit();
    expect(alert()).toBe(en("admin.counselAlreadyReplied"));

    vi.mocked(submitCounselReply).mockRejectedValueOnce(new ApiError(404, "NOT_FOUND"));
    await write(long);
    await submit();
    expect(alert()).toBe(en("admin.counselNotFound"));

    vi.mocked(submitCounselReply).mockRejectedValueOnce(new ApiError(409, "CONFLICT"));
    await write(long);
    await submit();
    expect(alert()).toBe(en("error.CONFLICT"));
  });

  it("says a letter outside the queue is not there", async () => {
    nav.search = new URLSearchParams("letter=l-peer");
    vi.mocked(getCounselLetter).mockRejectedValueOnce(new ApiError(404, "NOT_FOUND"));
    const text = await render(<AdminCounselView />);
    expect(text).toContain(en("admin.counselNotFound"));
    expect(container.querySelector("textarea")).toBeNull();
  });

  it("asks nothing of the server when capabilities forbid counseling (older server) and shows the role panel", async () => {
    useRole("MODERATOR");
    session.staffCapabilities = { ...caps("MODERATOR"), canCounsel: false };
    const text = await render(<AdminCounselView />);
    expect(text).toContain(en("admin.roleRequiredTitle"));
    expect(container.querySelector('a[href="/admin"]')).not.toBeNull();
    expect(listCounselLetters).not.toHaveBeenCalled();
    expect(getCounselLetter).not.toHaveBeenCalled();
  });

  it("opens for ADMIN too", async () => {
    useRole("ADMIN");
    vi.mocked(listCounselLetters).mockResolvedValueOnce({ items: [ITEM()] });
    await render(<AdminCounselView />);
    expect(listCounselLetters).toHaveBeenCalledTimes(1);
    expect(container.querySelectorAll('[data-testid="counsel-queue-item"]')).toHaveLength(1);
  });

  it("builds its URLs and checks the reply bounds like the server", () => {
    expect(counselStateParam(null)).toBe("unanswered");
    expect(counselStateParam(" Answered ")).toBe("answered");
    expect(counselStateParam("open")).toBe("unanswered");
    expect(counselHref("unanswered")).toBe("/admin/counsel");
    expect(counselHref("all", "l 1")).toBe("/admin/counsel?state=all&letter=l+1");
    expect(counselTextFits(`  ${"x".repeat(20)}  `, 20, 3000)).toBe(true);
    expect(counselTextFits("x".repeat(19), 20, 3000)).toBe(false);
    expect(counselTextFits("x".repeat(3001), 20, 3000)).toBe(false);
  });
});

describe("a counsel-only capability session elsewhere in the console", () => {
  beforeEach(() => {
    session.staffCapabilities = { ...caps("MODERATOR"), canModerateContent: false, canCounsel: true };
  });

  it("is refused the moderation pages without a request", async () => {
    nav.pathname = "/admin/letters";
    const text = await render(<AdminLettersView />);
    expect(text).toContain(en("admin.roleRequiredTitle"));
    expect(listAdminLetters).not.toHaveBeenCalled();
  });

  it("gets the counselor home at /admin instead of the moderation dashboard", async () => {
    nav.pathname = "/admin";
    const text = await render(<AdminView />);
    expect(getAdminDashboard).not.toHaveBeenCalled();
    expect(text).toContain(en("admin.counselTitle"));
    expect(text).toContain(en("admin.counselHomeDesc"));
    expect(text).not.toContain(en("admin.logout"));
    expect(container.querySelector('[role="switch"]')).toBeNull();
    expect(container.querySelector('main a[href="/admin/counsel"], section a[href="/admin/counsel"]')).not.toBeNull();
    const navLinks = Array.from(container.querySelectorAll("nav a")).map((a) => a.getAttribute("href"));
    expect(navLinks).toEqual(["/admin/counsel", "/admin/account"]);
  });
});

describe("the dashboard's counselor numbers", () => {
  const DASHBOARD: DashboardResponse = {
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
    emotionRadar: { items: [], sampleSize: 0 },
    feedback: { feedbackCount: 0, reports: 0, understoodCount: 0 },
    generatedAt: "2026-11-22T01:00:00.000Z",
    letters: { highRisk: 0, lettersToday: 0, pendingLetters: 0 },
    pendingModeration: 0,
    rates: { rejectedPercent: null, understoodPercent: null },
    replies: { pendingReplies: 0, rejectedReplyCount: 0, repliesToday: 0, replyCount: 0 },
    role: "ADMIN",
    timeZone: "Asia/Seoul",
    todayStart: "2026-11-21T15:00:00.000Z",
    totalUsers: 0
  };

  it("shows the queue and warns when no counselor is active", async () => {
    useRole("ADMIN");
    nav.pathname = "/admin";
    vi.mocked(getAdminDashboard).mockResolvedValue({ ...DASHBOARD, counselorQueue: 3, activeCounselors: 0 });
    const text = await render(<AdminView />);
    expect(text).toContain(en("admin.metricsCounselQueue"));
    expect(text).toContain(en("admin.metricsCounselQueueDetail", { count: "3", counselors: "0" }));
    expect(container.querySelector('[data-testid="no-counselor-warning"]')?.textContent).toBe(en("admin.noCounselorWarning"));
    // ADMIN can counsel: the card opens the console.
    expect(container.querySelector('a[href="/admin/counsel"]')).not.toBeNull();
    // A new queue letter refreshes the numbers.
    await act(async () => handlerFor<CounselLetter>("counsel.letter")({ letterId: "l", riskLevel: "NORMAL", at: "x" }));
    expect(getAdminDashboard).toHaveBeenCalledTimes(2);
  });

  it("sends a moderator to the counselor console, or the pool list on an older server", async () => {
    useRole("MODERATOR");
    nav.pathname = "/admin";
    vi.mocked(getAdminDashboard).mockResolvedValueOnce({ ...DASHBOARD, role: "MODERATOR", counselorQueue: 1, activeCounselors: 2 });
    await render(<AdminView />);
    expect(container.querySelector('a[href="/admin/counsel"]')).not.toBeNull();
    expect(container.querySelector('[data-testid="no-counselor-warning"]')).toBeNull();
    unmount();

    session.staffCapabilities = { ...caps("MODERATOR"), canCounsel: false };
    vi.mocked(getAdminDashboard).mockResolvedValueOnce({ ...DASHBOARD, role: "MODERATOR", counselorQueue: 1, activeCounselors: 2 });
    await render(<AdminView />);
    expect(container.querySelector('a[href="/admin/letters?pool=COUNSELOR"]')).not.toBeNull();
    unmount();

    useRole("MODERATOR");
    vi.mocked(getAdminDashboard).mockResolvedValueOnce({ ...DASHBOARD, role: "MODERATOR" });
    const text = await render(<AdminView />);
    expect(text).not.toContain(en("admin.metricsCounselQueue"));
    expect(container.querySelector('[data-testid="no-counselor-warning"]')).toBeNull();
  });

  it("lists the counselor pool in the admin letters when asked", async () => {
    useRole("MODERATOR");
    nav.pathname = "/admin/letters";
    nav.search = new URLSearchParams("pool=counselor");
    vi.mocked(listAdminLetters).mockResolvedValueOnce({
      calendar: DASHBOARD.calendar,
      filteredCount: 0,
      items: [],
      page: 1,
      pageSize: 50,
      statusCounts: { ALL: 0, APPROVED: 0, DRAFT: 0, PENDING: 0, REJECTED: 0, ROUTED_TO_SUPPORT: 0 },
      totalCount: 0,
      totalPages: 0
    } as never);
    const text = await render(<AdminLettersView />);
    expect(listAdminLetters).toHaveBeenCalledWith(expect.objectContaining({ pool: "COUNSELOR" }), expect.anything());
    expect(text).toContain(en("admin.pool.COUNSELOR"));
  });
});

describe("counselor alerts in the browser", () => {
  class FakeNotification {
    static permission: NotificationPermission = "granted";
    static instances: FakeNotification[] = [];
    static requestPermission = vi.fn(async () => "granted" as NotificationPermission);
    onclick: ((event: Event) => unknown) | null = null;
    close = vi.fn();
    constructor(
      public title: string,
      public options: NotificationOptions = {}
    ) {
      FakeNotification.instances.push(this);
    }
  }

  beforeEach(() => {
    window.history.replaceState({}, "", "/admin");
    nav.pathname = "/admin/counsel";
    FakeNotification.instances = [];
    vi.stubGlobal("Notification", FakeNotification);
    Object.defineProperty(window, "isSecureContext", { value: true, configurable: true });
  });

  const subscription = (name: string) => {
    const call = vi.mocked(useHzEvent).mock.calls.filter(([event]) => event === name).at(-1);
    return { handler: call?.[1] as (payload: never) => void, enabled: call?.[2]?.enabled !== false };
  };

  it("says only the risk level and opens the letter in the console", () => {
    const t = createTranslator("en_US");
    const text = counselNotificationText({ riskLevel: "HIGH" }, t);
    expect(text).toEqual({
      title: en("admin.alertNotifyCounselTitle"),
      body: en("admin.alertNotifyBodyOther", { riskLevel: en("status.HIGH") })
    });
    // The moderation alert's tag for the same letter: one notification per letter.
    expect(counselNotificationTag({ letterId: "l-1" })).toBe("hz-alert-LETTER-l-1");
    expect(counselNotificationTag({ letterId: "l-1" })).toBe(
      alertNotificationTag({ targetType: "LETTER", targetId: "l-1" })
    );
    expect(counselTargetPath({ letterId: "l 1" })).toBe("/admin/counsel?letter=l%201");
    expect(counselTargetPath({ letterId: "" })).toBe("/admin/counsel");
  });

  it("notifies staff of a new queue letter without leaking text", async () => {
    setAlertsEnabled(true);
    session.staffCapabilities = { ...caps("MODERATOR"), canModerateContent: false, canCounsel: true };
    vi.spyOn(window, "focus").mockImplementation(() => undefined);
    await render(<CrisisAlertNotifier />);
    expect(subscription("moderation.alert").enabled).toBe(false);
    const counsel = subscription("counsel.letter");
    expect(counsel.enabled).toBe(true);
    act(() => counsel.handler({ letterId: "l-7", riskLevel: "HIGH", at: "2026-11-22T00:00:00Z", excerpt: RAW_TEXT } as never));
    expect(FakeNotification.instances).toHaveLength(1);
    const [notification] = FakeNotification.instances;
    expect(notification.title).toBe(en("admin.alertNotifyCounselTitle"));
    expect(`${notification.title} ${notification.options.body}`).not.toContain("raw words");
    expect(notification.options.tag).toBe("hz-alert-LETTER-l-7");
    notification.onclick?.(new Event("click"));
    expect(router.push).toHaveBeenCalledWith("/admin/counsel?letter=l-7");
  });

  it("gives an ADMIN one notification per letter: the counselor alert and the moderation alert share its tag", async () => {
    setAlertsEnabled(true);
    useRole("ADMIN");
    vi.spyOn(window, "focus").mockImplementation(() => undefined);
    await render(<CrisisAlertNotifier />);
    const moderation = subscription("moderation.alert");
    const counsel = subscription("counsel.letter");
    expect(moderation.enabled && counsel.enabled).toBe(true);
    act(() =>
      moderation.handler({
        targetType: "LETTER",
        targetId: "l-9",
        riskLevel: "HIGH",
        action: "SAFETY_ROUTED",
        at: "2026-11-22T00:00:00Z"
      } as never)
    );
    act(() => counsel.handler({ letterId: "l-9", riskLevel: "HIGH", at: "2026-11-22T00:00:00Z" } as never));
    const tags = FakeNotification.instances.map((n) => n.options.tag);
    expect(tags).toHaveLength(2);
    // The browser replaces a notification with the same tag: the OS shows one.
    expect(new Set(tags)).toEqual(new Set(["hz-alert-LETTER-l-9"]));
  });

  it("listens to both counselor letters and moderation alerts for ADMIN and MODERATOR", async () => {
    setAlertsEnabled(true);
    useRole("ADMIN");
    await render(<CrisisAlertNotifier />);
    expect(subscription("counsel.letter").enabled).toBe(true);
    expect(subscription("moderation.alert").enabled).toBe(true);
    unmount();

    useRole("MODERATOR");
    await render(<CrisisAlertNotifier />);
    expect(subscription("counsel.letter").enabled).toBe(true);
    expect(subscription("moderation.alert").enabled).toBe(true);
  });

  it("words the switch for moderation + counseling for MODERATOR, and counsel-only for legacy capability", async () => {
    session.staffCapabilities = { ...caps("MODERATOR"), canModerateContent: false, canCounsel: true };
    await render(<CrisisAlertToggle />);
    expect(container.textContent).toContain(en("admin.alertNotifyLabelCounsel"));
    expect(container.textContent).toContain(en("admin.alertNotifyHintCounsel"));
    unmount();

    useRole("MODERATOR");
    await render(<CrisisAlertToggle />);
    expect(container.textContent).toContain(en("admin.alertNotifyLabel"));
    expect(container.textContent).not.toContain(en("admin.alertNotifyLabelCounsel"));
  });
});
