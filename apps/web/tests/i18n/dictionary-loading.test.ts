// @vitest-environment jsdom
// The client bundles only the build default's dictionary; the others load on demand (lib/i18n/dictionaries.ts). The
// vitest setup registers every dictionary, so these tests take fresh module instances (vi.resetModules) and hold the
// other locale's chunk behind a gate to see what renders before it arrives.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { LOCALE_PENDING_ATTR } from "@/lib/i18n/boot-script";
import { locales, type StandardLocale } from "@/lib/i18n/types";
import { dictionaries } from "@/locales";

const DEFAULT = BUILD_DEFAULTS.i18n.defaultLocale;
const OTHER = locales.find((locale) => locale !== DEFAULT) as StandardLocale;
const EXPORT_NAMES: Record<StandardLocale, string> = { ko_KR: "koKR", en_US: "enUS", zh_CN: "zhCN" };
const KEY = "common.retry";

let release: () => void = () => undefined;

/** Fresh modules, with the other locale's dictionary chunk held until `release()`. */
function freshModulesWithGate(): void {
  vi.resetModules();
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  vi.doMock(`@/locales/${OTHER}`, async () => {
    await gate;
    return { [EXPORT_NAMES[OTHER]]: dictionaries[OTHER] };
  });
}

function resetHtml(attributes: Record<string, string>): void {
  const html = document.documentElement;
  for (const attribute of [...html.attributes]) html.removeAttribute(attribute.name);
  for (const [name, value] of Object.entries(attributes)) html.setAttribute(name, value);
}

afterEach(() => {
  release();
  vi.doUnmock(`@/locales/${OTHER}`);
  vi.resetModules();
  resetHtml({});
});

describe("on-demand dictionaries", () => {
  it("has the default at once, loads another once, and translates with the default until it arrives", async () => {
    expect(dictionaries[DEFAULT][KEY]).not.toBe(dictionaries[OTHER][KEY]);
    freshModulesWithGate();
    const { getDictionaryVersion, hasDictionary, loadDictionary } = await import("@/lib/i18n/dictionaries");
    const { translate } = await import("@/lib/i18n/translator");

    expect(hasDictionary(DEFAULT)).toBe(true);
    expect(hasDictionary("debug")).toBe(true);
    expect(hasDictionary(OTHER)).toBe(false);
    expect(translate(OTHER, KEY)).toBe(dictionaries[DEFAULT][KEY]);

    const first = loadDictionary(OTHER);
    const second = loadDictionary(OTHER);
    expect(getDictionaryVersion()).toBe(0);
    release();
    await Promise.all([first, second]);
    expect(hasDictionary(OTHER)).toBe(true);
    expect(getDictionaryVersion()).toBe(1);
    expect(translate(OTHER, KEY)).toBe(dictionaries[OTHER][KEY]);
  });

  it("switches the client locale only after the new dictionary has loaded", async () => {
    resetHtml({ "data-locale": DEFAULT, lang: DEFAULT.replace("_", "-") });
    freshModulesWithGate();
    const { getClientLocale, setClientLocale } = await import("@/lib/i18n/store");

    setClientLocale(OTHER);
    await Promise.resolve();
    expect(getClientLocale()).toBe(DEFAULT);
    expect(document.documentElement.getAttribute("data-locale")).toBe(DEFAULT);

    release();
    await vi.waitFor(() => expect(getClientLocale()).toBe(OTHER));
    expect(document.documentElement.lang).toBe(OTHER.replace("_", "-"));
  });

  it("keeps the page hidden until the boot locale renders with its own dictionary (no flash of the default)", async () => {
    // What the boot script leaves for a visitor whose language is not the prerendered one.
    resetHtml({ "data-locale": OTHER, lang: OTHER.replace("_", "-"), [LOCALE_PENDING_ATTR]: "1" });
    freshModulesWithGate();
    const React = await import("react");
    const { createRoot } = await import("react-dom/client");
    const { I18nProvider, useI18n } = await import("@/lib/i18n/context");

    function Probe() {
      const { t, locale } = useI18n();
      return React.createElement("p", { "data-locale": locale }, t(KEY));
    }

    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await React.act(async () => {
      root.render(React.createElement(I18nProvider, null, React.createElement(Probe)));
    });
    const html = document.documentElement;
    expect(container.querySelector("p")?.getAttribute("data-locale")).toBe(OTHER);
    expect(html.hasAttribute(LOCALE_PENDING_ATTR)).toBe(true);

    await React.act(async () => {
      release();
      await vi.waitFor(() => expect(container.textContent).toBe(dictionaries[OTHER][KEY]));
    });
    expect(html.hasAttribute(LOCALE_PENDING_ATTR)).toBe(false);

    await React.act(async () => root.unmount());
    container.remove();
  });
});

describe("client bundles", () => {
  const webRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

  function sources(dir: string, found: string[] = []): string[] {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) sources(path, found);
      else if (/\.(ts|tsx)$/.test(name)) found.push(path);
    }
    return found;
  }

  it("import no dictionary statically but the build default's", () => {
    const offenders: string[] = [];
    for (const dir of ["app", "components", "lib"]) {
      for (const file of sources(join(webRoot, dir))) {
        const text = readFileSync(file, "utf8");
        for (const match of text.matchAll(/(?:from|import)\s*\(?\s*["']@\/locales(?:\/([\w.]+))?["']/g)) {
          const target = match[1];
          const dynamic = /import\s*\(\s*["']@\/locales\/[a-z]{2}_[A-Z]{2}["']/.test(match[0]);
          if (target === "default.gen" || dynamic) continue;
          offenders.push(`${relative(webRoot, file).split(sep).join("/")}: ${match[0]}`);
        }
      }
    }
    expect(offenders).toEqual([]);
  });
});
