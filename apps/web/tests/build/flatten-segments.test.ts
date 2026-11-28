import { afterEach, describe, expect, it } from "vitest";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
// @ts-expect-error -- plain ESM build script without type declarations
import { flattenSegmentPayloads } from "../../scripts/build-export.mjs";

let dir = "";

afterEach(() => {
  if (dir) rmSync(dir, { recursive: true, force: true });
});

function file(path: string, body: string) {
  mkdirSync(join(dir, path, ".."), { recursive: true });
  writeFileSync(join(dir, path), body);
}

describe("flattenSegmentPayloads (static export prefetch payloads)", () => {
  it("adds the flat names the client router requests next to the nested files", () => {
    dir = mkdtempSync(join(tmpdir(), "46hz-flatten-"));
    file("__next.__PAGE__.txt", "root");
    file("licenses/__next.licenses/__PAGE__.txt", "licenses");
    file("admin/settings/__next.admin/settings/__PAGE__.txt", "settings");
    file("letters/_/__next.letters/$d$id/__PAGE__.txt", "letter");
    file("letters/_/index.txt", "index");

    expect(flattenSegmentPayloads(dir)).toBe(3);
    expect(readFileSync(join(dir, "licenses", "__next.licenses.__PAGE__.txt"), "utf8")).toBe("licenses");
    expect(readFileSync(join(dir, "admin", "settings", "__next.admin.settings.__PAGE__.txt"), "utf8")).toBe("settings");
    expect(readFileSync(join(dir, "letters", "_", "__next.letters.$d$id.__PAGE__.txt"), "utf8")).toBe("letter");
    // Nested originals stay; a second run adds nothing.
    expect(existsSync(join(dir, "licenses", "__next.licenses", "__PAGE__.txt"))).toBe(true);
    expect(flattenSegmentPayloads(dir)).toBe(0);
  });

  it("tolerates a missing out/ directory", () => {
    expect(flattenSegmentPayloads(join(tmpdir(), "46hz-does-not-exist-out"))).toBe(0);
  });
});
