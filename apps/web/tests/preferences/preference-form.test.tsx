// @vitest-environment jsdom
import { describe, it, expect, vi } from "vitest";
import React, { act } from "react";
import { createRoot } from "react-dom/client";
import { PreferenceForm } from "@/components/preference-form";
import { applyTheme, persistPreferences } from "@/lib/preferences-client";

// Mock next/navigation
vi.mock("next/navigation", () => ({
  useRouter: () => ({
    refresh: vi.fn()
  })
}));

// Preferences are written client-side (cookies + PATCH /session/preferences); mock the writer.
vi.mock("@/lib/preferences-client", () => ({
  applyTheme: vi.fn(),
  persistPreferences: vi.fn().mockResolvedValue(undefined)
}));

function key(target: HTMLElement, name: string) {
  target.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true }));
}

describe("PreferenceForm component", () => {
  it("renders the header pickers as icon-only select-only comboboxes that keep the focus", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);

    await act(async () => {
      root.render(
        <PreferenceForm
          locale="ko_KR"
          theme="system"
          localeLabel="언어"
          themeLabel="테마"
          localeOptions={[
            { value: "ko_KR", label: "한국어" },
            { value: "en_US", label: "English" },
            { value: "zh_CN", label: "中文" }
          ]}
          themeOptions={[
            { value: "system", label: "시스템 설정 따름" },
            { value: "light", label: "라이트 모드" },
            { value: "dark", label: "다크 모드" }
          ]}
          variant="compact"
        />
      );
    });

    const langButton = container.querySelector("button[aria-label='언어']") as HTMLButtonElement;
    const themeButton = container.querySelector("button[aria-label='테마']") as HTMLButtonElement;

    expect(langButton).not.toBeNull();
    expect(themeButton).not.toBeNull();
    expect(langButton.getAttribute("role")).toBe("combobox");
    expect(langButton.getAttribute("aria-haspopup")).toBe("listbox");
    expect(langButton.getAttribute("aria-expanded")).toBe("false");
    expect(themeButton.getAttribute("aria-expanded")).toBe("false");
    // Icon-only on screen; the chosen value is read as the combobox value (screen-reader-only text).
    expect(langButton.querySelector("svg")).not.toBeNull();
    expect(langButton.querySelector(".sr-only")?.textContent).toBe("한국어");
    expect(langButton.querySelector(".sr-only")?.getAttribute("lang")).toBe("ko-KR");
    expect(themeButton.querySelector(".sr-only")?.textContent).toBe("시스템 설정 따름");
    // KWCAG 2.2: 44×44 targets.
    expect(langButton.className).toContain("min-w-[44px]");
    expect(langButton.className).toContain("min-h-[44px]");
    expect(themeButton.className).toContain("min-w-[44px]");
    expect(themeButton.className).toContain("min-h-[44px]");
    expect(container.querySelectorAll("[role='listbox']").length).toBe(0);

    // 1. Open the language list with a click: focus stays on the trigger (aria-activedescendant points into the list).
    langButton.focus();
    await act(async () => {
      langButton.click();
    });
    expect(langButton.getAttribute("aria-expanded")).toBe("true");
    let listbox = container.querySelector("[role='listbox']");
    expect(listbox?.getAttribute("aria-label")).toBe("언어");
    // Each language name is marked with its own language.
    expect(Array.from(listbox?.querySelectorAll("[role='option']") ?? []).map((option) => option.getAttribute("lang"))).toEqual([
      "ko-KR",
      "en-US",
      "zh-CN"
    ]);

    // 2. A press outside closes it (as a click on the theme button does in a browser).
    await act(async () => {
      themeButton.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
      themeButton.click();
    });
    expect(langButton.getAttribute("aria-expanded")).toBe("false");
    expect(themeButton.getAttribute("aria-expanded")).toBe("true");
    listbox = container.querySelector("[role='listbox']");
    expect(listbox?.getAttribute("aria-label")).toBe("테마");
    expect(listbox?.className).toContain("w-52");
    const themeOptions = listbox?.querySelectorAll("[role='option']");
    expect(themeOptions?.length).toBe(3);
    expect(listbox?.querySelectorAll("span.whitespace-nowrap").length).toBe(3);

    // 3. Choose a theme: the list closes, the choice applies and focus is back on the trigger.
    await act(async () => {
      (themeOptions?.[2] as HTMLButtonElement).click();
    });
    expect(themeButton.getAttribute("aria-expanded")).toBe("false");
    expect(container.querySelectorAll("[role='listbox']").length).toBe(0);
    expect(document.activeElement).toBe(themeButton);
    expect(applyTheme).toHaveBeenCalledWith("dark");
    expect(persistPreferences).toHaveBeenCalledWith({ locale: "ko_KR", theme: "dark" });
    expect(themeButton.querySelector(".sr-only")?.textContent).toBe("다크 모드");

    // 4. Keyboard: ArrowDown opens and moves, Escape closes and keeps focus on the trigger.
    langButton.focus();
    await act(async () => key(langButton, "ArrowDown"));
    expect(langButton.getAttribute("aria-expanded")).toBe("true");
    expect(langButton.getAttribute("aria-activedescendant")).toBeTruthy();
    await act(async () => key(langButton, "End"));
    const active = container.querySelector(`#${CSS.escape(langButton.getAttribute("aria-activedescendant") ?? "")}`);
    expect(active?.textContent).toContain("中文");
    await act(async () => key(langButton, "Escape"));
    expect(langButton.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(langButton);

    // Clean up
    await act(async () => {
      root.unmount();
    });
    container.remove();
  });
});
