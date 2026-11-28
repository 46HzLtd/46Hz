// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import type { LeaseUpdated } from "@/lib/api/types.gen";

// Capture the SSE subscription so the test can emit `lease.updated` events.
const handlers = new Map<string, (payload: unknown) => void>();
vi.mock("@/lib/events/provider", () => ({
  useHzEvent: (name: string, handler: (payload: unknown) => void) => {
    handlers.set(name, handler);
  }
}));

import { LeaseStatus } from "@/components/lease-status";
import { I18nProvider } from "@/lib/i18n";

const LETTER = "letter-1";
const EXPIRES = "2026-11-04T10:15:00Z";

let container: HTMLDivElement;
let root: Root;
let clock = 0;
const now = () => clock;

async function advance(seconds: number) {
  await act(async () => {
    for (let i = 0; i < seconds; i++) {
      clock += 1000;
      vi.advanceTimersByTime(1000);
    }
  });
}

const timerText = () => container.querySelector('[role="timer"]')?.textContent ?? "";
const statusText = () => container.querySelector('[role="status"]')?.textContent ?? "";

async function renderLease(remainingSeconds: number, onEnded = vi.fn()) {
  const lease = { remainingSeconds, leaseExpiresAt: EXPIRES, leaseDurationMinutes: 15 };
  await act(async () => {
    root.render(
      <I18nProvider locale="en_US">
        <LeaseStatus letterId={LETTER} lease={lease} onEnded={onEnded} now={now} />
      </I18nProvider>
    );
  });
  return onEnded;
}

beforeEach(() => {
  vi.useFakeTimers();
  clock = 0;
  handlers.clear();
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
});

describe("LeaseStatus countdown", () => {
  it("anchors the deadline on remainingSeconds and renders mm:ss in a silent timer", async () => {
    await renderLease(6 * 60 + 2);
    const timer = container.querySelector('[role="timer"]');
    expect(timer?.getAttribute("aria-live")).toBe("off");
    expect(timerText()).toBe("06:02 remaining");
    expect(container.textContent).toContain("Held for you: 15 min");
    await advance(3);
    expect(timerText()).toBe("05:59 remaining");
  });

  it("announces politely at 5 minutes and 1 minute, then ends at 0", async () => {
    const onEnded = await renderLease(5 * 60 + 2);
    expect(statusText()).toBe("");
    await advance(2);
    expect(statusText()).toBe("5 min left in your reply window.");
    expect(container.querySelector('[role="status"]')?.getAttribute("aria-live")).toBe("polite");
    await advance(4 * 60);
    expect(statusText()).toBe("1 min left in your reply window.");
    expect(onEnded).not.toHaveBeenCalled();
    await advance(60);
    expect(timerText()).toBe("00:00 remaining");
    expect(onEnded).toHaveBeenCalledTimes(1);
    expect(onEnded).toHaveBeenCalledWith("timeout");
    await advance(5);
    expect(onEnded).toHaveBeenCalledTimes(1);
  });

  it("ends the lease on lease.updated for this letter with mine and status != OFFERED", async () => {
    const onEnded = await renderLease(10 * 60);
    const emit = handlers.get("lease.updated");
    expect(emit).toBeTypeOf("function");
    const other: LeaseUpdated = { letterId: LETTER, mine: false, status: "EXPIRED", expiresAt: null };
    await act(async () => emit?.(other));
    expect(onEnded).not.toHaveBeenCalled();
    const elsewhere: LeaseUpdated = { letterId: "other", mine: true, status: "EXPIRED", expiresAt: null };
    await act(async () => emit?.(elsewhere));
    expect(onEnded).not.toHaveBeenCalled();
    const mine: LeaseUpdated = { letterId: LETTER, mine: true, status: "SKIPPED", expiresAt: null };
    await act(async () => emit?.(mine));
    expect(onEnded).toHaveBeenCalledWith("event");
  });

  it("extends the deadline when the own lease is renewed from another tab", async () => {
    await renderLease(60);
    const emit = handlers.get("lease.updated");
    const renewed: LeaseUpdated = {
      letterId: LETTER,
      mine: true,
      status: "OFFERED",
      expiresAt: "2026-11-04T10:25:00Z"
    };
    await act(async () => emit?.(renewed));
    await advance(1);
    expect(timerText()).toBe("10:59 remaining");
  });
});
