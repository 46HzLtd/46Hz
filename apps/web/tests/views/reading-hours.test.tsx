// @vitest-environment jsdom
// When staff read letters and replies, as the operator states it: said to whoever is about to send, has just sent or
// waits, in the reader's own language and clock, with the way to the helplines while nobody reads.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const where = vi.hoisted(() => ({ zone: "Asia/Seoul", query: "id=l1" }));
vi.mock("@/lib/dates", async (original) => ({ ...(await original<typeof import("@/lib/dates")>()), browserTimeZone: () => where.zone }));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(where.query),
  usePathname: () => window.location.pathname
}));
vi.mock("@/lib/api/endpoints", () => ({
  cancelLetterDraft: vi.fn(),
  confirmLetter: vi.fn(),
  getInbox: vi.fn(),
  getLetter: vi.fn(),
  getLetterDraft: vi.fn(),
  getPublicConfig: vi.fn()
}));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: vi.fn() }));
const session = {
  status: "ready",
  me: null,
  user: { id: "u1", suspended: false },
  staffRole: null,
  isSysAdmin: false,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { InboxView } from "@/components/views/InboxView";
import { LetterDetailView } from "@/components/views/LetterDetailView";
import { WriteReviewView } from "@/components/views/WriteReviewView";
import { getInbox, getLetter, getLetterDraft, getPublicConfig } from "@/lib/api/endpoints";
import type { ConfigReadingHours, InboxResponse, LetterDetailResponse, LetterDraft, PublicConfig } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, createTranslator, locales } from "@/lib/i18n";
import { readingHoursText, readingIsClosed } from "@/lib/reading-hours";

const HOURS: ConfigReadingHours = { days: [1, 2, 3, 4, 5], start: "09:00", end: "18:00", timeZone: "Asia/Seoul" };
/** Monday, 28 December 2026, at this time in Seoul. */
const monday = (time: string) => new Date(`2026-12-28T${time}:00+09:00`);
const say = (hours: Partial<ConfigReadingHours> = {}, locale: (typeof locales)[number] = "ko_KR") =>
  readingHoursText({ ...HOURS, ...hours }, locale, createTranslator(locale), monday("10:00"));

const DRAFT: LetterDraft = {
  createdAt: "2026-12-28T00:00:00Z",
  desiredReplyType: "COMFORT",
  emotionTags: [],
  id: "l1",
  language: "ko_KR",
  maxReplies: 7,
  processedText: "A letter that is long enough to be confirmed.",
  rawText: "A letter that is long enough to be confirmed.",
  riskLevel: "NORMAL",
  safetyRouted: false,
  situationTags: [],
  status: "DRAFT"
};

const LETTER = {
  comments: [],
  createdAt: "2026-12-28T00:00:00Z",
  desiredReplyType: "COMFORT",
  emotionTags: [],
  id: "l1",
  isAuthor: true,
  language: "ko_KR",
  masked: false,
  maxReplies: 7,
  processedText: "My library moved.",
  replies: [],
  resonance: { canExpand: false, current: 0, defaultMaxReplies: 7, expanded: false, expandedMaxReplies: 15, fulfilled: false, max: 7, nodeLabels: ["7.8Hz"] },
  riskLevel: "NORMAL",
  situationTags: [],
  status: "APPROVED"
} as unknown as LetterDetailResponse;

let root: Root;
let container: HTMLDivElement;
const line = () => container.querySelector('[data-testid="reading-hours"]');

async function render(node: React.ReactNode, readingHours: ConfigReadingHours | null = HOURS) {
  vi.mocked(getPublicConfig).mockResolvedValue({ delivery: { deliveryDelaySeconds: 0, readingHours } } as unknown as PublicConfig);
  await act(async () =>
    root.render(
      <ConfigProvider>
        <I18nProvider locale="ko_KR">{node}</I18nProvider>
      </ConfigProvider>
    )
  );
  for (let turn = 0; turn < 3; turn++) await act(async () => void (await Promise.resolve()));
}

beforeEach(() => {
  where.zone = "Asia/Seoul";
  where.query = "id=l1";
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(monday("10:00"));
  vi.mocked(getLetterDraft).mockResolvedValue(DRAFT);
  vi.mocked(getInbox).mockResolvedValue({ letters: [], receivedReplies: [], sentReplies: [] } as unknown as InboxResponse);
});
afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("the sentence", () => {
  it("names the days and times the way each language does", () => {
    expect(say()).toBe("운영진은 평일 오전 9:00부터 오후 6:00까지 편지와 답장을 읽어요.");
    expect(say({ days: [7, 6, 5, 4, 3, 2, 1] })).toContain("운영진은 매일 오전 9:00부터");
    expect(say({ days: [5, 1, 3], start: "09:30" })).toContain("월요일, 수요일, 금요일 오전 9:30부터");
    // Browsers put a narrow space before AM and PM.
    expect(say({}, "en_US").replace(/\u202f/g, " ")).toBe("Staff read letters and replies on weekdays from 9:00 AM to 6:00 PM.");
    expect(say({ days: [6, 7] }, "en_US")).toContain("on Saturday, Sunday from");
    expect(say({ days: [1, 6] }, "zh_CN")).toBe("工作人员星期一、星期六 9:00 至 18:00 阅读信件和回信。");
    for (const locale of locales) expect(say({}, locale), locale).not.toMatch(/\{\w+\}/);
  });

  it("names the time zone only to someone whose own clock shows another time", () => {
    where.zone = "Asia/Tokyo";
    expect(say(), "Tokyo has Seoul's time").not.toContain("(");
    where.zone = "America/New_York";
    expect(say()).toMatch(/오후 6:00까지\(.*(한국|대한민국|GMT\+9).*\) 편지와/);
  });

  it("knows when nobody reads, by the clock where they are read", () => {
    for (const [at, closed] of [
      [monday("08:59"), true],
      [monday("09:00"), false],
      [monday("17:59"), false],
      [monday("18:00"), true],
      // Sunday in Seoul, still Saturday in New York.
      [new Date("2026-12-27T10:00:00+09:00"), true]
    ] as const) {
      for (const zone of ["Asia/Seoul", "America/New_York"]) {
        where.zone = zone;
        expect(readingIsClosed(HOURS, at), `${at.toISOString()} ${zone}`).toBe(closed);
      }
    }
    // A zone the browser does not know claims nothing.
    expect(readingIsClosed({ ...HOURS, timeZone: "Mars/Olympus" }, monday("23:00"))).toBe(false);
  });
});

describe("where it stands", () => {
  it("is said before a letter is sent, and points to the helplines at night", async () => {
    await render(<WriteReviewView />);
    expect(line()?.textContent).toBe("운영진은 평일 오전 9:00부터 오후 6:00까지 편지와 답장을 읽어요.");
    expect(line()?.querySelector("a")).toBeNull();

    act(() => root.unmount());
    root = createRoot(container);
    vi.setSystemTime(monday("23:30"));
    await render(<WriteReviewView />);
    expect(line()?.textContent).toContain("지금은 쉬는 시간이에요.");
    expect(line()?.querySelector("a")?.getAttribute("href")).toBe("/support-resources");
  });

  it("says nothing without reading hours, nor to someone who is led to the helplines at once", async () => {
    await render(<WriteReviewView />, null);
    expect(line()).toBeNull();
    act(() => root.unmount());
    root = createRoot(container);
    vi.mocked(getLetterDraft).mockResolvedValue({ ...DRAFT, riskLevel: "HIGH", safetyRouted: true });
    await render(<WriteReviewView />);
    expect(container.querySelector('[data-testid="review-safety-notice"]')).not.toBeNull();
    expect(line()).toBeNull();
  });

  it("is said once more when a letter or a reply has been sent, and with no other banner", async () => {
    for (const [query, shown] of [
      ["submitted=1", true],
      ["replySubmitted=1", true],
      ["deleted=1", false],
      ["", false]
    ] as const) {
      where.query = query;
      await render(<InboxView key={query} />);
      expect(line() !== null, query).toBe(shown);
      if (shown) expect(line()?.closest('[role="status"]'), query).not.toBeNull();
    }
  });

  it("is said to the writer of a letter that waits, with one way to EXIT on the screen", async () => {
    window.history.replaceState(null, "", "/letters/l1");
    vi.setSystemTime(monday("23:30"));
    for (const [letter, own] of [
      [{ ...LETTER }, true],
      [{ ...LETTER, masked: true, status: "PENDING" }, true],
      [{ ...LETTER, isAuthor: false }, false]
    ] as const) {
      vi.mocked(getLetter).mockResolvedValue(letter);
      await render(<LetterDetailView key={`${letter.status} ${own}`} />);
      expect(line() !== null, letter.status).toBe(own);
      if (own) expect(container.querySelectorAll('a[href="/support-resources"]'), letter.status).toHaveLength(1);
    }
    window.history.replaceState(null, "", "/");
  });
});
