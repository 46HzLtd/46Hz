// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { ConfirmDialog, CopyButton, PageSkeleton } from "@/components/ui";
import { I18nProvider, translate } from "@/lib/i18n";
import { clickDialogButton, installDialogPolyfill, pressEscape } from "./dialog-polyfill";

installDialogPolyfill();

let root: Root | undefined;
let container: HTMLDivElement;

async function render(node: React.ReactNode) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(<I18nProvider locale="en_US">{node}</I18nProvider>);
  });
}

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.restoreAllMocks();
});

function Harness({ onClose }: { onClose: (confirmed: boolean) => void }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" id="opener" onClick={() => setOpen(true)}>
        open
      </button>
      <ConfirmDialog
        open={open}
        onClose={(confirmed) => {
          setOpen(false);
          onClose(confirmed);
        }}
        title="Delete it?"
        description={<p>It cannot be undone.</p>}
        confirmLabel="Delete"
      />
    </>
  );
}

describe("ConfirmDialog", () => {
  it("is a native modal dialog with its title as name, its description, and Cancel focused first", async () => {
    const onClose = vi.fn();
    await render(<Harness onClose={onClose} />);
    expect(container.querySelector("dialog")).toBeNull();
    const opener = container.querySelector("#opener") as HTMLButtonElement;
    opener.focus();
    await act(async () => opener.click());

    const dialog = container.querySelector("dialog") as HTMLDialogElement;
    expect(dialog.open).toBe(true);
    expect(dialog.getAttribute("role")).toBeNull();
    expect(dialog.hasAttribute("aria-modal")).toBe(false);
    expect(document.getElementById(dialog.getAttribute("aria-labelledby") ?? "")?.textContent).toBe("Delete it?");
    expect(document.getElementById(dialog.getAttribute("aria-labelledby") ?? "")?.tagName).toBe("H1");
    expect(document.getElementById(dialog.getAttribute("aria-describedby") ?? "")?.textContent).toBe("It cannot be undone.");
    const form = dialog.querySelector("form");
    expect(form?.getAttribute("method")).toBe("dialog");
    const cancel = dialog.querySelector('button[value="cancel"]') as HTMLButtonElement;
    expect(cancel.textContent).toBe(translate("en_US", "common.cancel"));
    expect(cancel.hasAttribute("autofocus")).toBe(true);
    expect(document.activeElement).toBe(cancel);
    // Both actions keep the 44 px target.
    for (const button of Array.from(dialog.querySelectorAll("button"))) expect(button.className).toContain("min-h-[44px]");

    await act(async () => clickDialogButton(dialog, "confirm"));
    expect(onClose).toHaveBeenCalledWith(true);
    expect(container.querySelector("dialog")).toBeNull();
    expect(document.activeElement).toBe(opener);
  });

  it("reports Cancel and Escape as not confirmed", async () => {
    const onClose = vi.fn();
    await render(<Harness onClose={onClose} />);
    const opener = container.querySelector("#opener") as HTMLButtonElement;

    await act(async () => opener.click());
    await act(async () => clickDialogButton(container.querySelector("dialog") as HTMLDialogElement, "cancel"));
    expect(onClose).toHaveBeenLastCalledWith(false);

    await act(async () => opener.click());
    await act(async () => pressEscape(container.querySelector("dialog") as HTMLDialogElement));
    expect(onClose).toHaveBeenLastCalledWith(false);
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(container.querySelector("dialog")).toBeNull();
  });
});

describe("CopyButton", () => {
  async function copyWith(writeText: () => Promise<void>) {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    await render(<CopyButton text="46HZ-ABCD-EFGH" />);
    const button = container.querySelector("button") as HTMLButtonElement;
    const status = container.querySelector('[role="status"]') as HTMLElement;
    return { button, status };
  }

  it("keeps one name and says the outcome in an empty-until-used status line outside the button", async () => {
    const { button, status } = await copyWith(vi.fn().mockResolvedValue(undefined));
    expect(button.contains(status)).toBe(false);
    expect(status.textContent).toBe("");
    expect(button.textContent).toBe(translate("en_US", "common.copy"));

    await act(async () => button.click());
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 80));
    });
    expect(status.textContent).toBe(translate("en_US", "common.copied"));
    // The button's name does not change and it is never disabled.
    expect(button.textContent).toBe(translate("en_US", "common.copy"));
    expect(button.disabled).toBe(false);
    expect(button.hasAttribute("data-copied")).toBe(true);
  });

  it("says so when the clipboard refuses", async () => {
    const { button, status } = await copyWith(vi.fn().mockRejectedValue(new Error("denied")));
    await act(async () => button.click());
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 80));
    });
    expect(status.textContent).toBe(translate("en_US", "common.copyFailed"));
    expect(button.hasAttribute("data-failed")).toBe(true);
  });
});

describe("PageSkeleton", () => {
  it("announces loading through a sibling status region and hides the busy inert silhouette", async () => {
    await render(<PageSkeleton />);
    const status = container.querySelector("[role='status']") as HTMLElement | null;
    const busy = container.querySelector("[aria-busy='true']") as HTMLElement | null;
    expect(status).not.toBeNull();
    expect(busy).not.toBeNull();
    expect(busy?.contains(status)).toBe(false);
    expect(busy?.getAttribute("aria-hidden")).toBe("true");
    expect(busy?.hasAttribute("inert")).toBe(true);
    expect(status?.textContent).toBe("");

    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 80));
    });
    expect(status?.textContent?.trim()).toBe(translate("en_US", "common.loadingAria"));
  });
});
