// @vitest-environment jsdom
// The requests screen (compliance P9): only the representative's account sees it; preservation requests open nothing,
// a provision names only what the paper names (an emergency may carry the text too), the bundle is saved once from
// memory, and the register is listed with its chain check. The screen is split into sub-tabs (`?tab=`) whose panels
// all stay mounted.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
/** The address's query as the screen reads it (`?tab=`); the screen writes the address with `history.replaceState`. */
const nav = vi.hoisted(() => ({ search: new URLSearchParams() }));
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => nav.search,
  usePathname: () => "/admin/requests"
}));

vi.mock("@/lib/api/endpoints", () => ({
  getRequestsOverview: vi.fn(),
  createPreservationHold: vi.fn(),
  extendPreservationHold: vi.fn(),
  releasePreservationHold: vi.fn(),
  createProvision: vi.fn(),
  provideOwnRecords: vi.fn(),
  getProvision: vi.fn(),
  recordProvisionReceipt: vi.fn(),
  updateProvisionNotice: vi.fn(),
  listRegisterEntries: vi.fn(),
  getRequestsReport: vi.fn()
}));

const REPRESENTATIVE = {
  canExportCompliancePacket: true,
  canManageResources: true,
  canManageSettings: true,
  canManageUsers: true,
  canModerateContent: true
};

const session = {
  status: "ready" as const,
  me: null,
  user: null,
  staffRole: "ADMIN" as "ADMIN" | "MODERATOR",
  staff: { id: "acct-rep", loginId: "lead", displayName: "Lead", role: "ADMIN" },
  staffCapabilities: REPRESENTATIVE as typeof REPRESENTATIVE | null,
  isSysAdmin: true,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { BundlePanel } from "@/components/admin-requests-provisions";
import { AdminRequestsView, requestsAccess } from "@/components/views/AdminRequestsView";
import { ApiError } from "@/lib/api/client";
import {
  createPreservationHold,
  createProvision,
  extendPreservationHold,
  getProvision,
  getRequestsOverview,
  getRequestsReport,
  listRegisterEntries,
  provideOwnRecords,
  recordProvisionReceipt,
  updateProvisionNotice
} from "@/lib/api/endpoints";
import type {
  DisclosureCaseDto,
  PreservationHoldDto,
  ProvisionResponse,
  RegisterEntryDto,
  RegisterListResponse,
  RequestsOverviewResponse
} from "@/lib/api/types.gen";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";
import {
  confirmPendingBundle,
  dropPendingBundle,
  getPendingBundle,
  setPendingBundle,
  usePendingBundle
} from "@/lib/pending-bundle";
import { saveBundleFile } from "@/lib/requests";
import { formatDateWithYear } from "@/lib/utils";

const SIGNER = "A1".repeat(20);
const RECIPIENT = "B2".repeat(20);
const DIGEST = "ab".repeat(32);
/** `{"format":"46hz-bundle-v1"}` */
const BUNDLE_BASE64 = "eyJmb3JtYXQiOiI0Nmh6LWJ1bmRsZS12MSJ9";

const HOLD_ACTIVE: PreservationHoldDto = {
  id: "hold-1",
  agency: "Seoul Prosecutors",
  documentNumber: "2026-P-17",
  requestSha256: DIGEST,
  note: null,
  receivedAt: "2026-11-01T01:00:00.000Z",
  expiresAt: "2027-01-01T01:00:00.000Z",
  extendedAt: null,
  releasedAt: null,
  end: null,
  active: true,
  canExtend: true,
  staffId: "acct-rep",
  staffLogin: "lead",
  createdAt: "2026-11-01T01:05:00.000Z",
  targets: [
    { targetType: "LETTER", targetId: "letter-9" },
    { targetType: "USER", targetId: "user-3" }
  ]
};

const HOLD_RELEASED: PreservationHoldDto = {
  ...HOLD_ACTIVE,
  id: "hold-0",
  documentNumber: "2026-P-02",
  active: false,
  canExtend: false,
  end: "RELEASED",
  releasedAt: "2026-10-20T03:00:00.000Z",
  targets: [{ targetType: "SEALED_COPY", targetId: "sc-1" }]
};

const PROVISION: DisclosureCaseDto = {
  id: "case-1",
  ground: "WARRANT",
  agency: "Gangnam Police",
  documentNumber: "2026-E-3",
  requestSha256: null,
  periodFrom: null,
  periodTo: null,
  note: null,
  bundleSha256: "ef".repeat(32),
  bundleBytes: 4096,
  signer: SIGNER,
  recipients: [RECIPIENT],
  itemCount: 1,
  staffId: "acct-rep",
  staffLogin: "lead",
  createdAt: "2026-11-10T02:00:00.000Z",
  noticeFrom: "2026-12-10T02:00:00.000Z",
  secrecy: false,
  visibleToPerson: false,
  receiptSha256: null,
  receiptAt: null
};

const OVERVIEW: RequestsOverviewResponse = {
  holds: [HOLD_ACTIVE, HOLD_RELEASED],
  provisions: [PROVISION],
  register: { ok: true, verified: 4, headSeq: 4, headHash: "cd".repeat(32), faultSeq: null, fault: null },
  // Unlike the factory values, so every number on the page visibly comes from the answer.
  settings: { preservationHoldDays: 61, preservationExtensionDays: 29 },
  limits: { textMax: 120, noteMax: 900, maxTargets: 7 },
  seal: { signerFingerprint: SIGNER, recipientFingerprints: [RECIPIENT] }
};

function entry(seq: number, overrides: Partial<RegisterEntryDto> = {}): RegisterEntryDto {
  return {
    seq,
    id: `entry-${seq}`,
    kind: "PRESERVATION",
    caseId: null,
    holdId: "hold-1",
    createdAt: "2026-11-01T01:05:00.000Z",
    staffId: "acct-rep",
    staffLogin: "lead",
    payload: { agency: "Seoul Prosecutors", documentNumber: "2026-P-17", items: [{ targetType: "LETTER", targetId: "letter-9" }] },
    prevHash: "0".repeat(64),
    entryHash: `${String(seq).padStart(2, "0")}`.repeat(32),
    ...overrides
  };
}

const REGISTER: RegisterListResponse = {
  items: [
    entry(1),
    entry(2, { kind: "PRESERVATION_EXPIRED", staffId: null, staffLogin: null, payload: {} }),
    entry(3, { kind: "RECEIPT", caseId: "case-1", holdId: null, payload: { bundleSha256: "9f".repeat(32) } })
  ],
  nextAfterSeq: null,
  verification: OVERVIEW.register
};

const MADE: ProvisionResponse = {
  provision: { ...PROVISION, id: "case-2", documentNumber: "2026-E-4", bundleSha256: "12".repeat(32) },
  items: [
    {
      id: "item-1",
      ordinal: 1,
      kind: "ORIGIN",
      targetType: "LETTER",
      targetId: "letter-9",
      userId: "user-3",
      recordId: "origin-1",
      sealedSha256: "34".repeat(32)
    }
  ],
  entry: entry(5, { kind: "PROVISION", caseId: "case-2", holdId: null }),
  bundleFileName: "46hz-bundle-case-2.json",
  bundleBase64: BUNDLE_BASE64
};

let root: Root | undefined;
let container: HTMLDivElement;

beforeEach(() => {
  session.staffRole = "ADMIN";
  session.isSysAdmin = true;
  session.staffCapabilities = REPRESENTATIVE;
  nav.search = new URLSearchParams();
  window.history.replaceState(null, "", "/admin/requests");
  vi.mocked(getRequestsOverview).mockResolvedValue(OVERVIEW);
  vi.mocked(listRegisterEntries).mockResolvedValue(REGISTER);
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  // The bundle store is this tab's memory: no test may hand one to the next.
  dropPendingBundle();
  vi.clearAllMocks();
  vi.restoreAllMocks();
});

/** Whether leaving the page now makes the browser warn. */
function unloadWarns(): boolean {
  const event = new Event("beforeunload", { cancelable: true });
  window.dispatchEvent(event);
  return event.defaultPrevented;
}

async function flush() {
  for (let i = 0; i < 4; i++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

async function render(locale: StandardLocale = "en_US") {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <I18nProvider locale={locale}>
        <AdminRequestsView />
      </I18nProvider>
    );
  });
  await flush();
}

const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const text = () => container.textContent ?? "";
const form = (titleId: string) => container.querySelector(`form[aria-labelledby="${titleId}"]`) as HTMLFormElement;

async function type(element: Element | null, value: string) {
  const input = element as HTMLInputElement | HTMLTextAreaElement;
  const proto = input instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
  await act(async () => {
    setter?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function click(element: Element | null | undefined) {
  if (!element) throw new Error("click: the element was not found");
  await act(async () => {
    (element as HTMLElement).click();
  });
  await flush();
}

async function submit(target: HTMLFormElement) {
  await act(async () => {
    target.requestSubmit();
  });
  await flush();
}

function buttonWithText(label: string, scope: ParentNode = container): HTMLButtonElement | undefined {
  return Array.from(scope.querySelectorAll("button")).find((button) => button.textContent?.trim() === label);
}

describe("who sees the requests screen", () => {
  it("decides from the role and the served capability, asking the server when it is unknown", () => {
    expect(requestsAccess("MODERATOR", REPRESENTATIVE)).toBe("denied");
    expect(requestsAccess("ADMIN", { ...REPRESENTATIVE, canExportCompliancePacket: false })).toBe("denied");
    expect(requestsAccess("ADMIN", null)).toBe("ask");
    expect(requestsAccess("ADMIN", REPRESENTATIVE)).toBe("allowed");
    expect(requestsAccess(null, null)).toBe("denied");
  });

  it("shows a moderator one sentence and loads nothing", async () => {
    session.staffRole = "MODERATOR";
    session.isSysAdmin = false;
    session.staffCapabilities = { ...REPRESENTATIVE, canExportCompliancePacket: false };
    await render();
    expect(getRequestsOverview).not.toHaveBeenCalled();
    expect(listRegisterEntries).not.toHaveBeenCalled();
    expect(text()).toContain(en("admin.requestsRepresentativeOnly"));
    expect(container.querySelector('a[href="/admin/requests"]')).toBeNull();
  });

  it("shows another ADMIN the same sentence and loads nothing", async () => {
    session.staffCapabilities = { ...REPRESENTATIVE, canExportCompliancePacket: false };
    await render();
    expect(getRequestsOverview).not.toHaveBeenCalled();
    expect(text()).toContain(en("admin.requestsRepresentativeOnly"));
    expect(text()).not.toContain(en("admin.requestsHoldsTitle"));
  });

  it("asks the server when the capabilities are unknown, and its 403 shows the sentence", async () => {
    session.staffCapabilities = null;
    vi.mocked(getRequestsOverview).mockRejectedValue(new ApiError(403, "FORBIDDEN"));
    await render();
    expect(getRequestsOverview).toHaveBeenCalledTimes(1);
    expect(text()).toContain(en("admin.requestsRepresentativeOnly"));
    expect(listRegisterEntries).not.toHaveBeenCalled();
  });
});

describe("the representative's screen", () => {
  it("shows the requests, the provisions, the keys and the register with the served numbers", async () => {
    await render();
    expect(getRequestsOverview).toHaveBeenCalledTimes(1);
    expect(listRegisterEntries).toHaveBeenCalledWith({ limit: 50 }, expect.anything());
    const page = text();
    expect(page).toContain(en("admin.requestsTitle"));
    expect(page).toContain(en("admin.requestsPrincipleTitle"));
    expect(page).toContain(en("admin.requestsHoldsDesc", { holdDays: "61", extensionDays: "29" }));
    expect(page).toContain(en("admin.requestsDocumentLine", { agency: "Seoul Prosecutors", documentNumber: "2026-P-17" }));
    expect(page).toContain(en("admin.requestsHoldStatus.ACTIVE"));
    expect(page).toContain(en("admin.requestsHoldStatus.RELEASED"));
    expect(page).toContain(en("admin.requestsHoldTarget.USER"));
    expect(page).toContain(en("admin.requestsHoldTarget.SEALED_COPY"));
    expect(page).toContain(en("admin.requestsHoldExpires", { date: formatDateWithYear(HOLD_ACTIVE.expiresAt, "en_US") }));
    expect(page).toContain(en("admin.requestsGround.WARRANT"));
    expect(page).toContain(PROVISION.bundleSha256);
    expect(page).toContain(en("admin.requestsNoticeFrom", { date: formatDateWithYear(PROVISION.noticeFrom as string, "en_US") }));
    expect(page).toContain(en("admin.requestsReceiptMissing"));
    expect(page).toContain(SIGNER);
    expect(page).toContain(RECIPIENT);
    expect(page).toContain(en("admin.requestsRegisterOk", { count: "4" }));
    expect(page).toContain(en("admin.requestsRegisterKind.PRESERVATION_EXPIRED"));
    expect(page).toContain(en("admin.requestsRegisterBySystem"));
    expect(page).toContain("9f".repeat(32));
    expect(page).toContain(en("admin.requestsNoticeFromHint"));
    expect(page).toContain(en("admin.requestsTargetsHint", { max: "7" }));
    // The nav leads the representative here.
    expect(container.querySelector('a[href="/admin/requests"]')).not.toBeNull();
    // Only the active request can be extended or released.
    expect(container.querySelectorAll("button").length).toBeGreaterThan(5);
    expect(Array.from(container.querySelectorAll("button")).filter((b) => b.textContent?.trim() === en("admin.requestsHoldRelease"))).toHaveLength(1);
  });

  it("says where the chain breaks", async () => {
    vi.mocked(listRegisterEntries).mockResolvedValue({
      ...REGISTER,
      verification: { ok: false, verified: 1, headSeq: 1, headHash: "aa".repeat(32), faultSeq: 2, fault: "fault-detail-x9" }
    });
    vi.mocked(getRequestsOverview).mockResolvedValue({
      ...OVERVIEW,
      register: { ok: false, verified: 1, headSeq: 1, headHash: "aa".repeat(32), faultSeq: 2, fault: "fault-detail-x9" }
    });
    await render();
    expect(text()).toContain(en("admin.requestsRegisterBroken", { seq: "2" }));
    expect(text()).not.toContain("fault-detail-x9");
  });

  it("offers no provision on a server without seal keys", async () => {
    vi.mocked(getRequestsOverview).mockResolvedValue({ ...OVERVIEW, seal: null });
    await render();
    expect(text()).toContain(en("admin.requestsSealMissing"));
    expect(form("requests-provision-new-title")).toBeNull();
    expect(form("requests-hold-new-title")).not.toBeNull();
  });

  it("writes no configurable number by hand in the copy that states one", () => {
    for (const locale of locales) {
      for (const key of [
        "admin.requestsHoldsDesc",
        "admin.requestsHoldExtendConfirm",
        "admin.requestsNoticeFromHint",
        "admin.requestsTargetsHint",
        "admin.requestsAgencyHint",
        "admin.requestsNoteHint",
        "admin.requestsError.too_many",
        "admin.settingsPreservationHoldDaysDesc",
        "admin.settingsPreservationExtensionDaysDesc"
      ]) {
        expect(translate(locale, key).replace(/\{\w+\}/g, ""), `${locale} ${key}`).not.toMatch(/\d/);
      }
      expect(translate(locale, "admin.requestsRepresentativeOnly"), locale).not.toMatch(/직원|员工|employee/i);
    }
  });
});

describe("preservation requests", () => {
  it("refuses an empty form without a request and marks the fields", async () => {
    await render();
    await submit(form("requests-hold-new-title"));
    expect(createPreservationHold).not.toHaveBeenCalled();
    const holdForm = form("requests-hold-new-title");
    expect(holdForm.querySelector("#requests-hold-agency")?.getAttribute("aria-invalid")).toBe("true");
    expect(holdForm.querySelector("#requests-hold-sha256")?.getAttribute("aria-invalid")).toBe("true");
    expect(holdForm.querySelector('input[name="targets[0].targetId"]')?.getAttribute("aria-invalid")).toBe("true");
    expect(holdForm.textContent).toContain(en("admin.requestsError.required"));
  });

  it("records a request with trimmed values and the lowercased digest, then reads the screen again", async () => {
    vi.mocked(createPreservationHold).mockResolvedValueOnce({ ...HOLD_ACTIVE, id: "hold-2" });
    await render();
    const holdForm = form("requests-hold-new-title");
    await type(holdForm.querySelector("#requests-hold-agency"), "  Busan Police ");
    await type(holdForm.querySelector("#requests-hold-document"), "2026-P-30");
    await type(holdForm.querySelector("#requests-hold-sha256"), DIGEST.toUpperCase());
    await type(holdForm.querySelector('input[name="targets[0].targetId"]'), " letter-77 ");
    await submit(holdForm);
    expect(createPreservationHold).toHaveBeenCalledWith({
      agency: "Busan Police",
      documentNumber: "2026-P-30",
      requestSha256: DIGEST,
      note: null,
      receivedAt: null,
      targets: [{ targetType: "LETTER", targetId: "letter-77" }]
    });
    expect(text()).toContain(en("admin.requestsHoldSaved"));
    expect(getRequestsOverview).toHaveBeenCalledTimes(2);
    expect(vi.mocked(listRegisterEntries).mock.calls.length).toBeGreaterThanOrEqual(2);
    expect((holdForm.querySelector("#requests-hold-agency") as HTMLInputElement).value).toBe("");
  });

  it("shows the server's field errors on the row they name", async () => {
    vi.mocked(createPreservationHold).mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "targets[0]", code: "not_found" }])
    );
    await render();
    const holdForm = form("requests-hold-new-title");
    await type(holdForm.querySelector("#requests-hold-agency"), "Busan Police");
    await type(holdForm.querySelector("#requests-hold-document"), "2026-P-31");
    await type(holdForm.querySelector("#requests-hold-sha256"), DIGEST);
    await type(holdForm.querySelector('input[name="targets[0].targetId"]'), "missing");
    await submit(holdForm);
    expect(holdForm.textContent).toContain(en("admin.requestsError.not_found"));
    expect(holdForm.querySelector('input[name="targets[0].targetId"]')?.getAttribute("aria-invalid")).toBe("true");
  });

  it("extends once after a confirmation that states the served days, and says why a second one is refused", async () => {
    vi.mocked(extendPreservationHold).mockRejectedValueOnce(
      new ApiError(409, "CONFLICT", [{ field: "hold", code: "already_extended" }])
    );
    await render();
    await click(buttonWithText(en("admin.requestsHoldExtend")));
    expect(text()).toContain(en("admin.requestsHoldExtendConfirm", { days: "29" }));
    expect(extendPreservationHold).not.toHaveBeenCalled();
    const group = container.querySelector('[role="group"]') as HTMLElement;
    await click(buttonWithText(en("admin.requestsHoldExtend"), group));
    expect(extendPreservationHold).toHaveBeenCalledWith("hold-1");
    expect(text()).toContain(en("admin.requestsError.already_extended"));
  });
});

async function chooseGround(label: string) {
  await click(container.querySelector("#requests-provision-ground"));
  const option = Array.from(container.querySelectorAll('[role="option"]')).find((node) => node.textContent?.trim() === label);
  await click(option ?? null);
}

describe("provisions", () => {
  // The provisions form is used on its own tab (a hidden panel takes no focus).
  beforeEach(() => {
    nav.search = new URLSearchParams("tab=provisions");
  });

  it("makes an emergency provision with the text a rescue needs, after a confirmation, and hands out the bundle once", async () => {
    vi.mocked(createProvision).mockResolvedValueOnce(MADE);
    const createObjectURL = vi.fn((blob: Blob) => (blob ? "blob:bundle" : ""));
    const revokeObjectURL = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { value: createObjectURL, configurable: true, writable: true });
    Object.defineProperty(URL, "revokeObjectURL", { value: revokeObjectURL, configurable: true, writable: true });
    const downloads: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      downloads.push(this.download);
    });

    await render();
    await chooseGround(en("admin.requestsGround.EMERGENCY"));
    const provisionForm = form("requests-provision-new-title");
    expect(provisionForm.textContent).toContain(en("admin.requestsEmergencyNote"));
    expect(provisionForm.textContent).toContain(en("admin.requestsRequestSha256EmergencyHint"));
    // The text can be chosen on an emergency too.
    const textChoice = provisionForm.querySelector('input[name="targets[0].text"]') as HTMLInputElement;
    expect(textChoice.disabled).toBe(false);
    expect(textChoice.checked).toBe(false);
    await click(textChoice);
    expect(textChoice.checked).toBe(true);

    await type(provisionForm.querySelector("#requests-provision-agency"), "Gangnam Police");
    await type(provisionForm.querySelector("#requests-provision-document"), "2026-E-4");
    await type(provisionForm.querySelector('input[name="targets[0].targetId"]'), "letter-9");
    await submit(provisionForm);
    // Nothing leaves before the confirmation.
    expect(createProvision).not.toHaveBeenCalled();
    expect(text()).toContain(en("admin.requestsProvisionConfirm"));
    const group = provisionForm.querySelector('[role="group"]') as HTMLElement;
    await click(buttonWithText(en("admin.requestsProvisionSubmit"), group));

    expect(createProvision).toHaveBeenCalledWith({
      ground: "EMERGENCY",
      agency: "Gangnam Police",
      documentNumber: "2026-E-4",
      requestSha256: null,
      periodFrom: null,
      periodTo: null,
      note: null,
      noticeFrom: null,
      secrecy: false,
      noticeReason: null,
      targets: [{ targetType: "LETTER", targetId: "letter-9", origin: true, text: true }]
    });
    expect(text()).toContain(en("admin.requestsProvisionDone"));
    expect(text()).toContain(MADE.provision.bundleSha256);
    expect(text()).toContain(en("admin.requestsBundleNextSteps"));

    await click(buttonWithText(en("admin.requestsBundleSave")));
    expect(createObjectURL).toHaveBeenCalledTimes(1);
    const blob = createObjectURL.mock.calls[0][0];
    expect(blob.type).toBe("application/json");
    expect(blob.size).toBe('{"format":"46hz-bundle-v1"}'.length);
    expect(downloads).toEqual(["46hz-bundle-case-2.json"]);

    // The Save click proves nothing (the browser's dialog may have been cancelled): Close still asks first.
    await click(buttonWithText(en("common.close")));
    expect(text()).toContain(en("admin.requestsBundleCloseConfirm"));
    expect(text()).toContain(en("admin.requestsProvisionDone"));
    expect(revokeObjectURL).not.toHaveBeenCalled();

    // Once the representative says the file is saved, closing the panel drops the bundle from the page.
    await click(container.querySelector("#requests-bundle-saved"));
    expect(text()).not.toContain(en("admin.requestsBundleCloseConfirm"));
    await click(buttonWithText(en("common.close")));
    expect(text()).not.toContain(en("admin.requestsProvisionDone"));
    expect(revokeObjectURL).toHaveBeenCalledWith("blob:bundle");
  });

  describe("while the last bundle is not confirmed saved", () => {
    const NEXT: ProvisionResponse = {
      ...MADE,
      provision: { ...MADE.provision, id: "case-3", documentNumber: "2026-W-9", bundleSha256: "56".repeat(32) },
      bundleFileName: "46hz-bundle-case-3.json"
    };

    beforeEach(() => {
      Object.defineProperty(URL, "createObjectURL", { value: vi.fn(() => "blob:bundle"), configurable: true, writable: true });
      Object.defineProperty(URL, "revokeObjectURL", { value: vi.fn(), configurable: true, writable: true });
      vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
      vi.mocked(createProvision).mockResolvedValueOnce(MADE).mockResolvedValueOnce(NEXT);
    });

    afterEach(() => {
      // An answer a test did not use must not reach the next one.
      vi.mocked(createProvision).mockReset();
    });

    /** Fills the (warrant) form and submits it: the first question appears, nothing is sent yet. */
    async function fillAndSubmit(documentNumber: string) {
      const provisionForm = form("requests-provision-new-title");
      await type(provisionForm.querySelector("#requests-provision-agency"), "Seoul Court");
      await type(provisionForm.querySelector("#requests-provision-document"), documentNumber);
      await type(provisionForm.querySelector("#requests-provision-sha256"), DIGEST);
      await type(provisionForm.querySelector('input[name="targets[0].targetId"]'), "letter-1");
      await submit(provisionForm);
    }

    const replaceGroup = () =>
      form("requests-provision-new-title").querySelector('[aria-describedby="requests-provision-replace-confirm"]') as HTMLElement | null;
    const makeGroup = () =>
      form("requests-provision-new-title").querySelector('[aria-describedby="requests-provision-confirm"]') as HTMLElement | null;

    async function makeFirst() {
      await fillAndSubmit("2026-W-8");
      await click(buttonWithText(en("admin.requestsProvisionSubmit"), makeGroup() as HTMLElement));
      expect(createProvision).toHaveBeenCalledTimes(1);
      expect(text()).toContain(MADE.provision.bundleSha256);
    }

    it("asks to close the unconfirmed bundle first, and sends the new provision only after Close anyway", async () => {
      await render();
      await makeFirst();

      await fillAndSubmit("2026-W-9");
      expect(createProvision).toHaveBeenCalledTimes(1);
      expect(replaceGroup()?.textContent).toContain(en("admin.requestsBundleReplaceConfirm"));
      expect(makeGroup()).toBeNull();
      expect(document.activeElement?.id).toBe("requests-provision-replace-confirm");
      // The first bundle is still on the page, its guard still on.
      expect(text()).toContain(MADE.provision.bundleSha256);
      const unload = new Event("beforeunload", { cancelable: true });
      window.dispatchEvent(unload);
      expect(unload.defaultPrevented).toBe(true);

      // Cancel sends nothing and keeps the bundle.
      await click(buttonWithText(en("common.cancel"), replaceGroup() as HTMLElement));
      expect(replaceGroup()).toBeNull();
      expect(createProvision).toHaveBeenCalledTimes(1);
      expect(text()).toContain(MADE.provision.bundleSha256);

      await submit(form("requests-provision-new-title"));
      await click(buttonWithText(en("admin.requestsBundleCloseAnyway"), replaceGroup() as HTMLElement));
      // The first panel is gone; the new provision still waits for its own confirmation.
      expect(text()).not.toContain(MADE.provision.bundleSha256);
      expect(createProvision).toHaveBeenCalledTimes(1);
      expect(makeGroup()?.textContent).toContain(en("admin.requestsProvisionConfirm"));
      expect(document.activeElement?.id).toBe("requests-provision-confirm");

      await click(buttonWithText(en("admin.requestsProvisionSubmit"), makeGroup() as HTMLElement));
      expect(createProvision).toHaveBeenCalledTimes(2);
      expect(vi.mocked(createProvision).mock.calls[1][0]).toMatchObject({ documentNumber: "2026-W-9" });
      expect(text()).toContain(NEXT.provision.bundleSha256);
      expect((container.querySelector("#requests-bundle-saved") as HTMLInputElement).checked).toBe(false);
    });

    it("goes straight to the provision's own confirmation once the bundle is confirmed saved", async () => {
      await render();
      await makeFirst();

      // Saving and ticking the box while the question is open answers it.
      await fillAndSubmit("2026-W-9");
      expect(replaceGroup()).not.toBeNull();
      await click(buttonWithText(en("admin.requestsBundleSave")));
      await click(container.querySelector("#requests-bundle-saved"));
      expect(replaceGroup()).toBeNull();
      expect(makeGroup()).toBeNull();

      await submit(form("requests-provision-new-title"));
      expect(replaceGroup()).toBeNull();
      expect(makeGroup()?.textContent).toContain(en("admin.requestsProvisionConfirm"));
      await click(buttonWithText(en("admin.requestsProvisionSubmit"), makeGroup() as HTMLElement));
      expect(createProvision).toHaveBeenCalledTimes(2);
      expect(text()).toContain(NEXT.provision.bundleSha256);
      expect(text()).not.toContain(MADE.provision.bundleSha256);
      // The new bundle starts unconfirmed and guarded.
      expect((container.querySelector("#requests-bundle-saved") as HTMLInputElement).checked).toBe(false);
      const unload = new Event("beforeunload", { cancelable: true });
      window.dispatchEvent(unload);
      expect(unload.defaultPrevented).toBe(true);
    });

    it("never replaces a bundle whose confirmation was taken back while the provision question was open", async () => {
      await render();
      await makeFirst();
      const checkbox = () => container.querySelector("#requests-bundle-saved") as HTMLInputElement;
      await click(buttonWithText(en("admin.requestsBundleSave")));
      await click(checkbox());
      await fillAndSubmit("2026-W-9");
      expect(makeGroup()).not.toBeNull();
      await click(checkbox());
      await click(buttonWithText(en("admin.requestsProvisionSubmit"), makeGroup() as HTMLElement));
      expect(createProvision).toHaveBeenCalledTimes(1);
      expect(replaceGroup()?.textContent).toContain(en("admin.requestsBundleReplaceConfirm"));
      expect(text()).toContain(MADE.provision.bundleSha256);
    });

    async function unmountScreen() {
      act(() => root?.unmount());
      root = undefined;
      container.remove();
    }

    it("keeps the unconfirmed bundle and its guard when the screen unmounts, and shows it again on return", async () => {
      await render();
      await makeFirst();
      await click(buttonWithText(en("admin.requestsBundleSave")));

      // Back to another page, a redirect or a session error: the screen goes, the bundle does not.
      await unmountScreen();
      expect(getPendingBundle()?.response.provision.id).toBe(MADE.provision.id);
      expect(unloadWarns()).toBe(true);

      await render();
      expect(text()).toContain(MADE.provision.bundleSha256);
      expect(document.activeElement?.id).toBe("requests-bundle-title");
      expect((container.querySelector("#requests-bundle-saved") as HTMLInputElement).disabled).toBe(false);
      // Still guarded: Close asks, and a new provision asks first.
      await click(buttonWithText(en("common.close")));
      expect(text()).toContain(en("admin.requestsBundleCloseConfirm"));
      await fillAndSubmit("2026-W-9");
      expect(replaceGroup()).not.toBeNull();
      expect(createProvision).toHaveBeenCalledTimes(1);
    });

    it("keeps the bundle through a refused refetch (the representative-only sentence) and shows it after", async () => {
      vi.mocked(getRequestsOverview).mockResolvedValueOnce(OVERVIEW).mockRejectedValueOnce(new ApiError(403, "FORBIDDEN"));
      await render();
      await fillAndSubmit("2026-W-8");
      await click(buttonWithText(en("admin.requestsProvisionSubmit"), makeGroup() as HTMLElement));
      expect(createProvision).toHaveBeenCalledTimes(1);
      // The refetch after the provision is refused: the whole screen gives way to one sentence.
      expect(text()).toContain(en("admin.requestsRepresentativeOnly"));
      expect(text()).not.toContain(MADE.provision.bundleSha256);
      expect(unloadWarns()).toBe(true);

      await unmountScreen();
      await render();
      expect(text()).toContain(MADE.provision.bundleSha256);
    });

    it("lets a confirmed bundle leave memory with the screen", async () => {
      await render();
      await makeFirst();
      await click(buttonWithText(en("admin.requestsBundleSave")));
      await click(container.querySelector("#requests-bundle-saved"));
      await unmountScreen();
      expect(getPendingBundle()).toBeNull();
      expect(unloadWarns()).toBe(false);
      await render();
      expect(text()).not.toContain(MADE.provision.bundleSha256);
    });
  });

  it("puts the server's refusal of a target on its row", async () => {
    vi.mocked(createProvision).mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "targets[0]", code: "origin_unavailable" }])
    );
    await render();
    const provisionForm = form("requests-provision-new-title");
    await type(provisionForm.querySelector("#requests-provision-agency"), "Seoul Court");
    await type(provisionForm.querySelector("#requests-provision-document"), "2026-W-1");
    await type(provisionForm.querySelector("#requests-provision-sha256"), DIGEST);
    await type(provisionForm.querySelector('input[name="targets[0].targetId"]'), "letter-1");
    await submit(provisionForm);
    await click(buttonWithText(en("admin.requestsProvisionSubmit"), provisionForm.querySelector('[role="group"]') as HTMLElement));
    expect(createProvision).toHaveBeenCalledTimes(1);
    expect(provisionForm.textContent).toContain(en("admin.requestsError.origin_unavailable"));
    expect(text()).not.toContain(en("admin.requestsProvisionDone"));
  });

  it("asks a paper's provision for the scan's digest before anything is sent", async () => {
    await render();
    const provisionForm = form("requests-provision-new-title");
    await type(provisionForm.querySelector("#requests-provision-agency"), "Seoul Court");
    await type(provisionForm.querySelector("#requests-provision-document"), "2026-W-2");
    await type(provisionForm.querySelector('input[name="targets[0].targetId"]'), "letter-1");
    await submit(provisionForm);
    expect(text()).not.toContain(en("admin.requestsProvisionConfirm"));
    expect(provisionForm.querySelector("#requests-provision-sha256")?.getAttribute("aria-invalid")).toBe("true");
    expect(createProvision).not.toHaveBeenCalled();
  });

  it("files a receipt, saves the notice state and lists the items on demand", async () => {
    vi.mocked(recordProvisionReceipt).mockResolvedValueOnce({ ...PROVISION, receiptSha256: DIGEST, receiptAt: "2026-11-12T00:00:00.000Z" });
    vi.mocked(updateProvisionNotice).mockResolvedValueOnce({ ...PROVISION, secrecy: true });
    vi.mocked(getProvision).mockResolvedValueOnce({ provision: PROVISION, items: MADE.items });
    await render();
    const card = container.querySelector('article[aria-labelledby="requests-provision-case-1"]') as HTMLElement;

    const receiptInput = card.querySelector('input[name="receiptSha256"]');
    await type(receiptInput, "not a digest");
    await submit(receiptInput?.closest("form") as HTMLFormElement);
    expect(recordProvisionReceipt).not.toHaveBeenCalled();
    expect(card.textContent).toContain(en("admin.requestsError.sha256"));
    await type(receiptInput, DIGEST.toUpperCase());
    await submit(receiptInput?.closest("form") as HTMLFormElement);
    expect(recordProvisionReceipt).toHaveBeenCalledWith("case-1", { receiptSha256: DIGEST });

    const secrecy = card.querySelector('input[name="secrecy"]') as HTMLInputElement;
    await click(secrecy);
    await submit(secrecy.closest("form") as HTMLFormElement);
    expect(updateProvisionNotice).toHaveBeenCalledWith("case-1", {
      noticeFrom: new Date((card.querySelector('input[name="noticeFrom"]') as HTMLInputElement).value).toISOString(),
      secrecy: true,
      noticeReason: null
    });

    await click(buttonWithText(en("admin.requestsProvisionShowItems"), card));
    expect(getProvision).toHaveBeenCalledWith("case-1", expect.anything());
    expect(card.textContent).toContain(
      en("admin.requestsItemLine", {
        kind: en("admin.requestsItemKind.ORIGIN"),
        target: en("admin.requestsProvisionTarget.LETTER"),
        targetId: "letter-9"
      })
    );
    expect(card.textContent).toContain("34".repeat(32));
  });
});

describe("telling the person of an emergency provision", () => {
  const EMERGENCY: DisclosureCaseDto = { ...PROVISION, ground: "EMERGENCY", noticeFrom: null };
  const card = () => container.querySelector('article[aria-labelledby="requests-provision-case-1"]') as HTMLElement;
  const save = () => submit(card().querySelector('input[name="putOff"]')?.closest("form") as HTMLFormElement);

  it("happens at once: putting it off needs a reason, and only then", async () => {
    await render();
    await chooseGround(en("admin.requestsGround.EMERGENCY"));
    const provisionForm = form("requests-provision-new-title");
    expect(provisionForm.textContent).toContain(en("admin.requestsNoticeAtOnce"));
    // Neither a date nor a secrecy flag is offered: both would hide it without a reason.
    expect(provisionForm.querySelector('input[name="noticeFrom"]')).toBeNull();
    expect(provisionForm.querySelector('input[name="secrecy"]')).toBeNull();
    await type(provisionForm.querySelector("#requests-provision-agency"), "Gangnam Police");
    await type(provisionForm.querySelector("#requests-provision-document"), "2026-E-5");
    await type(provisionForm.querySelector('input[name="targets[0].targetId"]'), "letter-9");
    await click(provisionForm.querySelector('input[name="putOff"]'));
    await submit(provisionForm);
    const reason = provisionForm.querySelector('textarea[name="noticeReason"]') as HTMLTextAreaElement;
    expect(reason.getAttribute("aria-invalid")).toBe("true");
    expect(createProvision).not.toHaveBeenCalled();
    await type(reason, " The person lives with the one who threatens them ");
    await submit(provisionForm);
    vi.mocked(createProvision).mockResolvedValueOnce(MADE);
    await click(buttonWithText(en("admin.requestsProvisionSubmit"), provisionForm.querySelector('[role="group"]') as HTMLElement));
    expect(createProvision).toHaveBeenCalledWith(
      expect.objectContaining({
        ground: "EMERGENCY",
        noticeFrom: null,
        secrecy: false,
        noticeReason: "The person lives with the one who threatens them"
      })
    );
  });

  it("is on the overview while it is put off, and is shown again with one tick", async () => {
    vi.mocked(getRequestsOverview).mockResolvedValue({ ...OVERVIEW, provisions: [EMERGENCY] });
    vi.mocked(updateProvisionNotice).mockResolvedValue({ ...EMERGENCY, visibleToPerson: true });
    vi.mocked(getProvision).mockResolvedValueOnce({ provision: EMERGENCY, items: MADE.items, noticeReason: "In danger at home" });
    await render();
    expect(text()).toContain(en("admin.requestsAttentionEmergencyHidden", { count: "1" }));
    expect(text()).not.toContain(en("admin.requestsAttentionNotice", { count: "1" }));
    await click(buttonWithText(en("admin.requestsProvisionShowItems"), card()));
    expect(card().textContent).toContain(en("admin.requestsNoticeReasonLine", { reason: "In danger at home" }));

    // Saved as it is, it needs a reason again: the earlier one is not taken over silently.
    await save();
    expect(updateProvisionNotice).not.toHaveBeenCalled();
    expect(card().querySelector('textarea[name="noticeReason"]')?.getAttribute("aria-invalid")).toBe("true");
    vi.mocked(getProvision).mockResolvedValueOnce({ provision: EMERGENCY, items: MADE.items, noticeReason: null });
    await click(card().querySelector('input[name="putOff"]'));
    await save();
    expect(updateProvisionNotice).toHaveBeenCalledWith("case-1", { noticeFrom: null, secrecy: false, noticeReason: null });
    // The open list reads the reason again: the old one is no longer true.
    expect(getProvision).toHaveBeenCalledTimes(2);
    expect(card().textContent).not.toContain("In danger at home");
  });

  it("keeps a put-off that is being written while something else on the page is saved", async () => {
    const shown = { ...EMERGENCY, visibleToPerson: true };
    // Every read of the overview is a new object, as from the server.
    vi.mocked(getRequestsOverview).mockImplementation(async () => ({ ...OVERVIEW, provisions: [{ ...shown }] }));
    vi.mocked(recordProvisionReceipt).mockResolvedValueOnce({ ...shown, receiptSha256: DIGEST, receiptAt: "2026-11-12T00:00:00.000Z" });
    await render();
    await click(card().querySelector('input[name="putOff"]'));
    await type(card().querySelector('textarea[name="noticeReason"]') as HTMLTextAreaElement, "In danger at home");
    const reads = vi.mocked(getRequestsOverview).mock.calls.length;
    const receipt = card().querySelector('input[name="receiptSha256"]');
    await type(receipt, DIGEST);
    await submit(receipt?.closest("form") as HTMLFormElement);
    expect(vi.mocked(getRequestsOverview).mock.calls.length).toBeGreaterThan(reads);
    expect((card().querySelector('textarea[name="noticeReason"]') as HTMLTextAreaElement).value).toBe("In danger at home");

    vi.mocked(updateProvisionNotice).mockResolvedValueOnce({ ...EMERGENCY, visibleToPerson: false });
    await save();
    expect(updateProvisionNotice).toHaveBeenCalledWith("case-1", {
      noticeFrom: null,
      secrecy: false,
      noticeReason: "In danger at home"
    });
  });
});

describe("a person's own records", () => {
  // The form is on the provisions tab (a hidden panel takes no focus).
  beforeEach(() => {
    nav.search = new URLSearchParams("tab=provisions");
  });

  const ownForm = () => container.querySelector('[data-testid="own-records-form"]') as HTMLFormElement;
  const field = (name: string) => ownForm().querySelector(`[name="${name}"]`);

  it("names the numbers the person quoted, asks once, and hands out the bundle", async () => {
    await render();
    await submit(ownForm());
    expect(field("records")?.getAttribute("aria-invalid")).toBe("true");
    await vi.waitFor(() => expect(document.activeElement).toBe(field("records")));
    expect(provideOwnRecords).not.toHaveBeenCalled();

    await type(field("records"), "record-1\nrecord-2");
    await type(field("documentNumber"), "2026-own-1");
    await type(field("requestSha256"), DIGEST);
    vi.mocked(provideOwnRecords).mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "records[1]", code: "other_person" }])
    );
    await submit(ownForm());
    const make = () => click(buttonWithText(en("admin.requestsOwnSubmit"), ownForm().querySelector('[role="group"]') as HTMLElement));
    await make();
    expect(ownForm().textContent).toContain(`record-2: ${en("admin.requestsError.other_person")}`);

    await type(field("records"), "record-1");
    const own = { ...MADE, provision: { ...MADE.provision, ground: "SUBJECT_REQUEST" as const, agency: "SELF" } };
    vi.mocked(provideOwnRecords).mockResolvedValueOnce(own);
    await submit(ownForm());
    await make();
    expect(provideOwnRecords).toHaveBeenLastCalledWith({
      records: ["record-1"],
      includeText: false,
      documentNumber: "2026-own-1",
      requestSha256: DIGEST,
      note: null
    });
    expect(text()).toContain(MADE.provision.bundleSha256);
    // Nothing goes to an agency: the panel says so too.
    expect(text()).toContain(en("admin.requestsOwnNextSteps"));
    expect(text()).not.toContain(en("admin.requestsBundleNextSteps"));
    expect((field("records") as HTMLTextAreaElement).value).toBe("");

    // The bundle is not saved yet: a second one asks to close it first.
    await type(field("records"), "record-1");
    await type(field("documentNumber"), "2026-own-2");
    await type(field("requestSha256"), DIGEST);
    await submit(ownForm());
    expect(ownForm().textContent).toContain(en("admin.requestsBundleReplaceConfirm"));
    expect(provideOwnRecords).toHaveBeenCalledTimes(2);
  });

  it("shows no receipt and no notice to set on its card, and never the code for the person", async () => {
    vi.mocked(getRequestsOverview).mockResolvedValue({
      ...OVERVIEW,
      provisions: [{ ...PROVISION, ground: "SUBJECT_REQUEST", agency: "SELF", receiptSha256: null, visibleToPerson: true }]
    });
    await render();
    const card = container.querySelector('article[aria-labelledby="requests-provision-case-1"]') as HTMLElement;
    expect(card.querySelector("form")).toBeNull();
    expect(card.textContent).toContain(en("admin.requestsNoticeOwn"));
    expect(card.textContent).toContain(en("admin.requestsOwnReceiver"));
    expect(card.textContent).not.toContain("SELF");
    expect(text()).not.toContain(en("admin.requestsAttentionReceipts", { count: "1" }));
  });
});

describe("the one-time bundle panel", () => {
  let urls: string[];
  let createObjectURL: ReturnType<typeof vi.fn>;
  let revokeObjectURL: ReturnType<typeof vi.fn>;
  const onClose = vi.fn();

  beforeEach(() => {
    urls = [];
    createObjectURL = vi.fn(() => {
      const url = `blob:bundle-${urls.length + 1}`;
      urls.push(url);
      return url;
    });
    revokeObjectURL = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { value: createObjectURL, configurable: true, writable: true });
    Object.defineProperty(URL, "revokeObjectURL", { value: revokeObjectURL, configurable: true, writable: true });
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
  });

  /** Renders the panel the way the provisions section does: from the in-memory store. */
  function Panel() {
    const pending = usePendingBundle();
    return pending ? (
      <BundlePanel
        key={pending.response.provision.id}
        bundle={pending}
        onClose={() => {
          onClose();
          dropPendingBundle();
        }}
      />
    ) : null;
  }

  async function mountPanel() {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await act(async () => {
      root?.render(
        <I18nProvider locale="en_US">
          <Panel />
        </I18nProvider>
      );
    });
    await flush();
  }

  async function renderPanel() {
    setPendingBundle(MADE);
    await mountPanel();
  }

  const confirmGroup = () => container.querySelector('[role="group"][aria-describedby="requests-bundle-close-confirm"]') as HTMLElement | null;
  const checkbox = () => container.querySelector("#requests-bundle-saved") as HTMLInputElement;
  const hintOf = (input: HTMLInputElement) => document.getElementById(input.getAttribute("aria-describedby") ?? "")?.textContent;

  it("keeps the box disabled until the first Save, and says why", async () => {
    await renderPanel();
    expect(checkbox().disabled).toBe(true);
    expect(hintOf(checkbox())).toBe(en("admin.requestsBundleSavedDisabledHint"));
    await click(checkbox());
    expect(checkbox().checked).toBe(false);
    // Nor can the store be told otherwise.
    confirmPendingBundle(true);
    expect(getPendingBundle()?.confirmed).toBe(false);
    expect(unloadWarns()).toBe(true);

    await click(buttonWithText(en("admin.requestsBundleSave")));
    expect(checkbox().disabled).toBe(false);
    expect(hintOf(checkbox())).toBe(en("admin.requestsBundleSavedHint"));
  });

  it("keeps the leave warning and asks on Close after Save, until the file is confirmed saved", async () => {
    await renderPanel();
    expect(unloadWarns()).toBe(true);

    await click(buttonWithText(en("admin.requestsBundleSave")));
    expect(createObjectURL).toHaveBeenCalledTimes(1);
    expect(unloadWarns()).toBe(true);

    await click(buttonWithText(en("common.close")));
    expect(onClose).not.toHaveBeenCalled();
    expect(confirmGroup()?.textContent).toContain(en("admin.requestsBundleCloseConfirm"));
    expect(document.activeElement?.id).toBe("requests-bundle-close-confirm");

    // Cancel keeps everything as it was.
    await click(buttonWithText(en("common.cancel"), confirmGroup() as HTMLElement));
    expect(confirmGroup()).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
    expect(unloadWarns()).toBe(true);

    // The explicit confirmation, a labelled checkbox of 44 px, ends the guard.
    expect(checkbox().type).toBe("checkbox");
    expect(checkbox().closest("label")?.className).toContain("min-h-[44px]");
    expect(checkbox().closest("label")?.textContent).toContain(en("admin.requestsBundleSavedLabel"));
    await click(checkbox());
    expect(checkbox().checked).toBe(true);
    expect(unloadWarns()).toBe(false);

    await click(buttonWithText(en("common.close")));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(confirmGroup()).toBeNull();
    expect(getPendingBundle()).toBeNull();
  });

  it("guards again when the confirmation is taken back", async () => {
    await renderPanel();
    await click(buttonWithText(en("admin.requestsBundleSave")));
    await click(checkbox());
    expect(unloadWarns()).toBe(false);
    await click(checkbox());
    expect(unloadWarns()).toBe(true);
    await click(buttonWithText(en("common.close")));
    expect(onClose).not.toHaveBeenCalled();
    expect(confirmGroup()).not.toBeNull();
  });

  it("closes without the file only through the explicit second step", async () => {
    await renderPanel();
    await click(buttonWithText(en("common.close")));
    await click(buttonWithText(en("admin.requestsBundleCloseAnyway"), confirmGroup() as HTMLElement));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(getPendingBundle()).toBeNull();
    expect(unloadWarns()).toBe(false);
  });

  it("keeps the bundle, its last file URL and the guard when the panel unmounts, and shows it again", async () => {
    await renderPanel();
    await click(buttonWithText(en("admin.requestsBundleSave")));
    expect(revokeObjectURL).not.toHaveBeenCalled();
    await click(buttonWithText(en("admin.requestsBundleSave")));
    expect(createObjectURL).toHaveBeenCalledTimes(2);
    expect(revokeObjectURL).toHaveBeenCalledTimes(1);
    expect(revokeObjectURL).toHaveBeenLastCalledWith("blob:bundle-1");

    act(() => root?.unmount());
    root = undefined;
    container.remove();
    expect(revokeObjectURL).toHaveBeenCalledTimes(1);
    expect(unloadWarns()).toBe(true);

    await mountPanel();
    expect(text()).toContain(MADE.provision.bundleSha256);
    expect(document.activeElement?.id).toBe("requests-bundle-title");
    // The save from before still counts: the box can be ticked.
    expect(checkbox().disabled).toBe(false);
    await click(checkbox());
    await click(buttonWithText(en("common.close")));
    expect(revokeObjectURL).toHaveBeenCalledTimes(2);
    expect(revokeObjectURL).toHaveBeenLastCalledWith("blob:bundle-2");
    expect(unloadWarns()).toBe(false);
  });

  it("hands the file over without revoking its URL on a timer", () => {
    vi.useFakeTimers();
    try {
      const url = saveBundleFile(BUNDLE_BASE64, "../46hz-bundle-case-2.json");
      expect(url).toBe("blob:bundle-1");
      vi.advanceTimersByTime(10 * 60_000);
      expect(revokeObjectURL).not.toHaveBeenCalled();
      expect(document.querySelector("a[download]")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the register and the report", () => {
  it("reads further pages after the last entry", async () => {
    vi.mocked(listRegisterEntries)
      .mockResolvedValueOnce({ ...REGISTER, items: [entry(1)], nextAfterSeq: 1 })
      .mockResolvedValueOnce({ ...REGISTER, items: [entry(2, { kind: "RECEIPT" })], nextAfterSeq: null });
    await render();
    await click(buttonWithText(en("admin.requestsRegisterMore")));
    expect(listRegisterEntries).toHaveBeenLastCalledWith({ afterSeq: 1, limit: 50 });
    expect(text()).toContain(en("admin.requestsRegisterKind.RECEIPT"));
    expect(buttonWithText(en("admin.requestsRegisterMore"))).toBeUndefined();
  });

  it("counts a period and labels every code", async () => {
    vi.mocked(getRequestsReport).mockResolvedValueOnce({
      from: "2026-07-01T00:00:00.000Z",
      to: "2027-01-01T00:00:00.000Z",
      entriesByKind: { PRESERVATION: 2, PROVISION: 1 },
      provisionsByGround: { WARRANT: 1, COURT_APPROVED_REQUEST: 0, COURT_ORDER: 0, EMERGENCY: 2, PRESERVATION: 0 },
      itemsByKind: { ORIGIN: 3, TEXT: 1, SEALED_COPY: 0 },
      people: 2,
      preservationRequests: 2
    });
    await render();
    const reportForm = container.querySelector("#requests-report-from")?.closest("form") as HTMLFormElement;
    await type(reportForm.querySelector("#requests-report-from"), "2026-07-01T00:00");
    await type(reportForm.querySelector("#requests-report-to"), "2027-01-01T00:00");
    await submit(reportForm);
    expect(getRequestsReport).toHaveBeenCalledWith({
      from: new Date("2026-07-01T00:00").toISOString(),
      to: new Date("2027-01-01T00:00").toISOString()
    });
    const page = text();
    expect(page).toContain(en("admin.requestsReportProvisions", { count: "3" }));
    expect(page).toContain(en("admin.requestsReportPeople", { count: "2" }));
    expect(page).toContain(en("admin.requestsReportCount", { label: en("admin.requestsGround.EMERGENCY"), count: "2" }));
    expect(page).toContain(en("admin.requestsReportCount", { label: en("admin.requestsItemKind.ORIGIN"), count: "3" }));
  });

  it("refuses an inverted period without asking the server", async () => {
    await render();
    const reportForm = container.querySelector("#requests-report-from")?.closest("form") as HTMLFormElement;
    await type(reportForm.querySelector("#requests-report-from"), "2027-01-01T00:00");
    await type(reportForm.querySelector("#requests-report-to"), "2026-07-01T00:00");
    await submit(reportForm);
    expect(getRequestsReport).not.toHaveBeenCalled();
    expect(reportForm.textContent).toContain(en("admin.requestsError.inverted"));
  });
});

describe("the sub-tabs", () => {
  const ORDER = ["overview", "holds", "provisions", "register", "report"];
  const tab = (id: string) => container.querySelector(`#requests-tab-${id}`) as HTMLButtonElement;
  const panel = (id: string) => container.querySelector(`#requests-panel-${id}`) as HTMLElement;
  const selected = () => container.querySelector('[role="tab"][aria-selected="true"]')?.id;
  const shown = () => Array.from(container.querySelectorAll('[role="tabpanel"]')).filter((node) => !(node as HTMLElement).hidden).map((node) => node.id);
  /** What a screen reader hears as the tab's description (the badge), or null. */
  const badgeOf = (id: string) => {
    const describedBy = tab(id).getAttribute("aria-describedby");
    return describedBy ? document.getElementById(describedBy)?.textContent ?? null : null;
  };

  async function press(target: Element, key: string) {
    await act(async () => {
      target.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
    });
  }

  /** The address the screen is opened on: what `useSearchParams` reads and what the location bar shows. */
  function openAt(search: string) {
    nav.search = new URLSearchParams(search);
    window.history.replaceState(null, "", search ? `/admin/requests?${search}` : "/admin/requests");
  }

  async function remount(search: string) {
    act(() => root?.unmount());
    root = undefined;
    container.remove();
    openAt(search);
    await render();
  }

  it("opens on the overview with every panel mounted, named by its tab", async () => {
    await render();
    const list = container.querySelector('[role="tablist"]') as HTMLElement;
    expect(list.getAttribute("aria-label")).toBe(en("admin.requestsTabsLabel"));
    const tabs = Array.from(list.querySelectorAll('[role="tab"]')) as HTMLButtonElement[];
    expect(tabs.map((node) => node.id)).toEqual(ORDER.map((id) => `requests-tab-${id}`));
    expect(tabs.map((node) => node.textContent)).toEqual([
      en("admin.requestsTabOverview"),
      `${en("admin.requestsTabHolds")}1${en("admin.requestsTabHoldsCount", { count: "1" })}`,
      `${en("admin.requestsTabProvisions")}1${en("admin.requestsTabProvisionsCount", { count: "1" })}`,
      en("admin.requestsTabRegister"),
      en("admin.requestsTabReport")
    ]);
    for (const id of ORDER) {
      expect(tab(id).type).toBe("button");
      expect(tab(id).getAttribute("aria-controls")).toBe(`requests-panel-${id}`);
      expect(tab(id).className).toContain("min-h-[44px]");
      expect(panel(id).getAttribute("role")).toBe("tabpanel");
      expect(panel(id).getAttribute("aria-labelledby")).toBe(`requests-tab-${id}`);
    }
    expect(selected()).toBe("requests-tab-overview");
    expect(tabs.map((node) => node.tabIndex)).toEqual([0, -1, -1, -1, -1]);
    expect(shown()).toEqual(["requests-panel-overview"]);
    // The other panels are hidden, not unmounted: their forms are already on the page.
    expect(panel("holds").contains(form("requests-hold-new-title"))).toBe(true);
    expect(panel("provisions").contains(form("requests-provision-new-title"))).toBe(true);
    // Only the server writes the register: its panel lists entries and offers no form.
    expect(panel("register").querySelector("#requests-register-title")).not.toBeNull();
    expect(panel("register").querySelector("form")).toBeNull();
    expect(panel("report").querySelector("#requests-report-from")).not.toBeNull();
    const overview = panel("overview").textContent ?? "";
    expect(overview).toContain(en("admin.requestsPrincipleTitle"));
    expect(overview).toContain(SIGNER);
    expect(overview).toContain(en("admin.requestsRegisterOk", { count: "4" }));
    expect(overview).toContain(en("admin.requestsAttentionTitle"));
    // One heading per section panel: the section's own, not a second copy of the tab label.
    for (const id of ["holds", "provisions", "register", "report"]) {
      expect(panel(id).querySelectorAll("h2")).toHaveLength(1);
    }
  });

  it("switches by click, keeps the choice in ?tab= without a navigation, and drops it for the overview", async () => {
    await render();
    await click(tab("holds"));
    expect(selected()).toBe("requests-tab-holds");
    expect(shown()).toEqual(["requests-panel-holds"]);
    expect(tab("holds").tabIndex).toBe(0);
    expect(tab("overview").tabIndex).toBe(-1);
    expect(window.location.pathname).toBe("/admin/requests");
    expect(window.location.search).toBe("?tab=holds");

    await click(tab("report"));
    expect(shown()).toEqual(["requests-panel-report"]);
    expect(window.location.search).toBe("?tab=report");

    await click(tab("overview"));
    expect(shown()).toEqual(["requests-panel-overview"]);
    expect(window.location.search).toBe("");
    expect(router.push).not.toHaveBeenCalled();
    expect(router.replace).not.toHaveBeenCalled();
    // Nothing on the screen was read again by switching.
    expect(getRequestsOverview).toHaveBeenCalledTimes(1);
  });

  it("moves the focus with Left, Right, Home and End, and selects only on activation", async () => {
    await render();
    act(() => tab("overview").focus());
    await press(tab("overview"), "ArrowRight");
    expect(document.activeElement).toBe(tab("holds"));
    expect(selected()).toBe("requests-tab-overview");
    await press(tab("holds"), "ArrowLeft");
    expect(document.activeElement).toBe(tab("overview"));
    // Both ends wrap.
    await press(tab("overview"), "ArrowLeft");
    expect(document.activeElement).toBe(tab("report"));
    await press(tab("report"), "ArrowRight");
    expect(document.activeElement).toBe(tab("overview"));
    await press(tab("overview"), "End");
    expect(document.activeElement).toBe(tab("report"));
    await press(tab("report"), "Home");
    expect(document.activeElement).toBe(tab("overview"));
    await press(tab("overview"), "ArrowDown");
    expect(document.activeElement).toBe(tab("overview"));
    expect(shown()).toEqual(["requests-panel-overview"]);

    // Enter and Space activate the focused button (a click).
    await press(tab("overview"), "End");
    await click(document.activeElement);
    expect(selected()).toBe("requests-tab-report");
    expect(shown()).toEqual(["requests-panel-report"]);
    expect(window.location.search).toBe("?tab=report");
  });

  it("restores the tab from ?tab= and falls back to the overview for anything else", async () => {
    openAt("tab=register");
    await render();
    expect(selected()).toBe("requests-tab-register");
    expect(shown()).toEqual(["requests-panel-register"]);
    expect(tab("register").tabIndex).toBe(0);

    await remount("tab=Report");
    expect(selected()).toBe("requests-tab-report");

    for (const search of ["tab=secrets", "tab=", "other=holds"]) {
      await remount(search);
      expect(selected(), search).toBe("requests-tab-overview");
      expect(shown(), search).toEqual(["requests-panel-overview"]);
    }
  });

  /** The address changes under the mounted screen (its own nav link, Back inside the app). */
  async function navigate(search: string) {
    openAt(search);
    await act(async () => {
      root?.render(
        <I18nProvider locale="en_US">
          <AdminRequestsView />
        </I18nProvider>
      );
    });
    await flush();
  }

  it("follows the address when it changes from outside, such as this screen's nav link", async () => {
    openAt("tab=report");
    await render();
    expect(selected()).toBe("requests-tab-report");
    await navigate("");
    expect(selected()).toBe("requests-tab-overview");
    await navigate("tab=holds");
    expect(selected()).toBe("requests-tab-holds");
    expect(shown()).toEqual(["requests-panel-holds"]);
  });

  it("keeps a half-filled form through a tab switch", async () => {
    await render();
    await click(tab("holds"));
    await type(container.querySelector("#requests-hold-agency"), "Busan Police");
    await type(container.querySelector('#requests-panel-holds input[name="targets[0].targetId"]'), "letter-77");
    await click(tab("provisions"));
    await type(container.querySelector("#requests-provision-document"), "2026-W-12");
    await click(tab("register"));
    await click(tab("holds"));
    expect((container.querySelector("#requests-hold-agency") as HTMLInputElement).value).toBe("Busan Police");
    expect((container.querySelector('#requests-panel-holds input[name="targets[0].targetId"]') as HTMLInputElement).value).toBe("letter-77");
    await click(tab("provisions"));
    expect((container.querySelector("#requests-provision-document") as HTMLInputElement).value).toBe("2026-W-12");
  });

  it("counts open holds and provisions needing action on their tabs, and recounts after a write", async () => {
    await render();
    // One active request (the released one does not count); one provision without its receipt.
    expect(badgeOf("holds")).toBe(en("admin.requestsTabHoldsCount", { count: "1" }));
    expect(tab("holds").querySelector('[aria-hidden="true"].rounded-full')?.textContent).toBe("1");
    expect(badgeOf("provisions")).toBe(en("admin.requestsTabProvisionsCount", { count: "1" }));
    for (const id of ["overview", "register", "report"]) expect(badgeOf(id), id).toBeNull();

    // Filing the receipt reads the overview again: the provision has its receipt and a notice date, so the count goes.
    const FILED = { ...PROVISION, receiptSha256: DIGEST, receiptAt: "2026-11-12T00:00:00.000Z" };
    vi.mocked(recordProvisionReceipt).mockResolvedValueOnce(FILED);
    vi.mocked(getRequestsOverview).mockResolvedValue({ ...OVERVIEW, provisions: [FILED] });
    await click(tab("provisions"));
    const receiptInput = panel("provisions").querySelector('input[name="receiptSha256"]');
    await type(receiptInput, DIGEST);
    await submit(receiptInput?.closest("form") as HTMLFormElement);
    expect(getRequestsOverview).toHaveBeenCalledTimes(2);
    expect(badgeOf("provisions")).toBeNull();
    expect(tab("provisions").textContent).toBe(en("admin.requestsTabProvisions"));
    expect(badgeOf("holds")).toBe(en("admin.requestsTabHoldsCount", { count: "1" }));
    // The write kept the representative where they were.
    expect(selected()).toBe("requests-tab-provisions");
  });

  it("counts a provision without a notice date once, even when its receipt is missing too", async () => {
    const UNDATED = { ...PROVISION, id: "case-9", noticeFrom: null };
    vi.mocked(getRequestsOverview).mockResolvedValue({ ...OVERVIEW, holds: [HOLD_RELEASED], provisions: [PROVISION, UNDATED] });
    await render();
    expect(badgeOf("holds")).toBeNull();
    expect(badgeOf("provisions")).toBe(en("admin.requestsTabProvisionsCount", { count: "2" }));
    const overview = panel("overview").textContent ?? "";
    expect(overview).toContain(en("admin.requestsAttentionReceipts", { count: "2" }));
    expect(overview).toContain(en("admin.requestsAttentionNotice", { count: "1" }));
    expect(overview).not.toContain(en("admin.requestsAttentionHolds", { count: "0" }));
  });

  it("lists what needs attention and opens the tab each line names", async () => {
    await render();
    const card = container.querySelector('section[aria-labelledby="requests-attention-title"]') as HTMLElement;
    const lines = Array.from(card.querySelectorAll("li")).map((node) => node.getAttribute("data-attention"));
    expect(lines).toEqual(["holds", "receipts"]);
    expect(card.textContent).toContain(en("admin.requestsAttentionHolds", { count: "1" }));
    expect(card.textContent).toContain(en("admin.requestsAttentionReceipts", { count: "1" }));
    const holdsLink = card.querySelector('li[data-attention="holds"] a') as HTMLAnchorElement;
    expect(holdsLink.getAttribute("href")).toBe("?tab=holds");
    expect(holdsLink.textContent).toBe(en("admin.requestsAttentionOpen", { tab: en("admin.requestsTabHolds") }));
    expect(holdsLink.className).toContain("min-h-[44px]");
    // The overview has links, so the panel itself stays out of the Tab order.
    expect(panel("overview").hasAttribute("tabindex")).toBe(false);

    await click(holdsLink);
    expect(selected()).toBe("requests-tab-holds");
    expect(shown()).toEqual(["requests-panel-holds"]);
    // The link is hidden now: the focus is on the tab it opened.
    expect(document.activeElement).toBe(tab("holds"));
    expect(window.location.search).toBe("?tab=holds");

    await click(tab("overview"));
    await click(card.querySelector('li[data-attention="receipts"] a'));
    expect(selected()).toBe("requests-tab-provisions");
    expect(document.activeElement).toBe(tab("provisions"));
  });

  it("says when the seal keys are missing or the chain breaks, and when nothing needs attention", async () => {
    const broken = { ok: false, verified: 1, headSeq: 1, headHash: "aa".repeat(32), faultSeq: 2, fault: "x" };
    vi.mocked(getRequestsOverview).mockResolvedValue({ ...OVERVIEW, seal: null, register: broken, holds: [], provisions: [] });
    await render();
    const card = () => container.querySelector('section[aria-labelledby="requests-attention-title"]') as HTMLElement;
    expect(Array.from(card().querySelectorAll("li")).map((node) => node.getAttribute("data-attention"))).toEqual(["register", "seal"]);
    expect(card().textContent).toContain(en("admin.requestsAttentionRegisterBroken", { seq: "2" }));
    expect(card().textContent).toContain(en("admin.requestsAttentionSealMissing"));
    // The seal keys are shown on the overview itself: that line has no link.
    expect(card().querySelector('li[data-attention="seal"] a')).toBeNull();
    await click(card().querySelector('li[data-attention="register"] a'));
    expect(selected()).toBe("requests-tab-register");

    vi.mocked(getRequestsOverview).mockResolvedValue({
      ...OVERVIEW,
      holds: [HOLD_RELEASED],
      provisions: [{ ...PROVISION, receiptSha256: DIGEST, receiptAt: "2026-11-12T00:00:00.000Z" }]
    });
    await remount("");
    expect(card().querySelectorAll("li")).toHaveLength(0);
    expect(card().textContent).toContain(en("admin.requestsAttentionNone"));
    // Nothing in the overview takes the focus then, so the panel does.
    expect(panel("overview").tabIndex).toBe(0);
    expect(badgeOf("holds")).toBeNull();
    expect(badgeOf("provisions")).toBeNull();
  });

  describe("with a provision's bundle not yet confirmed saved", () => {
    beforeEach(() => {
      Object.defineProperty(URL, "createObjectURL", { value: vi.fn(() => "blob:bundle"), configurable: true, writable: true });
      Object.defineProperty(URL, "revokeObjectURL", { value: vi.fn(), configurable: true, writable: true });
      vi.mocked(createProvision).mockResolvedValueOnce(MADE);
      openAt("tab=provisions");
    });

    afterEach(() => {
      vi.mocked(createProvision).mockReset();
    });

    const leaveGroup = () => container.querySelector('[role="group"][aria-describedby="requests-tab-leave-confirm"]') as HTMLElement | null;

    async function makeProvision() {
      const provisionForm = form("requests-provision-new-title");
      await type(provisionForm.querySelector("#requests-provision-agency"), "Seoul Court");
      await type(provisionForm.querySelector("#requests-provision-document"), "2026-W-8");
      await type(provisionForm.querySelector("#requests-provision-sha256"), DIGEST);
      await type(provisionForm.querySelector('input[name="targets[0].targetId"]'), "letter-1");
      await submit(provisionForm);
      await click(buttonWithText(en("admin.requestsProvisionSubmit"), provisionForm.querySelector('[role="group"]') as HTMLElement));
      expect(createProvision).toHaveBeenCalledTimes(1);
      expect(panel("provisions").textContent).toContain(MADE.provision.bundleSha256);
    }

    it("asks before leaving the provisions tab, and keeps the bundle whichever way the answer goes", async () => {
      await render();
      expect(selected()).toBe("requests-tab-provisions");
      await makeProvision();

      await click(tab("holds"));
      expect(leaveGroup()?.textContent).toContain(en("admin.requestsTabLeaveConfirm"));
      expect(document.activeElement?.id).toBe("requests-tab-leave-confirm");
      expect(selected()).toBe("requests-tab-provisions");
      expect(shown()).toEqual(["requests-panel-provisions"]);
      expect(window.location.search).toBe("?tab=provisions");

      // Stay: nothing changes, and the focus goes back to the provisions tab.
      await click(buttonWithText(en("common.cancel"), leaveGroup() as HTMLElement));
      expect(leaveGroup()).toBeNull();
      expect(selected()).toBe("requests-tab-provisions");
      expect(document.activeElement).toBe(tab("provisions"));

      // The arrow keys only move the focus, so they never ask.
      await press(tab("provisions"), "ArrowRight");
      expect(leaveGroup()).toBeNull();
      // Nor does the nav link to this screen take it away from the bundle: the address is put back.
      await navigate("");
      expect(selected()).toBe("requests-tab-provisions");
      expect(window.location.search).toBe("?tab=provisions");

      // Open anyway: the other tab opens, the bundle stays in memory and in its (hidden) panel, still guarded.
      await click(tab("holds"));
      await click(buttonWithText(en("admin.requestsTabLeaveAnyway"), leaveGroup() as HTMLElement));
      expect(leaveGroup()).toBeNull();
      expect(selected()).toBe("requests-tab-holds");
      expect(document.activeElement).toBe(tab("holds"));
      expect(window.location.search).toBe("?tab=holds");
      expect(getPendingBundle()?.response.provision.id).toBe(MADE.provision.id);
      expect(panel("provisions").textContent).toContain(MADE.provision.bundleSha256);
      expect(unloadWarns()).toBe(true);

      // Only leaving the provisions tab asks; the overview reminds of the bundle and leads back to it.
      await click(tab("overview"));
      expect(leaveGroup()).toBeNull();
      const reminder = container.querySelector('li[data-attention="bundle"]') as HTMLElement;
      expect(reminder.textContent).toContain(en("admin.requestsAttentionBundle"));
      await click(reminder.querySelector("a"));
      expect(selected()).toBe("requests-tab-provisions");
      expect((container.querySelector("#requests-bundle-saved") as HTMLInputElement).checked).toBe(false);
    });

    it("stops asking once the bundle is confirmed saved, also while the question is open", async () => {
      await render();
      await makeProvision();
      await click(tab("register"));
      expect(leaveGroup()).not.toBeNull();
      // Saving hands the file to the browser through a download link; the test only counts it.
      vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
      await click(buttonWithText(en("admin.requestsBundleSave")));
      await click(container.querySelector("#requests-bundle-saved"));
      expect(leaveGroup()).toBeNull();
      expect(selected()).toBe("requests-tab-provisions");

      await click(tab("register"));
      expect(leaveGroup()).toBeNull();
      expect(selected()).toBe("requests-tab-register");
      expect(container.querySelector('li[data-attention="bundle"]')).toBeNull();
    });

    it("comes back on the provisions tab with the bundle when the screen mounts again, whatever ?tab= says", async () => {
      await render();
      await makeProvision();
      await click(tab("holds"));
      await click(buttonWithText(en("admin.requestsTabLeaveAnyway"), leaveGroup() as HTMLElement));
      expect(window.location.search).toBe("?tab=holds");

      // Back and forward inside the app: the screen unmounts and mounts again on ?tab=holds.
      await remount("tab=holds");
      expect(selected()).toBe("requests-tab-provisions");
      expect(shown()).toEqual(["requests-panel-provisions"]);
      expect(document.activeElement?.id).toBe("requests-bundle-title");
      expect(window.location.search).toBe("?tab=provisions");
    });
  });
});
