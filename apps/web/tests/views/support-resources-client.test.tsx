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
});
