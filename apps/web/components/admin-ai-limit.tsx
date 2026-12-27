"use client";

import { ChevronDown } from "lucide-react";
import { FIELD_HINT, NumberSettingRow, type SettingsFields } from "@/components/admin-settings-fields";
import type { AiUsageResponse } from "@/lib/api/types.gen";
import { intlLocale } from "@/lib/dates";
import { useI18n } from "@/lib/i18n/context";
import { formatDateWithYear } from "@/lib/utils";

/** What the AI cost this month, the most it may cost, and how much of it one person may use. */
export function AdminAiLimit({ fields, usage, labelledBy }: { fields: SettingsFields; usage: AiUsageResponse | null; labelledBy: string }) {
  const { t, locale } = useI18n();
  const { baseline, draft } = fields;
  const tag = intlLocale(locale);
  const count = (calls: number) => new Intl.NumberFormat(tag).format(calls);
  const money = (dollars: number) =>
    new Intl.NumberFormat(tag, {
      style: "currency",
      currency: "USD",
      // A single call costs less than a cent.
      maximumFractionDigits: dollars > 0 && dollars < 1 ? 4 : 2
    }).format(dollars);
  const month = (key: string) =>
    new Intl.DateTimeFormat(tag, { year: "numeric", month: "long", timeZone: "UTC" }).format(new Date(`${key}-01T00:00:00Z`));

  const limited = draft.aiMonthlyBudgetUsd > 0;
  const needed = limited && t("admin.ai.priceNeeded");
  const priced = baseline.aiInputPriceUsd > 0 || baseline.aiOutputPriceUsd > 0;
  const used = () => {
    if (!usage) return null;
    const { calls, costUsd } = usage.thisMonth;
    const values = { calls: count(calls), cost: money(costUsd), limit: money(usage.budgetUsd) };
    if (!priced && costUsd === 0) return t("admin.ai.usedWithoutPrice", values);
    return `${t(usage.budgetUsd > 0 ? "admin.ai.usedWithLimit" : "admin.ai.usedWithoutLimit", values)} ${t("admin.ai.usedHow")}`;
  };

  return (
    <section aria-labelledby={labelledBy} className="space-y-6">
      <div>
        <h2 id={labelledBy} className="text-xl font-bold text-foreground">
          {t("admin.ai.limitTitle")}
        </h2>
        <p data-testid="ai-usage" className="mt-1.5 max-w-2xl leading-relaxed text-muted-foreground">
          {used()}
        </p>
      </div>

      <NumberSettingRow
        fields={fields}
        name="aiMonthlyBudgetUsd"
        labelKey="admin.ai.budgetLabel"
        hint={`${t("admin.ai.budgetHint")}${usage ? ` ${t("admin.ai.budgetResets", { when: formatDateWithYear(usage.resetsAt, locale) })}` : ""}`}
      />
      <NumberSettingRow fields={fields} name="aiInputPriceUsd" labelKey="admin.ai.inputPriceLabel" hint={t("admin.ai.priceHint")} step={0.01} needed={needed} />
      <NumberSettingRow
        fields={fields}
        name="aiOutputPriceUsd"
        labelKey="admin.ai.outputPriceLabel"
        hint={t("admin.ai.outputPriceHint")}
        step={0.01}
        needed={needed}
      />
      <NumberSettingRow fields={fields} name="aiMaxPerUserDaily" labelKey="admin.ai.personLabel" hint={t("admin.ai.personHint")} />

      {usage && usage.earlier.length > 0 ? (
        <details className="group">
          <summary className="inline-flex min-h-[44px] cursor-pointer list-none items-center gap-1 text-foreground [&::-webkit-details-marker]:hidden">
            <span>{t("admin.ai.earlierMonths")}</span>
            <ChevronDown className="h-4 w-4 transition-transform group-open:rotate-180" aria-hidden="true" />
          </summary>
          <table className="mt-1 w-full max-w-md text-left">
            <thead className={FIELD_HINT}>
              <tr>
                <th scope="col" className="py-1.5 font-normal">
                  {t("admin.ai.monthColumn")}
                </th>
                <th scope="col" className="py-1.5 text-right font-normal">
                  {t("admin.ai.callsColumn")}
                </th>
                <th scope="col" className="py-1.5 text-right font-normal">
                  {t("admin.ai.costColumn")}
                </th>
              </tr>
            </thead>
            <tbody className="tabular-nums">
              {usage.earlier.map((past) => (
                <tr key={past.month} className="border-t border-border/70">
                  <th scope="row" className="py-2 font-normal">
                    {month(past.month)}
                  </th>
                  <td className="py-2 text-right">{count(past.calls)}</td>
                  <td className="py-2 text-right">{money(past.costUsd)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </details>
      ) : null}
    </section>
  );
}
