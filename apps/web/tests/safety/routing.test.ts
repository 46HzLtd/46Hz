import { describe, expect, it } from "vitest";
import {
  BLOCKED_ROUTED_PATH,
  REPLY_ROUTED_PATH,
  REPLY_SUBMITTED_PATH,
  getLetterRouting,
  getReplyRouting,
  isPeerMatchable,
  replyApprovalNeedsLowerRisk,
  replySubmitDestination,
  shouldMaskLetterContent,
  shouldShowSupportResources
} from "@/lib/routing";

describe("risk routing", () => {
  it("allows normal and sensitive letters into moderation but only normal approved letters into peer matching by default", () => {
    expect(getLetterRouting("NORMAL")).toEqual({
      submitStatus: "PENDING",
      canEnterPeerPool: true,
      showSupportResources: false
    });
    expect(getLetterRouting("SENSITIVE")).toEqual({
      submitStatus: "PENDING",
      canEnterPeerPool: false,
      showSupportResources: false
    });
  });

  it("holds high and blocked letters for a person and rejects none", () => {
    expect(getLetterRouting("HIGH")).toEqual({
      submitStatus: "ROUTED_TO_SUPPORT",
      canEnterPeerPool: false,
      showSupportResources: true
    });
    expect(getLetterRouting("BLOCKED")).toEqual({
      submitStatus: "ROUTED_TO_SUPPORT",
      canEnterPeerPool: false,
      showSupportResources: true
    });
  });

  it("prevents high-risk approved records from being matched defensively", () => {
    expect(isPeerMatchable({ status: "APPROVED", riskLevel: "NORMAL" })).toBe(true);
    expect(isPeerMatchable({ status: "APPROVED", riskLevel: "SENSITIVE" })).toBe(false);
    expect(isPeerMatchable({ status: "APPROVED", riskLevel: "HIGH" })).toBe(false);
    expect(isPeerMatchable({ status: "PENDING", riskLevel: "NORMAL" })).toBe(false);
  });

  it("shows support resources for high-risk routes", () => {
    expect(shouldShowSupportResources("HIGH")).toBe(true);
    expect(shouldShowSupportResources("BLOCKED")).toBe(true);
    expect(shouldShowSupportResources("NORMAL")).toBe(false);
  });

  it("masks peer-unsafe letter content in ordinary user surfaces", () => {
    expect(shouldMaskLetterContent({ status: "ROUTED_TO_SUPPORT", riskLevel: "HIGH" })).toBe(true);
    expect(shouldMaskLetterContent({ status: "REJECTED", riskLevel: "BLOCKED" })).toBe(true);
    expect(shouldMaskLetterContent({ status: "APPROVED", riskLevel: "SENSITIVE" })).toBe(true);
    expect(shouldMaskLetterContent({ status: "APPROVED", riskLevel: "NORMAL" })).toBe(false);
  });
});

describe("reply routing (hz-core reply_routing)", () => {
  it("keeps normal and sensitive replies in the moderation queue without an alert", () => {
    for (const risk of ["NORMAL", "SENSITIVE"] as const) {
      expect(getReplyRouting(risk)).toEqual({ submitStatus: "PENDING", showSupportResources: false, alert: false });
    }
  });

  it("holds high replies for a moderator and rejects blocked ones, both with support resources and an alert", () => {
    expect(getReplyRouting("HIGH")).toEqual({ submitStatus: "PENDING", showSupportResources: true, alert: true });
    expect(getReplyRouting("BLOCKED")).toEqual({ submitStatus: "REJECTED", showSupportResources: true, alert: true });
  });

  it("needs a lower risk to approve a high or blocked reply, like hz-core", () => {
    expect(replyApprovalNeedsLowerRisk("HIGH")).toBe(true);
    expect(replyApprovalNeedsLowerRisk("BLOCKED")).toBe(true);
    for (const risk of [null, undefined, "NORMAL", "SENSITIVE"] as const) {
      expect(replyApprovalNeedsLowerRisk(risk), String(risk)).toBe(false);
    }
  });

  it("sends the writer to the support resources only when the server says the reply was held back", () => {
    expect(replySubmitDestination({ routedToSupport: true })).toBe(REPLY_ROUTED_PATH);
    expect(replySubmitDestination({ routedToSupport: true, reply: { status: "PENDING" } })).toBe(REPLY_ROUTED_PATH);
    expect(replySubmitDestination({ routedToSupport: true, reply: { status: "REJECTED" } })).toBe(BLOCKED_ROUTED_PATH);
    expect(BLOCKED_ROUTED_PATH).toBe("/support-resources?routed=blocked");
    expect(REPLY_ROUTED_PATH).toBe("/support-resources?routed=reply");
    expect(replySubmitDestination({ routedToSupport: false })).toBe(REPLY_SUBMITTED_PATH);
    // An older server sends no flag: the inbox, as before.
    expect(replySubmitDestination({})).toBe(REPLY_SUBMITTED_PATH);
    expect(replySubmitDestination(null)).toBe("/inbox?replySubmitted=1");
  });
});
