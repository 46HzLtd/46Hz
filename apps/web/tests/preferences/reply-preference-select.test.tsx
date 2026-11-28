// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("@/lib/api/endpoints", () => ({ updatePreferences: vi.fn() }));

import { ReplyPreferenceSelect } from "@/components/reply-preference-select";
import { ApiError } from "@/lib/api/client";
import { updatePreferences } from "@/lib/api/endpoints";
import type { UserProfile } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";

let root: Root | undefined;
let container: HTMLDivElement;

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

const OPTIONS = [
  { value: "COMFORT", label: "Comfort" },
  { value: "ADVICE", label: "Advice" }
];

async function render(onUpdated = vi.fn()) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <I18nProvider locale="en_US">
        <span id="reply-pref-label">Reply preference</span>
        <ReplyPreferenceSelect
          value="COMFORT"
          options={OPTIONS}
          label="Reply preference"
          labelledBy="reply-pref-label"
          onUpdated={onUpdated}
        />
      </I18nProvider>
    );
  });
  return container.querySelector("button[role='combobox']") as HTMLButtonElement;
}

async function choose(trigger: HTMLButtonElement, label: string) {
  await act(async () => trigger.click());
  const option = Array.from(container.querySelectorAll<HTMLButtonElement>("[role='option']")).find(
    (node) => node.textContent?.includes(label)
  );
  await act(async () => option?.click());
  await act(async () => {
    await Promise.resolve();
  });
}

describe("ReplyPreferenceSelect", () => {
  it("is named by the visible label and saves a choice without dropping focus", async () => {
    const user = { preferredReplyType: "ADVICE" } as UserProfile;
    vi.mocked(updatePreferences).mockResolvedValueOnce({ user } as Awaited<ReturnType<typeof updatePreferences>>);
    const onUpdated = vi.fn();
    const trigger = await render(onUpdated);
    expect(trigger.getAttribute("aria-labelledby")).toBe("reply-pref-label");
    expect(trigger.textContent).toContain("Comfort");

    trigger.focus();
    await choose(trigger, "Advice");
    expect(updatePreferences).toHaveBeenCalledWith({ preferredReplyType: "ADVICE" });
    expect(onUpdated).toHaveBeenCalledWith(user);
    expect(document.activeElement).toBe(trigger);
    expect(trigger.disabled).toBe(false);
    expect(container.querySelector("[role='alert']")).toBeNull();
  });

  it("puts the old value back and says why when the save fails, linked to the control", async () => {
    vi.mocked(updatePreferences).mockRejectedValueOnce(new ApiError(429, "RATE_LIMITED"));
    const trigger = await render();
    trigger.focus();
    await choose(trigger, "Advice");

    const alert = container.querySelector("[role='alert']") as HTMLElement;
    expect(alert.textContent).toBe(translate("en_US", "error.RATE_LIMITED"));
    expect(trigger.getAttribute("aria-describedby")).toBe(alert.id);
    expect(trigger.textContent).toContain("Comfort");
    expect(document.activeElement).toBe(trigger);
  });
});
