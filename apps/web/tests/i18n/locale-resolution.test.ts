// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { BOOT_SCRIPT, DEBUG_LOCALE_ATTR, LOCALE_PENDING_ATTR, LOCALE_SOURCE_ATTR, buildBootScript } from "@/lib/i18n/boot-script";
import {
  LOCALE_COOKIE,
  THEME_COOKIE,
  readCookieFrom,
  resolveClientLocale,
  resolveClientLocaleDetailed,
  resolveClientTheme
} from "@/lib/i18n/resolve";

describe("resolveClientLocale (cookie > navigator > config default > build default)", () => {
  it("prioritizes a valid cookie over the browser languages", () => {
    expect(resolveClientLocale({ cookieLocale: "zh_CN", languages: ["en-US", "en"] })).toBe("zh_CN");
  });

  it("detects supported languages from navigator.languages with Accept-Language rules", () => {
    expect(resolveClientLocale({ languages: ["en-GB", "en;q=0.9", "ko-KR;q=0.8"] })).toBe("en_US");
    expect(resolveClientLocale({ languages: ["zh-CN", "zh;q=0.9", "en;q=0.8"] })).toBe("zh_CN");
    expect(resolveClientLocale({ languages: ["ko-KR", "ko;q=0.9", "en-US;q=0.8"] })).toBe("ko_KR");
    expect(resolveClientLocale({ languages: ["ja-JP", "zh-TW"] })).toBe("zh_CN");
  });

  it("falls back to the live config default, then the build default", () => {
    expect(resolveClientLocale({ languages: ["de-DE", "de;q=0.9"] })).toBe(BUILD_DEFAULTS.i18n.defaultLocale);
    expect(resolveClientLocale({ languages: ["de-DE"], configDefault: "en_US" })).toBe("en_US");
    expect(resolveClientLocale({ languages: [], configDefault: "fr_FR", buildDefault: "zh_CN" })).toBe("zh_CN");
    expect(resolveClientLocaleDetailed({ cookieLocale: "nope", languages: [] }).source).toBe("default");
  });

  it("ignores invalid cookies and honors debug only for ADMIN", () => {
    expect(resolveClientLocaleDetailed({ cookieLocale: "fr_FR", languages: ["en"] })).toEqual({ locale: "en_US", source: "navigator" });
    expect(resolveClientLocale({ cookieLocale: "debug", staffRole: "ADMIN", languages: ["en"] })).toBe("debug");
    expect(resolveClientLocale({ cookieLocale: "debug", staffRole: "MODERATOR", languages: ["en"] })).toBe("en_US");
  });

  it("resolves the theme cookie or the default", () => {
    expect(resolveClientTheme("dark")).toBe("dark");
    expect(resolveClientTheme("dim")).toBe(BUILD_DEFAULTS.theme.defaultTheme);
    expect(resolveClientTheme(null, "light")).toBe("light");
  });

  it("reads cookies by exact name and decodes values", () => {
    const jar = "x46hz_locale=en_US; 46hz_locale=zh%5FCN; other=1";
    expect(readCookieFrom(jar, LOCALE_COOKIE)).toBe("zh_CN");
    expect(readCookieFrom("46hz_theme=light", THEME_COOKIE)).toBe("light");
    expect(readCookieFrom("", LOCALE_COOKIE)).toBeNull();
  });
});

describe("boot script", () => {
  const original = {
    languages: Object.getOwnPropertyDescriptor(window.navigator, "languages"),
    language: Object.getOwnPropertyDescriptor(window.navigator, "language")
  };

  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
    for (const name of ["languages", "language"] as const) {
      const descriptor = original[name];
      if (descriptor) Object.defineProperty(window.navigator, name, descriptor);
      else delete (window.navigator as unknown as Record<string, unknown>)[name];
    }
  });

  function clearCookies(): void {
    for (const part of document.cookie.split(";")) {
      const name = part.split("=")[0]?.trim();
      if (name) document.cookie = `${name}=; Max-Age=0; Path=/`;
    }
  }

  function runBoot(cookie: string, languages: string[], script = BOOT_SCRIPT) {
    const html = document.documentElement;
    for (const attribute of [...html.attributes]) html.removeAttribute(attribute.name);
    html.className = "theme-system font-sans";
    clearCookies();
    for (const part of cookie.split(";").map((value) => value.trim()).filter(Boolean)) {
      document.cookie = `${part}; Path=/`;
    }
    Object.defineProperty(window.navigator, "languages", { value: languages, configurable: true });
    Object.defineProperty(window.navigator, "language", { value: languages[0] ?? "", configurable: true });
    new Function(script)();
    return {
      locale: html.getAttribute("data-locale"),
      lang: html.lang,
      source: html.getAttribute(LOCALE_SOURCE_ATTR),
      theme: [...html.classList].filter((name) => name.startsWith("theme-")),
      keepsOtherClasses: html.classList.contains("font-sans"),
      pending: html.hasAttribute(LOCALE_PENDING_ATTR),
      debug: html.hasAttribute(DEBUG_LOCALE_ATTR)
    };
  }

  const matrix: Array<[string, string[]]> = [
    ["", ["ko-KR", "ko"]],
    ["46hz_locale=en_US", ["ko-KR"]],
    ["46hz_locale=zh_CN; 46hz_theme=dark", ["en-US"]],
    ["46hz_locale=debug", ["en-GB", "en;q=0.9"]],
    ["", ["de-DE", "de;q=0.9"]],
    ["", ["ja", "zh-TW"]],
    ["46hz_theme=dim", []],
    ["46hz_locale=fr_FR; 46hz_theme=light", ["en;q=0.1", "zh;q=0.9"]],
    ["x46hz_locale=en_US", ["ko"]],
    ["", ["*", "ko;q=0", "en-US;q=0.5"]]
  ];

  it.each(matrix)("cookie %j + languages %j matches resolveClientLocaleDetailed / resolveClientTheme", (cookie, languages) => {
    const result = runBoot(cookie, languages);
    const jar = cookie.replace(/;\s*/g, "; ");
    const expected = resolveClientLocaleDetailed({ cookieLocale: readCookieFrom(jar, LOCALE_COOKIE), staffRole: null, languages });
    expect(result.locale).toBe(expected.locale);
    expect(result.source).toBe(expected.source);
    expect(result.lang).toBe(expected.locale.replace("_", "-"));
    expect(result.theme).toEqual([`theme-${resolveClientTheme(readCookieFrom(jar, THEME_COOKIE))}`]);
    expect(result.keepsOtherClasses).toBe(true);
    expect(result.pending).toBe(expected.locale !== BUILD_DEFAULTS.i18n.defaultLocale);
    expect(result.debug).toBe(readCookieFrom(jar, LOCALE_COOKIE) === "debug");
  });

  it("fails open: the pending attribute is removed after 1.5 s", () => {
    const result = runBoot("46hz_locale=en_US", []);
    expect(result.pending).toBe(true);
    vi.advanceTimersByTime(1500);
    expect(document.documentElement.hasAttribute(LOCALE_PENDING_ATTR)).toBe(false);
  });

  it("uses the injected build defaults", () => {
    const script = buildBootScript({ locales: ["ko_KR", "en_US", "zh_CN"], defaultLocale: "en_US", themes: ["system", "light", "dark"], defaultTheme: "dark" });
    const result = runBoot("", ["de"], script);
    expect(result.locale).toBe("en_US");
    expect(result.theme).toEqual(["theme-dark"]);
    expect(result.pending).toBe(false);
  });

  it("stays under 1 KB and never throws on a hostile cookie jar", () => {
    expect(new TextEncoder().encode(BOOT_SCRIPT).length).toBeLessThan(1024);
    expect(() => runBoot("46hz_locale=%E0%A4%A", ["en"])).not.toThrow();
  });
});
