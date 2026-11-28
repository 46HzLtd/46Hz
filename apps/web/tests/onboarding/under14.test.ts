// @vitest-environment jsdom
// The remembered "under 14" answer (compliance P10): kept on the device for a day, in a cookie the browser never
// attaches to an API call.
import { afterEach, describe, expect, it } from "vitest";
import {
  UNDER14_COOKIE,
  UNDER14_COOKIE_PATH,
  UNDER14_HOLD_HOURS,
  parseUnder14Hold,
  readUnder14Hold,
  startUnder14Hold,
  under14Cookie
} from "@/lib/under14";

const HOUR = 60 * 60 * 1000;
const NOW = Date.UTC(2026, 10, 16, 1, 0, 0);

function goTo(path: string) {
  window.history.replaceState(null, "", path);
}

afterEach(() => {
  goTo("/onboarding");
  document.cookie = `${UNDER14_COOKIE}=; Path=${UNDER14_COOKIE_PATH}; Max-Age=0`;
  goTo("/");
});

describe("under-14 hold", () => {
  it("is remembered for 24 hours, like the native clients", () => {
    expect(UNDER14_HOLD_HOURS).toBe(24);
  });

  it("writes a cookie that holds only the time the question opens again, limited to the onboarding page", () => {
    const until = NOW + 24 * HOUR;
    expect(under14Cookie(until, NOW, false)).toBe(`46hz_under14=${until}; Path=/onboarding; Max-Age=86400; SameSite=Lax`);
    expect(under14Cookie(until, NOW, true)).toBe(`46hz_under14=${until}; Path=/onboarding; Max-Age=86400; SameSite=Lax; Secure`);
    // A hold that is partly used up lives only for what is left of it.
    expect(under14Cookie(until, NOW + 23 * HOUR, false)).toContain("Max-Age=3600;");
    expect(under14Cookie(NOW - 1, NOW, false)).toContain("Max-Age=0;");
  });

  it("reads nothing from a missing, malformed or passed value", () => {
    for (const raw of [null, undefined, "", "1", "abc", "-5", "1.5", "1e30", "99999999999999999", String(NOW), String(NOW - 1)]) {
      expect(parseUnder14Hold(raw, NOW), String(raw)).toBeNull();
    }
  });

  it("reads a time ahead, and never holds a device longer than one hold", () => {
    expect(parseUnder14Hold(String(NOW + 1), NOW)).toBe(NOW + 1);
    expect(parseUnder14Hold(String(NOW + 24 * HOUR), NOW)).toBe(NOW + 24 * HOUR);
    // The clock was set back, or the value was edited: cut down to 24 hours from now.
    expect(parseUnder14Hold(String(NOW + 400 * HOUR), NOW)).toBe(NOW + 24 * HOUR);
  });

  it("remembers the answer on the onboarding page and opens the question again after 24 hours", () => {
    goTo("/onboarding");
    expect(readUnder14Hold()).toBeNull();
    const before = Date.now();
    const until = startUnder14Hold();
    expect(until).toBeGreaterThanOrEqual(before + 24 * HOUR);
    expect(readUnder14Hold()).toBe(until);
    // The static export serves the page with a trailing slash.
    goTo("/onboarding/");
    expect(readUnder14Hold()).toBe(until);
    // The same stored value reads as nothing once its time has passed.
    expect(readUnder14Hold(until)).toBeNull();
    expect(readUnder14Hold(until - 1)).toBe(until);
  });

  it("is not visible to (so not sent with) any other path, the API included", () => {
    goTo("/onboarding");
    startUnder14Hold();
    expect(document.cookie).toContain(UNDER14_COOKIE);
    for (const path of ["/", "/write", "/settings/records", "/api/v1/session/onboard", "/api/v1/session/me", "/onboardingx"]) {
      goTo(path);
      expect(document.cookie, path).not.toContain(UNDER14_COOKIE);
      expect(readUnder14Hold(), path).toBeNull();
    }
  });

  it("starts from the given time", () => {
    goTo("/onboarding");
    expect(startUnder14Hold(NOW)).toBe(NOW + 24 * HOUR);
  });
});
