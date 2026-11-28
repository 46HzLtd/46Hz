// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("@/lib/api/endpoints", () => ({ updateDesiredReplyType: vi.fn() }));

import { DesiredReplyTypeEditor } from "@/components/desired-reply-type-editor";
import { ApiError } from "@/lib/api/client";
import { updateDesiredReplyType } from "@/lib/api/endpoints";
import { I18nProvider, translate } from "@/lib/i18n";

let root: Root | undefined;
let container: HTMLDivElement;

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

async function render(onUpdated = vi.fn()) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <I18nProvider locale="en_US">
        <DesiredReplyTypeEditor letterId="l1" currentType="COMFORT" isAuthor onUpdated={onUpdated} />
      </I18nProvider>
    );
  });
  return container.querySelector("button[aria-haspopup='menu']") as HTMLButtonElement;
}

const key = (target: Element, name: string) =>
  act(async () => {
    target.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true }));
  });

const items = () => Array.from(container.querySelectorAll<HTMLButtonElement>("[role='menuitemradio']"));

describe("DesiredReplyTypeEditor", () => {
  it("is a menu button whose menu holds one radio item per reply type, entered from the keyboard", async () => {
    const trigger = await render();
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(container.querySelector("[role='dialog']")).toBeNull();
    trigger.focus();

    await key(trigger, "ArrowDown");
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    const menu = container.querySelector("[role='menu']") as HTMLElement;
    expect(menu.getAttribute("aria-labelledby")).toBe(trigger.id);
    expect(items()).toHaveLength(4);
    expect(items().map((item) => item.getAttribute("aria-checked"))).toEqual(["true", "false", "false", "false"]);
    // Entering the menu lands on the checked item; the items are not Tab stops.
    expect(document.activeElement).toBe(items()[0]);
    expect(items().every((item) => item.tabIndex === -1)).toBe(true);

    await key(items()[0], "ArrowDown");
    expect(document.activeElement).toBe(items()[1]);
    await key(items()[1], "End");
    expect(document.activeElement).toBe(items()[3]);
    await key(items()[3], "ArrowDown");
    expect(document.activeElement).toBe(items()[0]);
    await key(items()[0], "ArrowUp");
    expect(document.activeElement).toBe(items()[3]);
    await key(items()[3], "Home");
    expect(document.activeElement).toBe(items()[0]);

    // Escape closes the menu and puts focus back on the button.
    await key(items()[0], "Escape");
    expect(container.querySelector("[role='menu']")).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it("saves the chosen type, returns focus to the button and stays focusable while saving", async () => {
    let resolve: () => void = () => undefined;
    vi.mocked(updateDesiredReplyType).mockReturnValueOnce(
      new Promise<void>((done) => {
        resolve = done;
      }) as unknown as ReturnType<typeof updateDesiredReplyType>
    );
    const onUpdated = vi.fn();
    const trigger = await render(onUpdated);
    await act(async () => trigger.click());
    const advice = items().find((item) => item.textContent === translate("en_US", "replyType.ADVICE")) as HTMLButtonElement;
    await act(async () => advice.click());

    expect(container.querySelector("[role='menu']")).toBeNull();
    expect(document.activeElement).toBe(trigger);
    expect(trigger.disabled).toBe(false);
    expect(trigger.getAttribute("aria-busy")).toBe("true");
    expect(trigger.getAttribute("aria-label")).toContain(translate("en_US", "replyType.ADVICE"));
    expect(updateDesiredReplyType).toHaveBeenCalledWith("l1", { desiredReplyType: "ADVICE" });

    await act(async () => {
      resolve();
      await Promise.resolve();
    });
    expect(onUpdated).toHaveBeenCalledWith("ADVICE");
  });

  it("puts the old type back and says why when the save fails", async () => {
    vi.mocked(updateDesiredReplyType).mockRejectedValueOnce(new ApiError(500, "INTERNAL"));
    const trigger = await render();
    await act(async () => trigger.click());
    const advice = items()[1];
    await act(async () => advice.click());
    await act(async () => {
      await Promise.resolve();
    });
    expect(container.querySelector("[role='alert']")?.textContent).toBe(translate("en_US", "error.INTERNAL"));
    expect(trigger.getAttribute("aria-label")).toContain(translate("en_US", "replyType.COMFORT"));
  });
});
