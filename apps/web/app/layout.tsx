import type { Metadata, Viewport } from "next";
import localFont from "next/font/local";
import "./globals.css";
import { Providers } from "./providers";
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { BOOT_SCRIPT } from "@/lib/i18n/boot-script";

// Static root layout: no cookies, no data. Locale and theme are resolved in the browser by the boot script
// (before first paint) and the client providers; brand metadata comes from the build defaults (settings.toml).

// The NAVER brand faces are WOFF2 conversions of the OTFs beside them (scripts/fonts/build_brand_woff2.py: the same
// tables, no subsetting, since letters hold any Korean). Only the weights the interface renders are listed; nothing
// uses 100-300. The faces mirror shared/tokens/design-tokens.json (typography.fontFamily.{ui,letter}.faces).

// The interface face: every page renders it, so its three files are preloaded.
const nanumSquareRound = localFont({
  src: [
    { path: "../fonts/NanumSquareRoundOTFR.woff2", weight: "400", style: "normal" },
    { path: "../fonts/NanumSquareRoundOTFR.woff2", weight: "500", style: "normal" },
    { path: "../fonts/NanumSquareRoundOTFB.woff2", weight: "600", style: "normal" },
    { path: "../fonts/NanumSquareRoundOTFB.woff2", weight: "700", style: "normal" },
    { path: "../fonts/NanumSquareRoundOTFEB.woff2", weight: "800", style: "normal" },
    { path: "../fonts/NanumSquareRoundOTFEB.woff2", weight: "900", style: "normal" }
  ],
  variable: "--font-ui",
  display: "swap"
});

// The stationery face styles only `.font-letter` (letters, replies, passage notes), which no page shell renders: not
// preloaded, so the browser fetches a weight when a letter shows it (display: swap meanwhile).
const maruBuri = localFont({
  src: [
    { path: "../fonts/MaruBuri-Regular.woff2", weight: "400", style: "normal" },
    { path: "../fonts/MaruBuri-Regular.woff2", weight: "500", style: "normal" },
    { path: "../fonts/MaruBuri-SemiBold.woff2", weight: "600", style: "normal" },
    { path: "../fonts/MaruBuri-Bold.woff2", weight: "700", style: "normal" },
    { path: "../fonts/MaruBuri-Bold.woff2", weight: "800", style: "normal" }
  ],
  variable: "--font-letter",
  display: "swap",
  preload: false
});

// Simplified Chinese: Resource Han Rounded SC (SIL OFL 1.1, a 46Hz subset), ahead of the brand face in both stacks
// (typography.fontFamily.* cssLeadingFontVars). Its unicode-range covers exactly what the font has, the CJK Unified
// Ideographs block (its GB2312 hanzi) and the Chinese full-width punctuation 、。，：；！？（）, so no other character
// fetches it: the brand faces have no Han and draw that punctuation in its Korean form,
// while Latin, Hangul and every other mark stay with them. Leaving out U+0020 keeps the brand face the first available
// font, which sets the line metrics. Not preloaded: the browser fetches it only for text that has one of its
// characters, so Korean and English pages never do. The faces mirror shared/tokens/design-tokens.json
// (typography.fontFamily.chinese).
const resourceHanRounded = localFont({
  src: [
    { path: "../fonts/ResourceHanRoundedSC-Regular.woff2", weight: "400", style: "normal" },
    { path: "../fonts/ResourceHanRoundedSC-Regular.woff2", weight: "500", style: "normal" },
    { path: "../fonts/ResourceHanRoundedSC-Bold.woff2", weight: "600", style: "normal" },
    { path: "../fonts/ResourceHanRoundedSC-Bold.woff2", weight: "700", style: "normal" }
  ],
  variable: "--font-chinese",
  display: "swap",
  preload: false,
  adjustFontFallback: false,
  declarations: [
    {
      prop: "unicode-range",
      value: "U+3001-3002, U+4E00-9FFF, U+FF01, U+FF08-FF09, U+FF0C, U+FF1A-FF1B, U+FF1F"
    }
  ]
});

const brand = BUILD_DEFAULTS.brand;
const buildLocale = BUILD_DEFAULTS.i18n.defaultLocale;

// `colorScheme` emits <meta name="color-scheme" content="light dark">: the canvas and native controls follow the OS
// before the stylesheet loads; globals.css then pins the scheme to the chosen theme on :root. The theme colors are the
// light and dark `background` tokens (shared/tokens/design-tokens.json).
export const viewport: Viewport = {
  colorScheme: "light dark",
  themeColor: [
    { media: "(prefers-color-scheme: light)", color: "#faf7f2" },
    { media: "(prefers-color-scheme: dark)", color: "#0f131a" }
  ],
  width: "device-width",
  initialScale: 1,
  maximumScale: 5,
  viewportFit: "cover"
};

export const metadata: Metadata = {
  metadataBase: new URL(process.env.NEXT_PUBLIC_APP_URL ?? "http://localhost:3000"),
  title: {
    default: brand.title,
    template: `%s | ${brand.name}`
  },
  description: brand.tagline,
  applicationName: brand.name,
  keywords: [brand.name],
  authors: [{ name: brand.name }],
  creator: brand.name,
  openGraph: {
    title: brand.title,
    description: brand.tagline,
    siteName: brand.name,
    type: "website"
  },
  appleWebApp: {
    capable: true,
    statusBarStyle: "default",
    title: brand.name
  },
  // Modern Web Guidance: respect-os-text-scale. <meta name="text-scale" content="scale">: browsers that support it scale
  // the root font size with the OS text size setting. Text, the rem font sizes and the spacing follow it (globals.css caps
  // the spacing step on narrow screens), and the pages reflow at 320 px with 200 % text without sideways scrolling.
  other: { "text-scale": "scale" }
};

export default function RootLayout({
  children
}: Readonly<{
  children: React.ReactNode;
}>) {
  return (
    <html
      lang={buildLocale.replace("_", "-")}
      data-locale={buildLocale}
      className={`theme-${BUILD_DEFAULTS.theme.defaultTheme} ${nanumSquareRound.variable} ${maruBuri.variable} ${resourceHanRounded.variable} font-sans`}
      suppressHydrationWarning
    >
      <head>
        <script id="hz-boot" dangerouslySetInnerHTML={{ __html: BOOT_SCRIPT }} />
      </head>
      <body className="font-sans antialiased">
        <Providers>{children}</Providers>
      </body>
    </html>
  );
}
