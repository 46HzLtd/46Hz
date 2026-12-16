import type { OperationsReportResponse } from "./api/types.gen";
import type { TranslationKey } from "./i18n/keys.gen";
import type { TranslateFn } from "./i18n/translator";

const metrics = [
  ["submittedLetters", "admin.opsReportSubmittedLetters"],
  ["peerPoolLetters", "admin.opsReportPeerPoolLetters"],
  ["counselorPoolLetters", "admin.opsReportCounselorPoolLetters"],
  ["approvedLetters", "admin.opsReportApprovedLetters"],
  ["routedToSupportLetters", "admin.opsReportRoutedToSupportLetters"],
  ["rejectedLetters", "admin.opsReportRejectedLetters"],
  ["pendingLetters", "admin.opsReportPendingLetters"],
  ["answeredLetters", "admin.opsReportAnsweredLetters"],
  ["submittedReplies", "admin.opsReportSubmittedReplies"],
  ["approvedPeerReplies", "admin.opsReportApprovedPeerReplies"],
  ["counselorReplies", "admin.opsReportCounselorReplies"],
  ["deliveredReplies", "admin.opsReportDeliveredReplies"],
  ["rejectedReplies", "admin.opsReportRejectedReplies"],
  ["moderationActions", "admin.opsReportModerationActions"],
  ["createdMailboxes", "admin.opsReportCreatedMailboxes"],
  ["activeParticipants", "admin.opsReportActiveParticipants"]
] as const satisfies readonly (readonly [keyof OperationsReportResponse, TranslationKey])[];

export interface ReportSection {
  id: "ops" | "satisfaction" | "latency" | "audit";
  title: string;
  rows: [string, string][];
}

export function reportSections(report: OperationsReportResponse, t: TranslateFn): ReportSection[] {
  const sections: ReportSection[] = [
    {
      id: "ops",
      title: t("admin.opsReportSectionOps"),
      rows: metrics.map(([key, label]) => [
        t(label),
        key === "activeParticipants" && (report.participantsSuppressed || report[key] == null)
          ? t("admin.opsReportSuppressed", { floor: String(report.participantSuppressionFloor) })
          : String(report[key])
      ])
    }
  ];

  const sat = report.satisfaction;
  if (sat) {
    const hidden = sat.suppressed || sat.responseCount == null;
    const suppressed = t("admin.opsReportSuppressedCount", { floor: String(sat.suppressionFloor) });
    const counts = sat.scoreCounts ?? [0, 0, 0, 0, 0];
    sections.push({
      id: "satisfaction",
      title: t("admin.opsReportSectionSatisfaction"),
      rows: [
        [t("admin.opsReportSatisfactionCount"), hidden ? suppressed : String(sat.responseCount)],
        [
          t("admin.opsReportSatisfactionAverage"),
          hidden ? suppressed : sat.averageScore == null ? t("admin.opsReportNoData") : sat.averageScore.toFixed(2)
        ],
        [
          t("admin.opsReportSatisfactionDist"),
          hidden
            ? suppressed
            : t("admin.opsReportScoreDist", {
                s1: String(counts[0] ?? 0),
                s2: String(counts[1] ?? 0),
                s3: String(counts[2] ?? 0),
                s4: String(counts[3] ?? 0),
                s5: String(counts[4] ?? 0)
              })
        ]
      ]
    });
  }

  const lat = report.firstReplyLatency;
  if (lat) {
    const hidden = lat.suppressed || lat.sampleCount == null;
    const suppressed = t("admin.opsReportSuppressedCount", { floor: String(lat.suppressionFloor) });
    const fmtMinutes = (value: number | null) =>
      value == null ? t("admin.opsReportNoData") : t("admin.opsReportMinutes", { minutes: String(value) });
    sections.push({
      id: "latency",
      title: t("admin.opsReportSectionLatency"),
      rows: [
        [t("admin.opsReportLatencySample"), hidden ? suppressed : String(lat.sampleCount)],
        [t("admin.opsReportLatencyAvg"), hidden ? suppressed : fmtMinutes(lat.averageMinutes)],
        [t("admin.opsReportLatencyMedian"), hidden ? suppressed : fmtMinutes(lat.medianMinutes)]
      ]
    });
  }

  const audit = report.auditSummary;
  if (audit) {
    sections.push({
      id: "audit",
      title: t("admin.opsReportSectionAudit"),
      rows: [
        [t("admin.opsReportModerationStaff"), String(audit.moderationStaffActions)],
        [t("admin.opsReportModerationSystem"), String(audit.moderationSystemActions)],
        [t("admin.opsReportModerationLetters"), String(audit.moderationLetterActions)],
        [t("admin.opsReportModerationReplies"), String(audit.moderationReplyActions)],
        [t("admin.opsReportAccessLogTotal"), String(audit.accessLogTotal)],
        [t("admin.opsReportAccessLogAllowed"), String(audit.accessLogAllowed)],
        [t("admin.opsReportAccessLogDenied"), String(audit.accessLogDenied)],
        [t("admin.opsReportAccessLogReviews"), String(audit.accessLogReviews)]
      ]
    });
  }

  return sections;
}

export function reportRows(report: OperationsReportResponse, t: TranslateFn): string[][] {
  return reportSections(report, t).flatMap(section => section.rows);
}

export function reportCsvRows(report: OperationsReportResponse, t: TranslateFn): string[][] {
  const sections = reportSections(report, t);
  if (sections.length <= 1) return sections.flatMap(section => section.rows);
  return sections.flatMap(section => [[`[${section.title}]`, ""], ...section.rows]);
}

function quote(value: string) {
  // A configurable brand must never execute as a spreadsheet formula.
  const safe = /^[\s\uFEFF]*[=+@-]/u.test(value) ? "'" + value : value;
  return '"' + safe.replaceAll('"', '""') + '"';
}

export function reportCsv(rows: string[][]) {
  return "\uFEFF" + rows.map(row => row.map(quote).join(",")).join("\r\n") + "\r\n";
}
