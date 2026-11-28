// @vitest-environment jsdom
import { describe, it, expect, vi } from "vitest";
import React, { act } from "react";
import { createRoot } from "react-dom/client";
import { TactileSelect } from "@/components/ui/tactile-select";
import { Languages } from "lucide-react";

describe("TactileSelect Component", () => {
  const options = [
    { value: "ko_KR", label: "한국어" },
    { value: "en_US", label: "English" },
    { value: "zh_CN", label: "简体中文" }
  ];

  it("renders with default value and complies with KWCAG 2.2 target size", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);

    await act(async () => {
      root.render(
        <TactileSelect
          id="test-lang"
          name="language"
          defaultValue="ko_KR"
          ariaLabel="언어 선택"
          icon="languages"
          options={options}
        />
      );
    });

    const trigger = container.querySelector("button[role='combobox']") as HTMLButtonElement;
    const hiddenInput = container.querySelector("input[name='language']") as HTMLInputElement;

    expect(trigger).not.toBeNull();
    expect(trigger.textContent).toContain("한국어");
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(trigger.className).toContain("min-h-[44px]");
    expect(hiddenInput.value).toBe("ko_KR");

    // Click trigger to open menu
    await act(async () => {
      trigger.click();
    });

    expect(trigger.getAttribute("aria-expanded")).toBe("true");

    const listbox = container.querySelector("div[role='listbox']");
    expect(listbox).not.toBeNull();

    const optionButtons = container.querySelectorAll("button[role='option']");
    expect(optionButtons.length).toBe(3);

    // Select "English"
    const englishOption = optionButtons[1] as HTMLButtonElement;
    expect(englishOption.textContent).toContain("English");

    await act(async () => {
      englishOption.click();
    });

    // Menu should close and value should update
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(trigger.textContent).toContain("English");
    expect(hiddenInput.value).toBe("en_US");
  });

  it("supports keyboard navigation with Arrow keys and Escape", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    const handleChange = vi.fn();

    await act(async () => {
      root.render(
        <TactileSelect
          name="language"
          defaultValue="ko_KR"
          options={options}
          onChange={handleChange}
        />
      );
    });

    const trigger = container.querySelector("button[role='combobox']") as HTMLButtonElement;

    // Arrow down to highlight next item (en_US)
    await act(async () => {
      trigger.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    });
    expect(trigger.getAttribute("aria-expanded")).toBe("true");

    // Enter to select highlighted item (en_US)
    await act(async () => {
      trigger.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    });

    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(handleChange).toHaveBeenCalledWith("en_US");
  });

  it("is named by a visible label, and stays focusable but closed while busy saving", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    const handleChange = vi.fn();

    const view = (busy: boolean) => (
      <>
        <span id="pref-label">Reply preference</span>
        <span id="pref-error">Could not save</span>
        <TactileSelect
          name="pref"
          value="ko_KR"
          options={options}
          ariaLabel="unused"
          ariaLabelledBy="pref-label"
          ariaDescribedBy={busy ? undefined : "pref-error"}
          busy={busy}
          onChange={handleChange}
        />
      </>
    );
    await act(async () => {
      root.render(view(true));
    });

    const trigger = container.querySelector("button[role='combobox']") as HTMLButtonElement;
    expect(trigger.getAttribute("aria-labelledby")).toBe("pref-label");
    expect(trigger.hasAttribute("aria-label")).toBe(false);
    expect(trigger.disabled).toBe(false);
    expect(trigger.getAttribute("aria-busy")).toBe("true");
    trigger.focus();
    await act(async () => trigger.click());
    await act(async () => {
      trigger.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    });
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(trigger);
    expect(handleChange).not.toHaveBeenCalled();

    await act(async () => {
      root.render(view(false));
    });
    expect(trigger.hasAttribute("aria-busy")).toBe(false);
    expect(trigger.getAttribute("aria-describedby")).toBe("pref-error");
    await act(async () => trigger.click());
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    expect(container.querySelector("[role='listbox']")?.getAttribute("aria-labelledby")).toBe("pref-label");

    act(() => root.unmount());
    container.remove();
  });
});
