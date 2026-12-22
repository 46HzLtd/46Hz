import { fileURLToPath } from "node:url";

// Two build modes, one code path (apps/web is a pure frontend; hz-server is the API):
//   NEXT_BUILD_MODE=standalone (default, also `next dev`): SSR server; /api/v1/* is proxied to HZ_SERVER_URL.
//   NEXT_BUILD_MODE=export: static files in out/ (embedded by `hz-server --features embed-web`, which sets the
//   headers and the placeholder fallbacks itself).
const isExport = process.env.NEXT_BUILD_MODE === "export";

// Frozen at build time for standalone images (or put a reverse proxy in front).
const HZ = (process.env.HZ_SERVER_URL ?? "http://127.0.0.1:4646").replace(/\/$/, "");

// Dynamic routes prerendered once with the placeholder segment `_` (see lib/route-param.ts).
const PLACEHOLDER_ROUTES = ["letters", "reply", "admin/letters", "admin/replies"];

// A cross-origin API (NEXT_PUBLIC_API_BASE_URL) must be reachable from the page.
const apiOrigin = (() => {
  try {
    return process.env.NEXT_PUBLIC_API_BASE_URL ? new URL(process.env.NEXT_PUBLIC_API_BASE_URL).origin : "";
  } catch {
    return "";
  }
})();

// These headers apply to the standalone server and `next dev` only: the static export embedded in hz-server gets its
// headers from hz-server (crates/hz-server/src/security.rs and web.rs), where every page's CSP allows exactly its own
// inline scripts by sha256 hash.
//
// DEVELOPMENT / PREVIEW ONLY: this CSP still allows every inline script ('unsafe-inline'), so it gives no protection
// against injected markup. The standalone server renders its inline scripts (RSC flight data, the locale/theme boot
// script) per request, so build-time hashes cannot list them, and a per-request nonce would need a proxy and dynamic
// rendering of every page. Serve production from the embedded export (`hz-server --features embed-web`).
// 'unsafe-eval' is added only in development (React refresh / dev overlay).
const isDev = process.env.NODE_ENV === "development";
const contentSecurityPolicy = [
  "default-src 'self'",
  `script-src 'self' 'unsafe-inline'${isDev ? " 'unsafe-eval'" : ""}`,
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data: blob:",
  "font-src 'self'",
  `connect-src 'self'${apiOrigin ? ` ${apiOrigin}` : ""}${isDev ? " ws: wss:" : ""}`,
  "frame-ancestors 'none'",
  "base-uri 'none'",
  "form-action 'self'",
  "object-src 'none'"
].join("; ");

// The device model and OS version that origin records seal (hz-server crate::device): Chromium sends these high-entropy
// hints to the page's own origin only, so a cross-origin API gets them only when the page delegates them to it.
const permissionsPolicy = [
  "camera=()",
  "microphone=()",
  "geolocation=()",
  "browsing-topics=()",
  ...(apiOrigin ? [`ch-ua-model=(self "${apiOrigin}")`, `ch-ua-platform-version=(self "${apiOrigin}")`] : [])
].join(", ");

const securityHeaders = [
  { key: "X-Content-Type-Options", value: "nosniff" },
  { key: "X-Frame-Options", value: "DENY" },
  { key: "Referrer-Policy", value: "strict-origin-when-cross-origin" },
  { key: "Permissions-Policy", value: permissionsPolicy },
  { key: "Strict-Transport-Security", value: "max-age=63072000; includeSubDomains; preload" },
  { key: "Content-Security-Policy", value: contentSecurityPolicy },
  { key: "X-Permitted-Cross-Domain-Policies", value: "none" },
  // As hz-server sends them: no cross-origin window keeps a handle on these pages (the app opens no popup flow), and no
  // other site may load any response as a no-cors subresource (CORS requests from a configured API origin are not
  // affected by CORP).
  { key: "Cross-Origin-Opener-Policy", value: "same-origin" },
  { key: "Cross-Origin-Resource-Policy", value: "same-origin" },
  // Asks for those two hints (the embedded export gets the same header from hz-server).
  { key: "Accept-CH", value: "Sec-CH-UA-Model, Sec-CH-UA-Platform-Version" }
];

/** @type {import('next').NextConfig} */
const nextConfig = {
  output: isExport ? "export" : "standalone",
  // export → out/letters/_/index.html (hz-server serves directories with index.html)
  trailingSlash: isExport,
  images: { unoptimized: true },
  poweredByHeader: false,
  // `next dev` would otherwise write an AGENTS.md into apps/web.
  agentRules: false,
  // Deterministic Next.js build ID for reproducible static exports (otherwise a random nanoid).
  ...(isExport || process.env.HZ_BUILD_COMMIT
    ? {
        generateBuildId: async () => {
          const commit = (process.env.HZ_BUILD_COMMIT ?? "").trim().toLowerCase();
          return /^[0-9a-f]{7,40}$/.test(commit) ? commit.slice(0, 12) : "46hz-export";
        }
      }
    : {}),
  // Monorepo root (the web app imports nothing outside apps/web today, but npm workspaces hoist node_modules there).
  // fileURLToPath, not URL.pathname: the latter breaks on Windows drive letters.
  turbopack: { root: fileURLToPath(new URL("../..", import.meta.url)) },
  outputFileTracingRoot: fileURLToPath(new URL("../..", import.meta.url)),
  ...(isExport
    ? {}
    : {
        // SSE through the rewrite proxy: must exceed the 15 s heartbeat by a wide margin.
        experimental: { proxyTimeout: 120_000 },
        async rewrites() {
          return {
            beforeFiles: [
              { source: "/api/v1/:path*", destination: `${HZ}/api/v1/:path*` },
              ...PLACEHOLDER_ROUTES.map((prefix) => ({ source: `/${prefix}/:id`, destination: `/${prefix}/_` }))
            ]
          };
        },
        async headers() {
          return [{ source: "/(.*)", headers: securityHeaders }];
        }
      })
};

export default nextConfig;
