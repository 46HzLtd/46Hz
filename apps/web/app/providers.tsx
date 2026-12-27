"use client";

import { AppShell } from "@/components/app-shell";
import { CrisisAlertNotifier } from "@/components/crisis-alert-notifier";
import { StaffLock } from "@/components/staff-lock";
import { ConfigProvider } from "@/lib/config/provider";
import { EventsProvider } from "@/lib/events/provider";
import { I18nProvider } from "@/lib/i18n/context";
import { SessionProvider } from "@/lib/session/provider";

/**
 * Client root: live config → UI locale → session (`/session/me`) → one SSE stream per tab → page chrome. The crisis
 * alert notifier listens on that stream on the staff console pages, and the idle lock covers those pages.
 */
export function Providers({ children }: { children: React.ReactNode }) {
  return (
    <ConfigProvider>
      <I18nProvider>
        <SessionProvider>
          <EventsProvider>
            <CrisisAlertNotifier />
            <AppShell>{children}</AppShell>
            <StaffLock />
          </EventsProvider>
        </SessionProvider>
      </I18nProvider>
    </ConfigProvider>
  );
}
