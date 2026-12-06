"use client";

import { useEffect, useRef, useState } from "react";
import { useRouter, useSearchParams } from "next/navigation";
import { AlertCircle, CheckCircle2, RotateCcw, Sliders } from "lucide-react";
import { AdminRequiredPanel } from "@/components/admin-list";
import { AdminNav } from "@/components/admin-nav";
import { AdminSettingsForm, settingsTabParam, type SettingsTab } from "@/components/admin-settings-form";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { getAdminSettings } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import { useConfig } from "@/lib/config/provider";
import { useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";

/**
 * `/admin/settings` — the settings studio. ADMIN edits; a MODERATOR sees the admin-required panel and a read-only
 * form (the API redacts the AI key for everyone). `?saved=1` / `?reset=1` / `?error=validation` banners.
 */
export function AdminSettingsView() {
  const guard = useRequireStaff({ adminOnly: true });
  const { t } = useI18n();
  const headingRef = usePageTitle(t("admin.settingsTitle"));
  const { config, refresh: refreshConfig } = useConfig();
  const router = useRouter();
  const params = useSearchParams();
  const tabParam = params.get("tab");
  const [activeTab, setActiveTab] = useState<SettingsTab>(() => settingsTabParam(tabParam));
  const seenTabParam = useRef(tabParam);
  useEffect(() => {
    if (seenTabParam.current === tabParam) return;
    seenTabParam.current = tabParam;
    setActiveTab(settingsTabParam(tabParam));
  }, [tabParam]);
  const ready = guard.status === "ready";
  const settings = useApiQuery(ready ? "admin-settings" : null, (signal) => getAdminSettings({ signal }), {
    auth: "staff"
  });

  if (!ready) return <GuardFallback guard={guard} />;
  const canEdit = guard.isAdmin && (settings.data?.canEdit ?? false);
  // The live lease: the settings response's once it answers, `/config/public`'s before then or when it fails.
  const leaseDurationMinutes = settings.data?.settings.leaseDurationMinutes ?? config.claiming.leaseDurationMinutes;

  const settingsUrl = (query: string, tab: SettingsTab = activeTab) =>
    tab === "general" ? `/admin/settings?${query}` : `/admin/settings?tab=${tab}&${query}`;

  const after = (banner: "saved" | "reset") => {
    router.replace(settingsUrl(`${banner}=1`));
    void settings.refetch();
    void refreshConfig();
  };

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="mb-5 flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl bg-accent/15 text-accent">
            <Sliders className="h-5 w-5" aria-hidden="true" />
          </span>
          <div>
            <div className="flex flex-wrap items-center gap-2">
              <h1 ref={headingRef} tabIndex={-1} className="text-2xl font-bold tracking-tight text-foreground sm:text-3xl">
                {t("admin.settingsTitle")}
              </h1>
              <StatusBadge tone="good">{t("admin.settingsCodePreviewBadge")}</StatusBadge>
            </div>
            <p className="mt-1 text-xs leading-relaxed text-muted-foreground">
              {t("admin.settingsSubtitle", { leaseDurationMinutes: String(leaseDurationMinutes) })}
            </p>
          </div>
        </div>
      </div>

      <AdminNav role={guard.role} retentionMonths={settings.data?.settings.staffAccessLogRetentionMonths} />

      {guard.adminRequired ? (
        <div className="mb-6">
          <AdminRequiredPanel />
        </div>
      ) : null}

      {params.get("saved") === "1" ? (
        <div
          role="status"
          className="mb-6 flex items-center gap-2.5 rounded-2xl border border-accent/35 bg-accent/10 px-4 py-3.5 text-xs font-semibold text-accent animate-entry"
        >
          <CheckCircle2 className="h-4.5 w-4.5 shrink-0" aria-hidden="true" />
          <span>{t("admin.settingsSavedBanner")}</span>
        </div>
      ) : null}

      {params.get("reset") === "1" ? (
        <div
          role="status"
          className="mb-6 flex items-center gap-2.5 rounded-2xl border border-accent/35 bg-accent/10 px-4 py-3.5 text-xs font-semibold text-accent animate-entry"
        >
          <RotateCcw className="h-4.5 w-4.5 shrink-0" aria-hidden="true" />
          <span>{t("admin.settingsResetBanner")}</span>
        </div>
      ) : null}

      {params.get("error") === "validation" ? (
        <div
          role="alert"
          className="mb-6 flex items-center gap-2.5 rounded-2xl border border-danger/35 bg-danger/10 px-4 py-3.5 text-xs font-semibold text-danger animate-entry"
        >
          <AlertCircle className="h-4.5 w-4.5 shrink-0" aria-hidden="true" />
          <span>{t("admin.settingsValidationError")}</span>
        </div>
      ) : null}

      {settings.error && !settings.data ? (
        <ErrorPanel error={settings.error} onRetry={() => void settings.refetch()} headingLevel={2} />
      ) : !settings.data ? (
        <PageSkeleton />
      ) : (
        <AdminSettingsForm
          initial={settings.data}
          canEdit={canEdit}
          initialTab={activeTab}
          onTabChange={setActiveTab}
          onSaved={() => after("saved")}
          onReset={() => after("reset")}
          onValidationError={(tab) => router.replace(settingsUrl("error=validation", tab))}
        />
      )}
    </section>
  );
}
