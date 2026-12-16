import { expect, it } from "vitest";
import { reportCsv, reportCsvRows, reportRows, reportSections } from "@/lib/operations-report";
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

it("includes satisfaction, latency, and audit sections with k-anonymity suppression and formula-safe CSV", () => {
  const t = (key: string, args?: Record<string, string>) => {
    if (key === "admin.opsReportSuppressedCount") return `<${args?.floor}`;
    if (key === "admin.opsReportMinutes") return `${args?.minutes}m`;
    if (key === "admin.opsReportScoreDist") return `${args?.s1}/${args?.s2}/${args?.s3}/${args?.s4}/${args?.s5}`;
    if (key === "admin.opsReportNoData") return "-";
    return key;
  };

  const suppressedReport = {
    brandName: "=SUM(A1)",
    fromDate: "2026-01-01",
    toDate: "2026-01-31",
    timeZone: "UTC",
    generatedAt: "2026-02-01T00:00:00Z",
    submittedLetters: 3,
    peerPoolLetters: 3,
    counselorPoolLetters: 0,
    approvedLetters: 3,
    routedToSupportLetters: 0,
    rejectedLetters: 0,
    pendingLetters: 0,
    answeredLetters: 2,
    submittedReplies: 2,
    approvedPeerReplies: 2,
    counselorReplies: 0,
    deliveredReplies: 2,
    rejectedReplies: 0,
    moderationActions: 5,
    createdMailboxes: 2,
    activeParticipants: null,
    participantsSuppressed: true,
    participantSuppressionFloor: 5,
    satisfaction: {
      responseCount: null,
      averageScore: null,
      scoreCounts: null,
      suppressed: true,
      suppressionFloor: 5
    },
    firstReplyLatency: {
      sampleCount: null,
      averageMinutes: null,
      medianMinutes: null,
      suppressed: true,
      suppressionFloor: 5
    },
    auditSummary: {
      moderationTotal: 5,
      moderationStaffActions: 2,
      moderationSystemActions: 3,
      moderationLetterActions: 3,
      moderationReplyActions: 2,
      accessLogTotal: 4,
      accessLogAllowed: 3,
      accessLogDenied: 1,
      accessLogReviews: 1
    }
  } satisfies OperationsReportResponse;

  const suppressedSections = reportSections(suppressedReport, t);
  expect(suppressedSections.map(s => s.id)).toEqual(["ops", "satisfaction", "latency", "audit"]);
  expect(suppressedSections[1].rows.map(([, v]) => v)).toEqual(["<5", "<5", "<5"]);
  expect(suppressedSections[2].rows.map(([, v]) => v)).toEqual(["<5", "<5", "<5"]);
  expect(suppressedSections[3].rows.map(([, v]) => v)).toEqual(["2", "3", "3", "2", "4", "3", "1", "1"]);

  const revealedReport: OperationsReportResponse = {
    ...suppressedReport,
    satisfaction: {
      responseCount: 6,
      averageScore: 4.5,
      scoreCounts: [0, 0, 1, 1, 4],
      suppressed: false,
      suppressionFloor: 5
    },
    firstReplyLatency: {
      sampleCount: 5,
      averageMinutes: 42,
      medianMinutes: 30,
      suppressed: false,
      suppressionFloor: 5
    }
  };
  const revealedSections = reportSections(revealedReport, t);
  expect(revealedSections[1].rows.map(([, v]) => v)).toEqual(["6", "4.50", "0/0/1/1/4"]);
  expect(revealedSections[2].rows.map(([, v]) => v)).toEqual(["5", "42m", "30m"]);

  const csv = reportCsv([["Title", suppressedReport.brandName], ...reportCsvRows(revealedReport, t)]);
  expect(csv.startsWith("\uFEFF")).toBe(true);
  expect(csv).toContain("\"'=SUM(A1)\"");
  expect(csv).toContain("\"[admin.opsReportSectionSatisfaction]\"");
  expect(csv).toContain("\"4.50\"");
  expect(csv).toContain("\"30m\"");
});
