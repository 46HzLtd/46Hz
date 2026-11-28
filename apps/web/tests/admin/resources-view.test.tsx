// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/admin/resources"
}));
vi.mock("@/lib/api/endpoints", () => ({
  createSupportResource: vi.fn(),
  deleteSupportResource: vi.fn(),
  listAdminSupportResources: vi.fn(),
  updateSupportResource: vi.fn()
}));
const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: "ADMIN",
  isSysAdmin: true,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminResourcesView } from "@/components/views/AdminResourcesView";
import { deleteSupportResource, listAdminSupportResources } from "@/lib/api/endpoints";
import type { SupportResourceLimits, SupportResourceListResponse } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";
import { clickDialogButton, installDialogPolyfill } from "../ui/dialog-polyfill";

installDialogPolyfill();

/** Unlike the server's limits, so every attribute visibly comes from the response. */
const LIMITS: SupportResourceLimits = {
  title: { min: 3, max: 77 },
  description: { min: 4, max: 88 },
  language: { min: 5, max: 9 },
  url: { min: 0, max: 66 },
  phone: { min: 0, max: 33 }
};

const LIST: SupportResourceListResponse = {
  items: [
    {
      id: "r1",
      title: "Line",
      description: "Desc",
      region: "KR",
      language: "ko",
      url: null,
      phone: "109",
      active: true,
      createdAt: "2026-11-04T00:00:00Z",
      updatedAt: "2026-11-04T00:00:00Z"
    }
  ],
  limits: LIMITS
};

let root: Root;
let container: HTMLDivElement;

async function render() {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(
      <I18nProvider locale="en_US">
        <AdminResourcesView />
      </I18nProvider>
    );
  });
  await act(async () => {
    await Promise.resolve();
  });
}

const field = <T extends HTMLInputElement | HTMLTextAreaElement>(selector: string): T => {
  const element = container.querySelector(selector) as T | null;
  expect(element, selector).not.toBeNull();
  return element as T;
};

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  vi.clearAllMocks();
});

describe("AdminResourcesView", () => {
  it("applies the length rules of GET /admin/support-resources to the create and edit forms", async () => {
    vi.mocked(listAdminSupportResources).mockResolvedValue(LIST);
    await render();
    for (const [selector, rule] of [
      ["#new-title", LIMITS.title],
      ["#new-description", LIMITS.description],
      ["#resource-r1-title", LIMITS.title],
      ["#resource-r1-language", LIMITS.language],
      ["#resource-r1-description", LIMITS.description]
    ] as const) {
      expect(field(selector).minLength, selector).toBe(rule.min);
      expect(field(selector).maxLength, selector).toBe(rule.max);
    }
    for (const [selector, rule] of [
      ["#new-phone", LIMITS.phone],
      ["#new-url", LIMITS.url],
      ["#resource-r1-phone", LIMITS.phone],
      ["#resource-r1-url", LIMITS.url]
    ] as const) {
      expect(field(selector).maxLength, selector).toBe(rule.max);
    }
    expect(field<HTMLInputElement>("#resource-r1-region").maxLength, "the region has no length rule").toBe(-1);
  });

  it("shows the create form before the list answers, without length rules", async () => {
    vi.mocked(listAdminSupportResources).mockReturnValue(new Promise(() => undefined));
    await render();
    const title = field<HTMLInputElement>("#new-title");
    expect(title.required).toBe(true);
    expect(title.maxLength).toBe(-1);
    expect(title.minLength).toBe(-1);
  });

  it("deletes a support resource only after the confirmation dialog, then focuses the page heading", async () => {
    vi.mocked(listAdminSupportResources).mockResolvedValue(LIST);
    vi.mocked(deleteSupportResource).mockResolvedValue(undefined);
    await render();
    const remove = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === translate("en_US", "admin.deleteResourceButton")
    ) as HTMLButtonElement;
    expect(remove.getAttribute("aria-haspopup")).toBe("dialog");

    await act(async () => remove.click());
    const dialog = container.querySelector("dialog") as HTMLDialogElement;
    expect(dialog.open).toBe(true);
    // The existing confirmation copy names the dialog; the resource it deletes is its description.
    expect(document.getElementById(dialog.getAttribute("aria-labelledby") ?? "")?.textContent).toBe(
      translate("en_US", "admin.deleteResourceConfirm")
    );
    expect(document.getElementById(dialog.getAttribute("aria-describedby") ?? "")?.textContent).toBe("Line");
    // Outside the editor form: forms do not nest.
    expect(dialog.closest("form")).toBeNull();

    await act(async () => clickDialogButton(dialog, "cancel"));
    expect(deleteSupportResource).not.toHaveBeenCalled();

    await act(async () => remove.click());
    await act(async () => clickDialogButton(container.querySelector("dialog") as HTMLDialogElement, "confirm"));
    await act(async () => {
      await Promise.resolve();
    });
    expect(deleteSupportResource).toHaveBeenCalledWith("r1");
    expect(document.activeElement?.tagName).toBe("H1");
    expect(document.activeElement?.textContent).toBe(translate("en_US", "admin.resourcesTitle"));
  });
});
