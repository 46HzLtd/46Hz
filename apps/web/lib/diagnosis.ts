import { apiBase, ApiError, CLIENT_HEADER, CLIENT_KIND, isAbortError } from "./api/client";
import { ErrorCodeValues, type DiagnosisOrigin, type ErrorCode } from "./api/types.gen";
import type { TranslateFn } from "./i18n/translator";

/**
 * The network of the current request on `/diagnosis`: operator name and AS number, whichever of them the server's
 * table knows. Only this live echo has a network; stored origin records do not keep one.
 */
export function diagnosisNetworkText(origin: Pick<DiagnosisOrigin, "asn" | "asnName">, t: TranslateFn): string {
  const name = origin.asnName?.trim() || "";
  if (origin.asn != null) {
    return name
      ? t("diagnosis.network", { asnName: name, asn: String(origin.asn) })
      : t("diagnosis.networkNumberOnly", { asn: String(origin.asn) });
  }
  return name || t("diagnosis.networkUnknown");
}

/**
 * Whether a TLS key exchange group name (`connection.tlsGroup`) includes ML-KEM, the post-quantum KEM: the hybrid
 * groups `X25519MLKEM768`, `SecP256r1MLKEM768`, `SecP384r1MLKEM1024` (and a pure `MLKEM1024`), also when a proxy
 * reports one by its TLS codepoint (nginx's `$ssl_curve` for a group OpenSSL has no name for): `0x11ec`, `0x11eb`,
 * `0x11ed` for the hybrids, `0x0200`-`0x0202` for pure ML-KEM.
 */
export function isPostQuantumGroup(group: string | null | undefined): boolean {
  return typeof group === "string" && (/mlkem/i.test(group) || /^0x(11e[bcd]|020[012])$/i.test(group));
}

/** Number of sequential `/diagnosis/ping` samples collected for RTT and clock-offset estimates. */
export const DIAGNOSIS_PING_SAMPLES = 4;

/** Maximum wait (ms) for the first `event: diagnosis` frame on `/diagnosis/stream`. */
export const DIAGNOSIS_STREAM_TIMEOUT_MS = 8000;

export interface RttSummary {
  min: number;
  median: number;
  max: number;
  count: number;
}

/** Summarizes finite non-negative RTT samples (ms), or returns null when no valid sample exists. */
export function summarizeRtt(samples: readonly number[]): RttSummary | null {
  const valid = samples.filter((value) => typeof value === "number" && Number.isFinite(value) && value >= 0);
  if (valid.length === 0) return null;
  const sorted = [...valid].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  const median = sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
  return {
    min: sorted[0],
    median,
    max: sorted[sorted.length - 1],
    count: sorted.length
  };
}

export interface ClockOffsetEstimate {
  /** Signed difference `Math.round(serverMs - (t0 + t1) / 2)`: negative when the device clock is ahead of the server. */
  offsetMs: number;
  /** Symmetric NTP half-RTT uncertainty bound in ms (`Math.ceil((t1 - t0) / 2)`). */
  uncertaintyMs: number;
}

/** Computes NTP-style clock offset from server epoch ms and client send/receive epoch ms (`t0`, `t1`). */
export function clockOffset(serverMs: number, t0: number, t1: number): ClockOffsetEstimate {
  const rawOffset = Math.round(serverMs - (t0 + t1) / 2);
  return {
    offsetMs: rawOffset === 0 ? 0 : rawOffset,
    uncertaintyMs: Math.max(0, Math.ceil((t1 - t0) / 2))
  };
}

/** Normalizes PerformanceTiming `nextHopProtocol` values into readable HTTP labels (empty -> null). */
export function protocolLabel(nextHopProtocol: string | null | undefined): string | null {
  const trimmed = (nextHopProtocol ?? "").trim();
  if (!trimmed) return null;
  const lower = trimmed.toLowerCase();
  if (lower === "h3" || lower.startsWith("h3-") || lower === "http/3" || lower === "http/3.0") return "HTTP/3";
  if (lower === "h2" || lower === "h2c" || lower === "http/2" || lower === "http/2.0") return "HTTP/2";
  if (lower === "http/1.1") return "HTTP/1.1";
  if (lower === "http/1.0") return "HTTP/1.0";
  return trimmed;
}

export interface ClientHintsSnapshot {
  model: string | null;
  platformVersion: string | null;
  platform: string | null;
}

interface NavigatorWithUaData extends Navigator {
  userAgentData?: {
    platform?: string;
    getHighEntropyValues?: (hints: string[]) => Promise<{ model?: string; platformVersion?: string }>;
  };
}

const EMPTY_CLIENT_HINTS: ClientHintsSnapshot = {
  model: null,
  platformVersion: null,
  platform: null
};

const cleanHint = (value: unknown): string | null =>
  typeof value === "string" && value.trim().length > 0 ? value.trim() : null;

/**
 * Reads Chromium User-Agent Client Hints if available (`getHighEntropyValues(["model", "platformVersion"])`).
 * Never throws in Firefox, Safari, insecure contexts, or SSR.
 */
export async function readClientHints(): Promise<ClientHintsSnapshot> {
  if (typeof navigator === "undefined") return EMPTY_CLIENT_HINTS;
  const uaData = (navigator as NavigatorWithUaData).userAgentData;
  if (!uaData) return EMPTY_CLIENT_HINTS;
  const platform = cleanHint(uaData.platform);
  if (typeof uaData.getHighEntropyValues !== "function") {
    return { model: null, platformVersion: null, platform };
  }
  try {
    const values = await uaData.getHighEntropyValues(["model", "platformVersion"]);
    return {
      model: cleanHint(values?.model),
      platformVersion: cleanHint(values?.platformVersion),
      platform
    };
  } catch {
    return { model: null, platformVersion: null, platform };
  }
}

export function diagnosisPingUrl(): string {
  return `${apiBase()}/diagnosis/ping`;
}

export interface TimedPingOptions {
  signal?: AbortSignal;
  fetchImpl?: typeof fetch;
}

export interface TimedPingResult {
  serverTime: string;
  serverMs: number;
  t0: number;
  t1: number;
  rttMs: number;
  nextHopProtocol: string | null;
}

const KNOWN_ERROR_CODES = new Set<string>(ErrorCodeValues);

function pingErrorCode(status: number, json: unknown): ErrorCode {
  const code = (json as { error?: { code?: unknown } } | null)?.error?.code;
  if (typeof code === "string" && KNOWN_ERROR_CODES.has(code)) return code as ErrorCode;
  if (status === 404) return "NOT_FOUND";
  if (status === 429) return "RATE_LIMITED";
  return status >= 500 ? "INTERNAL" : "BAD_REQUEST";
}

function resolveAbsoluteUrl(url: string): string {
  if (typeof window !== "undefined" && window.location?.href) {
    try {
      return new URL(url, window.location.href).href;
    } catch {
      return url;
    }
  }
  return url;
}

function latestResourceProtocol(absoluteUrl: string): string | null {
  if (typeof performance === "undefined" || typeof performance.getEntriesByName !== "function") return null;
  const entries = performance.getEntriesByName(absoluteUrl, "resource");
  if (!entries || entries.length === 0) return null;
  const latest = entries[entries.length - 1] as { nextHopProtocol?: unknown } | undefined;
  return cleanHint(latest?.nextHopProtocol);
}

/**
 * Performs one uncached GET ping and returns server timestamp, send/receive epoch timestamps (`performance.now() +
 * performance.timeOrigin`), round-trip time, and `nextHopProtocol` from Resource Timing when exposed.
 */
export async function timedPing(url: string, options: TimedPingOptions = {}): Promise<TimedPingResult> {
  const fetchFn = options.fetchImpl ?? fetch;
  const hasPerf = typeof performance !== "undefined" && typeof performance.now === "function";
  const timeOrigin =
    hasPerf && typeof performance.timeOrigin === "number" && Number.isFinite(performance.timeOrigin)
      ? performance.timeOrigin
      : null;

  const p0 = hasPerf ? performance.now() : Date.now();
  const t0 = timeOrigin !== null ? timeOrigin + p0 : p0;

  let response: Response;
  try {
    response = await fetchFn(url, {
      method: "GET",
      credentials: "include",
      cache: "no-store",
      signal: options.signal,
      headers: { Accept: "application/json", [CLIENT_HEADER]: CLIENT_KIND }
    });
  } catch (error) {
    if (isAbortError(error)) throw error;
    throw new ApiError(0, "INTERNAL");
  }

  const text = await response.text().catch(() => "");
  const p1 = hasPerf ? performance.now() : Date.now();
  const t1 = timeOrigin !== null ? timeOrigin + p1 : p1;

  let json: unknown = null;
  if (text) {
    try {
      json = JSON.parse(text);
    } catch {
      json = null;
    }
  }

  if (!response.ok) {
    const retryAfterHeader = Number(response.headers?.get?.("Retry-After"));
    const retryAfter = Number.isFinite(retryAfterHeader) && retryAfterHeader > 0 ? retryAfterHeader : undefined;
    throw new ApiError(response.status, pingErrorCode(response.status, json), undefined, retryAfter);
  }

  const serverTime = (json as { serverTime?: unknown } | null)?.serverTime;
  const serverMs = typeof serverTime === "string" ? Date.parse(serverTime) : Number.NaN;
  if (typeof serverTime !== "string" || !Number.isFinite(serverMs)) {
    throw new ApiError(response.status, "INTERNAL");
  }

  const rttMs = Math.max(0, p1 - p0);
  const nextHopProtocol = latestResourceProtocol(resolveAbsoluteUrl(url));
  return { serverTime, serverMs, t0, t1, rttMs, nextHopProtocol };
}

export type DiagnosisReportLine = readonly [string, string | null | undefined] | string | null | undefined;

/** Joins non-empty report headers and `label: value` lines cleanly for clipboard copying. */
export function buildDiagnosisReport(lines: readonly DiagnosisReportLine[]): string {
  const out: string[] = [];
  for (const item of lines) {
    if (item == null) continue;
    if (typeof item === "string") {
      const trimmed = item.trim();
      if (trimmed) out.push(trimmed);
      continue;
    }
    const label = item[0].trim();
    const value = item[1]?.trim() ?? "";
    if (label && value) out.push(`${label}: ${value}`);
  }
  return out.join("\n");
}
