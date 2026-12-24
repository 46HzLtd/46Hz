"use client";

import { useId, useState } from "react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { ArrowRight, Award, FileText, KeyRound, Loader2, ShieldCheck, Trash2, UserRound, Wifi } from "lucide-react";
import { MigrationCodeReveal } from "@/components/migration-code-reveal";
import { PreferenceForm } from "@/components/preference-form";
import { RegenerateMigrationCodeButton } from "@/components/regenerate-migration-code-button";
import { ReplyPreferenceSelect } from "@/components/reply-preference-select";
import { buttonVariants } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { errorKey } from "@/lib/api/client";
import { logout } from "@/lib/api/endpoints";
import { ReplyTypeValues } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useRequireUser } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { useSession } from "@/lib/session/provider";
import { themeOptions } from "@/lib/theme";
import { useThemePreference } from "@/lib/use-theme-preference";
import { cn } from "@/lib/utils";

/**
 * `/settings` — profile, reply preference, masked migration code (+ one-time reveal after rotation), language/theme,
 * the way to "My records" (`/settings/records`), to the privacy policy (`/privacy`) and to the deletion of the whole
 * letterbox (`/settings/delete`), leave. The plaintext code is never readable after creation (hash at rest).
 */
export function SettingsView() {
  const guard = useRequireUser();
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("settings.title"));
  const { config } = useConfig();
  const { localeOptions, setUser, clear } = useSession();
  const theme = useThemePreference();
  const router = useRouter();
  const [revealedCode, setRevealedCode] = useState<string | null>(null);
  const [leaving, setLeaving] = useState(false);
  const [confirmingLeave, setConfirmingLeave] = useState(false);
  const [leaveError, setLeaveError] = useState<unknown>(null);
  const replyPreferenceLabelId = `${useId()}-reply-preference`;

  if (guard.status !== "ready" || !guard.user) return <GuardFallback guard={guard} />;
  const user = guard.user;
  const prefix = config.session.migrationCodePrefix;

  async function handleLeave() {
    setLeaveError(null);
    setLeaving(true);
    try {
      await logout();
      clear("user");
      router.replace("/");
    } catch (failure) {
      setLeaveError(failure);
      setLeaving(false);
    }
  }

  return (
    <section className="mx-auto max-w-xl py-2">
      <div className="mb-6">
        <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
          {t("settings.title")}
        </h1>
        <p className="mt-1 text-sm text-muted-foreground">{t("settings.subtitle")}</p>
      </div>

      <div className="rounded-2xl border border-border/85 bg-surface p-6 shadow-soft">
        <div className="flex items-center gap-2 border-b border-border/60 pb-3 mb-5">
          <UserRound className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
          <h2 className="text-base font-semibold tracking-tight text-foreground">{t("settings.profileTitle")}</h2>
        </div>

        <dl className="space-y-4 text-sm">
          <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
            <dt className="text-muted-foreground">{t("settings.anonymousHandle")}</dt>
            <dd className="font-semibold text-foreground">{user.anonymousHandle}</dd>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
            <dt id={replyPreferenceLabelId} className="text-muted-foreground">
              {t("settings.replyPreference")}
            </dt>
            <dd className="font-medium text-foreground">
              <ReplyPreferenceSelect
                value={user.preferredReplyType}
                label={t("settings.replyPreference")}
                labelledBy={replyPreferenceLabelId}
                options={ReplyTypeValues.map((type) => ({ value: type, label: t(`replyType.${type}`) }))}
                onUpdated={(next) => {
                  if (next) setUser(next);
                }}
              />
            </dd>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
            <dt className="text-muted-foreground flex items-center gap-1.5">
              <Award className="h-4 w-4 text-accent" aria-hidden="true" />
              <span>{t("settings.trustScore")}</span>
            </dt>
            <dd className="font-bold text-accent">{user.trustScore}</dd>
          </div>

          <div className="border-t border-border/60 pt-4 mt-2">
            <dt className="text-xs font-semibold uppercase tracking-wider text-muted-foreground flex items-center gap-1.5">
              <KeyRound className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
              <span>{t("settings.migrationCode")}</span>
            </dt>
            <dd className="mt-2 flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border/70 bg-background/60 p-3">
              <span className="font-mono text-sm font-bold tracking-wider text-foreground" aria-hidden="true">
                {prefix}••••-••••
              </span>
              <span className="text-xs text-muted-foreground">{t("settings.migrationCodeMasked")}</span>
            </dd>
            <dd className="mt-2 text-xs leading-relaxed text-muted-foreground">{t("settings.migrationCodeHelp")}</dd>
            {revealedCode ? (
              <dd className="mt-4">
                <MigrationCodeReveal code={revealedCode} titleKey="settings.migrationCodeNewTitle" />
              </dd>
            ) : null}
            <dd>
              <RegenerateMigrationCodeButton
                onRotated={(code) => {
                  setRevealedCode(code);
                  if (!user.hasMigrationCode) setUser({ ...user, hasMigrationCode: true });
                }}
              />
            </dd>
          </div>
        </dl>
      </div>

      <PreferenceForm
        locale={locale}
        theme={theme}
        localeLabel={t("language.label")}
        themeLabel={t("theme.label")}
        localeOptions={localeOptions}
        themeOptions={themeOptions.map((option) => ({ value: option.value, label: t(option.labelKey) }))}
        title={t("settings.preferences")}
        variant="full"
      />

      <div className="mt-6 rounded-2xl border border-border/85 bg-surface p-6 shadow-soft">
        <div className="flex items-center gap-2 border-b border-border/60 pb-3 mb-4">
          <FileText className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
          <h2 className="text-base font-semibold tracking-tight text-foreground">{t("records.title")}</h2>
        </div>
        <p className="text-sm leading-relaxed text-muted-foreground">{t("records.settingsDesc")}</p>
        <div className="mt-4">
          <Link href="/settings/records" className={buttonVariants("secondary")}>
            <span>{t("records.settingsLink")}</span>
            <ArrowRight className="h-4 w-4" aria-hidden="true" />
          </Link>
        </div>
      </div>

      <div className="mt-6 rounded-2xl border border-border/85 bg-surface p-6 shadow-soft">
        <div className="flex items-center gap-2 border-b border-border/60 pb-3 mb-4">
          <ShieldCheck className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
          <h2 className="text-base font-semibold tracking-tight text-foreground">{t("privacy.title")}</h2>
        </div>
        <p className="text-sm leading-relaxed text-muted-foreground">{t("privacy.settingsDesc")}</p>
        <div className="mt-4">
          <Link href="/privacy" className={buttonVariants("secondary")}>
            <span>{t("privacy.link")}</span>
            <ArrowRight className="h-4 w-4" aria-hidden="true" />
          </Link>
        </div>
      </div>

      <div className="mt-6 rounded-2xl border border-border/85 bg-surface p-6 shadow-soft">
        <div className="flex items-center gap-2 border-b border-border/60 pb-3 mb-4">
          <Wifi className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
          <h2 className="text-base font-semibold tracking-tight text-foreground">{t("diagnosis.settingsCardTitle")}</h2>
        </div>
        <p className="text-sm leading-relaxed text-muted-foreground">{t("diagnosis.settingsCardDesc")}</p>
        <div className="mt-4">
          <Link href="/diagnosis" className={buttonVariants("secondary")}>
            <span>{t("diagnosis.settingsCardAction")}</span>
            <ArrowRight className="h-4 w-4" aria-hidden="true" />
          </Link>
        </div>
      </div>

      <div className="mt-6 rounded-2xl border border-border/85 bg-surface p-6 shadow-soft">
        <div className="flex items-center gap-2 border-b border-border/60 pb-3 mb-4">
          <Trash2 className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
          <h2 className="text-base font-semibold tracking-tight text-foreground">{t("mailbox.delete")}</h2>
        </div>
        <p className="text-sm leading-relaxed text-muted-foreground">{t("mailbox.settingsDesc")}</p>
        <div className="mt-4">
          <Link href="/settings/delete" className={buttonVariants("secondary")}>
            <span>{t("mailbox.settingsLink")}</span>
            <ArrowRight className="h-4 w-4" aria-hidden="true" />
          </Link>
        </div>
      </div>

      <div className="mt-6 pt-2">
        {/* Leaving asks first: for an anonymous letterbox the migration code is the only way back. */}
        <button
          type="button"
          onClick={() => {
            if (!leaving) setConfirmingLeave(true);
          }}
          aria-haspopup="dialog"
          aria-disabled={leaving || undefined}
          aria-busy={leaving || undefined}
          className={cn(buttonVariants("secondary"), "aria-disabled:cursor-progress aria-disabled:opacity-70")}
        >
          {leaving ? <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" /> : null}
          {t("settings.leave")}
        </button>
        {leaveError ? (
          <p role="alert" className="mt-2 text-sm font-semibold text-danger">
            {t(errorKey(leaveError))}
          </p>
        ) : null}
        <ConfirmDialog
          open={confirmingLeave}
          onClose={(confirmed) => {
            setConfirmingLeave(false);
            if (confirmed) void handleLeave();
          }}
          title={t("settings.leaveConfirmTitle")}
          description={<p>{t("settings.leaveConfirmDesc")}</p>}
          confirmLabel={t("settings.leave")}
        />
      </div>
    </section>
  );
}
