"use client";

import { useState } from "react";
import { Button } from "@/components/ui/button";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey } from "@/lib/api/client";
import { getAdminOperationsReport } from "@/lib/api/endpoints";
import type { OperationsReportResponse } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { reportCsv, reportRows } from "@/lib/operations-report";

function download(report: OperationsReportResponse, rows: string[][]) {
  const blob = new Blob([reportCsv(rows)], { type: "text/csv;charset=utf-8" });
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = `operations-${report.fromDate}-${report.toDate}.csv`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

export function OperationsReport({ zone }: { zone: string }) {
  const { t } = useI18n();
  const [report, setReport] = useState<OperationsReportResponse>();
  const [failure, setFailure] = useState("");
  const [pending, setPending] = useState(false);
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");

  async function run() {
    setPending(true);
    setFailure("");
    setReport(undefined);
    try {
      const data = await getAdminOperationsReport({ from: from || undefined, to: to || undefined, tz: zone });
      setFrom(data.fromDate);
      setTo(data.toDate);
      setReport(data);
    } catch (error) {
      setFailure(error instanceof ApiError && error.status === 422 ? "admin.opsReportInvalid" : errorKey(error));
    } finally {
      setPending(false);
    }
  }

  const rows = report ? reportRows(report, t) : [];
  const period = report ? t("admin.opsReportPeriod", { from: report.fromDate, to: report.toDate, zone: report.timeZone }) : "";
  const headers = [t("admin.opsReportMetric"), t("admin.opsReportValue")];
  const title = t("admin.opsReportTitle");

  return (
    <details className="mt-6 rounded-2xl border border-border bg-surface px-4 py-2">
      <summary className="min-h-[44px] cursor-pointer py-3 font-semibold">{title}</summary>
      <p className="text-sm text-muted-foreground">{t("admin.opsReportHint")}</p>
      <form className="my-4 flex flex-wrap items-end gap-3" onSubmit={event => {
        event.preventDefault();
        void run();
      }}>
        {(["From", "To"] as const).map(key => (
          <label key={key} className="grid min-w-0 gap-1 text-sm">
            {key === "From" ? t("admin.opsReportFrom") : t("admin.opsReportTo")}
            <input type="date" className="validated-field min-h-[44px] min-w-[44px] rounded-xl border border-border bg-surface px-3"
              disabled={pending} value={key === "From" ? from : to}
              onChange={event => {
                (key === "From" ? setFrom : setTo)(event.target.value);
                setReport(undefined);
                setFailure("");
              }} />
          </label>
        ))}
        <SubmitButton pending={pending}>{t("admin.opsReportRun")}</SubmitButton>
      </form>
      <p role="status" className={failure ? "text-danger" : "sr-only"}>{failure ? t(failure) : period}</p>
      {report && <>
        <div className="ops-sheet">
          <table className="w-full text-sm">
            <caption className="py-2 text-start">
              <strong>{report.brandName} · {title}</strong>
              <span className="block">{period}</span>
              {t("admin.opsReportAt")} {report.generatedAt}
            </caption>
            <thead><tr>{headers.map((header, index) =>
              <th key={header} scope="col" className={index ? "text-end" : "text-start"}>{header}</th>
            )}</tr></thead>
            <tbody>{rows.map(([name, value]) => (
              <tr key={name} className="border-t border-border">
                <th scope="row" className="py-2 text-start font-normal">{name}</th>
                <td className="text-end font-semibold tabular-nums">{value}</td>
              </tr>
            ))}</tbody>
          </table>
          <p className="hidden print:block">{t("admin.opsReportHint")}</p>
        </div>
        <div className="my-3 flex flex-wrap gap-2">
          <Button variant="secondary" onClick={() => download(report, [
            [title, report.brandName], [period, report.generatedAt], headers, ...rows
          ])}>{t("admin.opsReportCsv")}</Button>
          <Button variant="secondary" onClick={() => window.print()}>{t("admin.opsReportPrint")}</Button>
        </div>
      </>}
    </details>
  );
}
