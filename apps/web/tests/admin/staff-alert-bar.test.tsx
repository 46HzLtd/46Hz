// @vitest-environment jsdom
// The crisis alerts on every page of the staff console: each one is shown with the way to its review page, each one is
// announced (also when it says the same as the last), and it stays until it is opened or dismissed.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const nav = vi.hoisted(() => ({ pathname: "/admin/users" }));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  usePathname: () => nav.pathname,
  useSearchParams: () => new URLSearchParams()
}));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: vi.fn() }));

const session = {
  status: "ready" as const,
  me: null,
  user: null,
  staffRole: "MODERATOR" as "ADMIN" | "MODERATOR" | null,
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

import { AdminNav } from "@/components/admin-nav";
import { CrisisAlertNotifier } from "@/components/crisis-alert-notifier";
import type { ModerationAlert } from "@/lib/api/types.gen";
import { useHzEvent } from "@/lib/events/provider";
import { I18nProvider, translate } from "@/lib/i18n";
import { clearLiveAlerts, dismissLiveAlert } from "@/lib/live-alerts";

const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);

let root: Root | undefined;
let container: HTMLDivElement;

async function render(node: React.ReactNode) {
  if (!root) {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
  }
  await act(async () => {
    root?.render(<I18nProvider locale="en_US">{node}</I18nProvider>);
  });
}

/** The console page: the notifier (mounted once at the root) and the page's navigation. */
const page = (key = "users") => (
  <>
    <CrisisAlertNotifier />
    <AdminNav key={key} role={session.staffRole} />
  </>
);

/** Delivers an alert through every enabled \`moderation.alert\` subscription of the last render. */
async function arrive(overrides: Partial<ModerationAlert>) {
  const alert: ModerationAlert = {
    action: "SAFETY_ROUTED",
    at: "2026-12-22T12:31:00Z",
    riskLevel: "HIGH",
    targetId: "l-1",
    targetType: "LETTER",
    ...overrides
  };
  const [record] = vi
    .mocked(useHzEvent)
    .mock.calls.filter(([name, , options]) => name === "moderation.alert" && options?.enabled !== false)
    .slice(-1);
  await act(async () => (record?.[1] as ((payload: ModerationAlert) => void) | undefined)?.(alert));
}

const bar = () => container.querySelector('[data-testid="staff-alert-bar"]');
const links = () => Array.from(bar()?.querySelectorAll("li a") ?? []).map((a) => a.getAttribute("href"));
const announced = () => container.querySelector('[role="status"][aria-live="polite"]')?.textContent ?? "";

beforeEach(() => {
  session.staffRole = "MODERATOR";
  nav.pathname = "/admin/users";
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  act(() => clearLiveAlerts());
  vi.clearAllMocks();
});

describe("StaffAlertBar", () => {
  it("shows an alert on any console page with its kind, risk, time and the way to its review page", async () => {
    await render(page());
    expect(bar()).toBeNull();
    await arrive({ targetId: "l 9" });
    expect(links()).toEqual(["/admin/letters/l%209"]);
    expect(bar()?.textContent).toContain(en("admin.liveAlertHighRisk", { riskLevel: en("status.HIGH") }));
    expect(bar()?.querySelector("time")?.getAttribute("dateTime") ?? bar()?.querySelector("time")?.getAttribute("datetime")).toBe(
      "2026-12-22T12:31:00Z"
    );

    await arrive({ targetType: "REPLY", targetId: "r-1", riskLevel: "BLOCKED" });
    expect(links()).toEqual(["/admin/replies/r-1", "/admin/letters/l%209"]);
    expect(bar()?.textContent).toContain(en("admin.liveAlertReply", { riskLevel: en("status.BLOCKED") }));
  });

  it("says that a crisis is still being masked, and opens it once that is done", async () => {
    await render(page());
    await arrive({ targetId: "l-1", maskingPending: true });
    // Its review page does not exist yet: the way leads to the dashboard, which says what waits.
    expect(links()).toEqual(["/admin"]);
    const waiting = en("admin.liveAlertMasking", { riskLevel: en("status.HIGH") });
    expect(bar()?.textContent).toContain(waiting);
    expect(announced()).toContain(waiting);

    await arrive({ targetId: "l-1" });
    expect(links()).toEqual(["/admin/letters/l-1"]);
    expect(bar()?.textContent).not.toContain(waiting);
    expect(announced()).toContain(en("admin.liveAlertHighRisk", { riskLevel: en("status.HIGH") }));
  });

  it("keeps the alerts when the person goes to another console page", async () => {
    await render(page("users"));
    await arrive({});
    nav.pathname = "/admin/replies";
    await render(page("replies"));
    expect(links()).toEqual(["/admin/letters/l-1"]);
  });

  // The dashboard used to put the same words in the same place: React changed nothing and nobody was told.
  it("announces a second alert that says the same as the first", async () => {
    await render(page());
    await arrive({ targetId: "l-1" });
    const line = en("admin.liveAlertHighRisk", { riskLevel: en("status.HIGH") });
    const first = announced();
    expect(first).toBe(en("admin.liveAlertAnnounce", { alert: line, count: "1" }));
    await arrive({ targetId: "l-2" });
    expect(announced()).toBe(en("admin.liveAlertAnnounce", { alert: line, count: "2" }));

    // Dismissing one empties the line, so the next "2 alerts" is a change again.
    await act(async () => (bar()?.querySelector("li button") as HTMLButtonElement).click());
    expect(links()).toEqual(["/admin/letters/l-1"]);
    expect(announced()).toBe("");
    await arrive({ targetId: "l-3" });
    expect(announced()).toBe(en("admin.liveAlertAnnounce", { alert: line, count: "2" }));
  });

  it("lists one alert per letter, counts what does not fit and names every dismiss button", async () => {
    await render(page());
    for (const targetId of ["l-1", "l-2", "l-3", "l-4", "l-1"]) await arrive({ targetId });
    expect(links()).toEqual(["/admin/letters/l-1", "/admin/letters/l-4", "/admin/letters/l-3"]);
    expect(bar()?.textContent).toContain(en("admin.liveAlertsMore", { count: "1" }));
    for (const button of bar()?.querySelectorAll("li button") ?? []) {
      expect(button.getAttribute("aria-label")).toContain(en("admin.liveAlertDismiss"));
    }
    // Opened on its review page (AdminLetterDetailView): gone here too.
    await act(async () => dismissLiveAlert("LETTER", "l-4"));
    expect(links()).toEqual(["/admin/letters/l-1", "/admin/letters/l-3", "/admin/letters/l-2"]);
  });

  it("shows only the kind of an alert a newer server adds, never its raw words", async () => {
    await render(page());
    await arrive({ targetType: "COMMENT", targetId: "c-1", riskLevel: "SEVERE" as never });
    expect(bar()?.textContent).toContain(en("admin.liveAlertOther", { riskLevel: en("status.unrecognized") }));
    expect(bar()?.textContent).not.toContain("SEVERE");
    expect(links()).toEqual(["/admin"]);
  });

  it("is gone with the staff session, also for the next person who signs in", async () => {
    await render(page());
    await arrive({});
    expect(bar()).not.toBeNull();
    session.staffRole = null;
    await render(page());
    expect(bar()).toBeNull();
    session.staffRole = "ADMIN";
    await render(page());
    expect(bar()).toBeNull();
  });
});
