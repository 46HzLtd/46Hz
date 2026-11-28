import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { LicensesView } from "@/components/views/LicensesView";

export const dynamic = "force-static";

/** A text file read at build time: the first candidate that exists, or "" (cwd is apps/web). */
function readFirst(candidates: string[]): string {
  for (const candidate of candidates) {
    try {
      // Build-time only (the page is static): keep the file out of standalone output tracing.
      if (existsSync(/*turbopackIgnore: true*/ candidate)) return readFileSync(/*turbopackIgnore: true*/ candidate, "utf8");
    } catch {
      // try the next candidate
    }
  }
  return "";
}

export default function Page() {
  const cwd = process.cwd();
  // The AGPL lives at the repository root. The OFL text of the bundled Chinese font goes into the page itself, so every
  // distribution of the web client (static export, hz-server embed-web, the web image) carries it with the font.
  const licenseText = readFirst([join(cwd, "LICENSE"), join(cwd, "..", "..", "LICENSE")]);
  const chineseFontLicenseText = readFirst([
    join(cwd, "fonts", "OFL-ResourceHanRounded.txt"),
    join(cwd, "apps", "web", "fonts", "OFL-ResourceHanRounded.txt")
  ]);
  return <LicensesView licenseText={licenseText} chineseFontLicenseText={chineseFontLicenseText} />;
}
