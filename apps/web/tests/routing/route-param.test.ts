import { describe, expect, it } from "vitest";
import { PLACEHOLDER_ROUTES, extractRouteParam } from "@/lib/route-param";
import { buildUrl, isActivePath, normalizePathname } from "@/lib/routing";

describe("extractRouteParam", () => {
  it("reads the segment after the prefix (with or without a trailing slash)", () => {
    expect(extractRouteParam("/letters/abc/", "letters")).toBe("abc");
    expect(extractRouteParam("/letters/abc", "letters")).toBe("abc");
    expect(extractRouteParam("/reply/xyz?x=1", "reply")).toBe("xyz");
    expect(extractRouteParam("/letters/a%20b", "letters")).toBe("a b");
  });

  it("treats the placeholder, a missing id and deeper paths as missing", () => {
    expect(extractRouteParam("/letters/_", "letters")).toBeNull();
    expect(extractRouteParam("/letters/_/", "letters")).toBeNull();
    expect(extractRouteParam("/letters/", "letters")).toBeNull();
    expect(extractRouteParam("/letters", "letters")).toBeNull();
    expect(extractRouteParam("/letters/a/b", "letters")).toBeNull();
    expect(extractRouteParam("/letters/%E0%A4", "letters")).toBeNull();
    expect(extractRouteParam(null, "letters")).toBeNull();
  });

  it("handles the admin prefixes and never confuses them with user routes", () => {
    expect(extractRouteParam("/admin/letters/L1/", "admin/letters")).toBe("L1");
    expect(extractRouteParam("/admin/replies/R1", "admin/replies")).toBe("R1");
    expect(extractRouteParam("/admin/letters/L1", "letters")).toBeNull();
    expect(extractRouteParam("/letters/L1", "admin/letters")).toBeNull();
    expect(PLACEHOLDER_ROUTES).toEqual(["letters", "reply", "admin/letters", "admin/replies"]);
  });
});

describe("routing helpers", () => {
  it("normalizes trailing slashes and matches active links", () => {
    expect(normalizePathname("/inbox/")).toBe("/inbox");
    expect(normalizePathname("/")).toBe("/");
    expect(isActivePath("/inbox/", "/inbox")).toBe(true);
    expect(isActivePath("/reply/abc/", "/reply")).toBe(true);
    expect(isActivePath("/replyx", "/reply")).toBe(false);
    expect(isActivePath("/admin/letters", "/admin", true)).toBe(false);
    expect(isActivePath("/admin/", "/admin", true)).toBe(true);
    expect(isActivePath("/write", "/")).toBe(false);
  });

  it("buildUrl keeps key order and drops empty values", () => {
    expect(buildUrl("/admin/letters", { status: "PENDING", risk: undefined, tag: "", page: 2, view: null })).toBe(
      "/admin/letters?status=PENDING&page=2"
    );
    expect(buildUrl("/admin/letters", {})).toBe("/admin/letters");
  });
});
