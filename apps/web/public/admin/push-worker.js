// Shows the alerts of the staff console while none of its pages is open (lib/staff-push.ts registers this file, limited
// to /admin/). The server sends the words to show: the kind of text and its risk level, never a word of it. This worker
// reads and keeps nothing else, and never touches a request of a page.
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

self.addEventListener("push", (event) => {
  let notice = {};
  try {
    notice = event.data?.json() ?? {};
  } catch {
    // Not one of ours. The browser wants to see a notification all the same.
  }
  event.waitUntil(
    self.registration.showNotification(String(notice.title || self.location.host), {
      body: String(notice.body || ""),
      // The tag an open page gives the same alert (lib/crisis-alerts.ts): one notification, not two.
      tag: String(notice.tag || "hz-alert"),
      icon: "/icon.svg",
      data: { url: String(notice.url || "/admin") }
    })
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const target = new URL(event.notification.data?.url ?? "/admin", self.location.origin);
  const url = target.origin === self.location.origin && /^\/admin(\/|$)/.test(target.pathname) ? target.pathname + target.search : "/admin";
  event.waitUntil(
    (async () => {
      const pages = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      const open = pages.find((page) => /^\/admin(\/|$)/.test(new URL(page.url).pathname));
      if (!open) return self.clients.openWindow(url);
      // The open console goes there itself: a reload would lose what somebody is writing in it.
      open.postMessage({ type: "hz46:open-alert", url });
      return open.focus();
    })()
  );
});
