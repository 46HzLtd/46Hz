// apps/web is a pure frontend that must build as a static export: no server-only APIs, every page a tiny static
// Server Component, dynamic routes prerendered once with the `_` placeholder.
import { describe, expect, it } from "vitest";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const webRoot = join(dirname(fileURLToPath(import.meta.url)), "..");

function sourceFiles(dir: string, found: string[] = []): string[] {
  if (!existsSync(dir)) return found;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) sourceFiles(path, found);
    else if (/\.(ts|tsx|mts|mjs|js)$/.test(entry.name)) found.push(path);
  }
  return found;
}

const files = ["app", "components", "lib"].flatMap((dir) => sourceFiles(join(webRoot, dir)));
const rel = (path: string) => relative(webRoot, path).split(sep).join("/");

describe("static export guard", () => {
  it("finds the sources", () => {
    expect(files.length).toBeGreaterThan(40);
  });

  it("uses no server-only modules, Server Actions, database or validation libraries", () => {
    const forbidden: Array<[RegExp, string]> = [
      [/^\s*["']use server["']/m, '"use server"'],
      [/from\s+["']next\/headers["']/, "next/headers"],
      [/from\s+["']next\/cache["']/, "next/cache"],
      [/from\s+["']next\/server["']/, "next/server"],
      [/from\s+["']@prisma\//, "@prisma"],
      [/from\s+["']pg["']/, "pg"],
      [/from\s+["']zod["']/, "zod"],
      [/from\s+["']@\/settings["']/, "@/settings"]
    ];
    const offenders = files.flatMap((file) => {
      const text = readFileSync(file, "utf8");
      return forbidden.filter(([pattern]) => pattern.test(text)).map(([, name]) => `${rel(file)}: ${name}`);
    });
    expect(offenders).toEqual([]);
  });

  it("has no route handlers or middleware", () => {
    const handlers = files.filter((file) => /(^|\/)(route\.(ts|tsx|js)|middleware\.(ts|js)|proxy\.(ts|js))$/.test(rel(file)));
    expect(handlers).toEqual([]);
    expect(existsSync(join(webRoot, "middleware.ts"))).toBe(false);
  });

  it("never stores codes, tokens or letters in web storage", () => {
    const offenders = files.filter((file) => /\b(localStorage|sessionStorage)\b/.test(readFileSync(file, "utf8"))).map(rel);
    expect(offenders).toEqual([]);
  });

  it("writes cookies only for the locale, the theme and the remembered under-14 answer", () => {
    // `document.cookie = …` appears in exactly two modules: the preference cookies and the under-14 hold, whose
    // cookie is limited to the onboarding page so that it never travels with an API call.
    const writers = files.filter((file) => /document\.cookie\s*=(?!=)/.test(readFileSync(file, "utf8"))).map(rel).sort();
    expect(writers).toEqual(["lib/preferences-client.ts", "lib/under14.ts"]);
    const under14 = readFileSync(join(webRoot, "lib", "under14.ts"), "utf8");
    expect(under14).toMatch(/export const UNDER14_COOKIE_PATH = "\/onboarding";/);
    expect(under14).not.toMatch(/Path=\/;/);
  });

  it("keeps every page a static Server Component that renders a view", () => {
    const pages = files.filter((file) => /(^|\/)page\.tsx$/.test(rel(file)));
    // 22 + the staff account & access-log pages (/admin/account, /admin/staff, /admin/access-log) + "My records"
    // (/settings/records) + the requests screen (/admin/requests) + the privacy policy (/privacy) + connection
    // diagnosis (/diagnosis) + the counselor console (/admin/counsel, one letter by `?letter=`) + the deletion of the
    // whole letterbox (/settings/delete) + the consent asked again (/settings/consent): all static, no dynamic segment.
    expect(pages.length).toBe(32);
    for (const page of pages) {
      const text = readFileSync(page, "utf8");
      expect(text, rel(page)).not.toMatch(/^\s*["']use client["']/m);
      expect(text, rel(page)).not.toMatch(/\basync function Page\b|export const dynamic = "force-dynamic"|revalidate/);
      expect(text, rel(page)).toMatch(/from "@\/components\/views\/\w+View"/);
    }
  });

  it("prerenders every dynamic route once with the `_` placeholder", () => {
    const dynamicPages = files.filter((file) => /\[[^\]]+\]\/page\.tsx$/.test(rel(file)));
    expect(dynamicPages.map(rel).sort()).toEqual([
      "app/admin/letters/[id]/page.tsx",
      "app/admin/replies/[id]/page.tsx",
      "app/letters/[id]/page.tsx",
      "app/reply/[letterId]/page.tsx"
    ]);
    for (const page of dynamicPages) {
      const param = /\[([^\]]+)\]\/page\.tsx$/.exec(rel(page))?.[1];
      const text = readFileSync(page, "utf8");
      expect(text, rel(page)).toMatch(/export const dynamicParams = false;/);
      expect(text, rel(page)).toMatch(new RegExp(`export function generateStaticParams\\(\\) \\{\\s*return \\[\\{ ${param}: "_" \\}\\];`));
    }
  });

  it("passes no component functions across the RSC boundary from pages and the layout", () => {
    const serverFiles = files.filter((file) => /^app\/(.*\/)?(page|layout|loading|not-found)\.tsx$/.test(rel(file)));
    for (const file of serverFiles) {
      expect(readFileSync(file, "utf8"), rel(file)).not.toMatch(/from "lucide-react"/);
    }
  });
});
