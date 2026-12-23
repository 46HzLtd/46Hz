import { describe, expect, it } from "vitest";
import { adminParamsRecord, buildAdminUrl, readAdminListParams } from "@/components/admin-list";

const parse = (query: string) => readAdminListParams(new URLSearchParams(query));

describe("admin list URL state (v0.2.2 buildUrl)", () => {
  it("reads defaults and normalizes values", () => {
    expect(parse("")).toEqual({
      status: undefined,
      risk: undefined,
      filter: undefined,
      tag: undefined,
      sort: "attention",
      view: "list",
      date: undefined,
      month: undefined,
      page: 1
    });
    const p = parse("status=ALL&tag=Lonely&sort=asc&view=calendar&page=3");
    expect(p.status).toBeUndefined();
    expect(p.tag).toBe("lonely");
    expect(p.sort).toBe("asc");
    expect(p.view).toBe("calendar");
    expect(p.page).toBe(3);
    expect(parse("page=-2").page).toBe(1);
    expect(parse("page=abc").page).toBe(1);
    expect(parse("sort=sideways&view=grid").sort).toBe("attention");
    expect(parse("sort=desc").sort).toBe("desc");
  });

  it("keeps the fixed key order and drops defaults (sort=attention, view=list, page=1)", () => {
    const current = parse("page=2&month=2026-10&date=2026-10-01&view=calendar&sort=asc&tag=sad&filter=today&risk=HIGH&status=PENDING");
    expect(buildAdminUrl("/admin/letters", current)).toBe(
      "/admin/letters?status=PENDING&risk=HIGH&filter=today&tag=sad&sort=asc&view=calendar&date=2026-10-01&month=2026-10&page=2"
    );
    expect(buildAdminUrl("/admin/letters", current, { sort: "attention", view: "list", page: "1" })).toBe(
      "/admin/letters?status=PENDING&risk=HIGH&filter=today&tag=sad&date=2026-10-01&month=2026-10"
    );
  });

  it("chip changes keep the page (v0.2.2 quirk) and removing every filter yields the bare base", () => {
    const current = parse("status=PENDING&page=4");
    expect(buildAdminUrl("/admin/replies", current, { status: "APPROVED" })).toBe("/admin/replies?status=APPROVED&page=4");
    expect(buildAdminUrl("/admin/replies", parse("status=PENDING"), { status: undefined })).toBe("/admin/replies");
    expect(buildAdminUrl("/admin/replies", parse(""), { date: "" })).toBe("/admin/replies");
  });

  it("exposes the calendar's currentParams record without defaults", () => {
    expect(buildAdminUrl("/admin/letters", parse("sort=desc"))).toBe("/admin/letters?sort=desc");
    expect(adminParamsRecord(parse("view=list&sort=attention&page=1&month=2026-11"))).toEqual({
      status: undefined,
      risk: undefined,
      filter: undefined,
      tag: undefined,
      sort: undefined,
      view: undefined,
      date: undefined,
      month: "2026-11",
      page: undefined
    });
  });
});
