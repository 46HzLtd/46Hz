// Inline <head> script that runs before first paint (static export has no server cookies):
//   - `46hz_theme` cookie (system|light|dark, else the build default) → `theme-*` class on <html>;
//   - locale = `46hz_locale` cookie (ko_KR|en_US|zh_CN) → else first supported navigator language → else build
//     default; a `debug` cookie only sets `data-locale-debug` (SessionProvider applies it for a confirmed ADMIN);
//   - sets <html lang>, `data-locale`, `data-locale-source` (cookie|navigator|default) and, when the locale differs
//     from the prerendered one, `data-locale-pending` (body hidden by CSS) with a 1.5 s fail-open timeout.
// Mirrors resolveClientLocaleDetailed() / resolveClientTheme(); tests/i18n/boot-script.test.ts enforces parity and
// the < 1 KB budget. Plain ES5, wrapped in try/catch so a broken cookie can never block rendering.
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { themePreferences } from "@/lib/theme";
import { LOCALE_COOKIE, THEME_COOKIE } from "./resolve";
import { locales } from "./types";

/** Matches `html[data-locale-pending] body { visibility: hidden }` in globals.css. */
export const LOCALE_PENDING_ATTR = "data-locale-pending";
export const DEBUG_LOCALE_ATTR = "data-locale-debug";
export const LOCALE_SOURCE_ATTR = "data-locale-source";
export const BOOT_PENDING_TIMEOUT_MS = 1500;

export function buildBootScript(options: {
  locales: readonly string[];
  defaultLocale: string;
  themes: readonly string[];
  defaultTheme: string;
}): string {
  const json = JSON.stringify;
  const primaries = options.locales.map((locale) => locale.split("_")[0].toLowerCase());
  // A = "data-locale"; the -pending / -source / -debug attributes derive from it (see the exported constants).
  return (
    "(function(){try{var d=document.documentElement,A='data-locale',E=A+'-pending'," +
    `L=${json(options.locales)},P=${json(primaries)},T=${json(options.themes)},B=${json(options.defaultLocale)},` +
    "g=function(n){var m=document.cookie.match(RegExp('(^|;\\\\s*)'+n+'=([^;]*)'));try{return m&&decodeURIComponent(m[2])}catch(e){return m[2]}}," +
    `t=g(${json(THEME_COOKIE)}),l=g(${json(LOCALE_COOKIE)}),s='cookie',b=0,i,p,a,q,x,f,j;` +
    `if(T.indexOf(t)<0)t=${json(options.defaultTheme)};` +
    "d.className=d.className.replace(/\\btheme-\\w+/g,'')+' theme-'+t;" +
    "if(l=='debug')d.setAttribute(A+'-debug',1);" +
    // Accept-Language rules in one pass: the supported primary with the highest q (clamped to 1) wins, the
    // earliest entry on ties — the same result as matchAcceptLanguage's stable sort.
    "if(L.indexOf(l)<0){s='navigator';l=0;p=navigator.languages;p=(p&&p.length?p:[navigator.language]).join().split(',');" +
    "for(i=0;i<p.length;i++){a=p[i].split(';');q=1;" +
    "for(x=1;x<a.length;x++){f=parseFloat(a[x].split('q=')[1]);if(f==f)q=f>1?1:f}" +
    "j=P.indexOf(a[0].trim().toLowerCase().split('-')[0]);if(j>=0&&q>b){b=q;l=L[j]}}" +
    "if(!l){l=B;s='default'}}" +
    "d.lang=l.replace('_','-');d.setAttribute(A,l);d.setAttribute(A+'-source',s);" +
    `if(l!=B){d.setAttribute(E,1);setTimeout(function(){d.removeAttribute(E)},${BOOT_PENDING_TIMEOUT_MS})}` +
    "}catch(e){}})();"
  );
}

/** The script rendered by app/layout.tsx (build defaults from settings.toml). */
export const BOOT_SCRIPT = buildBootScript({
  locales,
  defaultLocale: BUILD_DEFAULTS.i18n.defaultLocale,
  themes: themePreferences,
  defaultTheme: BUILD_DEFAULTS.theme.defaultTheme
});
