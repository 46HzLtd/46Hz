"use client";

import Link from "next/link";
import { usePathname } from "next/navigation";
import { Inbox, PenLine, Settings, ShieldCheck, HeartHandshake, Sliders } from "lucide-react";
import { ConsentBanner } from "@/components/consent-banner";
import { ExitIsoIcon } from "@/components/exit-sign-emblem";
import { BrandMark } from "@/components/ui";
import { MobileBottomNav } from "@/components/mobile-bottom-nav";
import { PreferenceForm } from "@/components/preference-form";
import { configReplacements, runningCommit, runningVersionLabel, sourceUrl, useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { isActivePath } from "@/lib/routing";
import { useSession } from "@/lib/session/provider";
import { themeOptions } from "@/lib/theme";
import { useNavigationFocus } from "@/lib/use-page-title";
import { useThemePreference } from "@/lib/use-theme-preference";

/**
 * Page chrome: skip link, sticky header (brand, preferences, desktop nav), main landmark, mobile nav, footer (with the
 * privacy policy, licenses and connection diagnosis links on every page). On the home page the footer ends with the
 * commit the server runs, once `/config/public` states it. The shell also notes every in-app navigation, so the next
 * view's h1 takes the focus (lib/use-page-title.ts). The landmarks are the native elements, with no repeated roles.
 */
export function AppShell({ children }: { children: React.ReactNode }) {
  const { t, locale } = useI18n();
  const { config, publicConfig } = useConfig();
  const { localeOptions, user } = useSession();
  // Someone aged 14 to 17 answers no peer letter (counselors answer theirs): no way into the pool for them.
  const showPool = user?.counselorOnly !== true;
  const theme = useThemePreference();
  const pathname = usePathname();
  const brandName = config.brand.name;
  const brandTagline = t("shell.tagline");
  const commit = pathname === "/" ? runningCommit(publicConfig) : null;
  const versionLabel = pathname === "/" ? runningVersionLabel(publicConfig) : null;
  // Where the source of the running version is published: every page offers it, as the licence asks of a service.
  const source = sourceUrl(publicConfig);
  const isSupportActive = isActivePath(pathname, "/support-resources", false);
  useNavigationFocus(pathname);

  return (
    <div className="mx-auto flex min-h-screen w-full max-w-5xl flex-col px-3.5 pb-20 pt-2 sm:px-6 sm:pb-16 sm:pt-3 lg:px-8">
      {/* Skip to Main Content Link for Screen Readers (TalkBack / VoiceOver / Narrator) */}
      <a
        href="#main-content"
        className="sr-only focus:not-sr-only focus:fixed focus:left-4 focus:top-4 focus:z-50 focus:inline-flex focus:min-h-[44px] focus:items-center focus:rounded-xl focus:bg-accent focus:px-4 focus:py-2.5 focus:text-sm focus:font-semibold focus:text-accent-foreground focus:shadow-lg"
      >
        {t("shell.skipToContent")}
      </a>

      {/* Sticky Header with Frosted Glass; `app-header` pads it clear of notches (globals.css). */}
      <header className="app-header sticky top-0 z-30 -mx-3.5 border-b border-border/70 bg-background/85 py-2.5 backdrop-blur-md transition-colors sm:-mx-6 sm:py-3 lg:-mx-8">
        {/* Wraps instead of squeezing: with very large text on a narrow screen the preferences move to a second row. */}
        <div className="mx-auto flex max-w-5xl flex-wrap items-center justify-between gap-x-2 gap-y-1 sm:gap-x-3">
          {/* Logo & Brand Identity */}
          <Link
            href="/"
            aria-label={`${brandName} ${t("nav.home")}`}
            className="group flex min-h-[44px] items-center gap-2.5 text-sm font-semibold rounded-xl pr-2 sm:pr-3 transition-colors"
          >
            <BrandMark size={36} className="shrink-0 drop-shadow-xs transition-transform group-hover:scale-105 active:scale-95" />
            <span className="flex flex-col">
              <span className="text-base font-bold tracking-tight text-foreground">{brandName}</span>
              <span className="text-3xs font-normal text-muted-foreground leading-none hidden sm:inline">
                {brandTagline}
              </span>
            </span>
          </Link>

          {/* Quick EXIT link, preferences (a form, not navigation), then the desktop navigation links */}
          <div className="ml-auto flex flex-wrap items-center justify-end gap-1.5 sm:gap-2">
            <Link
              href="/support-resources"
              title={t("shell.crisisLink")}
              aria-label={t("shell.crisisLink")}
              aria-current={isSupportActive ? "page" : undefined}
              data-testid="header-exit-link"
              className={`relative inline-flex min-h-[44px] min-w-[44px] shrink-0 items-center justify-center rounded-full border transition-all duration-150 select-none shadow-2xs active:scale-95 ${
                isSupportActive
                  ? "border-exit bg-exit/22 ring-2 ring-success/35 dark:border-success dark:bg-emerald-500/25"
                  : "border-exit/75 bg-exit/12 hover:border-exit hover:bg-exit/20 dark:border-success/75 dark:bg-emerald-500/15 dark:hover:border-success dark:hover:bg-emerald-500/25"
              }`}
            >
              <ExitIsoIcon className="h-[22px] w-[22px] shrink-0" />
              {/* Current-page marker as a shape in addition to color (WCAG 1.4.1). */}
              {isSupportActive ? (
                <span className="absolute bottom-1 h-1 w-1 rounded-full bg-exit dark:bg-success" aria-hidden="true" />
              ) : null}
            </Link>

            <PreferenceForm
              locale={locale}
              theme={theme}
              localeLabel={t("language.label")}
              themeLabel={t("theme.label")}
              localeOptions={localeOptions}
              themeOptions={themeOptions.map((option) => ({
                value: option.value,
                label: t(option.labelKey)
              }))}
            />

            {/* Desktop navigation: plain links in the Tab order, the current page marked (the phone has the bottom bar). */}
            <nav aria-label={t("nav.mainAriaLabel")} className="hidden sm:block border-l border-border/60 pl-2">
              <ul role="list" className="flex items-center gap-1">
                <NavIcon href="/write" label={t("nav.write")} pathname={pathname}>
                  <PenLine className="h-4.5 w-4.5" aria-hidden="true" />
                </NavIcon>
                {showPool ? (
                  <NavIcon href="/reply" label={t("nav.reply")} pathname={pathname}>
                    <HeartHandshake className="h-4.5 w-4.5" aria-hidden="true" />
                  </NavIcon>
                ) : null}
                <NavIcon href="/inbox" label={t("nav.inbox")} pathname={pathname}>
                  <Inbox className="h-4.5 w-4.5" aria-hidden="true" />
                </NavIcon>
                <NavIcon href="/settings" label={t("nav.settings")} pathname={pathname}>
                  <Settings className="h-4.5 w-4.5" aria-hidden="true" />
                </NavIcon>
                <NavIcon href="/admin" label={t("nav.admin")} pathname={pathname}>
                  <ShieldCheck className="h-4.5 w-4.5" aria-hidden="true" />
                </NavIcon>
              </ul>
            </nav>
          </div>
        </div>
      </header>

      {/* Main Content Landmark */}
      <main id="main-content" tabIndex={-1} className="flex-1 py-6 pb-28 sm:py-8 sm:pb-16 outline-none">
        <ConsentBanner />
        {children}
      </main>

      {/* Mobile Bottom Navigation Bar */}
      <MobileBottomNav />

      {/* Barrier-Free Quiet Footer */}
      <footer
        className="mt-16 border-t border-border/70 pt-8 pb-12 sm:pb-0 text-xs text-muted-foreground"
      >
        <div className="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4">
          <div className="space-y-1">
            <div className="flex items-center gap-2 text-foreground font-medium">
              <BrandMark size={16} className="shrink-0" />
              <span>
                {brandName} · {brandTagline}
              </span>
            </div>
            <p className="max-w-md text-muted-foreground leading-relaxed text-2xs">{t("shell.footerDesc", configReplacements(config))}</p>
          </div>

          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
            <Link
              href="/support-resources"
              className="inline-flex min-h-[44px] items-center gap-1.5 font-semibold text-success underline-offset-4 hover:underline"
            >
              <ExitIsoIcon className="h-4 w-4 shrink-0" />
              <span className="text-box-trim">{t("shell.crisisLink")}</span>
            </Link>
            <Link
              href="/settings"
              className="inline-flex min-h-[44px] items-center text-muted-foreground hover:text-foreground transition-colors underline-offset-4 hover:underline"
            >
              {t("nav.settings")}
            </Link>
            <Link
              href="/admin/settings"
              className="inline-flex min-h-[44px] items-center gap-1 text-muted-foreground hover:text-foreground transition-colors underline-offset-4 hover:underline"
            >
              <Sliders className="h-3 w-3 text-accent/80" aria-hidden="true" />
              <span>{t("admin.navSettings")}</span>
            </Link>
            <span className="text-border" aria-hidden="true">
              ·
            </span>
            <span className="text-2xs text-muted-foreground">{t("shell.footerComplianceBadge")}</span>
            <span className="text-border" aria-hidden="true">
              ·
            </span>
            {/* The privacy policy link stands out from the other footer links, as Korean law asks of it. */}
            <Link
              href="/privacy"
              className="inline-flex min-h-[44px] items-center text-xs font-bold text-foreground hover:text-accent transition-colors underline-offset-4 hover:underline"
            >
              {t("privacy.link")}
            </Link>
            <Link
              href="/licenses"
              className="inline-flex min-h-[44px] items-center text-2xs font-medium text-muted-foreground hover:text-foreground transition-colors underline-offset-4 hover:underline"
            >
              {t("shell.licenseLink")}
            </Link>
            <Link
              href="/diagnosis"
              className="inline-flex min-h-[44px] items-center text-2xs font-medium text-muted-foreground hover:text-foreground transition-colors underline-offset-4 hover:underline"
            >
              {t("shell.diagnosisLink")}
            </Link>
            {source ? (
              <a
                href={source}
                target="_blank"
                rel="noopener noreferrer"
                data-testid="footer-source-link"
                className="inline-flex min-h-[44px] items-center text-2xs font-medium text-muted-foreground hover:text-foreground transition-colors underline-offset-4 hover:underline"
              >
                {t("shell.sourceLink")}
              </a>
            ) : null}
            {versionLabel ? (
              <>
                <span className="text-border" aria-hidden="true">
                  ·
                </span>
                <span
                  className="inline-flex min-h-[44px] items-center text-2xs text-muted-foreground"
                  data-testid="home-running-version"
                  title={commit ?? undefined}
                >
                  {t("home.runningVersion", { commit: versionLabel })}
                </span>
              </>
            ) : null}
          </div>
        </div>
      </footer>
    </div>
  );
}

function NavIcon({
  href,
  label,
  pathname,
  children
}: {
  href: string;
  label: string;
  pathname: string;
  children: React.ReactNode;
}) {
  const isActive = isActivePath(pathname, href, false);
  return (
    <li>
      <Link
        href={href}
        title={label}
        aria-label={label}
        aria-current={isActive ? "page" : undefined}
        className={`relative grid min-h-[44px] min-w-[44px] place-items-center rounded-xl transition-all duration-150 hover:bg-muted/70 hover:text-foreground active:scale-95 ${
          isActive ? "bg-accent/10 text-accent" : "text-muted-foreground"
        }`}
      >
        {children}
        {/* The current page also carries a dot under its icon (a shape, not only a color), as on the phone bar. */}
        {isActive ? <span className="absolute bottom-1 h-1 w-1 rounded-full bg-accent" aria-hidden="true" /> : null}
      </Link>
    </li>
  );
}
