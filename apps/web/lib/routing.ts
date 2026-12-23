// Pure domain predicates the UI uses (identical to hz-core::routing) plus small URL helpers.
import type { LetterPool, LetterStatus, ReplyStatus, RiskLevel, SubmitReplyResponse } from "@/lib/api/types.gen";

export type MaskedNoticeKey =
  | "letter.maskedCounselorPending"
  | "letter.maskedCounselor"
  | "letter.maskedPending"
  | "letter.masked";

/**
 * The notice shown in place of a masked letter's text. A counselor-pool letter (someone aged 14 to 17; `pool`
 * `COUNSELOR`) says that a counselor reads it, and never the peer or moderation wording, which would sit right above a
 * counselor's reply; a peer letter still waiting for review says that it waits. An absent pool (an older server) is the
 * peer pool.
 */
export function maskedNoticeKey(status: LetterStatus, pool?: LetterPool | null): MaskedNoticeKey {
  if (pool === "COUNSELOR") {
    return status === "PENDING" ? "letter.maskedCounselorPending" : "letter.maskedCounselor";
  }
  return status === "PENDING" ? "letter.maskedPending" : "letter.masked";
}

export type LetterRouting = {
  submitStatus: LetterStatus;
  canEnterPeerPool: boolean;
  showSupportResources: boolean;
};

/** Where a confirmed letter goes (hz-core `letter_routing`). Only a person rejects a letter: BLOCKED is held like HIGH. */
export function getLetterRouting(riskLevel: RiskLevel): LetterRouting {
  switch (riskLevel) {
    case "NORMAL":
      return { submitStatus: "PENDING", canEnterPeerPool: true, showSupportResources: false };
    case "SENSITIVE":
      return { submitStatus: "PENDING", canEnterPeerPool: false, showSupportResources: false };
    case "HIGH":
    case "BLOCKED":
      return { submitStatus: "ROUTED_TO_SUPPORT", canEnterPeerPool: false, showSupportResources: true };
  }
}

export type ReplyRouting = {
  submitStatus: ReplyStatus;
  /** The writer is shown the support resources instead of "submitted". */
  showSupportResources: boolean;
  /** Staff get a `moderation.alert` and the origin becomes troubling. */
  alert: boolean;
};

/** What the automatic screen does with a reply (hz-core `reply_routing`): no new status, HIGH waits, BLOCKED is rejected. */
export function getReplyRouting(riskLevel: RiskLevel): ReplyRouting {
  switch (riskLevel) {
    case "NORMAL":
    case "SENSITIVE":
      return { submitStatus: "PENDING", showSupportResources: false, alert: false };
    case "HIGH":
      return { submitStatus: "PENDING", showSupportResources: true, alert: true };
    case "BLOCKED":
      return { submitStatus: "REJECTED", showSupportResources: true, alert: true };
  }
}

/**
 * No reply is approved at HIGH or BLOCKED: approving one needs a lower risk level (NORMAL or SENSITIVE) in the
 * moderation request (hz-core `reply_approval_needs_lower_risk`; a BLOCKED reply is already rejected, so in practice it
 * is the HIGH ones). Replies from before screening have no risk.
 */
export function replyApprovalNeedsLowerRisk(riskLevel: RiskLevel | null | undefined): boolean {
  return riskLevel === "HIGH" || riskLevel === "BLOCKED";
}

/**
 * A peer letter is approved only at NORMAL: at any other risk the people who reply never see it (hz-core
 * `letter_approval_needs_normal_risk`; hz-server refuses such an approval). A counselor-pool letter is answered at
 * every risk. An absent pool (an older server) is the peer pool.
 */
export function letterApprovalNeedsNormalRisk(pool: LetterPool | null | undefined, riskLevel: RiskLevel): boolean {
  return pool !== "COUNSELOR" && riskLevel !== "NORMAL";
}

/** An approved letter that nobody who replies can see: its writer waits for replies that cannot come. */
export function isWithheldFromPeers(letter: {
  status: LetterStatus;
  riskLevel: RiskLevel;
  pool?: LetterPool | null;
}): boolean {
  return letter.status === "APPROVED" && letterApprovalNeedsNormalRisk(letter.pool, letter.riskLevel);
}

/** Badge tone of a risk level for staff: HIGH and BLOCKED stand out from SENSITIVE. */
export function riskTone(risk: RiskLevel | string | null | undefined): "neutral" | "good" | "warning" | "danger" {
  if (risk === "NORMAL") return "good";
  if (risk === "SENSITIVE") return "warning";
  if (risk === "HIGH" || risk === "BLOCKED") return "danger";
  return "neutral";
}

/** Support resources page for a reply the screen held back. */
export const REPLY_ROUTED_PATH = "/support-resources?routed=reply";
/** Support resources page for a reply rejected as a threat. */
export const BLOCKED_ROUTED_PATH = "/support-resources?routed=blocked";
/** Inbox with the "reply sent" banner. */
export const REPLY_SUBMITTED_PATH = "/inbox?replySubmitted=1";

/**
 * Where the writer goes after `POST /replies`: the support resources when the screen held the reply back
 * (`routedToSupport`, distinguishing `REJECTED`/blocked from `HIGH` hold), else the inbox. An older server sends no
 * flag, which means false.
 */
export function replySubmitDestination(
  response:
    | (Pick<SubmitReplyResponse, "routedToSupport"> & {
        reply?: Pick<SubmitReplyResponse["reply"], "status"> | null;
      })
    | null
    | undefined
): string {
  if (response?.routedToSupport !== true) return REPLY_SUBMITTED_PATH;
  return response.reply?.status === "REJECTED" ? BLOCKED_ROUTED_PATH : REPLY_ROUTED_PATH;
}

export function isPeerMatchable(input: { status: LetterStatus; riskLevel: RiskLevel }): boolean {
  return input.status === "APPROVED" && input.riskLevel === "NORMAL";
}

export function shouldShowSupportResources(riskLevel: RiskLevel): boolean {
  return riskLevel === "HIGH" || riskLevel === "BLOCKED";
}

/** Masking applies to the author too (v0.2.2 parity). */
export function shouldMaskLetterContent(input: { status: LetterStatus; riskLevel: RiskLevel }): boolean {
  return input.riskLevel !== "NORMAL" || input.status === "ROUTED_TO_SUPPORT" || input.status === "REJECTED";
}

/** Removes one trailing slash (static export uses `trailingSlash: true`); `/` stays `/`. */
export function normalizePathname(pathname: string | null | undefined): string {
  if (!pathname) return "/";
  return pathname.length > 1 && pathname.endsWith("/") ? pathname.slice(0, -1) : pathname;
}

/** Active-link test shared by the navigation bars. */
export function isActivePath(pathname: string | null | undefined, href: string, exact = false): boolean {
  const current = normalizePathname(pathname);
  if (exact || href === "/") return current === href;
  return current === href || current.startsWith(`${href}/`);
}

export type QueryValue = string | number | boolean | null | undefined;

/**
 * Builds `base?query` keeping the key order of `params` and dropping `undefined`, `null` and `""` (the v0.2.2 admin
 * `buildUrl` rule).
 */
export function buildUrl(base: string, params: Record<string, QueryValue>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === null || value === "") continue;
    search.set(key, String(value));
  }
  const query = search.toString();
  return query ? `${base}?${query}` : base;
}
