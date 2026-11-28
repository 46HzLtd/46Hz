// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "@/lib/api/client";
import {
  DIAGNOSIS_PING_SAMPLES,
  DIAGNOSIS_STREAM_TIMEOUT_MS,
  buildDiagnosisReport,
  clockOffset,
  diagnosisNetworkText,
  isPostQuantumGroup,
  protocolLabel,
  readClientHints,
  summarizeRtt,
  timedPing
} from "@/lib/diagnosis";
import { createTranslator } from "@/lib/i18n";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("diagnosis helpers", () => {
  it("names the live network by what the table knows of it", () => {
    const t = createTranslator("en_US");
    expect(diagnosisNetworkText({ asn: 4766, asnName: "Korea Telecom" }, t)).toBe("Korea Telecom (AS4766)");
    expect(diagnosisNetworkText({ asn: 4766, asnName: null }, t)).toBe("AS4766");
    expect(diagnosisNetworkText({ asn: 4766, asnName: "  " }, t)).toBe("AS4766");
    expect(diagnosisNetworkText({ asn: null, asnName: "Korea Telecom" }, t)).toBe("Korea Telecom");
    expect(diagnosisNetworkText({ asn: null, asnName: null }, t)).toBe(t("diagnosis.networkUnknown"));
    expect(t("diagnosis.networkUnknown")).not.toBe("diagnosis.networkUnknown");
  });

  it("recognizes key exchange groups that include ML-KEM", () => {
    for (const group of ["X25519MLKEM768", "SecP256r1MLKEM768", "SecP384r1MLKEM1024", "MLKEM1024", "x25519mlkem768"]) {
      expect(isPostQuantumGroup(group), group).toBe(true);
    }
    // nginx reports a group OpenSSL has no name for by its codepoint: the ML-KEM hybrids and pure ML-KEM.
    for (const group of ["0x11ec", "0x11EB", "0x11ed", "0x0200", "0x0201", "0x0202"]) {
      expect(isPostQuantumGroup(group), group).toBe(true);
    }
    for (const group of ["X25519", "CurveP256", "CurveP384", "prime256v1", "0x001d", "0x0017", "0x11ee", "0x0203", "0x11ec0", "x0x11ec", "", null, undefined]) {
      expect(isPostQuantumGroup(group), String(group)).toBe(false);
    }
  });

  it("exports expected measurement constants", () => {
    expect(DIAGNOSIS_PING_SAMPLES).toBe(4);
    expect(DIAGNOSIS_STREAM_TIMEOUT_MS).toBe(8000);
  });

  it("summarizes RTT samples and ignores invalid values", () => {
    expect(summarizeRtt([])).toBeNull();
    expect(summarizeRtt([-1, Number.NaN, Number.POSITIVE_INFINITY])).toBeNull();
    expect(summarizeRtt([0])).toEqual({ min: 0, median: 0, max: 0, count: 1 });
    expect(summarizeRtt([34, 12, 18])).toEqual({ min: 12, median: 18, max: 34, count: 3 });
    expect(summarizeRtt([40, 10, 20, 30])).toEqual({ min: 10, median: 25, max: 40, count: 4 });
  });

  it("computes NTP-style clock offset and symmetric uncertainty", () => {
    // Device midpoint 1100 vs server 1000 => device clock is 100 ms ahead (offsetMs = -100)
    expect(clockOffset(1000, 1090, 1110)).toEqual({ offsetMs: -100, uncertaintyMs: 10 });
    // Device midpoint 900 vs server 1000 => device clock is 100 ms behind (offsetMs = +100)
    expect(clockOffset(1000, 895, 905)).toEqual({ offsetMs: 100, uncertaintyMs: 5 });
    // Exact / sub-millisecond -0 normalizes to +0 and half-RTT rounds up via ceil
    const exact = clockOffset(1000, 999.6, 1000.6);
    expect(Object.is(exact.offsetMs, 0)).toBe(true);
    expect(exact.uncertaintyMs).toBe(1);
  });

  it("normalizes nextHopProtocol strings cleanly", () => {
    expect(protocolLabel("h3")).toBe("HTTP/3");
    expect(protocolLabel("h3-29")).toBe("HTTP/3");
    expect(protocolLabel("H3-Q050")).toBe("HTTP/3");
    expect(protocolLabel("h2")).toBe("HTTP/2");
    expect(protocolLabel("http/1.1")).toBe("HTTP/1.1");
    expect(protocolLabel("HTTP/1.0")).toBe("HTTP/1.0");
    expect(protocolLabel("")).toBeNull();
    expect(protocolLabel("   ")).toBeNull();
    expect(protocolLabel(null)).toBeNull();
    expect(protocolLabel("  custom-proto  ")).toBe("custom-proto");
  });

  it("reads Client Hints safely across Chromium, failing contexts, and non-Chromium browsers", async () => {
    vi.stubGlobal("navigator", {
      userAgentData: {
        platform: "Android",
        getHighEntropyValues: vi.fn().mockResolvedValue({ model: "  Pixel 9  ", platformVersion: "15.0.0" })
      }
    });
    expect(await readClientHints()).toEqual({
      model: "Pixel 9",
      platformVersion: "15.0.0",
      platform: "Android"
    });

    vi.stubGlobal("navigator", {
      userAgentData: {
        platform: "Windows",
        getHighEntropyValues: vi.fn().mockRejectedValue(new Error("insecure context"))
      }
    });
    expect(await readClientHints()).toEqual({
      model: null,
      platformVersion: null,
      platform: "Windows"
    });

    vi.stubGlobal("navigator", {});
    expect(await readClientHints()).toEqual({
      model: null,
      platformVersion: null,
      platform: null
    });
  });

  it("measures ping RTT, timestamps, and latest Resource Timing nextHopProtocol", async () => {
    let tick = 100;
    vi.spyOn(performance, "now").mockImplementation(() => {
      const value = tick;
      tick += 24;
      return value;
    });
    vi.spyOn(performance, "timeOrigin", "get").mockReturnValue(1_700_000_000_000);
    const getEntries = vi.spyOn(performance, "getEntriesByName").mockReturnValue([
      { nextHopProtocol: "http/1.1" } as unknown as PerformanceEntry,
      { nextHopProtocol: "h3-29" } as unknown as PerformanceEntry
    ]);

    const fetchImpl = vi.fn().mockResolvedValue({
      ok: true,
      status: 200,
      headers: new Headers(),
      text: async () => JSON.stringify({ serverTime: "2026-11-21T10:00:00.000Z" })
    });

    const result = await timedPing("/api/v1/diagnosis/ping", {
      fetchImpl: fetchImpl as unknown as typeof fetch
    });

    expect(fetchImpl).toHaveBeenCalledWith(
      "/api/v1/diagnosis/ping",
      expect.objectContaining({
        method: "GET",
        credentials: "include",
        cache: "no-store",
        headers: expect.objectContaining({ "X-Hz-Client": "web" })
      })
    );
    expect(getEntries).toHaveBeenCalledWith("http://localhost:3000/api/v1/diagnosis/ping", "resource");
    expect(result).toEqual({
      serverTime: "2026-11-21T10:00:00.000Z",
      serverMs: Date.parse("2026-11-21T10:00:00.000Z"),
      t0: 1_700_000_000_100,
      t1: 1_700_000_000_124,
      rttMs: 24,
      nextHopProtocol: "h3-29"
    });
  });

  it("throws ApiError on failed ping responses and rethrows AbortError", async () => {
    const rateLimitedFetch = vi.fn().mockResolvedValue({
      ok: false,
      status: 429,
      headers: new Headers({ "Retry-After": "12" }),
      text: async () => JSON.stringify({ error: { code: "RATE_LIMITED" } })
    });
    await expect(
      timedPing("/api/v1/diagnosis/ping", { fetchImpl: rateLimitedFetch as unknown as typeof fetch })
    ).rejects.toMatchObject({ name: "ApiError", status: 429, code: "RATE_LIMITED", retryAfter: 12 });

    const abortErr = Object.assign(new Error("aborted"), { name: "AbortError" });
    const abortedFetch = vi.fn().mockRejectedValue(abortErr);
    await expect(
      timedPing("/api/v1/diagnosis/ping", { fetchImpl: abortedFetch as unknown as typeof fetch })
    ).rejects.toBe(abortErr);

    const networkErrFetch = vi.fn().mockRejectedValue(new TypeError("offline"));
    await expect(
      timedPing("/api/v1/diagnosis/ping", { fetchImpl: networkErrFetch as unknown as typeof fetch })
    ).rejects.toBeInstanceOf(ApiError);
  });

  it("joins clean label/value report lines and drops blank items", () => {
    expect(
      buildDiagnosisReport([
        "Connection diagnosis",
        null,
        undefined,
        ["IP address", "203.0.113.7"],
        ["Empty value", "   "],
        ["Protocol", "HTTP/3"],
        "   "
      ])
    ).toBe("Connection diagnosis\nIP address: 203.0.113.7\nProtocol: HTTP/3");
  });
});
