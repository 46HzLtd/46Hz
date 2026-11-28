"use client";

import { useEffect, useState } from "react";
import { usePathname } from "next/navigation";

/**
 * Dynamic routes are prerendered once with the placeholder segment `_` (static export) and every real id is served by
 * that page (Next rewrites in standalone/dev, hz-server fallbacks in export mode). `useParams()` would therefore return
 * `"_"`; read the id from the address bar instead.
 */
export const PLACEHOLDER_SEGMENT = "_";

/** Route prefixes that use the placeholder strategy (keep in sync with next.config.mjs and hz-server). */
export const PLACEHOLDER_ROUTES = ["letters", "reply", "admin/letters", "admin/replies"] as const;
export type PlaceholderRoute = (typeof PLACEHOLDER_ROUTES)[number];

/**
 * The decoded segment right after `prefix` in `pathname`, or null when it is missing, the placeholder `_`, or not a
 * direct child (`/letters/abc/` → `"abc"`, `/letters/_` → null, `/admin/letters/x` with prefix `letters` → null).
 */
export function extractRouteParam(pathname: string | null | undefined, prefix: string): string | null {
  if (!pathname) return null;
  const path = pathname.split(/[?#]/, 1)[0].replace(/\/+$/, "");
  const head = `/${prefix.replace(/^\/+|\/+$/g, "")}/`;
  if (!path.startsWith(head)) return null;
  const rest = path.slice(head.length);
  if (!rest || rest.includes("/")) return null;
  let value: string;
  try {
    value = decodeURIComponent(rest);
  } catch {
    return null;
  }
  return value && value !== PLACEHOLDER_SEGMENT ? value : null;
}

export type RouteParamState =
  /** Server render, prerender and the first client render (avoids hydration mismatches). */
  | { status: "pending"; value: null }
  | { status: "ready"; value: string }
  /** No usable id in the URL: render the not-found view. */
  | { status: "missing"; value: null };

/**
 * Reads the id after `prefix` from `window.location.pathname` after mount and whenever the client pathname changes.
 */
export function useRouteParam(prefix: PlaceholderRoute | string): RouteParamState {
  const pathname = usePathname();
  const [state, setState] = useState<RouteParamState>({ status: "pending", value: null });

  useEffect(() => {
    const value = extractRouteParam(window.location.pathname, prefix);
    setState((previous) => {
      if (value === null) return previous.status === "missing" ? previous : { status: "missing", value: null };
      return previous.status === "ready" && previous.value === value ? previous : { status: "ready", value };
    });
  }, [pathname, prefix]);

  return state;
}
