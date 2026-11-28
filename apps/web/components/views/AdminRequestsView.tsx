"use client";

import { useEffect, useRef, useState } from "react";
import { useSearchParams } from "next/navigation";
import { Landmark, Lock } from "lucide-react";
import { AdminNav } from "@/components/admin-nav";
import { RequestsConfirm } from "@/components/admin-requests-fields";
import { HoldsSection } from "@/components/admin-requests-holds";
import { RequestsOverviewPanel } from "@/components/admin-requests-overview";
import { ProvisionsSection } from "@/components/admin-requests-provisions";
import { RegisterSection, ReportSection } from "@/components/admin-requests-register";
import { buttonVariants } from "@/components/ui/button";
import { GuardFallback } from "@/components/ui/guard-fallback";
import type { TactileIconName } from "@/components/ui/icon";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { SubTabPanel, SubTabs, focusSubTab, type SubTab } from "@/components/ui/sub-tabs";
import { ApiError } from "@/lib/api/client";
import { getRequestsOverview } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { StaffCapabilities, StaffRole } from "@/lib/api/types.gen";
import { useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { hasUnconfirmedBundle, usePendingBundle } from "@/lib/pending-bundle";
import {
  REQUESTS_TABS,
  attentionItems,
  requestsAttention,
  requestsTabLabelKey,
  requestsTabParam,
  type RequestsTab
} from "@/lib/requests";

/**
 * Whether this staff session may use the requests screen: `denied` for a MODERATOR and for an account the server says
 * is not the representative's (`canExportCompliancePacket: false`), `ask` when the capabilities are unknown (the
 * overview's 403 then decides), `allowed` for the representative's account. UX only: every route checks again.
 */
export function requestsAccess(role: StaffRole | null, capabilities: StaffCapabilities | null): "denied" | "ask" | "allowed" {
  if (role !== "ADMIN") return "denied";
  if (!capabilities) return "ask";
  return capabilities.canExportCompliancePacket ? "allowed" : "denied";
}

/** The id prefix of the sub-tabs (`requests-tab-holds`, `requests-panel-holds`, ...). */
const TABS = "requests";

const TAB_ICONS: Record<RequestsTab, TactileIconName> = {
  overview: "layout-dashboard",
  holds: "archive",
  provisions: "file-lock",
  register: "book-lock",
  report: "bar-chart"
};

/** Puts the selected tab in the address (`?tab=`, none for the overview) without a navigation or a history entry. */
function writeTabParam(tab: RequestsTab): void {
  const params = new URLSearchParams(window.location.search);
  if (tab === "overview") params.delete("tab");
  else params.set("tab", tab);
  const query = params.toString();
  window.history.replaceState(null, "", `${window.location.pathname}${query ? `?${query}` : ""}${window.location.hash}`);
}

/**
 * The selected sub-tab. It comes from `?tab=` on arrival (unknown values: the overview), except that a provision's
 * bundle still waiting for "I saved the bundle file" opens the provisions tab, where its panel is. Every change is
 * written back to the address, and a change of the address from outside (this screen's nav link) is followed. Leaving
 * the provisions tab while its bundle waits asks first (`leaving`); the bundle itself is never lost by switching, since
 * every panel stays mounted and the bundle lives in `lib/pending-bundle`.
 */
function useRequestsTab(bundleUnsaved: boolean) {
  const tabParam = useSearchParams().get("tab");
  const [tab, setTab] = useState<RequestsTab>(() => (hasUnconfirmedBundle() ? "provisions" : requestsTabParam(tabParam)));
  const [asked, setAsked] = useState<RequestsTab | null>(null);
  const seenParam = useRef(tabParam);

  useEffect(() => {
    // Arrived with a waiting bundle: the address says where the screen really is.
    if (tab !== requestsTabParam(tabParam)) writeTabParam(tab);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only on arrival
  }, []);

  useEffect(() => {
    if (seenParam.current === tabParam) return;
    seenParam.current = tabParam;
    setAsked(null);
    // Never away from a waiting bundle: the address is put back instead.
    if (tab === "provisions" && hasUnconfirmedBundle()) writeTabParam(tab);
    else setTab(requestsTabParam(tabParam));
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only when the address changes
  }, [tabParam]);

  function show(next: RequestsTab, focus: boolean) {
    setAsked(null);
    setTab(next);
    writeTabParam(next);
    if (focus) focusSubTab(TABS, next);
  }

  /** Selects a tab (`focus`: also move the focus to it, when the control that asked is about to be hidden). */
  function select(next: RequestsTab, focus = false) {
    if (next === tab) {
      setAsked(null);
      if (focus) focusSubTab(TABS, next);
      return;
    }
    if (tab === "provisions" && hasUnconfirmedBundle()) {
      setAsked(next);
      return;
    }
    show(next, focus);
  }

  // Ticking "I saved the bundle file" while the question is open answers it, and the question never comes back by
  // itself for a later bundle.
  useEffect(() => {
    if (!bundleUnsaved) setAsked(null);
  }, [bundleUnsaved]);
  const leaving = asked !== null && bundleUnsaved ? asked : null;
  return {
    tab,
    leaving,
    select,
    leave: () => {
      if (leaving) show(leaving, true);
    },
    stay: () => {
      setAsked(null);
      focusSubTab(TABS, "provisions");
    }
  };
}

/** The amber panel every account but the representative's sees; nothing about requests is loaded for it. */
function RepresentativeOnlyPanel() {
  const { t } = useI18n();
  return (
    <div role="status" className="rounded-2xl border border-amber-500/30 bg-amber-500/10 p-6 text-sm shadow-soft">
      <div className="flex items-start gap-3">
        <Lock className="mt-0.5 h-5 w-5 shrink-0 text-amber-600 dark:text-amber-400" aria-hidden="true" />
        <p className="font-semibold leading-relaxed text-foreground">{t("admin.requestsRepresentativeOnly")}</p>
      </div>
    </div>
  );
}

/**
 * `/admin/requests` — requests from authorities (compliance plan P9), for the representative's account only, in five
 * sub-tabs (`?tab=`): the overview (the principle, what needs attention, the seal keys and the register's chain check),
 * preservation requests (they open nothing), provisions on a court-involved paper or a written emergency request (a
 * bundle of sealed values with a signed manifest, saved once from this page and opened offline in the key-PC app), the
 * append-only disclosure register, and the half-yearly counts. Scans of papers never leave the representative's offline
 * PC: only their SHA-256 is entered here. Every other staff account sees one sentence and loads nothing.
 */
export function AdminRequestsView() {
  const guard = useRequireStaff({ adminOnly: true });
  const { t } = useI18n();
  const headingRef = usePageTitle(t("admin.requestsTitle"));
  const access = guard.status === "ready" ? requestsAccess(guard.role, guard.capabilities) : "denied";
  const [version, setVersion] = useState(0);
  const pending = usePendingBundle();
  const bundleUnsaved = pending !== null && !pending.confirmed;
  const tabs = useRequestsTab(bundleUnsaved);
  const overview = useApiQuery(
    guard.status === "ready" && access !== "denied" ? "admin-requests" : null,
    (signal) => getRequestsOverview({ signal }),
    { auth: "staff" }
  );

  if (guard.status !== "ready") return <GuardFallback guard={guard} />;

  const header = (
    <div className="mb-6 flex flex-wrap items-center justify-between gap-3">
      <div className="flex items-center gap-3">
        <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-accent/15 text-accent">
          <Landmark className="h-5 w-5" aria-hidden="true" />
        </span>
        <div>
          <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
            {t("admin.requestsTitle")}
          </h1>
          <p className="mt-1 text-xs text-muted-foreground">{t("admin.requestsSubtitle")}</p>
        </div>
      </div>
    </div>
  );

  const refused = overview.error instanceof ApiError && overview.error.status === 403;
  if (access === "denied" || refused) {
    return (
      <section className="mx-auto max-w-5xl py-2 sm:py-4">
        {header}
        <AdminNav role={guard.role} />
        <RepresentativeOnlyPanel />
      </section>
    );
  }

  const data = overview.data;
  /** After any write: the overview (and with it the counts) and the register list are read again. */
  const changed = () => {
    setVersion((value) => value + 1);
    void overview.refetch();
  };

  let content: React.ReactNode;
  if (overview.error && !data) {
    content = (
      <div role="alert" className="rounded-2xl border border-danger/40 bg-danger/10 p-6 text-sm shadow-soft">
        <p className="font-semibold text-danger">{t("admin.requestsLoadError")}</p>
        <button type="button" className={`${buttonVariants("secondary")} mt-4`} onClick={() => void overview.refetch()}>
          {t("admin.requestsRetry")}
        </button>
      </div>
    );
  } else if (!data) {
    content = (
      <>
        <p role="status" className="sr-only">
          {t("admin.requestsLoading")}
        </p>
        <PageSkeleton />
      </>
    );
  } else {
    const attention = requestsAttention(data);
    const items = attentionItems(attention, bundleUnsaved);
    const tabList: SubTab[] = REQUESTS_TABS.map((id) => {
      const tab: SubTab = { id, label: t(requestsTabLabelKey(id)), icon: TAB_ICONS[id] };
      if (id === "holds" && attention.activeHolds > 0) {
        const count = String(attention.activeHolds);
        return { ...tab, badge: count, badgeLabel: t("admin.requestsTabHoldsCount", { count }) };
      }
      if (id === "provisions" && attention.provisionsNeedingAction > 0) {
        const count = String(attention.provisionsNeedingAction);
        return { ...tab, badge: count, badgeLabel: t("admin.requestsTabProvisionsCount", { count }), badgeTone: "warning" };
      }
      return tab;
    });
    const panel = (id: RequestsTab) => ({ idPrefix: TABS, id, selected: tabs.tab === id });

    content = (
      <>
        <SubTabs
          idPrefix={TABS}
          label={t("admin.requestsTabsLabel")}
          tabs={tabList}
          selected={tabs.tab}
          onSelect={(id) => tabs.select(requestsTabParam(id))}
        />
        {tabs.leaving ? (
          <div className="mt-3">
            <RequestsConfirm
              id="requests-tab-leave-confirm"
              prompt={t("admin.requestsTabLeaveConfirm")}
              actionLabel={t("admin.requestsTabLeaveAnyway")}
              onConfirm={tabs.leave}
              onCancel={tabs.stay}
              pending={false}
            />
          </div>
        ) : null}
        <div className="mt-5">
          {/* Nothing in the overview takes the focus when nothing needs attention: the panel itself does then. */}
          <SubTabPanel {...panel("overview")} focusable={!items.some((item) => item.tab)}>
            <RequestsOverviewPanel data={data} items={items} onOpen={(next) => tabs.select(next, true)} />
          </SubTabPanel>
          <SubTabPanel {...panel("holds")}>
            <HoldsSection holds={data.holds} settings={data.settings} limits={data.limits} onChanged={changed} />
          </SubTabPanel>
          <SubTabPanel {...panel("provisions")}>
            <ProvisionsSection
              provisions={data.provisions}
              settings={data.settings}
              limits={data.limits}
              seal={data.seal}
              onChanged={changed}
            />
          </SubTabPanel>
          <SubTabPanel {...panel("register")}>
            <RegisterSection version={version} />
          </SubTabPanel>
          <SubTabPanel {...panel("report")}>
            <ReportSection limits={data.limits} />
          </SubTabPanel>
        </div>
      </>
    );
  }

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      {header}
      <AdminNav role={guard.role} />
      {content}
    </section>
  );
}
