// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
let search = new URLSearchParams();
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => search,
  usePathname: () => "/admin/access-log"
}));

vi.mock("@/lib/api/endpoints", () => ({
  listAccessLogs: vi.fn(),
  createAccessLogReview: vi.fn()
}));

const session = {
  status: "ready" as const,
  me: null,
  user: null,
  staffRole: "ADMIN" as "ADMIN" | "MODERATOR",
  staff: { id: "acc-admin", loginId: "admin", displayName: "Admin", role: "ADMIN" },
  isSysAdmin: true,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminNav, ADMIN_NAV_LINKS } from "@/components/admin-nav";
import {
  AdminAccessLogView,
  accessLogOutcomeKey,
  accessLogOutcomeTone,
  buildAccessLogUrl,
  toRfc3339Param
} from "@/components/views/AdminAccessLogView";
import { ApiError } from "@/lib/api/client";
import { createAccessLogReview, listAccessLogs } from "@/lib/api/endpoints";
import type { AccessLogListResponse, AccessLogOutcome } from "@/lib/api/types.gen";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";

const SAMPLE_LIST: AccessLogListResponse = {
  items: [
    {
      id: "log-1",
      staffId: "acc-mina",
      loginId: "mina",
      accessedAt: "2026-11-15T01:30:00.000Z",
      clientIp: "203.0.113.42",
      task: "GET /api/v1/admin/letters/{id}",
      targetKind: "LETTER",
      targetId: "letter-abc",
      targetUserId: "user-123",
      outcome: "ALLOWED"
    },
    {
      id: "log-2",
      staffId: "acc-mina",
      loginId: "mina",
      accessedAt: "2026-11-15T01:25:00.000Z",
      clientIp: "198.51.100.7",
      task: "GET /api/v1/admin/staff",
      targetKind: null,
      targetId: null,
      targetUserId: null,
      outcome: "DENIED"
    },
    {
      id: "log-3",
      staffId: "mcp-token",
      loginId: "mcp-token",
      accessedAt: "2026-11-15T01:20:00.000Z",
      clientIp: "127.0.0.1",
      task: "MCP tools/call",
      targetKind: null,
      targetId: null,
      targetUserId: null,
      outcome: "FUTURE_OUTCOME" as AccessLogOutcome
    }
  ],
  page: 1,
  pageSize: 50,
  retentionMonths: 36,
  reviews: [
    {
      id: "rev-1",
      staffId: "acc-admin",
      loginId: "admin",
      reviewedAt: "2026-11-01T09:00:00.000Z",
      note: "October monthly check clean"
    }
  ],
  totalCount: 3,
  totalPages: 1
};

let root: Root | undefined;
let container: HTMLDivElement;

beforeEach(() => {
  search = new URLSearchParams();
  session.staffRole = "ADMIN";
  session.isSysAdmin = true;
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

async function renderView(locale: StandardLocale = "en_US") {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <I18nProvider locale={locale}>
        <AdminAccessLogView />
      </I18nProvider>
    );
  });
  await act(async () => {
    await Promise.resolve();
  });
}

function unmountView() {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
}

describe("AdminAccessLogView", () => {
  it("lists /admin/access-log in ADMIN_NAV_LINKS as adminOnly", () => {
    const entry = ADMIN_NAV_LINKS.find((link) => link.href === "/admin/access-log");
    expect(entry).toBeDefined();
    expect(entry?.adminOnly).toBe(true);
    expect(entry?.labelKey).toBe("admin.navAccessLog");
  });

  it("writes no configurable retention or limit numbers by hand in access-log notice copy", () => {
    for (const locale of locales) {
      for (const key of [
        "admin.staffAccessNotice",
        "admin.staffAccessNoticeWithRetention",
        "admin.accessLogRetentionTitle",
        "admin.accessLogRetentionDesc",
        "admin.accessLogReviewNoteHint"
      ] as const) {
        const template = translate(locale, key);
        expect(template.replace(/\{\w+\}/g, ""), `${locale} ${key}`).not.toMatch(/\d/);
      }
      expect(translate(locale, "admin.staffAccessNotice")).not.toMatch(/직원|员工|employee/i);
    }
  });

  it("shows AdminRequiredPanel to MODERATOR without querying the access log endpoint", async () => {
    session.staffRole = "MODERATOR";
    session.isSysAdmin = false;
    await renderView();
    expect(listAccessLogs).not.toHaveBeenCalled();
    expect(container.textContent).toContain(translate("en_US", "admin.adminRequiredTitle"));
  });

  it("renders paged access logs with clear IP, retention notice from served months, and neutral fallback outcome", async () => {
    vi.mocked(listAccessLogs).mockResolvedValue(SAMPLE_LIST);
    await renderView("en_US");
    expect(listAccessLogs).toHaveBeenCalledWith({ page: 1, pageSize: 50 }, expect.anything());
    const text = container.textContent ?? "";
    expect(text).toContain("203.0.113.42");
    expect(text).toContain("198.51.100.7");
    expect(text).toContain("GET /api/v1/admin/letters/{id}");
    expect(text).toContain("LETTER · letter-abc");
    expect(text).toContain("user-123");
    expect(text).toContain(translate("en_US", "admin.accessLogOutcome.ALLOWED"));
    expect(text).toContain(translate("en_US", "admin.accessLogOutcome.DENIED"));
    expect(text).toContain(translate("en_US", "status.unrecognized"));
    expect(text).toContain(translate("en_US", "admin.accessLogRetentionTitle", { retentionMonths: "36" }));
    expect(text).toContain(translate("en_US", "admin.staffAccessNoticeWithRetention", { retentionMonths: "36" }));
    expect(text).toContain("October monthly check clean");
    // Scrollable region has tabindex="0" and caption exists per KWCAG/web guidance.
    const tableRegion = container.querySelector('[role="region"][tabindex="0"]');
    expect(tableRegion).not.toBeNull();
    expect(container.querySelector("table caption")?.textContent).toBe(translate("en_US", "admin.accessLogTableCaption"));
    expect(container.querySelector("search")).not.toBeNull();
  });

  it("applies loginId and datetime filters cleanly and validates date ranges", async () => {
    vi.mocked(listAccessLogs).mockResolvedValue(SAMPLE_LIST);
    await renderView("en_US");

    const accountInput = container.querySelector('input[name="loginId"]') as HTMLInputElement;
    const fromInput = container.querySelector('input[name="from"]') as HTMLInputElement;
    const toInput = container.querySelector('input[name="to"]') as HTMLInputElement;
    const filterForm = container.querySelector("search form") as HTMLFormElement;

    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    await act(async () => {
      setter?.call(accountInput, "mina");
      accountInput.dispatchEvent(new Event("input", { bubbles: true }));
      setter?.call(fromInput, "2026-11-10T09:00");
      fromInput.dispatchEvent(new Event("input", { bubbles: true }));
      setter?.call(toInput, "2026-11-15T18:00");
      toInput.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      filterForm.requestSubmit();
    });
    await act(async () => {
      await Promise.resolve();
    });

    expect(router.replace).toHaveBeenCalled();
    const lastCall = vi.mocked(listAccessLogs).mock.calls.at(-1)?.[0];
    expect(lastCall?.loginId).toBe("mina");
    expect(lastCall?.from).toBe(toRfc3339Param("2026-11-10T09:00"));
    expect(lastCall?.to).toBe(toRfc3339Param("2026-11-15T18:00"));
  });

  it("creates an append-only representative review mark and updates the list", async () => {
    const created = {
      id: "rev-2",
      staffId: "acc-admin",
      loginId: "admin",
      reviewedAt: "2026-11-15T02:00:00.000Z",
      note: "November check ok"
    };
    vi.mocked(listAccessLogs).mockResolvedValue(SAMPLE_LIST);
    vi.mocked(createAccessLogReview).mockResolvedValueOnce(created);
    await renderView("en_US");
    // After the save the view refetches; the server's list then holds the new mark.
    vi.mocked(listAccessLogs).mockResolvedValue({ ...SAMPLE_LIST, reviews: [created, ...SAMPLE_LIST.reviews] });

    const textarea = container.querySelector('textarea[name="note"]') as HTMLTextAreaElement;
    const forms = container.querySelectorAll("form");
    const reviewForm = forms[forms.length - 1] as HTMLFormElement;
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    await act(async () => {
      setter?.call(textarea, "  November check ok  ");
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      reviewForm.requestSubmit();
    });
    await act(async () => {
      await Promise.resolve();
    });

    expect(createAccessLogReview).toHaveBeenCalledWith({ note: "November check ok" });
    expect(container.textContent).toContain("November check ok");
    expect(container.textContent).toContain(translate("en_US", "admin.accessLogReviewSaved"));
  });

  it("marks note aria-invalid when createAccessLogReview returns 422 on note", async () => {
    vi.mocked(listAccessLogs).mockResolvedValue(SAMPLE_LIST);
    vi.mocked(createAccessLogReview).mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "note", code: "length_0_800" }])
    );
    await renderView("en_US");

    const forms = container.querySelectorAll("form");
    const reviewForm = forms[forms.length - 1] as HTMLFormElement;
    await act(async () => {
      reviewForm.requestSubmit();
    });
    await act(async () => {
      await Promise.resolve();
    });

    const textarea = container.querySelector('textarea[name="note"]') as HTMLTextAreaElement;
    expect(textarea.getAttribute("aria-invalid")).toBe("true");
    expect(textarea.className).toContain("user-invalid-fallback");
  });

  it("maps outcome keys/tones and builds clean URLs across locales", () => {
    expect(accessLogOutcomeKey("ALLOWED")).toBe("admin.accessLogOutcome.ALLOWED");
    expect(accessLogOutcomeKey("NEW_STATUS")).toBe("status.unrecognized");
    expect(accessLogOutcomeTone("ALLOWED")).toBe("good");
    expect(accessLogOutcomeTone("DENIED")).toBe("danger");
    expect(accessLogOutcomeTone("REJECTED")).toBe("warning");
    expect(accessLogOutcomeTone("NEW_STATUS")).toBe("neutral");
    expect(buildAccessLogUrl({ loginId: "mina", staffId: "", from: "", to: "", page: 1 })).toBe("/admin/access-log?loginId=mina");
    expect(buildAccessLogUrl({ loginId: "", staffId: "", from: "", to: "", page: 2 })).toBe("/admin/access-log?page=2");

    for (const loc of locales) {
      unmountView();
      container = document.createElement("div");
      document.body.appendChild(container);
      root = createRoot(container);
      act(() => {
        root?.render(
          <I18nProvider locale={loc}>
            <AdminNav role="ADMIN" retentionMonths={30} />
          </I18nProvider>
        );
      });
      expect(container.textContent).toContain(translate(loc, "admin.staffAccessNoticeWithRetention", { retentionMonths: "30" }));
      expect(container.textContent).toContain(translate(loc, "admin.navAccessLog"));
    }
  });
});
