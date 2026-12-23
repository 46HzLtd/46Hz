"use client";

import Link from "next/link";
import { usePathname } from "next/navigation";
import {
  BarChart3,
  Mail,
  MessageSquare,
  AlertTriangle,
  Users,
  HeartHandshake,
  ShieldCheck,
  History,
  Eye,
  Sliders,
  UserCog,
  KeyRound,
  Landmark,
  MessageCircleHeart
} from "lucide-react";
import { StaffAlertBar } from "@/components/staff-alert-bar";
import type { StaffRole } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import type { TranslationKey } from "@/lib/i18n/types";
import { isActivePath } from "@/lib/routing";
import { useSession } from "@/lib/session/provider";
import { staffCanCounsel, staffCanModerate } from "@/lib/staff-roles";

/** Staff role (kept for v0.2.2 imports). */
export type AdminRole = StaffRole;

/**
 * Who a link is for: `moderate` (ADMIN | MODERATOR, the moderation and admin pages), `counsel` (ADMIN | MODERATOR, the
 * counselor console) or `any` (every staff role: the own account). Capability flags from `/admin/session` still decide
 * for older servers where those scopes differed.
 */
export type AdminNavScope = "moderate" | "counsel" | "any";

type AdminNavLink = {
  href: string;
  labelKey: TranslationKey;
  adminOnly: boolean;
  scope: AdminNavScope;
  /**
   * Listed only for the representative's account (`canExportCompliancePacket` of `GET /admin/session`): the requests
   * screen refuses every other account, so nobody else is shown the way to it.
   */
  representativeOnly?: boolean;
  icon: typeof BarChart3;
};

export const ADMIN_NAV_LINKS: readonly AdminNavLink[] = [
  { href: "/admin", labelKey: "admin.navMetrics", adminOnly: false, scope: "moderate", icon: BarChart3 },
  { href: "/admin/letters", labelKey: "admin.navLetters", adminOnly: false, scope: "moderate", icon: Mail },
  { href: "/admin/replies", labelKey: "admin.navReplies", adminOnly: false, scope: "moderate", icon: MessageSquare },
  { href: "/admin/reports", labelKey: "admin.navReports", adminOnly: false, scope: "moderate", icon: AlertTriangle },
  // The letters of people aged 14 to 17 (ADMIN | MODERATOR).
  { href: "/admin/counsel", labelKey: "admin.navCounsel", adminOnly: false, scope: "counsel", icon: MessageCircleHeart },
  { href: "/admin/users", labelKey: "admin.navUsers", adminOnly: true, scope: "moderate", icon: Users },
  { href: "/admin/resources", labelKey: "admin.navResources", adminOnly: true, scope: "moderate", icon: HeartHandshake },
  { href: "/admin/compliance", labelKey: "admin.navCompliance", adminOnly: false, scope: "moderate", icon: ShieldCheck },
  {
    href: "/admin/requests",
    labelKey: "admin.navRequests",
    adminOnly: true,
    representativeOnly: true,
    scope: "moderate",
    icon: Landmark
  },
  { href: "/admin/moderation-log", labelKey: "admin.navLog", adminOnly: false, scope: "moderate", icon: History },
  { href: "/admin/access-log", labelKey: "admin.navAccessLog", adminOnly: true, scope: "moderate", icon: Eye },
  { href: "/admin/staff", labelKey: "admin.navStaff", adminOnly: true, scope: "moderate", icon: UserCog },
  { href: "/admin/settings", labelKey: "admin.navSettings", adminOnly: true, scope: "moderate", icon: Sliders },
  // Every staff member's own account and sign-in words.
  { href: "/admin/account", labelKey: "admin.navAccount", adminOnly: false, scope: "any", icon: KeyRound }
];

/**
 * The links a role is shown (`representative`: the representative's account, which alone opens the requests). With no
 * role known yet the moderation links are listed as before roles were split (the pages ask the server anyway).
 */
export function visibleAdminNavLinks(
  role: AdminRole | null | undefined,
  capabilities: ReturnType<typeof useSession>["staffCapabilities"],
  representative: boolean
): readonly AdminNavLink[] {
  const canModerate = role ? staffCanModerate(role, capabilities) : true;
  const canCounsel = role ? staffCanCounsel(role, capabilities) : false;
  return ADMIN_NAV_LINKS.filter((link) => {
    if (link.representativeOnly && !representative) return false;
    if (link.scope === "moderate") return canModerate;
    if (link.scope === "counsel") return canCounsel;
    return true;
  });
}

export function AdminNav({
  role,
  retentionMonths,
  t: customT
}: {
  role?: AdminRole | null;
  retentionMonths?: number | null;
  t?: (key: string, values?: Record<string, string>) => string;
}) {
  const pathname = usePathname();
  const { t: contextT } = useI18n();
  const { staffRole, staffCapabilities } = useSession();
  const t = customT ?? contextT;
  const representative = staffCapabilities?.canExportCompliancePacket === true;
  const effectiveRole = role ?? staffRole;

  return (
    <div className="mb-6 space-y-2.5">
      {/* Above the links: on a phone they take several rows. */}
      <StaffAlertBar />
      {/* The links wrap onto more rows instead of scrolling behind a hidden scrollbar. */}
      <nav aria-label={t("admin.staffNavAria")} className="flex flex-wrap gap-2 pb-2">
      {visibleAdminNavLinks(effectiveRole, staffCapabilities, representative).map(({ href, labelKey, adminOnly, icon: Icon }) => {
        const isActive = isActivePath(pathname, href, href === "/admin");

        return (
          <Link
            key={href}
            href={href}
            aria-current={isActive ? "page" : undefined}
            className={`inline-flex min-h-[44px] items-center gap-2 whitespace-nowrap rounded-xl border px-3.5 py-2 text-xs font-semibold transition-all ${
              isActive
                ? "border-accent bg-accent/15 text-accent shadow-soft ring-1 ring-accent/30"
                : "border-border/80 bg-surface text-muted-foreground hover:border-accent/40 hover:bg-muted/70 hover:text-foreground"
            }`}
          >
            <Icon className={`h-3.5 w-3.5 ${isActive ? "text-accent" : "text-muted-foreground"}`} aria-hidden="true" />
            {/* The current page is underlined as well as colored (never by color alone). */}
            <span className={isActive ? "underline decoration-2 underline-offset-4" : undefined}>{t(labelKey)}</span>
            {adminOnly && effectiveRole === "MODERATOR" ? (
              <span className="text-3xs font-bold text-muted-foreground">{t("admin.adminOnlyBadge")}</span>
            ) : null}
          </Link>
        );
      })}
      </nav>
      <p
        role="note"
        className="rounded-xl border border-border/60 bg-muted/35 px-3.5 py-2 text-xs leading-relaxed text-muted-foreground"
      >
        {retentionMonths != null
          ? t("admin.staffAccessNoticeWithRetention", { retentionMonths: String(retentionMonths) })
          : t("admin.staffAccessNotice")}
      </p>
    </div>
  );
}
