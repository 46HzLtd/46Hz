// Zero-dependency JSON client for the hz-server API (`/api/v1`, same origin by default).
//
// - Credentials are the HttpOnly cookies set by hz-server (`46hz_session`, `46hz_admin`); this client never reads,
//   stores or sends tokens itself.
// - Every request carries `X-Hz-Client: web` so the server keeps tokens out of JSON bodies.
// - Errors become `ApiError { status, code, fields, retryAfter }`; render them with `t(errorKey(error))`.
import { ErrorCodeValues, type ErrorCode, type FieldError } from "./types.gen";

export type { ErrorCode, FieldError };

/**
 * Raised in the window when a call was refused with `CONSENT_REQUIRED`: the profile this page read may be older than
 * what the server asks for now, and only the profile brings up the way to the consent (components/consent-banner.tsx).
 */
export const CONSENT_REQUIRED_EVENT = "hz46:consent-required";

/**
 * Raised in the window when a staff call was refused because the console is locked (`423 STAFF_LOCKED`), and once a
 * code has opened it again: components/staff-lock.tsx covers the console, lib/api/hooks.ts asks again afterwards.
 */
export const STAFF_LOCKED_EVENT = "hz46:staff-locked";
export const STAFF_UNLOCKED_EVENT = "hz46:staff-unlocked";

export const CLIENT_HEADER = "X-Hz-Client";
export const CLIENT_KIND = "web";

export class ApiError extends Error {
  readonly status: number;
  readonly code: ErrorCode;
  readonly fields?: FieldError[];
  readonly retryAfter?: number;

  constructor(status: number, code: ErrorCode, fields?: FieldError[], retryAfter?: number) {
    super(code);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
    this.fields = fields;
    this.retryAfter = retryAfter;
  }
}

export function isApiError(error: unknown, code?: ErrorCode): error is ApiError {
  return error instanceof ApiError && (code === undefined || error.code === code);
}

/** True for 404 / `NOT_FOUND` / `DRAFT_NOT_FOUND` (render the not-found view, not an error panel). */
export function isNotFoundError(error: unknown): boolean {
  return error instanceof ApiError && (error.status === 404 || error.code === "NOT_FOUND" || error.code === "DRAFT_NOT_FOUND");
}

export function isAbortError(error: unknown): boolean {
  return typeof error === "object" && error !== null && (error as { name?: unknown }).name === "AbortError";
}

/** Locale key for any error: `error.<CODE>` for API errors, `error.INTERNAL` otherwise. */
export function errorKey(error: unknown): `error.${ErrorCode}` {
  return `error.${error instanceof ApiError ? error.code : "INTERNAL"}`;
}

/** `NEXT_PUBLIC_API_BASE_URL` (cross-origin deployments) or same origin, always ending in `/api/v1`. */
export function apiBase(): string {
  const origin = (process.env.NEXT_PUBLIC_API_BASE_URL ?? "").trim().replace(/\/+$/, "");
  return `${origin}/api/v1`;
}

export type QueryParams = Record<string, string | number | boolean | null | undefined>;

export function toQuery(query?: QueryParams): string {
  if (!query) return "";
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) {
    if (value === undefined || value === null || value === "") continue;
    search.set(key, String(value));
  }
  const text = search.toString();
  return text ? `?${text}` : "";
}

export interface RequestOptions {
  signal?: AbortSignal;
}

export interface ApiRequest extends RequestOptions {
  method?: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  body?: unknown;
  query?: QueryParams;
  /** Tells an answer from an error where the API sends one with an error status; without it every such status throws. */
  isAnswer?: (json: unknown) => boolean;
}

const KNOWN_CODES = new Set<string>(ErrorCodeValues);

function errorCodeOf(status: number, json: unknown): ErrorCode {
  const code = (json as { error?: { code?: unknown } } | null)?.error?.code;
  if (typeof code === "string" && KNOWN_CODES.has(code)) return code as ErrorCode;
  if (status === 401) return "UNAUTHENTICATED";
  if (status === 403) return "FORBIDDEN";
  if (status === 404) return "NOT_FOUND";
  if (status === 429) return "RATE_LIMITED";
  return status >= 500 ? "INTERNAL" : "BAD_REQUEST";
}

function retryAfterOf(response: Response): number | undefined {
  const value = Number(response.headers.get("Retry-After"));
  return Number.isFinite(value) && value > 0 ? value : undefined;
}

/** Performs one API call. `path` is relative to `/api/v1` and starts with `/`. */
export async function api<T>(path: string, options: ApiRequest = {}): Promise<T> {
  const headers: Record<string, string> = { Accept: "application/json", [CLIENT_HEADER]: CLIENT_KIND };
  if (options.body !== undefined) headers["Content-Type"] = "application/json";

  let response: Response;
  try {
    response = await fetch(apiBase() + path + toQuery(options.query), {
      method: options.method ?? "GET",
      credentials: "include",
      cache: "no-store",
      signal: options.signal,
      headers,
      body: options.body !== undefined ? JSON.stringify(options.body) : undefined
    });
  } catch (error) {
    if (isAbortError(error)) throw error;
    throw new ApiError(0, "INTERNAL");
  }

  if (response.status === 204 || response.status === 205) return undefined as T;
  const text = await response.text().catch(() => "");
  let json: unknown = null;
  if (text) {
    try {
      json = JSON.parse(text);
    } catch {
      json = null;
    }
  }
  if (!response.ok && !options.isAnswer?.(json)) {
    const code = errorCodeOf(response.status, json);
    if (code === "CONSENT_REQUIRED" && typeof window !== "undefined") window.dispatchEvent(new Event(CONSENT_REQUIRED_EVENT));
    if (code === "STAFF_LOCKED" && typeof window !== "undefined") window.dispatchEvent(new Event(STAFF_LOCKED_EVENT));
    const fields = (json as { error?: { fields?: FieldError[] | null } } | null)?.error?.fields ?? undefined;
    throw new ApiError(response.status, code, fields ?? undefined, retryAfterOf(response));
  }
  if (json === null && text) throw new ApiError(response.status, "INTERNAL");
  return (json ?? undefined) as T;
}
