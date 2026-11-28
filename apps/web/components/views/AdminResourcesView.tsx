"use client";

import { useRef, useState } from "react";
import { HeartHandshake, Loader2, PlusCircle, Trash2 } from "lucide-react";
import { AdminRequiredPanel } from "@/components/admin-list";
import { AdminNav } from "@/components/admin-nav";
import { ModerationSelect, type ModerationOption } from "@/components/moderation-select";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey } from "@/lib/api/client";
import {
  createSupportResource,
  deleteSupportResource,
  listAdminSupportResources,
  updateSupportResource
} from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { SupportResourceAdmin, SupportResourceLimits, SupportResourceRequest } from "@/lib/api/types.gen";
import { useAuthErrorHandler, useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";

const INPUT =
  "w-full min-h-[44px] rounded-xl border border-input bg-background px-3.5 py-2 text-xs transition-colors focus:border-accent";

/** FormData → request body (`active` = checkbox present; blank phone/url mean none). */
export function resourceRequestFromForm(formData: FormData): SupportResourceRequest {
  const text = (name: string) => String(formData.get(name) ?? "").trim();
  return {
    title: text("title"),
    region: text("region").toUpperCase(),
    language: text("language"),
    phone: text("phone") || null,
    url: text("url") || null,
    description: text("description"),
    active: formData.get("active") !== null
  };
}

function ResourceEditor({
  resource,
  limits,
  onChanged,
  onDeleted
}: {
  resource: SupportResourceAdmin;
  /** Length rules from `GET /admin/support-resources` (what `PUT` validates). */
  limits: SupportResourceLimits | undefined;
  onChanged: () => void;
  /** After a deletion: this editor (and the focused button) is about to go, so the page moves focus elsewhere. */
  onDeleted?: () => void;
}) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [error, setError] = useState<unknown>(null);
  const [deleting, setDeleting] = useState(false);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const field = (name: string) => `resource-${resource.id}-${name}`;

  async function handleSave(formData: FormData) {
    setError(null);
    try {
      await updateSupportResource(resource.id, resourceRequestFromForm(formData));
      onChanged();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setError(failure);
    }
  }

  async function handleDelete() {
    setError(null);
    setDeleting(true);
    try {
      await deleteSupportResource(resource.id);
      onDeleted?.();
      onChanged();
    } catch (failure) {
      setDeleting(false);
      if (handleAuthError(failure, "staff")) return;
      setError(failure);
    }
  }

  const small = "mt-1 w-full min-h-[44px] rounded-xl border border-input bg-background px-3 py-2 text-xs font-medium focus:border-accent";

  return (
    <>
      <form action={handleSave} className="rounded-2xl border border-border/80 bg-surface p-5 shadow-soft transition-all hover:border-accent/40">
        <input type="hidden" name="id" value={resource.id} />
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/40 pb-3">
          <div className="flex items-center gap-2">
            <StatusBadge tone={resource.active ? "good" : "neutral"}>
              {resource.active ? t("admin.resourceActiveBadge") : t("admin.resourceInactiveBadge")}
            </StatusBadge>
            <span className="font-bold text-foreground text-sm">{resource.title}</span>
          </div>
          <div className="flex items-center gap-1.5">
            <StatusBadge tone="neutral">{resource.region}</StatusBadge>
            <StatusBadge tone="neutral">{resource.language.toUpperCase()}</StatusBadge>
          </div>
        </div>

        <div className="mt-4 grid gap-3 sm:grid-cols-2">
          {(
            [
              ["title", "admin.resourceNameLabel", resource.title, limits?.title],
              ["region", "admin.resourceRegionShortLabel", resource.region, undefined],
              ["language", "admin.resourceLangShortLabel", resource.language, limits?.language],
              ["phone", "admin.resourcePhoneShortLabel", resource.phone ?? "", limits?.phone]
            ] as const
          ).map(([name, key, value, length]) => (
            <div key={name}>
              <label className="text-2xs font-semibold text-muted-foreground" htmlFor={field(name)}>
                {t(key)}
              </label>
              <input
                id={field(name)}
                name={name}
                defaultValue={value}
                minLength={length?.min}
                maxLength={length?.max}
                className={small}
              />
            </div>
          ))}
        </div>

        <div className="mt-3">
          <label className="text-2xs font-semibold text-muted-foreground" htmlFor={field("url")}>
            {t("admin.resourceUrlLabel")}
          </label>
          <input
            id={field("url")}
            name="url"
            type="url"
            defaultValue={resource.url ?? ""}
            maxLength={limits?.url.max}
            className={small}
          />
        </div>

        <div className="mt-3">
          <label className="text-2xs font-semibold text-muted-foreground" htmlFor={field("description")}>
            {t("admin.resourceDescLabel")}
          </label>
          <textarea
            id={field("description")}
            name="description"
            defaultValue={resource.description}
            minLength={limits?.description.min}
            maxLength={limits?.description.max}
            rows={2}
            className="mt-1 w-full rounded-xl border border-input bg-background p-3 text-xs leading-relaxed focus:border-accent"
          />
        </div>

        {error ? (
          <p role="alert" className="mt-3 text-xs font-semibold text-danger">
            {t(errorKey(error))}
          </p>
        ) : null}

        <div className="mt-3 flex flex-wrap items-center justify-between gap-3 pt-1">
          <label className="flex min-h-[44px] items-center gap-2 text-xs font-medium cursor-pointer">
            <input name="active" type="checkbox" defaultChecked={resource.active} className="h-4 w-4 rounded border-border text-accent" />
            <span>{t("admin.keepActiveLabel")}</span>
          </label>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => {
                if (!deleting) setConfirmingDelete(true);
              }}
              aria-haspopup="dialog"
              aria-disabled={deleting || undefined}
              aria-busy={deleting || undefined}
              className="inline-flex min-h-[44px] items-center gap-1.5 rounded-xl border border-danger/40 bg-danger/10 px-3.5 py-1.5 text-xs font-semibold text-danger hover:bg-danger/15 transition-all active:scale-98 aria-disabled:cursor-progress aria-disabled:opacity-60"
            >
              {deleting ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
              ) : (
                <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
              )}
              <span>{t("admin.deleteResourceButton")}</span>
            </button>
            <SubmitButton variant="secondary">{t("admin.saveResourceChangesButton")}</SubmitButton>
          </div>
        </div>
      </form>
      {/* Outside the editor form: the dialog has its own <form method="dialog">, and forms do not nest. */}
      <ConfirmDialog
        open={confirmingDelete}
        onClose={(confirmed) => {
          setConfirmingDelete(false);
          if (confirmed) void handleDelete();
        }}
        title={t("admin.deleteResourceConfirm")}
        description={<p className="font-semibold text-foreground">{resource.title}</p>}
        confirmLabel={t("admin.deleteResourceButton")}
      />
    </>
  );
}

/** `/admin/resources` (ADMIN content) — curated support directory CRUD. */
export function AdminResourcesView() {
  const guard = useRequireStaff({ adminOnly: true });
  const { t } = useI18n();
  const headingRef = usePageTitle(t("admin.resourcesTitle"));
  const titleRef = useRef<HTMLHeadingElement | null>(null);
  const handleAuthError = useAuthErrorHandler();
  const canLoad = guard.status === "ready" && guard.isAdmin;
  const list = useApiQuery(canLoad ? "admin-resources" : null, (signal) => listAdminSupportResources({ signal }), {
    auth: "staff"
  });
  const [createError, setCreateError] = useState<unknown>(null);
  const [formKey, setFormKey] = useState(0);

  if (guard.status !== "ready") return <GuardFallback guard={guard} />;
  const resources = list.data?.items ?? [];
  // The create form shows before the list answers; its length rules apply once they arrive (the server validates anyway).
  const limits = list.data?.limits;
  const refetch = () => void list.refetch();

  const regionOptions: ModerationOption[] = [
    { value: "KR", label: t("admin.resourceRegionKR") },
    { value: "CN", label: t("admin.resourceRegionCN") }
  ];
  const languageOptions: ModerationOption[] = [
    { value: "ko", label: t("admin.resourceLangKo") },
    { value: "zh", label: t("admin.resourceLangZh") },
    { value: "en", label: t("admin.resourceLangEn") }
  ];

  async function handleCreate(formData: FormData) {
    setCreateError(null);
    try {
      await createSupportResource(resourceRequestFromForm(formData));
      setFormKey((key) => key + 1);
      refetch();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setCreateError(failure);
    }
  }

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="flex flex-wrap items-center justify-between gap-3 mb-6">
        <div className="flex items-center gap-3">
          <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-accent/15 text-accent">
            <HeartHandshake className="h-5 w-5" aria-hidden="true" />
          </span>
          <div>
            <div className="flex items-center gap-2">
              <h1
                ref={(heading) => {
                  titleRef.current = heading;
                  headingRef(heading);
                }}
                tabIndex={-1}
                className="text-3xl font-bold tracking-tight text-foreground"
              >
                {t("admin.resourcesTitle")}
              </h1>
              {guard.adminRequired ? null : (
                <StatusBadge tone="neutral">{t("admin.itemUnit", { count: String(resources.length) })}</StatusBadge>
              )}
            </div>
            {guard.adminRequired ? null : <p className="mt-1 text-xs text-muted-foreground">{t("admin.resourcesSubtitle")}</p>}
          </div>
        </div>
      </div>

      <AdminNav role={guard.role} />

      {guard.adminRequired ? (
        <AdminRequiredPanel />
      ) : (
        <>
          <form key={formKey} action={handleCreate} className="rounded-2xl border border-border/80 bg-surface p-6 shadow-soft">
            <div className="flex items-center gap-2 border-b border-border/50 pb-3">
              <PlusCircle className="h-4 w-4 text-accent" aria-hidden="true" />
              <h2 className="text-sm font-bold text-foreground">{t("admin.addResourceTitle")}</h2>
            </div>

            <div className="mt-4 grid gap-3.5 sm:grid-cols-2">
              <div>
                <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="new-title">
                  {t("admin.resourceTitleLabel")}
                </label>
                <input
                  id="new-title"
                  name="title"
                  placeholder={t("admin.resourceTitlePlaceholder")}
                  minLength={limits?.title.min}
                  maxLength={limits?.title.max}
                  className={INPUT}
                  required
                />
              </div>
              <div>
                <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="resource-region">
                  {t("admin.resourceRegionLabel")}
                </label>
                <ModerationSelect
                  id="resource-region"
                  name="region"
                  defaultValue="KR"
                  options={regionOptions}
                  ariaLabel={t("admin.resourceRegionLabel")}
                  required
                />
              </div>
              <div>
                <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="resource-language">
                  {t("admin.resourceLangLabel")}
                </label>
                <ModerationSelect
                  id="resource-language"
                  name="language"
                  defaultValue="ko"
                  options={languageOptions}
                  ariaLabel={t("admin.resourceLangLabel")}
                  required
                />
              </div>
              <div>
                <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="new-phone">
                  {t("admin.resourcePhoneLabel")}
                </label>
                <input
                  id="new-phone"
                  name="phone"
                  maxLength={limits?.phone.max}
                  placeholder={t("admin.resourcePhonePlaceholder")}
                  className={INPUT}
                />
              </div>
            </div>

            <div className="mt-3.5">
              <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="new-url">
                {t("admin.resourceUrlLabel")}
              </label>
              <input id="new-url" name="url" type="url" maxLength={limits?.url.max} placeholder="https://" className={INPUT} />
            </div>

            <div className="mt-3.5">
              <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="new-description">
                {t("admin.resourceDescLabel")}
              </label>
              <textarea
                id="new-description"
                name="description"
                rows={3}
                minLength={limits?.description.min}
                maxLength={limits?.description.max}
                placeholder={t("admin.resourceDescPlaceholder")}
                className="w-full rounded-xl border border-input bg-background p-3 text-xs transition-colors focus:border-accent"
                required
              />
            </div>

            <div className="mt-3.5 flex min-h-[44px] items-center gap-2 text-xs">
              <input
                id="new-active"
                name="active"
                type="checkbox"
                defaultChecked
                className="h-4 w-4 rounded border-border text-accent"
              />
              <label htmlFor="new-active" className="font-semibold text-foreground">
                {t("admin.resourceActiveLabel")}
              </label>
            </div>

            {createError ? (
              <p role="alert" className="mt-3 text-xs font-semibold text-danger">
                {t(errorKey(createError))}
              </p>
            ) : null}

            <div className="mt-5">
              <SubmitButton>{t("admin.addResourceButton")}</SubmitButton>
            </div>
          </form>

          {list.error && !list.data ? (
            <div className="mt-6">
              <ErrorPanel error={list.error} onRetry={refetch} headingLevel={2} />
            </div>
          ) : !list.data ? (
            <div className="mt-6">
              <PageSkeleton />
            </div>
          ) : (
            <div className="mt-6 space-y-4">
              {resources.map((resource) => (
                <ResourceEditor
                  key={`${resource.id}:${resource.updatedAt}`}
                  resource={resource}
                  limits={limits}
                  onChanged={refetch}
                  onDeleted={() => titleRef.current?.focus()}
                />
              ))}
            </div>
          )}
        </>
      )}
    </section>
  );
}
