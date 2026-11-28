// @vitest-environment jsdom
// The sub-tab primitive (`components/ui/sub-tabs.tsx`): the WAI-ARIA tabs pattern with selection by activation, a
// roving tabindex, panels that stay mounted, and badges that a screen reader hears as the tab's description.
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { SubTabPanel, SubTabs, focusSubTab, subTabId, subTabPanelId, type SubTab } from "@/components/ui";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const TABS: SubTab[] = [
  { id: "one", label: "One", icon: "list" },
  { id: "two", label: "Two", badge: "3", badgeLabel: "3 waiting", badgeTone: "warning" },
  { id: "three", label: "Three", badge: "!" }
];

let root: Root | undefined;
let container: HTMLDivElement;

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
});

/** A controlled owner: `onSelect` is observed, and selection happens only when `accept` says so. */
function Harness({ onSelect, accept = true }: { onSelect: (id: string) => void; accept?: boolean }) {
  const [selected, setSelected] = useState("one");
  return (
    <>
      <SubTabs
        idPrefix="demo"
        label="Demo sections"
        tabs={TABS}
        selected={selected}
        onSelect={(id) => {
          onSelect(id);
          if (accept) setSelected(id);
        }}
      />
      <SubTabPanel idPrefix="demo" id="one" selected={selected === "one"} focusable>
        <p>Plain text only</p>
      </SubTabPanel>
      <SubTabPanel idPrefix="demo" id="two" selected={selected === "two"}>
        <input aria-label="Field" defaultValue="" />
      </SubTabPanel>
      <SubTabPanel idPrefix="demo" id="three" selected={selected === "three"}>
        <button type="button">Act</button>
      </SubTabPanel>
    </>
  );
}

async function mount(element: React.ReactElement) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(element);
  });
}

const tab = (id: string) => document.getElementById(subTabId("demo", id)) as HTMLButtonElement;
const panel = (id: string) => document.getElementById(subTabPanelId("demo", id)) as HTMLElement;

async function press(target: Element, key: string) {
  await act(async () => {
    target.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
  });
}

describe("SubTabs", () => {
  it("wires the tablist, the tabs and the panels together", async () => {
    await mount(<Harness onSelect={vi.fn()} />);
    const list = container.querySelector('[role="tablist"]') as HTMLElement;
    expect(list.getAttribute("aria-label")).toBe("Demo sections");
    expect(list.getAttribute("aria-orientation")).toBe("horizontal");
    for (const { id } of TABS) {
      expect(tab(id).getAttribute("role")).toBe("tab");
      expect(tab(id).type).toBe("button");
      expect(tab(id).getAttribute("aria-controls")).toBe(panel(id).id);
      expect(panel(id).getAttribute("role")).toBe("tabpanel");
      expect(panel(id).getAttribute("aria-labelledby")).toBe(tab(id).id);
      // 44 px targets.
      expect(tab(id).className).toContain("min-h-[44px]");
      expect(tab(id).className).toContain("min-w-[44px]");
    }
    expect(TABS.map(({ id }) => tab(id).getAttribute("aria-selected"))).toEqual(["true", "false", "false"]);
    expect(TABS.map(({ id }) => tab(id).tabIndex)).toEqual([0, -1, -1]);
    expect(TABS.map(({ id }) => panel(id).hidden)).toEqual([false, true, true]);
    // The bar scrolls inside itself.
    expect(list.className).toContain("overflow-x-auto");
    expect(tab("one").className).toContain("shrink-0");
  });

  it("describes a tab by its badge's label, and reads a badge without one as it is", async () => {
    await mount(<Harness onSelect={vi.fn()} />);
    expect(tab("one").hasAttribute("aria-describedby")).toBe(false);
    const description = document.getElementById(tab("two").getAttribute("aria-describedby") ?? "");
    expect(description?.textContent).toBe("3 waiting");
    // Hidden, so it is not also part of the tab's name (aria-describedby still reads it as the description).
    expect(description?.hidden).toBe(true);
    const visible = Array.from(tab("two").querySelectorAll("span")).find((node) => node.textContent === "3");
    expect(visible?.getAttribute("aria-hidden")).toBe("true");
    expect(visible?.className).toContain("text-amber-800");
    expect(tab("three").hasAttribute("aria-describedby")).toBe(false);
    expect(tab("three").textContent).toBe("Three!");
  });

  it("moves the focus with the arrow keys, Home and End (wrapping), without selecting", async () => {
    const onSelect = vi.fn();
    await mount(<Harness onSelect={onSelect} />);
    act(() => tab("one").focus());
    await press(tab("one"), "ArrowRight");
    expect(document.activeElement).toBe(tab("two"));
    await press(tab("two"), "ArrowRight");
    await press(tab("three"), "ArrowRight");
    expect(document.activeElement).toBe(tab("one"));
    await press(tab("one"), "ArrowLeft");
    expect(document.activeElement).toBe(tab("three"));
    await press(tab("three"), "Home");
    expect(document.activeElement).toBe(tab("one"));
    await press(tab("one"), "End");
    expect(document.activeElement).toBe(tab("three"));
    // Other keys are left alone.
    const other = new KeyboardEvent("keydown", { key: "a", bubbles: true, cancelable: true });
    act(() => {
      tab("three").dispatchEvent(other);
    });
    expect(other.defaultPrevented).toBe(false);
    expect(onSelect).not.toHaveBeenCalled();
    expect(tab("one").getAttribute("aria-selected")).toBe("true");
  });

  it("selects on activation, moving the roving tabindex and the shown panel, with the panels kept mounted", async () => {
    const onSelect = vi.fn();
    await mount(<Harness onSelect={onSelect} />);
    const field = panel("two").querySelector("input") as HTMLInputElement;
    await act(async () => {
      tab("two").click();
    });
    expect(onSelect).toHaveBeenCalledWith("two");
    expect(tab("two").getAttribute("aria-selected")).toBe("true");
    expect(TABS.map(({ id }) => tab(id).tabIndex)).toEqual([-1, 0, -1]);
    expect(TABS.map(({ id }) => panel(id).hidden)).toEqual([true, false, true]);
    field.value = "kept";
    await act(async () => {
      tab("three").click();
    });
    await act(async () => {
      tab("two").click();
    });
    // The same element, never remounted.
    expect(panel("two").querySelector("input")).toBe(field);
    expect(field.value).toBe("kept");
  });

  it("leaves the decision to its owner", async () => {
    const onSelect = vi.fn();
    await mount(<Harness onSelect={onSelect} accept={false} />);
    await act(async () => {
      tab("three").click();
    });
    expect(onSelect).toHaveBeenCalledWith("three");
    expect(tab("one").getAttribute("aria-selected")).toBe("true");
    expect(panel("three").hidden).toBe(true);
  });

  it("puts a shown panel without anything focusable in the Tab order, and only that one", async () => {
    await mount(<Harness onSelect={vi.fn()} />);
    expect(panel("one").tabIndex).toBe(0);
    expect(panel("two").hasAttribute("tabindex")).toBe(false);
    await act(async () => {
      tab("two").click();
    });
    expect(panel("one").hasAttribute("tabindex")).toBe(false);
  });

  it("hands the focus to a tab by its id", async () => {
    await mount(<Harness onSelect={vi.fn()} />);
    act(() => focusSubTab("demo", "three"));
    expect(document.activeElement).toBe(tab("three"));
  });
});
