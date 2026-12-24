// @vitest-environment jsdom
// Crisis alerts as browser notifications: permission only from the switch's click, neutral content (kind and risk
// level, never any text), one notification per target, a click that opens the review page, and nothing at all for
// people who are not moderating staff, a switch that is off, a denied permission, or a browser that cannot notify.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
const nav = vi.hoisted(() => ({ pathname: "/admin" }));
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  usePathname: () => nav.pathname,
  useSearchParams: () => new URLSearchParams()
}));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: vi.fn() }));

const CAN_MODERATE = {
  canExportCompliancePacket: false,
  canManageResources: false,
  canManageSettings: false,
  canManageUsers: false,
  canModerateContent: true
};

const session = {
  status: "ready" as const,
  me: null,
  user: null,
  staffRole: "MODERATOR" as "ADMIN" | "MODERATOR" | null,
  staff: null,
  staffCapabilities: CAN_MODERATE as typeof CAN_MODERATE | null,
  isSysAdmin: false,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { CrisisAlertNotifier, isAdminPath } from "@/components/crisis-alert-notifier";
import { CrisisAlertToggle } from "@/components/crisis-alert-toggle";
import type { ModerationAlert } from "@/lib/api/types.gen";
import {
  STAFF_ALERTS_COOKIE,
  alertNotificationTag,
  alertNotificationText,
  alertSwitchState,
  alertTargetPath,
  notificationSupport,
  readAlertsEnabled,
  setAlertsEnabled,
  showAlertNotification
} from "@/lib/crisis-alerts";
import { useHzEvent } from "@/lib/events/provider";
import { I18nProvider, createTranslator, translate } from "@/lib/i18n";
import { scopedPreferenceCookie } from "@/lib/preferences-client";

const LETTER_TEXT = "I cannot keep going like this, please read my letter";

class FakeNotification {
  static permission: NotificationPermission = "default";
  static answer: NotificationPermission = "granted";
  static throwOnCreate = false;
  static instances: FakeNotification[] = [];
  static requestPermission = vi.fn(async () => {
    FakeNotification.permission = FakeNotification.answer;
    return FakeNotification.answer;
  });
  onclick: ((event: Event) => unknown) | null = null;
  close = vi.fn();
  constructor(
    public title: string,
    public options: NotificationOptions = {}
  ) {
    if (FakeNotification.throwOnCreate) throw new TypeError("Illegal constructor. Use ServiceWorkerRegistration.showNotification()");
    FakeNotification.instances.push(this);
  }
}

function setSecure(secure: boolean) {
  Object.defineProperty(window, "isSecureContext", { value: secure, configurable: true });
}

const alert = (overrides: Partial<ModerationAlert> = {}): ModerationAlert => ({
  action: "SAFETY_ROUTED",
  at: "2026-11-22T00:00:00Z",
  riskLevel: "HIGH",
  targetId: "r-1",
  targetType: "REPLY",
  ...overrides
});

let root: Root | undefined;
let container: HTMLDivElement;

async function render(node: React.ReactNode) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(<I18nProvider locale="en_US">{node}</I18nProvider>);
  });
}

const toggle = () => container.querySelector<HTMLButtonElement>('[role="switch"]');

async function click(element: Element | null) {
  await act(async () => {
    (element as HTMLElement | null)?.click();
  });
  await act(async () => {
    await Promise.resolve();
  });
}

/** The latest `moderation.alert` subscription the notifier made: its handler and whether it is enabled. */
function subscription() {
  const calls = vi.mocked(useHzEvent).mock.calls.filter(([name]) => name === "moderation.alert");
  const last = calls.at(-1);
  if (!last) throw new Error("no moderation.alert subscription");
  return { handler: last[1] as (payload: ModerationAlert) => void, enabled: last[2]?.enabled !== false };
}

beforeEach(() => {
  // The switch's cookie lives under /admin, so the page has to be there to read it back.
  window.history.replaceState({}, "", "/admin");
  FakeNotification.permission = "default";
  FakeNotification.answer = "granted";
  FakeNotification.throwOnCreate = false;
  FakeNotification.instances = [];
  vi.stubGlobal("Notification", FakeNotification);
  setSecure(true);
  session.staffRole = "MODERATOR";
  session.staffCapabilities = CAN_MODERATE;
  nav.pathname = "/admin";
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  setAlertsEnabled(false);
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("crisis alert helpers", () => {
  const t = createTranslator("en_US");

  it("says only the kind and the risk level, never any text, even if an alert carried some", () => {
    const leaky = { ...alert(), excerpt: LETTER_TEXT, rawText: LETTER_TEXT } as ModerationAlert;
    const reply = alertNotificationText(leaky, t);
    expect(reply).toEqual({
      title: translate("en_US", "admin.alertNotifyTitle"),
      body: translate("en_US", "admin.alertNotifyBody.REPLY", { riskLevel: translate("en_US", "status.HIGH") })
    });
    expect(JSON.stringify(reply)).not.toContain("cannot keep going");
    expect(alertNotificationText(alert({ targetType: "LETTER", riskLevel: "BLOCKED" }), t).body).toBe(
      translate("en_US", "admin.alertNotifyBody.LETTER", { riskLevel: translate("en_US", "status.BLOCKED") })
    );
    const other = alertNotificationText(alert({ targetType: "COMMENT", riskLevel: "SEVERE" as never }), t);
    expect(other.body).toBe(translate("en_US", "admin.alertNotifyBodyOther", { riskLevel: translate("en_US", "status.unrecognized") }));
    expect(other.body).not.toContain("SEVERE");
    for (const locale of ["ko_KR", "en_US", "zh_CN"] as const) {
      for (const key of ["admin.alertNotifyTitle", "admin.alertNotifyBody.LETTER", "admin.alertNotifyBody.REPLY", "admin.alertNotifyBodyOther"]) {
        expect(translate(locale, key), `${locale} ${key}`).not.toBe(key);
      }
    }
  });

  it("collapses tabs into one notification per target and opens the review page", () => {
    expect(alertNotificationTag(alert())).toBe("hz-alert-REPLY-r-1");
    expect(alertNotificationTag(alert({ targetType: "LETTER", targetId: "l-9" }))).toBe("hz-alert-LETTER-l-9");
    expect(alertTargetPath(alert())).toBe("/admin/replies/r-1");
    expect(alertTargetPath(alert({ targetType: "LETTER", targetId: "l 9" }))).toBe("/admin/letters/l%209");
    expect(alertTargetPath(alert({ targetType: "COMMENT", targetId: "c-1" }))).toBe("/admin");
    // Nothing to open while its personal data is being masked.
    expect(alertTargetPath(alert({ maskingPending: true }))).toBe("/admin");
    // The later "it can be read now" is a notification of its own, not a silent change of this one.
    expect(alertNotificationTag(alert({ maskingPending: true }))).not.toBe(alertNotificationTag(alert()));
    expect(alertNotificationText(alert({ maskingPending: true }), (key) => key).body).toBe("admin.alertNotifyBodyMasking");
  });

  it("knows when the browser cannot notify", () => {
    expect(notificationSupport()).toBe("supported");
    setSecure(false);
    expect(notificationSupport()).toBe("insecure");
    expect(alertSwitchState(true)).toBe("insecure");
    setSecure(true);
    vi.stubGlobal("Notification", undefined);
    expect(notificationSupport()).toBe("unsupported");
    expect(alertSwitchState(true)).toBe("unsupported");
  });

  it("is on only when switched on and granted", () => {
    expect(alertSwitchState(true)).toBe("off");
    FakeNotification.permission = "granted";
    expect(alertSwitchState(false)).toBe("off");
    expect(alertSwitchState(true)).toBe("on");
    FakeNotification.permission = "denied";
    expect(alertSwitchState(true)).toBe("denied");
  });

  it("remembers the switch in a strict cookie limited to /admin", () => {
    expect(scopedPreferenceCookie(STAFF_ALERTS_COOKIE, "1", "/admin", true)).toBe(
      "hz_staff_alerts=1; Path=/admin; Max-Age=31536000; SameSite=Strict; Secure"
    );
    expect(readAlertsEnabled()).toBe(false);
    setAlertsEnabled(true);
    expect(readAlertsEnabled()).toBe(true);
    expect(document.cookie).toContain("hz_staff_alerts=1");
    setAlertsEnabled(false);
    expect(readAlertsEnabled()).toBe(false);
  });

  it("shows nothing without permission and survives a browser that refuses page notifications", () => {
    const navigate = vi.fn();
    expect(showAlertNotification(alert(), t, navigate)).toBeNull();
    FakeNotification.permission = "granted";
    FakeNotification.throwOnCreate = true;
    expect(() => showAlertNotification(alert(), t, navigate)).not.toThrow();
    expect(showAlertNotification(alert(), t, navigate)).toBeNull();
    expect(FakeNotification.instances).toEqual([]);
  });

  it("matches the console pages only", () => {
    expect(isAdminPath("/admin")).toBe(true);
    expect(isAdminPath("/admin/")).toBe(true);
    expect(isAdminPath("/admin/replies/r-1")).toBe(true);
    expect(isAdminPath("/administrator")).toBe(false);
    expect(isAdminPath("/inbox")).toBe(false);
    expect(isAdminPath(null)).toBe(false);
  });
});

describe("CrisisAlertToggle", () => {
  it("asks for permission only when clicked, then switches on and off", async () => {
    await render(<CrisisAlertToggle />);
    expect(FakeNotification.requestPermission).not.toHaveBeenCalled();
    expect(toggle()?.getAttribute("aria-checked")).toBe("false");
    expect(toggle()?.hasAttribute("aria-disabled")).toBe(false);
    expect(container.textContent).toContain(translate("en_US", "admin.alertNotifyHint"));

    await click(toggle());
    expect(FakeNotification.requestPermission).toHaveBeenCalledTimes(1);
    expect(toggle()?.getAttribute("aria-checked")).toBe("true");
    expect(readAlertsEnabled()).toBe(true);

    await click(toggle());
    expect(toggle()?.getAttribute("aria-checked")).toBe("false");
    expect(readAlertsEnabled()).toBe(false);

    // Already granted: switching on again asks nothing.
    await click(toggle());
    expect(FakeNotification.requestPermission).toHaveBeenCalledTimes(1);
    expect(toggle()?.getAttribute("aria-checked")).toBe("true");
  });

  it("stays off when the person declines, and explains a denied permission", async () => {
    FakeNotification.answer = "denied";
    await render(<CrisisAlertToggle />);
    await click(toggle());
    expect(FakeNotification.requestPermission).toHaveBeenCalledTimes(1);
    expect(readAlertsEnabled()).toBe(false);
    expect(toggle()?.getAttribute("aria-checked")).toBe("false");
    expect(toggle()?.getAttribute("aria-disabled")).toBe("true");
    expect(container.textContent).toContain(translate("en_US", "admin.alertNotifyDenied"));
    await click(toggle());
    expect(FakeNotification.requestPermission).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["unsupported", () => vi.stubGlobal("Notification", undefined), "admin.alertNotifyUnsupported"],
    ["insecure", () => setSecure(false), "admin.alertNotifyInsecure"]
  ] as const)("cannot be switched on in an %s browser", async (_state, arrange, key) => {
    arrange();
    await render(<CrisisAlertToggle compact />);
    expect(toggle()?.getAttribute("aria-disabled")).toBe("true");
    expect(container.textContent).toContain(translate("en_US", key));
    await click(toggle());
    expect(FakeNotification.requestPermission).not.toHaveBeenCalled();
    expect(readAlertsEnabled()).toBe(false);
  });

  it("is not there for people who do not moderate", async () => {
    session.staffCapabilities = { ...CAN_MODERATE, canModerateContent: false };
    await render(<CrisisAlertToggle />);
    expect(toggle()).toBeNull();
    act(() => root?.unmount());
    container.remove();

    session.staffRole = null;
    session.staffCapabilities = null;
    await render(<CrisisAlertToggle />);
    expect(toggle()).toBeNull();
  });
});

describe("CrisisAlertNotifier", () => {
  it("turns an alert into one neutral notification whose click opens the review page", async () => {
    FakeNotification.permission = "granted";
    setAlertsEnabled(true);
    const focus = vi.spyOn(window, "focus").mockImplementation(() => undefined);
    await render(<CrisisAlertNotifier />);
    const { handler, enabled } = subscription();
    expect(enabled).toBe(true);

    act(() => handler({ ...alert(), excerpt: LETTER_TEXT } as ModerationAlert));
    expect(FakeNotification.instances).toHaveLength(1);
    const [notification] = FakeNotification.instances;
    expect(notification.title).toBe(translate("en_US", "admin.alertNotifyTitle"));
    expect(notification.options.body).toBe(
      translate("en_US", "admin.alertNotifyBody.REPLY", { riskLevel: translate("en_US", "status.HIGH") })
    );
    expect(`${notification.title} ${notification.options.body}`).not.toContain("cannot keep going");
    expect(notification.options.tag).toBe("hz-alert-REPLY-r-1");
    expect(notification.options.icon).toBe("/icon.svg");
    expect(router.push).not.toHaveBeenCalled();

    notification.onclick?.(new Event("click"));
    expect(focus).toHaveBeenCalled();
    expect(router.push).toHaveBeenCalledWith("/admin/replies/r-1");
    expect(notification.close).toHaveBeenCalled();

    act(() => handler(alert({ targetType: "LETTER", targetId: "l-2", riskLevel: "BLOCKED" })));
    FakeNotification.instances[1].onclick?.(new Event("click"));
    expect(router.push).toHaveBeenLastCalledWith("/admin/letters/l-2");
  });

  it("checks the permission again for every alert", async () => {
    FakeNotification.permission = "granted";
    setAlertsEnabled(true);
    await render(<CrisisAlertNotifier />);
    FakeNotification.permission = "denied";
    act(() => subscription().handler(alert()));
    expect(FakeNotification.instances).toEqual([]);
  });

  it.each([
    ["the switch is off", () => setAlertsEnabled(false)],
    ["the person is not staff", () => {
      session.staffRole = null;
      session.staffCapabilities = null;
    }],
    ["the staff member cannot moderate", () => {
      session.staffCapabilities = { ...CAN_MODERATE, canModerateContent: false };
    }],
    ["the capabilities are unknown", () => {
      session.staffCapabilities = null;
    }],
    ["the page is not on the console", () => {
      nav.pathname = "/inbox";
    }]
  ] as const)("listens to nothing when %s", async (_case, arrange) => {
    FakeNotification.permission = "granted";
    setAlertsEnabled(true);
    arrange();
    await render(<CrisisAlertNotifier />);
    expect(subscription().enabled).toBe(false);
  });
});
