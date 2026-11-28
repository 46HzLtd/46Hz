// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/diagnosis"
}));
vi.mock("@/lib/api/endpoints", () => ({
  getDiagnosis: vi.fn(),
  getMyRecords: vi.fn(),
  getPublicConfig: vi.fn(),
  updatePreferences: vi.fn(() => Promise.resolve({}))
}));

const USER = {
  ageRange: "ADULT" as const,
  anonymousHandle: "Letter ABCDE",
  createdAt: "2026-11-01T00:00:00Z",
  hasMigrationCode: true,
  id: "u1",
  language: "en_US",
  preferredReplyType: "COMFORT" as const,
  suspended: false,
  suspendedAt: null as string | null,
  themePreference: "system",
  trustScore: 50
};

const session = {
  status: "ready" as const,
  me: null,
  user: null as typeof USER | null,
  staffRole: null as string | null,
  staff: null,
  staffCapabilities: null,
  isSysAdmin: false,
  localeOptions: [
    { value: "ko_KR", label: "한국어" },
    { value: "en_US", label: "English" },
    { value: "zh_CN", label: "简体中文" }
  ],
  error: null as unknown,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));
vi.mock("@/lib/events/provider", () => ({ useEventStreamState: () => "open" as const }));

import { DiagnosisView } from "@/components/views/DiagnosisView";
import { ApiError } from "@/lib/api/client";
import { getDiagnosis, getMyRecords, getPublicConfig } from "@/lib/api/endpoints";
import type { DiagnosisResponse, MyRecordsResponse, PublicConfig } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";
import { formatDate, formatDateWithYear } from "@/lib/utils";

class FakeEventSource {
  readyState = 1;
  onopen: ((event: Event) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  listeners = new Map<string, Set<(event: MessageEvent) => void>>();
  constructor(readonly url: string) {
    queueMicrotask(() => {
      for (const listener of this.listeners.get("diagnosis") ?? []) {
        listener(new MessageEvent("diagnosis", { data: JSON.stringify({ at: "2026-11-21T10:00:00Z", sequence: 1 }) }));
      }
    });
  }
  addEventListener(name: string, listener: (event: MessageEvent) => void) {
    if (!this.listeners.has(name)) this.listeners.set(name, new Set());
    this.listeners.get(name)?.add(listener);
  }
  removeEventListener(name: string, listener: (event: MessageEvent) => void) {
    this.listeners.get(name)?.delete(listener);
  }
  close() {
    this.readyState = 2;
  }
}

function diagnosisFixture(overrides: Partial<DiagnosisResponse> = {}): DiagnosisResponse {
  return {
    serverTime: "2026-11-21T10:00:00.000Z",
    origin: {
      ip: "203.0.113.42",
      port: 54321,
      ipFamily: "IPV4",
      viaProxy: true,
      userAgent: "UniqueDiagAgent/9.0",
      reportedDeviceModel: "DiagPhone 46",
      reportedOs: "Android 15",
      serverIp: "198.51.100.10",
      serverPort: 443,
      osFamily: "android",
      asn: 4766,
      asnName: "Korea Telecom",
      client: "web"
    },
    connection: {
      httpVersion: "HTTP/3",
      tlsVersion: "TLS 1.3",
      tlsCipherSuite: "TLS_AES_128_GCM_SHA256",
      tlsGroup: "X25519MLKEM768",
      echAccepted: true,
      secure: true
    },
    seal: {
      keysConfigured: true,
      addressKnown: true
    },
    mailbox: null,
    ...overrides
  };
}

function recordsFixture(): MyRecordsResponse {
  return {
    consentVersion: "2026-11-draft",
    contact: "privacy@46hz.example",
    originRetentionMonths: 3,
    origins: [
      {
        client: "web",
        collectedAt: "2026-11-10T03:00:00Z",
        id: "or-1",
        keepUntil: "2027-02-10T03:00:00Z",
        letterId: "l1",
        osFamily: "android",
        sealed: true,
        targetType: "LETTER",
        tier: "ORDINARY"
      }
    ],
    originsTruncated: false,
    provisions: [],
    sealedCopies: [],
    sensitiveConsentAt: "2026-11-09T02:00:00Z",
    troublingRetentionMonths: 12
  };
}

const PUBLIC_CONFIG = {
  brand: { name: "Zetin", title: "Zetin", tagline: "t", version: "0.3.0", commit: "abcdef1" }
} as unknown as PublicConfig;

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let turn = 0; turn < 25; turn++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

async function render(locale: StandardLocale = "en_US") {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <ConfigProvider>
        <I18nProvider locale={locale}>
          <DiagnosisView />
        </I18nProvider>
      </ConfigProvider>
    );
  });
  await settle();
}

function unmount() {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
}

const text = () => container.textContent ?? "";
const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const UNFILLED = /\{[A-Za-z0-9_]+\}/;

beforeEach(() => {
  session.status = "ready";
  session.user = null;
  session.staffRole = null;
  vi.mocked(getPublicConfig).mockResolvedValue(PUBLIC_CONFIG);
  vi.stubGlobal("EventSource", FakeEventSource);
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValue({
      ok: true,
      status: 200,
      headers: new Headers(),
      text: async () => JSON.stringify({ serverTime: "2026-11-21T10:00:00.000Z" })
    })
  );
});

afterEach(() => {
  unmount();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  localStorage.clear();
  sessionStorage.clear();
});

describe("DiagnosisView", () => {
  it("serves visitors publicly without getMyRecords, redirects, console leaks, or storage writes", async () => {
    const logSpy = vi.spyOn(console, "log").mockImplementation(() => undefined);
    const infoSpy = vi.spyOn(console, "info").mockImplementation(() => undefined);
    const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);

    vi.mocked(getDiagnosis).mockResolvedValue(diagnosisFixture());
    await render("en_US");

    expect(router.replace).not.toHaveBeenCalled();
    expect(getMyRecords).not.toHaveBeenCalled();

    const page = text();
    expect(page).toContain(en("diagnosis.title"));
    expect(page).toContain(en("diagnosis.subtitle"));
    expect(page).toContain(en("diagnosis.onlyYouNote"));
    expect(page).toContain("203.0.113.42");
    expect(page).toContain("54321");
    expect(page).toContain("UniqueDiagAgent/9.0");
    expect(page).toContain("DiagPhone 46");
    expect(page).toContain("Android 15");
    expect(page).toContain("198.51.100.10");
    expect(page).toContain("443");
    // The live network echo stays on /diagnosis (nothing stores it).
    expect(page).toContain(en("diagnosis.asnLabel"));
    expect(page).toContain(en("diagnosis.network", { asnName: "Korea Telecom", asn: "4766" }));
    expect(page).toContain(en("diagnosis.addressFamilyV4"));
    expect(page).toContain(en("diagnosis.viaProxyYes"));
    expect(page).toContain(en("diagnosis.echAccepted"));
    // The key exchange row, and the post-quantum note for an ML-KEM group.
    expect(page).toContain(en("diagnosis.tlsGroup"));
    expect(page).toContain("X25519MLKEM768");
    expect(page).toContain(en("diagnosis.tlsGroupPqNote"));
    expect(page).toContain(en("diagnosis.sealKeysOn"));
    expect(page).toContain(en("diagnosis.sealAddressKnown"));
    // The UDP origin probe is gone: no probe row, no WebRTC check.
    expect(page).not.toMatch(/UDP|WebRTC/);
    expect(page).toContain(en("diagnosis.mailboxNone"));
    expect(page).toContain("0.3.0 (abcdef1)");
    expect(page).not.toMatch(UNFILLED);

    const serializedLogs = JSON.stringify([
      logSpy.mock.calls,
      infoSpy.mock.calls,
      warnSpy.mock.calls,
      errorSpy.mock.calls
    ]);
    for (const secret of ["203.0.113.42", "54321", "UniqueDiagAgent", "DiagPhone", "198.51.100.10"]) {
      expect(serializedLogs).not.toContain(secret);
      expect(window.location.href).not.toContain(secret);
    }
    expect(localStorage.length).toBe(0);
    expect(sessionStorage.length).toBe(0);

    // Every interactive control satisfies KWCAG 2.2 minimum 44px touch target class.
    const controls = Array.from(container.querySelectorAll("button, a[href]"));
    expect(controls.length).toBeGreaterThan(0);
    for (const el of controls) {
      expect(el.className).toContain("min-h-[44px]");
    }
  });

  it("renders signed-in user mailbox sessions, counts, profile, and recent records", async () => {
    session.user = { ...USER };
    vi.mocked(getDiagnosis).mockResolvedValue(
      diagnosisFixture({
        mailbox: {
          counts: { letters: 3, replies: 2, comments: 5 },
          sessions: [
            {
              client: "web",
              createdAt: "2026-11-20T00:00:00Z",
              lastSeenAt: "2026-11-21T09:00:00Z",
              expiresAt: "2027-05-20T00:00:00Z",
              current: true
            }
          ]
        }
      })
    );
    vi.mocked(getMyRecords).mockResolvedValue(recordsFixture());
    await render("en_US");

    expect(getMyRecords).toHaveBeenCalledTimes(1);
    const page = text();
    expect(page).toContain("Letter ABCDE");
    expect(page).toContain(en("age.adult"));
    expect(page).toContain(en("diagnosis.mailboxLocaleTheme", { locale: "English", theme: en("theme.system") }));
    expect(page).toContain(en("diagnosis.countsValue", { letters: "3", replies: "2", comments: "5" }));
    expect(page).toContain(
      en("diagnosis.sessionItem", {
        client: en("records.client.web"),
        expires: formatDate("2027-05-20T00:00:00Z", "en_US")
      })
    );
    expect(page).toContain(en("diagnosis.sessionCurrent"));
    expect(page).toContain(en("diagnosis.mailboxConsentYes"));
    expect(page).toContain(en("records.collectedAt", { date: formatDateWithYear("2026-11-10T03:00:00Z", "en_US") }));
    expect(page).toContain(en("diagnosis.sharedStreamLabel"));
    expect(container.querySelector('a[href="/settings/records"]')?.textContent).toContain(en("diagnosis.mailboxDetailsLink"));
    expect(page).not.toMatch(UNFILLED);
  });

  it("keeps serving suspended users without redirecting", async () => {
    session.user = { ...USER, suspended: true, suspendedAt: "2026-11-14T00:00:00Z" };
    vi.mocked(getDiagnosis).mockResolvedValue(
      diagnosisFixture({
        mailbox: { counts: { letters: 1, replies: 0, comments: 0 }, sessions: [] }
      })
    );
    vi.mocked(getMyRecords).mockResolvedValue(recordsFixture());
    await render("en_US");

    expect(router.replace).not.toHaveBeenCalled();
    expect(getMyRecords).toHaveBeenCalledTimes(1);
    expect(text()).toContain(en("diagnosis.sessionsEmpty"));
  });

  it("shows no mailbox for a staff-only session without a user session", async () => {
    session.user = null;
    session.staffRole = "ADMIN";
    vi.mocked(getDiagnosis).mockResolvedValue(diagnosisFixture());
    await render("en_US");

    expect(getMyRecords).not.toHaveBeenCalled();
    expect(text()).toContain(en("diagnosis.mailboxNone"));
    expect(text()).not.toContain(en("diagnosis.sharedStreamLabel"));
  });

  it("handles 404 from an older server gracefully while still running browser checks", async () => {
    vi.mocked(getDiagnosis).mockRejectedValue(new ApiError(404, "NOT_FOUND"));
    await render("en_US");

    const page = text();
    expect(page).toContain(en("diagnosis.notAvailable"));
    expect(container.querySelector('[role="alert"]')).toBeNull();
    // Browser-side latency & stream checks still ran and rendered.
    expect(page).toContain("4 samples");
    expect(page).toContain("Connected (first event in");
  });

  it("renders diagnosis.notReported for null fields and neutral labels for unknown enums", async () => {
    session.user = { ...USER, ageRange: "ELDER" as unknown as "ADULT" };
    vi.mocked(getDiagnosis).mockResolvedValue({
      serverTime: "2026-11-21T10:00:00.000Z",
      origin: {
        ip: null,
        port: null,
        ipFamily: "IPV9",
        viaProxy: false,
        userAgent: null,
        reportedDeviceModel: null,
        reportedOs: null,
        serverIp: null,
        serverPort: null,
        osFamily: "harmonyos" as unknown as "other",
        asn: null,
        asnName: null,
        client: "smartwatch"
      },
      connection: {
        httpVersion: null,
        tlsVersion: null,
        tlsCipherSuite: null,
        echAccepted: null,
        secure: null
      },
      seal: { keysConfigured: false, addressKnown: false },
      mailbox: {
        counts: { letters: 0, replies: 0, comments: 0 },
        sessions: [
          {
            client: "smartwatch",
            createdAt: "2026-11-21T00:00:00Z",
            lastSeenAt: "2026-11-21T00:00:00Z",
            expiresAt: "2027-05-21T00:00:00Z",
            current: false
          }
        ]
      }
    });
    vi.mocked(getMyRecords).mockResolvedValue(recordsFixture());
    await render("en_US");

    const page = text();
    expect(page).toContain(en("diagnosis.notReported"));
    // No key exchange from the server: the row says not reported and there is no post-quantum note.
    expect(page).toContain(en("diagnosis.tlsGroup"));
    expect(page).not.toContain(en("diagnosis.tlsGroupPqNote"));
    expect(page).toContain(en("diagnosis.viaProxyNo"));
    expect(page).toContain(en("diagnosis.sealKeysOff"));
    expect(page).toContain(en("records.clientUnknown"));
    expect(page).toContain(en("records.osFamily.other"));
    expect(page).toContain(en("diagnosis.networkUnknown"));
    expect(page).toContain(en("age.unknown"));
    expect(page).not.toContain("IPV9");
    expect(page).not.toContain("harmonyos");
    expect(page).not.toContain("smartwatch");
    expect(page).not.toContain("ELDER");
  });

  it("shows a classic key exchange without the post-quantum note", async () => {
    vi.mocked(getDiagnosis).mockResolvedValue(
      diagnosisFixture({
        connection: {
          httpVersion: "HTTP/2",
          tlsVersion: "TLS 1.3",
          tlsCipherSuite: "TLS_AES_256_GCM_SHA384",
          tlsGroup: "X25519",
          echAccepted: false,
          secure: true
        }
      })
    );
    await render("en_US");

    const page = text();
    expect(page).toContain(en("diagnosis.tlsGroup"));
    expect(page).toContain("X25519");
    expect(page).not.toContain(en("diagnosis.tlsGroupPqNote"));
    unmount();

    // nginx names a group OpenSSL does not know by its codepoint: 0x11ec is X25519MLKEM768, so the note shows.
    vi.mocked(getDiagnosis).mockResolvedValue(
      diagnosisFixture({
        connection: {
          httpVersion: "HTTP/2",
          tlsVersion: "TLS 1.3",
          tlsCipherSuite: "TLS_AES_256_GCM_SHA384",
          tlsGroup: "0x11ec",
          echAccepted: false,
          secure: true
        }
      })
    );
    await render("en_US");
    expect(text()).toContain("0x11ec");
    expect(text()).toContain(en("diagnosis.tlsGroupPqNote"));
    unmount();

    // Every locale has the row and the note for a hybrid post-quantum group.
    vi.mocked(getDiagnosis).mockResolvedValue(
      diagnosisFixture({
        connection: {
          httpVersion: "HTTP/3",
          tlsVersion: "TLS 1.3",
          tlsCipherSuite: "TLS_AES_128_GCM_SHA256",
          tlsGroup: "SecP256r1MLKEM768",
          echAccepted: null,
          secure: true
        }
      })
    );
    for (const locale of locales) {
      await render(locale);
      expect(text(), locale).toContain(translate(locale, "diagnosis.tlsGroup"));
      expect(text(), locale).toContain("SecP256r1MLKEM768");
      expect(text(), locale).toContain(translate(locale, "diagnosis.tlsGroupPqNote"));
      unmount();
    }
  });

  it("announces RATE_LIMITED via role=alert on 429", async () => {
    vi.mocked(getDiagnosis).mockRejectedValue(new ApiError(429, "RATE_LIMITED"));
    await render("en_US");

    const alert = container.querySelector('[role="alert"]');
    expect(alert?.textContent).toContain(en("error.RATE_LIMITED"));
  });

  it("supports Re-run, Copy report with its own status line, and all locales with no unfilled placeholders", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });

    vi.mocked(getDiagnosis).mockResolvedValue(diagnosisFixture());
    await render("en_US");
    expect(getDiagnosis).toHaveBeenCalledTimes(1);

    const copyBtn = Array.from(container.querySelectorAll("button")).find((btn) =>
      btn.textContent?.includes(en("diagnosis.copyReport"))
    );
    expect(copyBtn).toBeDefined();
    await act(async () => copyBtn?.click());
    await settle();
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText.mock.calls[0][0]).toContain("203.0.113.42");
    expect(writeText.mock.calls[0][0]).toContain(`: X25519MLKEM768`);
    // The copy button says "Copied" in its own status line, outside the button; the view does not say it a second time.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 80));
    });
    const copyStatus = copyBtn?.parentElement?.querySelector('[role="status"]');
    expect(copyBtn?.contains(copyStatus as Node)).toBe(false);
    expect(copyStatus?.textContent).toContain(en("common.copied"));
    expect(copyBtn?.textContent).toContain(en("diagnosis.copyReport"));
    const viewStatus = container.querySelector('[role="status"][aria-live="polite"]');
    expect(viewStatus?.textContent ?? "").not.toContain(en("common.copied"));

    const rerunBtn = Array.from(container.querySelectorAll("button")).find((btn) =>
      btn.textContent?.includes(en("diagnosis.rerun"))
    );
    expect(rerunBtn).toBeDefined();
    await act(async () => rerunBtn?.click());
    await settle();
    expect(getDiagnosis).toHaveBeenCalledTimes(2);
    unmount();

    for (const locale of locales) {
      await render(locale);
      expect(text(), locale).toContain(translate(locale, "diagnosis.title"));
      expect(text(), locale).not.toMatch(UNFILLED);
      unmount();
    }
  });
});
