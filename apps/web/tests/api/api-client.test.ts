import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, api, apiBase, errorKey, isApiError, isNotFoundError, toQuery } from "@/lib/api/client";
import { claimLetter, getInbox, getMyRecords, logout, onboard } from "@/lib/api/endpoints";
import { createTranslator } from "@/lib/i18n/translator";

function jsonResponse(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers }
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe("api()", () => {
  it("sends credentials, the web client header and JSON only when there is a body", async () => {
    const fetchMock = vi.fn().mockResolvedValue(jsonResponse(200, { ok: 1 }));
    vi.stubGlobal("fetch", fetchMock);

    await expect(api("/session/me")).resolves.toEqual({ ok: 1 });
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/api/v1/session/me");
    expect(init.credentials).toBe("include");
    expect(init.cache).toBe("no-store");
    expect(init.method).toBe("GET");
    expect(init.headers).toEqual({ Accept: "application/json", "X-Hz-Client": "web" });
    expect(init.body).toBeUndefined();

    await api("/letters/preview", { method: "POST", body: { rawText: "x" } });
    const [, post] = fetchMock.mock.calls[1] as [string, RequestInit];
    expect(post.headers).toMatchObject({ "Content-Type": "application/json", "X-Hz-Client": "web" });
    expect(post.body).toBe('{"rawText":"x"}');
  });

  it("maps the error envelope to ApiError with fields and Retry-After", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        jsonResponse(422, { error: { code: "VALIDATION_FAILED", fields: [{ field: "rawText", code: "length_40_4000" }] } }, { "Retry-After": "12" })
      )
    );
    const error = await api("/letters/preview", { method: "POST", body: {} }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiError);
    expect(error).toMatchObject({ status: 422, code: "VALIDATION_FAILED", retryAfter: 12 });
    expect((error as ApiError).fields).toEqual([{ field: "rawText", code: "length_40_4000" }]);
    expect(errorKey(error)).toBe("error.VALIDATION_FAILED");
    expect(isApiError(error, "VALIDATION_FAILED")).toBe(true);
  });

  it("derives a code from the status when the body is not an error envelope", async () => {
    const cases: Array<[number, string]> = [
      [401, "UNAUTHENTICATED"],
      [403, "FORBIDDEN"],
      [404, "NOT_FOUND"],
      [429, "RATE_LIMITED"],
      [418, "BAD_REQUEST"],
      [502, "INTERNAL"]
    ];
    for (const [status, code] of cases) {
      vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("<html>", { status })));
      await expect(api("/x")).rejects.toMatchObject({ status, code });
    }
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(jsonResponse(409, { error: { code: "SOMETHING_NEW" } })));
    await expect(api("/x")).rejects.toMatchObject({ status: 409, code: "BAD_REQUEST" });
  });

  it("returns undefined for 204 and turns network failures into INTERNAL", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(null, { status: 204 })));
    await expect(logout()).resolves.toBeUndefined();

    vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new TypeError("Failed to fetch")));
    const error = await api("/health").catch((e: unknown) => e);
    expect(error).toMatchObject({ status: 0, code: "INTERNAL" });
    expect(errorKey(new Error("boom"))).toBe("error.INTERNAL");
  });

  it("rethrows aborts untouched", async () => {
    const abort = new DOMException("aborted", "AbortError");
    vi.stubGlobal("fetch", vi.fn().mockRejectedValue(abort));
    await expect(api("/health")).rejects.toBe(abort);
  });

  it("joins the base URL with and without NEXT_PUBLIC_API_BASE_URL", () => {
    expect(apiBase()).toBe("/api/v1");
    vi.stubEnv("NEXT_PUBLIC_API_BASE_URL", "https://api.example.test/");
    expect(apiBase()).toBe("https://api.example.test/api/v1");
  });

  it("builds queries without empty values and encodes path ids", async () => {
    expect(toQuery({ a: 1, b: undefined, c: "", d: null, e: false, f: "x y" })).toBe("?a=1&e=false&f=x+y");
    expect(toQuery({})).toBe("");
    const fetchMock = vi.fn().mockResolvedValue(jsonResponse(200, {}));
    vi.stubGlobal("fetch", fetchMock);
    await getInbox({ sentLimit: 10 });
    await claimLetter("a/b?c");
    expect(fetchMock.mock.calls[0][0]).toBe("/api/v1/letters/inbox?sentLimit=10");
    expect(fetchMock.mock.calls[1][0]).toBe("/api/v1/letters/a%2Fb%3Fc/claim");
    expect((fetchMock.mock.calls[1][1] as RequestInit).method).toBe("POST");
  });

  it("sends the onboarding consent and reads the caller's records with the cookie only", async () => {
    const fetchMock = vi.fn().mockImplementation(async () => jsonResponse(200, {}));
    vi.stubGlobal("fetch", fetchMock);
    await onboard({
      language: "ko_KR",
      ageRange: "UNDER_18",
      preferredReplyType: "COMFORT",
      sensitiveConsent: true,
      consentVersion: "2026-11-draft"
    });
    const [onboardUrl, onboardInit] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(onboardUrl).toBe("/api/v1/session/onboard");
    expect(onboardInit.method).toBe("POST");
    expect(JSON.parse(String(onboardInit.body))).toEqual({
      language: "ko_KR",
      ageRange: "UNDER_18",
      preferredReplyType: "COMFORT",
      sensitiveConsent: true,
      consentVersion: "2026-11-draft"
    });

    await getMyRecords();
    const [recordsUrl, recordsInit] = fetchMock.mock.calls[1] as [string, RequestInit];
    expect(recordsUrl).toBe("/api/v1/session/records");
    expect(recordsInit.method).toBe("GET");
    expect(recordsInit.credentials).toBe("include");
    expect(recordsInit.body).toBeUndefined();
    expect(recordsInit.headers).toEqual({ Accept: "application/json", "X-Hz-Client": "web" });
  });

  it("names the server's refusal of an under-14 answer", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(jsonResponse(403, { error: { code: "UNDER_14" } })));
    const error = await api("/session/onboard", { method: "POST", body: {} }).catch((e: unknown) => e);
    expect(error).toMatchObject({ status: 403, code: "UNDER_14" });
    expect(isApiError(error, "UNDER_14")).toBe(true);
    expect(errorKey(error)).toBe("error.UNDER_14");
  });

  it("renders an update request from its own copy, not from the server's words", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(jsonResponse(422, { error: { code: "CLIENT_UPDATE_REQUIRED", message: "server words" } }))
    );
    const error = await api("/session/onboard", { method: "POST", body: {} }).catch((e: unknown) => e);
    expect(error).toMatchObject({ status: 422, code: "CLIENT_UPDATE_REQUIRED" });
    expect(errorKey(error)).toBe("error.CLIENT_UPDATE_REQUIRED");
    for (const locale of ["ko_KR", "en_US", "zh_CN"] as const) {
      const text = createTranslator(locale)(errorKey(error));
      expect(text).not.toBe("error.CLIENT_UPDATE_REQUIRED");
      expect(text).not.toBe("server words");
    }
  });

  it("recognizes not-found errors", () => {
    expect(isNotFoundError(new ApiError(404, "NOT_FOUND"))).toBe(true);
    expect(isNotFoundError(new ApiError(404, "DRAFT_NOT_FOUND"))).toBe(true);
    expect(isNotFoundError(new ApiError(409, "CONFLICT"))).toBe(false);
  });
});
