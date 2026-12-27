// @vitest-environment jsdom
// Alerts with the console closed: this browser subscribes with the server's key, stays subscribed, and ends it with the
// switch or a sign-out; the worker shows what the server says and leads an open console there without a reload.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import vm from "node:vm";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
vi.mock("next/navigation", () => ({ useRouter: () => router, usePathname: () => "/admin", useSearchParams: () => new URLSearchParams() }));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: vi.fn() }));
vi.mock("@/lib/api/endpoints", () => ({
  adminLogout: vi.fn(),
  getStaffPush: vi.fn(),
  subscribeStaffPush: vi.fn(),
  testStaffPush: vi.fn(),
  unsubscribeStaffPush: vi.fn()
}));
const session = {
  status: "ready" as const,
  staff: { id: "s1", loginId: "mina", displayName: "Mina", role: "MODERATOR" as const },
  staffRole: "MODERATOR" as const,
  staffCapabilities: { canModerateContent: true } as { canModerateContent: boolean } | null
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { CrisisAlertNotifier } from "@/components/crisis-alert-notifier";
import { CrisisAlertToggle } from "@/components/crisis-alert-toggle";
import { ApiError } from "@/lib/api/client";
import { adminLogout, getStaffPush, subscribeStaffPush, testStaffPush, unsubscribeStaffPush } from "@/lib/api/endpoints";
import { STAFF_ALERTS_COOKIE, readAlertsEnabled, setAlertsEnabled } from "@/lib/crisis-alerts";
import { I18nProvider, translate } from "@/lib/i18n";
import { OPEN_ALERT_MESSAGE, connectStaffPush, disconnectStaffPush, signOutStaff } from "@/lib/staff-push";

const KEY = "BAECAwQ";
const KEY_BYTES = [4, 1, 2, 3, 4];
const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);

/** A push service and a worker as a browser has them. */
function browser() {
  const events = new EventTarget();
  const state = { subscription: null as null | ReturnType<typeof made>, refuses: false };
  const made = (key: number[], endpoint: string) => ({
    endpoint,
    options: { applicationServerKey: new Uint8Array(key).buffer },
    toJSON: () => ({ endpoint, keys: { p256dh: "browser-key", auth: "browser-secret" } }),
    unsubscribe: vi.fn(async () => {
      state.subscription = null;
      return true;
    })
  });
  const pushManager = {
    getSubscription: vi.fn(async () => state.subscription),
    subscribe: vi.fn(async ({ applicationServerKey }: { applicationServerKey: Uint8Array }) => {
      if (state.refuses) throw new DOMException("no push service", "AbortError");
      state.subscription = made([...applicationServerKey], "https://push.example/new");
      return state.subscription;
    })
  };
  const registration = { active: {}, installing: null, waiting: null, pushManager };
  const serviceWorker = Object.assign(events, {
    register: vi.fn(async () => registration),
    getRegistration: vi.fn(async () => (state.subscription ? registration : undefined))
  });
  Object.defineProperty(navigator, "serviceWorker", { configurable: true, value: serviceWorker });
  vi.stubGlobal("PushManager", class {});
  return { state, made, pushManager, serviceWorker };
}

function allowNotifications(answer: NotificationPermission = "granted") {
  const api = Object.assign(vi.fn(), { permission: "default" as NotificationPermission, requestPermission: vi.fn() });
  api.requestPermission.mockImplementation(async () => (api.permission = answer));
  vi.stubGlobal("Notification", api);
  return api;
}

let root: Root;
let container: HTMLDivElement;
let its: ReturnType<typeof browser>;

const settle = async () => {
  for (let turn = 0; turn < 12; turn++) await act(async () => void (await Promise.resolve()));
};
async function render(node: React.ReactNode, locale: "en_US" | "ko_KR" = "en_US") {
  await act(async () => root.render(<I18nProvider locale={locale}>{node}</I18nProvider>));
  await settle();
}
const theSwitch = () => container.querySelector('[role="switch"]') as HTMLButtonElement;
const press = async (element: Element | undefined | null) => {
  await act(async () => (element as HTMLElement).click());
  await settle();
};
const testButton = () => [...container.querySelectorAll("button")].find((button) => button.textContent === en("admin.alertNotifyTest"));

beforeEach(async () => {
  window.history.replaceState(null, "", "/admin/account");
  its = browser();
  vi.stubGlobal("isSecureContext", true);
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  vi.mocked(getStaffPush).mockResolvedValue({ publicKey: KEY, browsers: 0 });
  vi.mocked(subscribeStaffPush).mockResolvedValue({ publicKey: KEY, browsers: 1 });
  vi.mocked(unsubscribeStaffPush).mockResolvedValue({ publicKey: KEY, browsers: 0 });
});
afterEach(async () => {
  act(() => root.unmount());
  container.remove();
  await disconnectStaffPush();
  document.cookie = `${STAFF_ALERTS_COOKIE}=; path=/admin; max-age=0`;
  Object.defineProperty(navigator, "serviceWorker", { configurable: true, value: undefined });
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("a staff sign-out on purpose", () => {
  it("ends the alerts of this browser and turns their switch off", async () => {
    for (const refused of [null, new ApiError(401, "UNAUTHENTICATED")]) {
      vi.mocked(adminLogout).mockImplementationOnce(async () => {
        if (refused) throw refused;
      });
      setAlertsEnabled(true);
      await connectStaffPush("en_US");
      await signOutStaff("en_US");
      expect(its.state.subscription).toBeNull();
      expect(readAlertsEnabled()).toBe(false);
    }
    expect(unsubscribeStaffPush).toHaveBeenCalledTimes(2);
  });

  it("keeps the alerts of somebody the server could not sign out", async () => {
    vi.mocked(adminLogout).mockRejectedValueOnce(new ApiError(0, "INTERNAL"));
    setAlertsEnabled(true);
    await connectStaffPush("ko_KR");
    await expect(signOutStaff("ko_KR")).rejects.toThrow();
    await settle();
    expect(readAlertsEnabled()).toBe(true);
    expect(its.state.subscription).not.toBeNull();
    expect(vi.mocked(subscribeStaffPush).mock.calls.at(-1)?.[0].locale).toBe("ko_KR");
  });
});

describe("the subscription of this browser", () => {
  it("is made with the server's key and told to the server in the language of the console", async () => {
    expect(await connectStaffPush("ko_KR")).toBe(true);
    expect(its.serviceWorker.register).toHaveBeenCalledWith("/admin/push-worker.js", { scope: "/admin/" });
    const asked = its.pushManager.subscribe.mock.calls[0][0] as { userVisibleOnly?: boolean; applicationServerKey: Uint8Array };
    expect(asked.userVisibleOnly).toBe(true);
    expect([...asked.applicationServerKey]).toEqual(KEY_BYTES);
    expect(subscribeStaffPush).toHaveBeenCalledWith({ endpoint: "https://push.example/new", p256dh: "browser-key", auth: "browser-secret", locale: "ko_KR" });
  });

  it("stays as it is while the key does, and is made anew for another key", async () => {
    const kept = its.made(KEY_BYTES, "https://push.example/kept");
    its.state.subscription = kept;
    await connectStaffPush("en_US");
    expect(its.pushManager.subscribe).not.toHaveBeenCalled();
    expect(vi.mocked(subscribeStaffPush).mock.calls[0][0].endpoint).toBe("https://push.example/kept");

    vi.mocked(getStaffPush).mockResolvedValue({ publicKey: "BAkJCQk", browsers: 0 });
    await connectStaffPush("en_US");
    expect(kept.unsubscribe).toHaveBeenCalledTimes(1);
    expect(vi.mocked(subscribeStaffPush).mock.calls[1][0].endpoint).toBe("https://push.example/new");
  });

  it("ends in the browser first, whatever the server says", async () => {
    await connectStaffPush("en_US");
    const { subscription } = its.state;
    vi.mocked(unsubscribeStaffPush).mockRejectedValue(new ApiError(423, "STAFF_LOCKED"));
    await disconnectStaffPush();
    expect(subscription?.unsubscribe).toHaveBeenCalled();
    expect(unsubscribeStaffPush).toHaveBeenCalledWith({ endpoint: "https://push.example/new" });
  });
});

describe("the switch", () => {
  it("subscribes after the permission, offers a test, and ends it again", async () => {
    allowNotifications();
    await render(<CrisisAlertToggle />);
    expect(testButton()).toBeUndefined();
    await press(theSwitch());
    expect(theSwitch().getAttribute("aria-checked")).toBe("true");
    expect(readAlertsEnabled()).toBe(true);
    expect(subscribeStaffPush).toHaveBeenCalledTimes(1);

    vi.mocked(testStaffPush).mockResolvedValue({ sent: 1, failures: [] });
    await press(testButton());
    expect(container.querySelector('[role="status"]')?.textContent).toBe(en("admin.alertNotifyTestSent"));
    vi.mocked(testStaffPush).mockResolvedValue({ sent: 0, failures: ["NETWORK"] });
    await press(testButton());
    expect(container.querySelector('[role="status"]')?.textContent).toBe(en("admin.alertNotifyTestFailed", { reason: "NETWORK" }));

    await press(theSwitch());
    expect(theSwitch().getAttribute("aria-checked")).toBe("false");
    expect(its.state.subscription).toBeNull();
    expect(testButton()).toBeUndefined();
  });

  it("subscribes nobody who declines", async () => {
    allowNotifications("denied");
    await render(<CrisisAlertToggle />);
    await press(theSwitch());
    expect(theSwitch().getAttribute("aria-checked")).toBe("false");
    expect(its.serviceWorker.register).not.toHaveBeenCalled();
  });

  it("says that a console tab has to stay open where push does not work", async () => {
    allowNotifications();
    its.state.refuses = true;
    await render(<CrisisAlertToggle />);
    await press(theSwitch());
    expect(theSwitch().getAttribute("aria-checked"), "an open console still tells").toBe("true");
    expect(container.textContent).toContain(en("admin.alertNotifyPageOnly"));
    expect(testButton()).toBeUndefined();

    await press(theSwitch());
    vi.stubGlobal("PushManager", undefined);
    delete (window as { PushManager?: unknown }).PushManager;
    await press(theSwitch());
    expect(container.textContent).toContain(en("admin.alertNotifyPageOnlyBrowser"));
  });
});

describe("the open console", () => {
  it("subscribes again at every load, once, while the switch is on", async () => {
    const api = allowNotifications();
    await render(<CrisisAlertNotifier />);
    expect(subscribeStaffPush).not.toHaveBeenCalled();
    act(() => root.unmount());
    root = createRoot(container);
    api.permission = "granted";
    document.cookie = `${STAFF_ALERTS_COOKIE}=1; path=/admin`;
    await render(<CrisisAlertNotifier />);
    await render(<CrisisAlertNotifier />);
    expect(subscribeStaffPush).toHaveBeenCalledTimes(1);
    // The alerts follow the language of the console.
    await render(<CrisisAlertNotifier />, "ko_KR");
    expect(vi.mocked(subscribeStaffPush).mock.calls.map(([body]) => body.locale)).toEqual(["en_US", "ko_KR"]);
  });

  it("goes where a notification leads, and nowhere outside the console", async () => {
    await render(<CrisisAlertNotifier />);
    const say = (data: unknown) => act(() => void its.serviceWorker.dispatchEvent(new MessageEvent("message", { data })));
    say({ type: OPEN_ALERT_MESSAGE, url: "/admin/counsel?letter=abc" });
    say({ type: OPEN_ALERT_MESSAGE, url: "/settings" });
    say({ type: OPEN_ALERT_MESSAGE, url: "https://example.org/admin" });
    say({ type: "something else", url: "/admin" });
    expect(router.push.mock.calls).toEqual([["/admin/counsel?letter=abc"]]);
  });
});

describe("the push worker", () => {
  const source = readFileSync(join(import.meta.dirname, "../../public/admin/push-worker.js"), "utf8");
  const ORIGIN = "https://letters.example.com";

  function start(pages: Array<{ url: string; focus: () => Promise<void>; postMessage: (data: unknown) => void }> = []) {
    const handlers = new Map<string, (event: unknown) => void>();
    const showNotification = vi.fn(async (_title: string, _options: NotificationOptions) => {});
    const openWindow = vi.fn(async (_url: string) => null);
    const self = {
      addEventListener: (type: string, handler: (event: unknown) => void) => handlers.set(type, handler),
      clients: { claim: vi.fn(), matchAll: vi.fn(async () => pages), openWindow },
      location: new URL(`${ORIGIN}/admin/push-worker.js`),
      registration: { showNotification },
      skipWaiting: vi.fn()
    };
    vm.runInNewContext(source, { self, URL });
    const fire = async (type: string, event: object) => {
      let waited: Promise<unknown> = Promise.resolve();
      handlers.get(type)?.({ ...event, waitUntil: (promise: Promise<unknown>) => (waited = promise) });
      await waited;
    };
    return { fire, showNotification, openWindow, handlers };
  }

  it("shows the words of the server, and something even when there are none", async () => {
    const { fire, showNotification, handlers } = start();
    const notice = { title: "Something needs your eyes", body: "Letter · risk level HIGH", tag: "hz-alert-LETTER-l1", url: "/admin/letters/l1" };
    await fire("push", { data: { json: () => notice } });
    expect(showNotification.mock.calls[0]).toEqual([notice.title, { body: notice.body, tag: notice.tag, icon: "/icon.svg", data: { url: notice.url } }]);
    await fire("push", { data: { json: () => { throw new SyntaxError("not JSON"); } } });
    await fire("push", { data: null });
    expect(showNotification.mock.calls[1][0]).toBe("letters.example.com");
    expect(showNotification).toHaveBeenCalledTimes(3);
    // It never stands between a page and the server.
    expect([...handlers.keys()].sort()).toEqual(["activate", "install", "notificationclick", "push"]);
  });

  it("leads an open console there, or opens one", async () => {
    const click = (url: string) => ({ notification: { close: vi.fn(), data: { url } } });
    const page = (url: string) => ({ url, focus: vi.fn(async () => {}), postMessage: vi.fn() });
    const letterbox = page(`${ORIGIN}/inbox`);
    const consolePage = page(`${ORIGIN}/admin/account/`);
    const both = start([letterbox, consolePage]);
    await both.fire("notificationclick", click("/admin/letters/l1"));
    expect(consolePage.focus).toHaveBeenCalled();
    expect(consolePage.postMessage).toHaveBeenCalledWith({ type: OPEN_ALERT_MESSAGE, url: "/admin/letters/l1" });
    expect(letterbox.postMessage).not.toHaveBeenCalled();
    expect(both.openWindow).not.toHaveBeenCalled();

    const alone = start([letterbox]);
    for (const [url, opened] of [
      ["/admin/counsel?letter=abc", "/admin/counsel?letter=abc"],
      ["https://example.org/admin", "/admin"],
      ["/settings", "/admin"],
      ["/administration", "/admin"]
    ]) {
      await alone.fire("notificationclick", click(url));
      expect(alone.openWindow, url).toHaveBeenLastCalledWith(opened);
    }
  });
});
