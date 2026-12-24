// Pure helpers of the requests screen (compliance P9): labels for wire codes, field errors, request bodies, the
// bundle file name and bytes. hz-server checks every rule again; these only keep the forms honest.
import { describe, expect, it } from "vitest";
import { ApiError } from "@/lib/api/client";
import {
  DisclosureGroundValues,
  DisclosureItemKindValues,
  HoldTargetTypeValues,
  RegisterEntryKindValues,
  type RequestsLimits
} from "@/lib/api/types.gen";
import { locales, translate } from "@/lib/i18n";
import {
  HOLD_TARGET_TYPES,
  PROVISION_GROUNDS,
  PROVISION_TARGET_TYPES,
  buildHoldRequest,
  buildOwnRecordsRequest,
  buildProvisionRequest,
  bundleDownloadName,
  characterLength,
  currentHalfYear,
  decodeBase64,
  errorFor,
  formLevelErrors,
  groundKey,
  holdStatus,
  holdTargetKey,
  itemKindKey,
  localInputToRfc3339,
  newTargetRow,
  normalizeSha256,
  noticeState,
  provisionTargetKey,
  recordsError,
  registerKindKey,
  requestErrorKey,
  requestFieldErrors,
  rfc3339ToLocalInput,
  targetErrorFor,
  type HoldFormState,
  type ProvisionFormState
} from "@/lib/requests";

/** Unlike the server's limits, so every check visibly uses the served ones. */
const LIMITS: RequestsLimits = { textMax: 12, noteMax: 20, maxTargets: 3 };
const DIGEST = "ab".repeat(32);

function holdForm(overrides: Partial<HoldFormState> = {}): HoldFormState {
  const row = { ...newTargetRow("LETTER"), targetId: " letter-1 " };
  return { agency: " Police ", documentNumber: "2026-7", requestSha256: DIGEST.toUpperCase(), receivedAt: "", note: "", targets: [row], ...overrides };
}

function provisionForm(overrides: Partial<ProvisionFormState> = {}): ProvisionFormState {
  const row = { ...newTargetRow("REPLY"), targetId: "reply-1", origin: true, text: true };
  return {
    ground: "WARRANT",
    agency: "Court",
    documentNumber: "2026-9",
    requestSha256: DIGEST,
    periodFrom: "",
    periodTo: "",
    note: "",
    noticeFrom: "",
    secrecy: false,
    putOff: false,
    noticeReason: "",
    targets: [row],
    ...overrides
  };
}

describe("labels", () => {
  it("labels every code the contract lists, in every locale, and a newer code neutrally", () => {
    const cases: Array<[readonly string[], (code: string) => string]> = [
      [DisclosureGroundValues, groundKey],
      [HoldTargetTypeValues, holdTargetKey],
      [PROVISION_TARGET_TYPES, provisionTargetKey],
      [DisclosureItemKindValues, itemKindKey],
      [RegisterEntryKindValues, registerKindKey]
    ];
    for (const [codes, key] of cases) {
      for (const code of codes) {
        expect(key(code), code).not.toBe("status.unrecognized");
        for (const locale of locales) expect(translate(locale, key(code)), `${locale} ${code}`).not.toBe(key(code));
      }
      expect(key("SOMETHING_NEW")).toBe("status.unrecognized");
      expect(key(null as unknown as string)).toBe("status.unrecognized");
    }
  });

  it("offers only the grounds that export something, and every target kind a request can name", () => {
    expect(PROVISION_GROUNDS).not.toContain("PRESERVATION");
    // A person's own records have a form of their own: no agency, and numbers instead of targets.
    expect([...PROVISION_GROUNDS, "PRESERVATION", "SUBJECT_REQUEST"].sort()).toEqual([...DisclosureGroundValues].sort());
    expect([...HOLD_TARGET_TYPES].sort()).toEqual([...HoldTargetTypeValues].sort());
    expect(PROVISION_TARGET_TYPES).not.toContain("USER");
  });

  it("builds a person's own request from the numbers they quoted, each once", () => {
    const filled = { records: " r-1\nr-2, r-1 ;", includeText: true, documentNumber: " 1 ", requestSha256: "AB".repeat(32), note: "" };
    expect(buildOwnRecordsRequest(filled, LIMITS)).toEqual({
      ok: true,
      body: { records: ["r-1", "r-2"], includeText: true, documentNumber: "1", requestSha256: "ab".repeat(32), note: null }
    });
    const refused = (change: Partial<typeof filled>) => {
      const built = buildOwnRecordsRequest({ ...filled, ...change }, LIMITS);
      return built.ok ? [] : built.errors;
    };
    expect(refused({ records: " , " })).toEqual([{ field: "records", code: "required" }]);
    expect(refused({ records: "a b c d" })).toEqual([{ field: "records", code: "too_many" }]);
    expect(refused({ records: "r-1 ../x" })).toEqual([{ field: "records[1]", code: "invalid_id" }]);
    expect(refused({ documentNumber: "", requestSha256: "" }).map((error) => error.field)).toEqual(["documentNumber", "requestSha256"]);
    // The refused number is found again in the text, whatever separates them.
    expect(recordsError([{ field: "records[1]", code: "other_person" }], filled.records)?.number).toBe("r-2");
    expect(recordsError([{ field: "records", code: "required" }], "")?.number).toBeNull();
    expect(recordsError([{ field: "note", code: "too_long" }], "r-1")).toBeNull();
  });

  it("knows only the register kinds the server writes, and an older server's retired kinds neutrally", () => {
    expect([...RegisterEntryKindValues].sort()).toEqual([
      "NOTICE_UPDATED",
      "PRESERVATION",
      "PRESERVATION_EXPIRED",
      "PRESERVATION_EXTENDED",
      "PRESERVATION_RELEASED",
      "PROVISION",
      "RECEIPT"
    ]);
    // Schema 17 retired the hand-written monthly manifest and shredded disc entries.
    expect(registerKindKey("MANIFEST")).toBe("status.unrecognized");
    expect(registerKindKey("DISC_SHREDDED")).toBe("status.unrecognized");
  });

  it("says where a preservation request stands", () => {
    expect(holdStatus({ active: true, end: null }).key).toBe("admin.requestsHoldStatus.ACTIVE");
    expect(holdStatus({ active: false, end: "RELEASED" }).key).toBe("admin.requestsHoldStatus.RELEASED");
    expect(holdStatus({ active: false, end: "EXPIRED" }).key).toBe("admin.requestsHoldStatus.EXPIRED");
    expect(holdStatus({ active: false, end: "WITHDRAWN" as never }).key).toBe("status.unrecognized");
  });

  it("puts secrecy before the notice date", () => {
    expect(noticeState({ secrecy: true, visibleToPerson: false, noticeFrom: "2026-12-01T00:00:00Z" })).toBe("secret");
    expect(noticeState({ secrecy: false, visibleToPerson: true, noticeFrom: "2026-12-01T00:00:00Z" })).toBe("visible");
    expect(noticeState({ secrecy: false, visibleToPerson: false, noticeFrom: "2026-12-01T00:00:00Z" })).toBe("scheduled");
    expect(noticeState({ secrecy: false, visibleToPerson: false, noticeFrom: null })).toBe("none");
  });
});

describe("field errors", () => {
  it("maps the server's codes onto admin.requestsError.* and everything else onto the generic line", () => {
    for (const code of ["required", "sha256", "nothing_selected", "origin_unavailable", "already_extended", "exists", "not_configured", "no_export"]) {
      expect(requestErrorKey(code)).toBe(`admin.requestsError.${code}`);
    }
    expect(requestErrorKey("length_1_200")).toBe("admin.requestsError.too_long");
    expect(requestErrorKey("length_0_1000")).toBe("admin.requestsError.too_long");
    // `not_manual` belonged to the retired register notes route.
    for (const code of ["type", "enum", "range_1_1000", "brand_new", "not_manual"]) expect(requestErrorKey(code)).toBe("admin.requestsError.generic");
    for (const locale of locales) {
      expect(translate(locale, "admin.requestsError.too_many", { max: "3" }), locale).toContain("3");
      expect(translate(locale, "admin.requestsError.too_many").replace("{max}", ""), locale).not.toMatch(/\d/);
    }
  });

  it("reads fields from 422 and from the 409 answers that name their rule, nothing from other errors", () => {
    const validation = new ApiError(422, "VALIDATION_FAILED", [
      { field: "agency", code: "length_1_200" },
      { field: "targets[1]", code: "duplicate" },
      { field: "targets[2].targetId", code: "required" },
      { field: "period", code: "inverted" }
    ]);
    const errors = requestFieldErrors(validation);
    expect(errors).toHaveLength(4);
    expect(errorFor(errors, "agency")?.code).toBe("length_1_200");
    expect(targetErrorFor(errors, 1)?.code).toBe("duplicate");
    expect(targetErrorFor(errors, 2)?.field).toBe("targets[2].targetId");
    expect(targetErrorFor(errors, 0)).toBeUndefined();
    expect(formLevelErrors(errors, ["agency", "targets"])).toEqual([{ field: "period", code: "inverted" }]);

    expect(requestFieldErrors(new ApiError(409, "CONFLICT", [{ field: "hold", code: "already_extended" }]))).toEqual([
      { field: "hold", code: "already_extended" }
    ]);
    expect(requestFieldErrors(new ApiError(403, "FORBIDDEN"))).toEqual([]);
    expect(requestFieldErrors(new Error("boom"))).toEqual([]);
  });
});

describe("values", () => {
  it("normalizes digests and counts characters like the server", () => {
    expect(normalizeSha256(`  ${DIGEST.toUpperCase()} `)).toBe(DIGEST);
    expect(normalizeSha256("abc")).toBeNull();
    expect(normalizeSha256("g".repeat(64))).toBeNull();
    expect(characterLength("서울🙂")).toBe(3);
  });

  it("converts datetime-local values both ways", () => {
    expect(localInputToRfc3339("")).toBe("");
    expect(localInputToRfc3339("not a time")).toBeNull();
    const iso = localInputToRfc3339("2026-11-16T09:30");
    expect(iso).toBe(new Date("2026-11-16T09:30").toISOString());
    expect(rfc3339ToLocalInput(iso)).toBe("2026-11-16T09:30");
    expect(rfc3339ToLocalInput(null)).toBe("");
    expect(rfc3339ToLocalInput("garbage")).toBe("");
  });

  it("defaults the report to the half-year around today", () => {
    expect(currentHalfYear(new Date(2026, 10, 16, 12, 0))).toEqual({ from: "2026-07-01T00:00", to: "2027-01-01T00:00" });
    expect(currentHalfYear(new Date(2027, 1, 3, 8, 0))).toEqual({ from: "2027-01-01T00:00", to: "2027-07-01T00:00" });
  });
});

describe("request bodies", () => {
  it("builds a preservation request with trimmed values and the lowercased digest", () => {
    const built = buildHoldRequest(holdForm({ note: "  call back  " }), LIMITS);
    expect(built).toEqual({
      ok: true,
      body: {
        agency: "Police",
        documentNumber: "2026-7",
        requestSha256: DIGEST,
        note: "call back",
        receivedAt: null,
        targets: [{ targetType: "LETTER", targetId: "letter-1" }]
      }
    });
  });

  it("refuses a preservation request the server would refuse, naming each field", () => {
    const now = new Date("2026-11-16T00:00:00Z");
    const built = buildHoldRequest(
      holdForm({
        agency: "",
        documentNumber: "x".repeat(LIMITS.textMax + 1),
        requestSha256: "",
        receivedAt: "2099-01-01T00:00",
        note: "n".repeat(LIMITS.noteMax + 1),
        targets: [
          { ...newTargetRow("LETTER"), targetId: "a" },
          { ...newTargetRow("LETTER"), targetId: " a " },
          { ...newTargetRow("USER"), targetId: "" }
        ]
      }),
      LIMITS,
      now
    );
    expect(built.ok).toBe(false);
    const codes = built.ok ? [] : built.errors.map((error) => `${error.field}:${error.code}`);
    expect(codes).toEqual([
      "agency:required",
      "documentNumber:too_long",
      "requestSha256:required",
      "receivedAt:future",
      "note:too_long",
      "targets[1]:duplicate",
      "targets[2].targetId:required"
    ]);
    const noTargets = buildHoldRequest(holdForm({ targets: [] }), LIMITS);
    expect(noTargets.ok ? [] : noTargets.errors).toEqual([{ field: "targets", code: "required" }]);
    const tooMany = buildHoldRequest(
      holdForm({ targets: ["1", "2", "3", "4"].map((id) => ({ ...newTargetRow("LETTER"), targetId: id })) }),
      LIMITS
    );
    expect(tooMany.ok ? [] : tooMany.errors).toEqual([{ field: "targets", code: "too_many" }]);
    const badDigest = buildHoldRequest(holdForm({ requestSha256: "1234" }), LIMITS);
    expect(badDigest.ok ? [] : badDigest.errors).toEqual([{ field: "requestSha256", code: "sha256" }]);
  });

  it("builds a provision with only what the form names", () => {
    const built = buildProvisionRequest(provisionForm({ periodFrom: "2026-10-01T00:00", periodTo: "2026-11-01T00:00", secrecy: true }), LIMITS);
    expect(built.ok).toBe(true);
    if (!built.ok) return;
    expect(built.body).toMatchObject({
      ground: "WARRANT",
      agency: "Court",
      documentNumber: "2026-9",
      requestSha256: DIGEST,
      periodFrom: new Date("2026-10-01T00:00").toISOString(),
      periodTo: new Date("2026-11-01T00:00").toISOString(),
      noticeFrom: null,
      secrecy: true,
      targets: [{ targetType: "REPLY", targetId: "reply-1", origin: true, text: true }]
    });
  });

  it("asks for the scan's digest on a paper, not on an emergency, and sends the text in an emergency too", () => {
    const paper = buildProvisionRequest(provisionForm({ requestSha256: "" }), LIMITS);
    expect(paper.ok ? [] : paper.errors).toEqual([{ field: "requestSha256", code: "required" }]);

    // A rescue may need what the letter says: an emergency provision carries the text when the row asks for it.
    const emergency = buildProvisionRequest(provisionForm({ ground: "EMERGENCY", requestSha256: "" }), LIMITS);
    expect(emergency.ok).toBe(true);
    if (emergency.ok) {
      expect(emergency.body.requestSha256).toBeNull();
      expect(emergency.body.targets).toEqual([{ targetType: "REPLY", targetId: "reply-1", origin: true, text: true }]);
    }

    const originOnly = buildProvisionRequest(
      provisionForm({ ground: "EMERGENCY", requestSha256: "", targets: [{ ...newTargetRow("LETTER"), targetId: "l1", origin: true, text: false }] }),
      LIMITS
    );
    expect(originOnly.ok).toBe(true);
    if (originOnly.ok) {
      expect(originOnly.body.requestSha256).toBeNull();
      expect(originOnly.body.targets).toEqual([{ targetType: "LETTER", targetId: "l1", origin: true, text: false }]);
    }
  });

  it("refuses a provision row that provides nothing, an inverted period and a malformed time", () => {
    const built = buildProvisionRequest(
      provisionForm({
        periodFrom: "2026-11-02T00:00",
        periodTo: "2026-11-01T00:00",
        noticeFrom: "soon",
        targets: [{ ...newTargetRow("COMMENT"), targetId: "c1", origin: false, text: false }]
      }),
      LIMITS
    );
    const codes = built.ok ? [] : built.errors.map((error) => `${error.field}:${error.code}`);
    expect(codes).toEqual(["period:inverted", "noticeFrom:datetime", "targets[0]:nothing_selected"]);
  });
});

describe("the bundle file", () => {
  it("decodes standard base64 byte for byte", () => {
    const bytes = decodeBase64("eyJmb3JtYXQiOiI0Nmh6LWJ1bmRsZS12MSJ9");
    expect(new TextDecoder().decode(bytes)).toBe('{"format":"46hz-bundle-v1"}');
    expect(Array.from(decodeBase64("AP8="))).toEqual([0, 255]);
  });

  it("saves under a plain file name, never a path", () => {
    expect(bundleDownloadName("46hz-bundle-case-1.json")).toBe("46hz-bundle-case-1.json");
    expect(bundleDownloadName("../../etc/46hz-bundle.json")).toBe("46hz-bundle.json");
    expect(bundleDownloadName("C:\\temp\\x y.json")).toBe("xy.json");
    expect(bundleDownloadName(".hidden")).toBe("46hz-bundle.json");
    expect(bundleDownloadName(null)).toBe("46hz-bundle.json");
  });
});
