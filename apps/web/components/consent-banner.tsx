"use client";

import { useEffect } from "react";
import Link from "next/link";
import { usePathname } from "next/navigation";
import { CONSENT_REQUIRED_EVENT } from "@/lib/api/client";
import { getMe } from "@/lib/api/endpoints";
import { CONSENT_PATH, mayHoldDraft } from "@/lib/consent";
import { useI18n } from "@/lib/i18n/context";
import { isActivePath, normalizePathname } from "@/lib/routing";
import { useSession } from "@/lib/session/provider";

/**
 * Says on every page that the consent is asked for again, with the way to it (`consentRenewal` of the profile). A page
 * that may hold typed text keeps it: the consent opens in a new tab there. The profile is read again when a call was
 * refused for want of the consent, and when the person comes back from the other tab; a read that fails changes nothing
 * (the session's own refresh would take the page away).
 */
export function ConsentBanner() {
  const { t } = useI18n();
  const { user, setUser } = useSession();
  const pathname = usePathname();
  const asked = Boolean(user?.consentRenewal) && user?.suspended !== true;

  useEffect(() => {
    let ended = false;
    const read = () =>
      void getMe()
        .then((me) => {
          if (!ended && me.user) setUser(me.user);
        })
        .catch(() => undefined);
    const onVisible = () => {
      if (asked && document.visibilityState === "visible") read();
    };
    window.addEventListener(CONSENT_REQUIRED_EVENT, read);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      ended = true;
      window.removeEventListener(CONSENT_REQUIRED_EVENT, read);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [asked, setUser]);

  // The staff console is no place of the letterbox, and holds typed answers too.
  if (!asked || normalizePathname(pathname) === CONSENT_PATH || isActivePath(pathname, "/admin")) return null;
  const beside = mayHoldDraft(pathname);
  return (
    <p
      role="status"
      data-testid="consent-banner"
      className="mb-6 flex flex-wrap items-center gap-x-4 gap-y-1 rounded-xl border border-accent/30 bg-accent/10 px-4 py-2 text-sm font-medium text-foreground"
    >
      <span>{t("consent.banner")}</span>
      <Link
        href={CONSENT_PATH}
        {...(beside ? { target: "_blank", rel: "noopener" } : {})}
        className="inline-flex min-h-[44px] items-center font-semibold text-accent underline-offset-4 hover:underline"
      >
        {t(beside ? "consent.bannerLinkNewTab" : "consent.bannerLink")}
      </Link>
    </p>
  );
}
