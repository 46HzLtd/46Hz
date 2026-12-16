import { expect, it } from "vitest";
import { reportCsv, reportRows } from "@/lib/operations-report";
import type { OperationsReportResponse } from "@/lib/api/types.gen";

it("quotes CSV, neutralizes formula prefixes and includes a UTF-8 BOM", () => {
  expect(reportCsv([['가,"나"', ' =1'], ["a\nb", "0"]]))
    .toBe('\uFEFF"가,""나""","\' =1"\r\n"a\nb","0"\r\n');
});

it("keeps suppressed counts out of the table and export, preserving zero", () => {
  const report = { participantsSuppressed: true, activeParticipants: 3, participantSuppressionFloor: 5 } as OperationsReportResponse;
  const t = (key: string, args?: Record<string, string>) => args?.floor ?? key;
  expect(reportRows(report, t).at(-1)?.[1]).toBe("5");
  expect(reportRows({ ...report, participantsSuppressed: false, activeParticipants: 0 }, t).at(-1)?.[1]).toBe("0");
});
