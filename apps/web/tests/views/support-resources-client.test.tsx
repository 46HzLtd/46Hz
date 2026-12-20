// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { SupportResourcesClient } from "@/components/support-resources-client";
import type { SupportResourceDto } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";
import { CRISIS_HOTLINES } from "@/lib/resources/hotlines";

let root: Root | undefined;
let container: HTMLDivElement;

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.useRealTimers();
});

const RESOURCES = [
  { id: "r1", title: "Seoul line", description: "Night counseling", region: "KR", phone: "1393", url: null },
  { id: "r2", title: "Beijing line", description: "Hotline", region: "CN", phone: "12355", url: null }
] as unknown as SupportResourceDto[];

async function render() {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <I18nProvider locale="en_US">
        <SupportResourcesClient resources={RESOURCES} hotlines={[...CRISIS_HOTLINES]} enableChinaSupportInfo />
      </I18nProvider>
    );
  });
}

const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);

describe("SupportResourcesClient", () => {
  it("offers the region filter as radio buttons in a named group, inside a search landmark", async () => {
    await render();
    const search = container.querySelector("search") as HTMLElement;
    expect(search).not.toBeNull();
    const fieldset = search.querySelector("fieldset") as HTMLFieldSetElement;
    expect(fieldset.querySelector("legend")?.textContent).toContain(en("resources.filterRegionLabel"));
    const radios = Array.from(fieldset.querySelectorAll<HTMLInputElement>('input[type="radio"]'));
    expect(radios.map((radio) => radio.value)).toEqual(["ALL", "KR", "CN"]);
    expect(radios.map((radio) => radio.labels?.[0]?.textContent)).toEqual([
      en("resources.filterAll"),
      en("resources.filterKR"),
      en("resources.filterCN")
    ]);
    expect(radios[0].checked).toBe(true);
    // Every chip keeps the 44 px target.
    for (const radio of radios) expect(radio.labels?.[0]?.className).toContain("min-h-[44px]");

    // The search field has a visible label, not just a placeholder.
    const input = search.querySelector('input[type="search"]') as HTMLInputElement;
    expect(input.labels?.[0]?.textContent).toBe(en("resources.searchLabel"));
    expect(input.hasAttribute("aria-label")).toBe(false);
  });

  it("announces the result count once, after the search settles, and never clips a hotline description", async () => {
    vi.useFakeTimers();
    await render();
    const status = container.querySelector('[role="status"]') as HTMLElement;
    expect(status.textContent).toBe("");
    // The visible count is not a live region.
    const visible = Array.from(container.querySelectorAll("p")).find(
      (p) => p.textContent === en("resources.showingCount", { count: "2" })
    );
    expect(visible?.hasAttribute("aria-live")).toBe(false);

    const kr = container.querySelector('input[type="radio"][value="KR"]') as HTMLInputElement;
    await act(async () => kr.click());
    expect(kr.checked).toBe(true);
    expect(status.textContent).toBe("");
    await act(async () => {
      vi.advanceTimersByTime(500);
    });
    expect(status.textContent).toBe(en("resources.showingCount", { count: "1" }));

    for (const p of Array.from(container.querySelectorAll("article p"))) {
      expect(p.className).not.toContain("line-clamp");
    }
  });

  it("omits the 24/7 subtitle, centers the emergency heading beside the EXIT icon, and keeps hotline call buttons concise", async () => {
    await render();
    expect(container.textContent).not.toContain(en("resources.emergency247Badge"));

    const heading = container.querySelector("#emergency-hotlines-title") as HTMLElement;
    expect(heading).not.toBeNull();
    expect(heading.textContent).toBe(en("resources.emergencyBannerTitle"));
    // Heading sits directly in the vertically centered flex row alongside the EXIT icon box.
    expect(heading.parentElement?.className).toContain("items-center");
    expect(heading.parentElement?.querySelector("svg")).not.toBeNull();

    const hotlineLinks = Array.from(container.querySelectorAll<HTMLAnchorElement>('section[aria-labelledby="emergency-hotlines-title"] a[href^="tel:"]'));
    expect(hotlineLinks.length).toBeGreaterThan(0);
    for (const link of hotlineLinks) {
      expect(link.textContent).toContain(en("resources.callAction"));
      expect(link.textContent).not.toContain(en("resources.callDirectly"));
      // WCAG 2.5.3 Label in Name: accessible name contains the visible action text.
      expect(link.getAttribute("aria-label")).toContain(en("resources.callAction"));
    }
  });

  it("runs the interactive 4-5-4 breathing guide through inhale, hold, exhale and completion with a semantic progress ring", async () => {
    vi.useFakeTimers();
    let now = 1_000;
    const perfSpy = vi.spyOn(performance, "now").mockImplementation(() => now);
    const rafCallbacks = new Map<number, FrameRequestCallback>();
    let nextRafId = 1;
    const rafSpy = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      const id = nextRafId++;
      rafCallbacks.set(id, cb);
      return id;
    });
    const cancelSpy = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => {
      rafCallbacks.delete(id);
    });
    const stepTo = async (elapsedMs: number) => {
      now = 1_000 + elapsedMs;
      const pending = Array.from(rafCallbacks.values());
      rafCallbacks.clear();
      await act(async () => {
        for (const cb of pending) cb(now);
      });
    };

    try {
      await render();
      // Closed by default (does not auto-start on page load).
      expect(container.querySelector('[data-testid="breathing-guide"]')).toBeNull();

      const toggle = Array.from(container.querySelectorAll("button")).find((b) =>
        b.textContent?.includes(en("resources.exitBreathStart"))
      ) as HTMLButtonElement;
      expect(toggle.getAttribute("aria-expanded")).toBe("false");
      expect(toggle.hasAttribute("aria-pressed")).toBe(false);

      await act(async () => toggle.click());
      expect(toggle.getAttribute("aria-expanded")).toBe("true");
      expect(toggle.textContent).toContain(en("resources.exitBreathStop"));

      const guide = () => container.querySelector('[data-testid="breathing-guide"]') as HTMLElement;
      const progress = () => guide().querySelector("progress") as HTMLProgressElement;
      expect(guide().dataset.phase).toBe("inhale");
      expect(progress().getAttribute("aria-label")).toBe(en("resources.breathingRingAria"));
      expect(guide().querySelector('[data-testid="breathing-phase-label"]')?.textContent).toBe(en("resources.breathInhale"));
      expect(guide().querySelector('[data-testid="breathing-countdown"]')?.textContent).toBe(en("resources.breathSecondsLeft", { seconds: "4" }));
      expect(guide().querySelector('[data-testid="breathing-cycle-label"]')?.textContent).toBe(en("resources.breathCycle", { current: "1", total: "4" }));

      // 4s -> hold (5s remaining)
      await stepTo(4_000);
      expect(guide().dataset.phase).toBe("hold");
      expect(guide().querySelector('[data-testid="breathing-phase-label"]')?.textContent).toBe(en("resources.breathHold"));
      expect(guide().querySelector('[data-testid="breathing-countdown"]')?.textContent).toBe(en("resources.breathSecondsLeft", { seconds: "5" }));

      // 9s -> exhale (4s remaining)
      await stepTo(9_000);
      expect(guide().dataset.phase).toBe("exhale");
      expect(guide().querySelector('[data-testid="breathing-phase-label"]')?.textContent).toBe(en("resources.breathExhale"));
      expect(guide().querySelector('[data-testid="breathing-countdown"]')?.textContent).toBe(en("resources.breathSecondsLeft", { seconds: "4" }));

      // 52s (4 cycles × 13s) -> complete
      await stepTo(52_000);
      expect(guide().dataset.phase).toBe("complete");
      expect(progress().value).toBe(100);
      expect(guide().querySelector('[data-testid="breathing-phase-label"]')?.textContent).toBe(en("resources.breathComplete"));

      // Closing stops and removes the guide.
      await act(async () => toggle.click());
      expect(container.querySelector('[data-testid="breathing-guide"]')).toBeNull();
    } finally {
      perfSpy.mockRestore();
      rafSpy.mockRestore();
      cancelSpy.mockRestore();
    }
  });

  it("supports WCAG 2.2.2 pause/resume without timer drift and keeps breath sound opt-in (muted by default)", async () => {
    vi.useFakeTimers();
    let now = 2_000;
    const perfSpy = vi.spyOn(performance, "now").mockImplementation(() => now);
    const rafCallbacks = new Map<number, FrameRequestCallback>();
    let nextRafId = 1;
    const rafSpy = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      const id = nextRafId++;
      rafCallbacks.set(id, cb);
      return id;
    });
    const cancelSpy = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => {
      rafCallbacks.delete(id);
    });
    const advanceFrameBy = async (deltaMs: number) => {
      now += deltaMs;
      const pending = Array.from(rafCallbacks.values());
      rafCallbacks.clear();
      await act(async () => {
        for (const cb of pending) cb(now);
      });
    };

    try {
      await render();
      const toggle = Array.from(container.querySelectorAll("button")).find((b) =>
        b.textContent?.includes(en("resources.exitBreathStart"))
      ) as HTMLButtonElement;
      await act(async () => toggle.click());

      const guide = () => container.querySelector('[data-testid="breathing-guide"]') as HTMLElement;
      const pauseBtn = () => guide().querySelector('[data-testid="breathing-pause-toggle"]') as HTMLButtonElement;
      const soundBtn = () => guide().querySelector('[data-testid="breathing-sound-toggle"]') as HTMLButtonElement;

      // Sound starts muted; neither label-swapping button carries aria-pressed.
      expect(soundBtn().dataset.active).toBe("false");
      expect(soundBtn().textContent).toContain(en("resources.breathSoundOn"));
      expect(soundBtn().hasAttribute("aria-pressed")).toBe(false);
      expect(pauseBtn().hasAttribute("aria-pressed")).toBe(false);

      // Move 2s into inhale, then pause.
      await advanceFrameBy(2_000);
      expect(guide().dataset.phase).toBe("inhale");
      expect(guide().querySelector('[data-testid="breathing-countdown"]')?.textContent).toBe(
        en("resources.breathSecondsLeft", { seconds: "2" })
      );

      await act(async () => pauseBtn().click());
      expect(guide().dataset.paused).toBe("true");
      expect(pauseBtn().textContent).toContain(en("resources.breathResume"));
      expect(guide().querySelector('[data-testid="breathing-phase-label"]')?.textContent).toBe(
        en("resources.breathPaused")
      );

      // Wall-clock time passes while paused; no active frame advances elapsed breathing time.
      now += 15_000;
      await advanceFrameBy(0);
      expect(guide().dataset.phase).toBe("inhale");

      // Resume continues seamlessly from 2s (another 2s reaches hold at 4s).
      await act(async () => pauseBtn().click());
      expect(guide().dataset.paused).toBe("false");
      await advanceFrameBy(2_000);
      expect(guide().dataset.phase).toBe("hold");

      // Sound button toggles cleanly without throwing even when AudioContext is absent in jsdom.
      await act(async () => soundBtn().click());
      expect(soundBtn().dataset.active).toBe("true");
      expect(soundBtn().textContent).toContain(en("resources.breathSoundOff"));
      await act(async () => soundBtn().click());
      expect(soundBtn().dataset.active).toBe("false");
    } finally {
      perfSpy.mockRestore();
      rafSpy.mockRestore();
      cancelSpy.mockRestore();
    }
  });
});
