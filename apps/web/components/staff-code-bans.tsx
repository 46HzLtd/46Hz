"use client";

// The connections that sent too many wrong codes at the staff sign-in and have to give the three words first, for
// admins. The server keeps no address, so none is shown: only that there was one, when, and whether it is this one.
import { useState } from "react";
import { buttonVariants, smallTextLinkClassName } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { errorKey } from "@/lib/api/client";
import { liftStaffCodeBan, listStaffCodeBans } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { LiftStaffCodeBanRequest, StaffCodeBanItem } from "@/lib/api/types.gen";
import { intlLocale } from "@/lib/dates";
import { useI18n } from "@/lib/i18n/context";
import { formatDate, formatDateWithYear } from "@/lib/utils";

/** A chance as people read it: never "0%" for something that can happen. */
export function chanceText(chance: number, locale: string): string {
  const percent = (value: number, digits: number) =>
    new Intl.NumberFormat(intlLocale(locale), { style: "percent", maximumFractionDigits: digits }).format(value);
  if (chance > 0 && chance < 0.0001) return `< ${percent(0.0001, 2)}`;
  return percent(chance, chance < 0.001 ? 2 : chance < 0.1 ? 1 : 0);
}

function Ban({ ban, pending, onLift }: { ban: StaffCodeBanItem; pending: boolean; onLift: () => void }) {
  const { t, locale } = useI18n();
  const what = t(
    `admin.codeBanKind.${ban.kind}`,
    ban.account ? { displayName: ban.account.displayName, loginId: ban.account.loginId } : { displayName: "", loginId: "" }
  );
  return (
    <li className="flex items-center justify-between gap-3 border-t border-border/60 py-2 first:border-t-0">
      <div className="min-w-0">
        <p className="text-sm text-foreground">
          {what}
          {ban.mine ? <strong className="ml-2 font-semibold text-accent">{t("admin.codeBanMine")}</strong> : null}
        </p>
        <p className="text-xs leading-relaxed text-muted-foreground">
          {t("admin.codeBanLine", {
            wrong: String(ban.wrong),
            time: formatDate(ban.lastAt, locale),
            until: formatDateWithYear(ban.until, locale)
          })}
        </p>
      </div>
      <button type="button" disabled={pending} onClick={onLift} className={`${buttonVariants("ghost")} shrink-0`} aria-label={`${t("admin.codeBanLift")}: ${what}`}>
        {t("admin.codeBanLift")}
      </button>
    </li>
  );
}

export function StaffCodeBans() {
  const { t, locale } = useI18n();
  const list = useApiQuery("admin-code-bans", (signal) => listStaffCodeBans({ signal }), { auth: "staff" });
  const [pending, setPending] = useState(false);
  const [said, setSaid] = useState<{ key: string; error: boolean } | null>(null);
  const bans = list.data;

  async function lift(body: LiftStaffCodeBanRequest) {
    if (pending) return;
    setPending(true);
    setSaid(null);
    try {
      list.setData(await liftStaffCodeBan(body));
      setSaid({ key: "admin.codeBansLifted", error: false });
    } catch (error) {
      setSaid({ key: errorKey(error), error: true });
    } finally {
      setPending(false);
    }
  }

  return (
    <section aria-labelledby="code-bans-title" className="stationery-card mt-6 p-6">
      <h2 id="code-bans-title" className="text-base font-bold text-foreground">
        {t("admin.codeBansTitle")}
      </h2>
      {list.error && !bans ? (
        <ErrorPanel error={list.error} onRetry={() => void list.refetch()} />
      ) : !bans ? (
        <p className="mt-2 text-xs text-muted-foreground">{t("common.loadingAria")}</p>
      ) : !bans.enabled ? (
        <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.codeBansOff")}</p>
      ) : (
        <>
          <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.codeBansDesc")}</p>
          <p className={bans.closed ? "mt-3 text-sm font-medium leading-relaxed text-warning-text" : "mt-3 text-sm leading-relaxed text-foreground"}>
            {t(bans.closed ? "admin.codeBansClosed" : "admin.codeBansTotal", {
              days: String(bans.days),
              limit: String(bans.limit),
              wrong: String(bans.wrong)
            })}
          </p>
          <p className="mt-1 text-xs leading-relaxed text-muted-foreground">
            {t("admin.codeBansChance", { accounts: String(bans.accounts), chance: chanceText(bans.yearlyChance, locale) })}
          </p>
          {bans.items.length ? (
            <ul className="mt-3">
              {bans.items.map((ban) => (
                <Ban key={`${ban.kind}-${ban.id}`} ban={ban} pending={pending} onLift={() => void lift({ kind: ban.kind, id: ban.id })} />
              ))}
            </ul>
          ) : (
            <p className="mt-3 text-sm text-muted-foreground">{t("admin.codeBansEmpty")}</p>
          )}
          {bans.wrong > 0 || bans.items.length ? (
            <button type="button" disabled={pending} onClick={() => void lift({})} className={smallTextLinkClassName}>
              {t("admin.codeBansLiftAll")}
            </button>
          ) : null}
        </>
      )}
      <p role={said?.error ? "alert" : "status"} className={said?.error ? "mt-2 text-xs font-medium text-danger" : "mt-2 text-xs text-foreground empty:mt-0"}>
        {said ? t(said.key) : null}
      </p>
    </section>
  );
}
