"use client";

// The connections that sent too many wrong codes at the staff sign-in and have to give the three words first, for
// admins. The server keeps no address, so none is shown: only that there was one, when, and whether it is this one.
import { useRef, useState } from "react";
import { buttonVariants } from "@/components/ui/button";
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
  const time = formatDate(ban.lastAt, locale);
  // The browsers of one person are not banned: they only count like unknown ones for a while.
  const person = ban.kind === "ACCOUNT";
  const action = t(person ? "admin.codeBanRestart" : "admin.codeBanLift");
  return (
    <li className="flex items-center justify-between gap-3 border-t border-border/60 py-2 first:border-t-0">
      <div className="min-w-0">
        <p className="text-sm text-foreground">
          {what}
          {ban.mine && ban.kind === "ADDRESS" ? (
            <>
              {" "}
              <strong className="ml-1 font-semibold text-accent">{t("admin.codeBanMine")}</strong>
            </>
          ) : null}
        </p>
        <p className="text-xs leading-relaxed text-muted-foreground">
          {t(person ? "admin.codeBanLineAccount" : "admin.codeBanLine", {
            wrong: String(ban.wrong),
            time,
            until: formatDateWithYear(ban.until, locale)
          })}
        </p>
      </div>
      {/* It hands out new guesses, which nobody gives themselves: another admin does. */}
      {person && ban.mine ? null : (
        <button type="button" disabled={pending} onClick={onLift} className={`${buttonVariants("ghost")} shrink-0`} aria-label={`${action}: ${what}, ${time}`}>
          {action}
        </button>
      )}
    </li>
  );
}

export function StaffCodeBans() {
  const { t, locale } = useI18n();
  const list = useApiQuery("admin-code-bans", (signal) => listStaffCodeBans({ signal }), { auth: "staff" });
  const [pending, setPending] = useState(false);
  const [said, setSaid] = useState<{ key: string; error: boolean } | null>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const bans = list.data;

  async function lift(body: LiftStaffCodeBanRequest) {
    if (pending) return;
    setPending(true);
    setSaid(null);
    try {
      const left = await liftStaffCodeBan(body);
      list.setData(left);
      const freed = left.closed ? "admin.codeBansLiftedStillClosed" : "admin.codeBansLifted";
      setSaid({ key: body.kind === "ACCOUNT" ? "admin.codeBanRestarted" : freed, error: false });
      // The button that was pressed goes with its line.
      headingRef.current?.focus();
    } catch (error) {
      setSaid({ key: errorKey(error), error: true });
    } finally {
      setPending(false);
    }
  }

  return (
    <section aria-labelledby="code-bans-title" className="stationery-card mt-6 p-6">
      <h2 ref={headingRef} id="code-bans-title" tabIndex={-1} className="text-base font-bold text-foreground">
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
          ) : bans.closed ? null : (
            <p className="mt-3 text-sm text-muted-foreground">{t("admin.codeBansEmpty")}</p>
          )}
        </>
      )}
      <p role="status" className="mt-2 text-xs text-foreground empty:mt-0">
        {said && !said.error ? t(said.key, { days: String(bans?.days ?? "") }) : null}
      </p>
      {said?.error ? (
        <p role="alert" className="mt-2 text-xs font-medium text-danger">
          {t(said.key)}
        </p>
      ) : null}
    </section>
  );
}
