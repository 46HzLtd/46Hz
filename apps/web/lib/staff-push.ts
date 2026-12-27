"use client";

// Alerts to staff whose console is closed: this browser's subscription at its push service. The server encrypts each
// message for this browser alone (crates/hz-server/src/web_push.rs), and public/admin/push-worker.js shows it. The
// subscription belongs to the staff account, not to a session: the alerts go on after the session has ended, until the
// switch is turned off or the person signs out here.
import { useSyncExternalStore } from "react";
import { ApiError } from "@/lib/api/client";
import { adminLogout, getStaffPush, subscribeStaffPush, unsubscribeStaffPush } from "@/lib/api/endpoints";
import { readAlertsEnabled, setAlertsEnabled } from "@/lib/crisis-alerts";

const WORKER = "/admin/push-worker.js";
const SCOPE = "/admin/";
/** What the worker tells an open console after a click on a notification. */
export const OPEN_ALERT_MESSAGE = "hz46:open-alert";

/**
 * `off`: not asked for, or not possible in this browser. `on`: alerts come with the console closed. `failed`: the push
 * service or the server could not be reached; an open console still shows them itself.
 */
export type StaffPushState = "off" | "connecting" | "on" | "failed";

let current: StaffPushState = "off";
const listeners = new Set<() => void>();

function publish(next: StaffPushState): void {
  if (next === current) return;
  current = next;
  for (const listener of [...listeners]) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useStaffPush(): StaffPushState {
  return useSyncExternalStore(
    subscribe,
    () => current,
    () => "off"
  );
}

/** Whether this browser has a push service at all (an iPhone only for a site on its home screen). */
export function staffPushSupported(): boolean {
  return (
    typeof window !== "undefined" &&
    window.isSecureContext !== false &&
    typeof navigator.serviceWorker?.register === "function" &&
    "PushManager" in window
  );
}

const bytesOf = (base64url: string) => Uint8Array.from(atob(base64url.replace(/-/g, "+").replace(/_/g, "/")), (char) => char.charCodeAt(0));

function sameKey(subscription: PushSubscription, key: Uint8Array): boolean {
  const own = subscription.options?.applicationServerKey;
  if (!own) return false;
  const bytes = new Uint8Array(own);
  return bytes.length === key.length && bytes.every((byte, index) => byte === key[index]);
}

/** Subscribing needs a worker that runs. `serviceWorker.ready` would wait forever on `/admin` itself, outside the scope. */
async function running(registration: ServiceWorkerRegistration): Promise<ServiceWorkerRegistration> {
  const worker = registration.active ? null : (registration.installing ?? registration.waiting);
  if (worker) {
    await new Promise<void>((resolve, reject) => {
      const look = () => {
        if (worker.state === "activated") resolve();
        else if (worker.state === "redundant") reject(new Error("the push worker was not installed"));
      };
      worker.addEventListener("statechange", look);
      look();
    });
  }
  return registration;
}

let work: Promise<unknown> = Promise.resolve();
/** One change after the other: a switch pressed twice must not end in the state of the first press. */
function inTurn<T>(task: () => Promise<T>): Promise<T> {
  const next = work.then(task, task);
  work = next.catch(() => undefined);
  return next;
}

/**
 * Makes sure that this browser gets the alerts of the signed-in account in `locale`; does nothing new when it already
 * does. The permission must have been granted. Returns whether they come with the console closed.
 */
export function connectStaffPush(locale: string): Promise<boolean> {
  return inTurn(async () => {
    if (!staffPushSupported()) {
      publish("off");
      return false;
    }
    if (current !== "on") publish("connecting");
    try {
      const key = bytesOf((await getStaffPush()).publicKey);
      const registration = await running(await navigator.serviceWorker.register(WORKER, { scope: SCOPE }));
      let subscription = await registration.pushManager.getSubscription();
      if (subscription && !sameKey(subscription, key)) {
        // Made for another key of the server: its messages would be refused.
        await subscription.unsubscribe();
        subscription = null;
      }
      subscription ??= await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
      const { endpoint, keys } = subscription.toJSON();
      await subscribeStaffPush({ endpoint: endpoint ?? "", p256dh: keys?.p256dh ?? "", auth: keys?.auth ?? "", locale });
      publish("on");
      return true;
    } catch {
      publish("failed");
      return false;
    }
  });
}

/**
 * Ends the alerts of this browser. Its push service then refuses the address, so nothing comes any more even when the
 * server cannot be told now (a locked console, no connection).
 */
export function disconnectStaffPush(): Promise<void> {
  return inTurn(async () => {
    publish("off");
    if (!staffPushSupported()) return;
    try {
      const registration = await navigator.serviceWorker.getRegistration(SCOPE);
      const subscription = await registration?.pushManager.getSubscription();
      if (!subscription) return;
      const { endpoint } = subscription;
      await subscription.unsubscribe();
      await unsubscribeStaffPush({ endpoint });
    } catch {
      // The server forgets the address when the push service refuses it.
    }
  });
}

/**
 * A staff sign-out on purpose. The alerts of this browser end with it and their switch goes off: whoever signs in next
 * may be somebody else. When the server cannot be told, the person is still signed in, and their alerts stay.
 */
export async function signOutStaff(locale: string): Promise<void> {
  // A slow push service does not hold it up.
  await Promise.race([disconnectStaffPush(), new Promise<void>((resolve) => setTimeout(resolve, 2000))]);
  try {
    await adminLogout();
  } catch (error) {
    // 401: that session is over already.
    if (!(error instanceof ApiError && error.status === 401)) {
      if (readAlertsEnabled()) void connectStaffPush(locale);
      throw error;
    }
  }
  setAlertsEnabled(false);
}
