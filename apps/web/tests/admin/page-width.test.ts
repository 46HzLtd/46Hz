// Every admin page is as wide as the shell, so the tab bar and the cards keep their place when staff move between
// tabs (the account and reports pages were narrower once, and the tab bar wrapped differently there).
import { describe, expect, it } from "vitest";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const viewsDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "components", "views");
const PAGE = /<section className="mx-auto (max-w-[\w.[\]-]+) /g;

describe("admin page width", () => {
  const views = readdirSync(viewsDir).filter((name) => /^Admin.*\.tsx$/.test(name));

  it("finds the admin views", () => {
    expect(views.length).toBeGreaterThanOrEqual(16);
  });

  it("gives every admin page the same width", () => {
    const widths: Record<string, string[]> = {};
    for (const name of views) {
      const found = [...readFileSync(join(viewsDir, name), "utf8").matchAll(PAGE)].map((match) => match[1]);
      expect(found.length, `${name} has no page section`).toBeGreaterThan(0);
      widths[name] = found;
    }
    // The one narrow page is the sign-in (components/staff-sign-in.tsx), shown before any tab exists.
    for (const [name, found] of Object.entries(widths)) {
      expect(found.every((width) => width === "max-w-5xl"), `${name}: ${found.join(", ")}`).toBe(true);
    }
  });
});
