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

export function reportRows(report: OperationsReportResponse, t: TranslateFn): string[][] {
  return metrics.map(([key, label]) => [
    t(label),
    key === "activeParticipants" && (report.participantsSuppressed || report[key] == null)
      ? t("admin.opsReportSuppressed", { floor: String(report.participantSuppressionFloor) })
      : String(report[key])
  ]);
}

function quote(value: string) {
  // A configurable brand must never execute as a spreadsheet formula.
  const safe = /^[\s\uFEFF]*[=+@-]/u.test(value) ? "'" + value : value;
  return '"' + safe.replaceAll('"', '""') + '"';
}

export function reportCsv(rows: string[][]) {
  return "\uFEFF" + rows.map(row => row.map(quote).join(",")).join("\r\n") + "\r\n";
}
