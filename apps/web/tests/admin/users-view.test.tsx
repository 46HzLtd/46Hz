// @vitest-environment jsdom
// `/admin/users`: finding a letterbox by its handle and deleting it on the person's request.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/admin/users"
}));
vi.mock("@/lib/api/endpoints", () => ({
  correctTrustScore: vi.fn(),
  deleteUserMailbox: vi.fn(),
  getPublicConfig: vi.fn(),
  listAdminUsers: vi.fn(),
  suspendUser: vi.fn()
}));
vi.mock("@/lib/events/provider", () => ({ useHzEvent: vi.fn() }));
vi.mock("@/lib/session/provider", () => {
  const session = {
    status: "ready",
    user: null,
    staffRole: "ADMIN",
    staff: null,
    staffCapabilities: null,
    error: null,
    refresh: vi.fn(async () => null),
    clear: vi.fn()
  };
  return { useSession: () => session };
});

import { AdminUsersView } from "@/components/views/AdminUsersView";
import { ApiError } from "@/lib/api/client";
import { correctTrustScore, deleteUserMailbox, listAdminUsers } from "@/lib/api/endpoints";
import type { AdminUserItem } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ko = (key: Parameters<typeof translate>[1], values?: Record<string, string>) => translate("ko_KR", key, values);
const person = (id: string, anonymousHandle: string): AdminUserItem => ({
  anonymousHandle,
  createdAt: "2026-12-01T00:00:00Z",
  id,
  latestOrigin: null,
  letterCount: 1,
  replyCount: 2,
  suspended: false,
  suspendedAt: null,
  trustScore: 50
});

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let i = 0; i < 5; i++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

async function type(input: HTMLInputElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function submit(form: HTMLFormElement) {
  await act(async () => form.requestSubmit());
  await settle();
}

const byText = (text: string, scope: ParentNode = container) =>
  [...scope.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === text)!;

beforeEach(async () => {
  vi.mocked(listAdminUsers).mockResolvedValue({ items: [person("u1", "Letter ABCDE"), person("u2", "Letter FGHIJ")] });
  vi.mocked(deleteUserMailbox).mockResolvedValue(undefined);
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <I18nProvider locale="ko_KR">
        <AdminUsersView />
      </I18nProvider>
    );
  });
  await settle();
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

async function openForm(row = 0): Promise<HTMLFormElement> {
  const article = container.querySelectorAll("article")[row];
  await act(async () => byText(ko("admin.userDeleteButton"), article).click());
  return article.querySelector<HTMLFormElement>("form[aria-labelledby]")!;
}

describe("the staff user list", () => {
  it("deletes a letterbox with the typed handle and a reason", async () => {
    const form = await openForm();
    expect(form.textContent).toContain(ko("admin.userDeleteTitle", { handle: "Letter ABCDE" }));
    expect(document.activeElement).toBe(form.querySelector('input[name="anonymousHandle"]'));
    await type(form.querySelector('input[name="anonymousHandle"]')!, "Letter ABCDE");
    await type(form.querySelector('input[name="reason"]')!, "본인 요청");
    vi.mocked(listAdminUsers).mockResolvedValue({ items: [person("u2", "Letter FGHIJ")] });
    await submit(form);
    expect(deleteUserMailbox).toHaveBeenCalledWith("u1", { anonymousHandle: "Letter ABCDE", reason: "본인 요청" });
    expect([...container.querySelectorAll('[role="status"]')].map((status) => status.textContent)).toContain(
      ko("admin.userDeleteDone", { handle: "Letter ABCDE" })
    );
    expect(document.activeElement?.textContent).toBe(ko("admin.userDeleteDone", { handle: "Letter ABCDE" }));
    expect(container.querySelectorAll("article")).toHaveLength(1);
  });

  it("corrects a trust score in the row, which stays with the new score", async () => {
    const article = () => container.querySelectorAll("article")[0];
    await act(async () => byText(ko("admin.trustCorrectTitle"), article()).click());
    const form = article().querySelector<HTMLFormElement>('[data-testid="trust-score-form"]')!;
    const [score, reason] = [...form.querySelectorAll("input")];
    await type(score, "50");
    await type(reason, "확인함");
    vi.mocked(correctTrustScore).mockResolvedValue({ previousTrustScore: 50, trustScore: 50 });
    const reads = vi.mocked(listAdminUsers).mock.calls.length;
    await submit(form);
    expect(correctTrustScore).toHaveBeenCalledWith({ targetType: "USER", targetId: "u1", trustScore: 50, reason: "확인함" });
    expect(form.querySelector('[role="status"]')?.textContent).toBe(ko("admin.trustCorrectKept", { score: "50" }));
    expect(vi.mocked(listAdminUsers).mock.calls.length).toBe(reads + 1);
  });

  it("sends nothing until both fields are filled", async () => {
    const form = await openForm();
    await submit(form);
    await type(form.querySelector('input[name="anonymousHandle"]')!, "Letter ABCDE");
    await submit(form);
    expect(deleteUserMailbox).not.toHaveBeenCalled();
  });

  it("says when the typed handle is another one", async () => {
    vi.mocked(deleteUserMailbox).mockRejectedValue(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "anonymousHandle", code: "mismatch" }])
    );
    const form = await openForm(1);
    const handle = form.querySelector<HTMLInputElement>('input[name="anonymousHandle"]')!;
    await type(handle, "Letter ABCDE");
    await type(form.querySelector('input[name="reason"]')!, "본인 요청");
    await submit(form);
    expect(handle.getAttribute("aria-invalid")).toBe("true");
    expect(document.activeElement).toBe(handle);
    expect(document.getElementById(handle.getAttribute("aria-describedby")!)?.textContent).toBe(
      ko("admin.userDeleteHandleMismatch")
    );
    expect(container.querySelectorAll("article")).toHaveLength(2);
  });

  it("closes the form on cancel and gives the focus back", async () => {
    const form = await openForm();
    await act(async () => byText(ko("common.cancel"), form).click());
    expect(container.querySelector("form[aria-labelledby]")).toBeNull();
    expect(document.activeElement?.textContent).toBe(ko("admin.userDeleteButton"));
  });

  it("finds a letterbox by its handle and goes back to everyone", async () => {
    const search = container.querySelector<HTMLFormElement>('form[role="search"]')!;
    const field = search.querySelector("input")!;
    let answer: (value: { items: AdminUserItem[] }) => void = () => undefined;
    vi.mocked(listAdminUsers).mockReturnValue(new Promise((resolve) => (answer = resolve)));
    field.focus();
    await type(field, " zzzzz ");
    await submit(search);
    // The field, and the focus in it, stay while the answer loads.
    expect(document.activeElement).toBe(field);
    await act(async () => answer({ items: [] }));
    await settle();
    expect(vi.mocked(listAdminUsers).mock.lastCall?.[0]).toEqual({ limit: 80, handle: "zzzzz" });
    const said = () => [...container.querySelectorAll('[role="status"]')].map((status) => status.textContent);
    expect(said()).toContain(ko("admin.userSearchEmpty"));

    vi.mocked(listAdminUsers).mockResolvedValue({ items: [person("u1", "Letter ABCDE")] });
    await type(field, "abcde");
    await submit(search);
    expect(said()).toContain(ko("admin.userSearchResult", { count: "1" }));

    // A search that fails keeps the field too.
    vi.mocked(listAdminUsers).mockRejectedValueOnce(new ApiError(500, "INTERNAL"));
    await type(field, "fghij");
    await submit(search);
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    expect(container.querySelector('form[role="search"] input')).toBe(field);

    await act(async () => byText(ko("admin.userSearchClear")).click());
    await settle();
    expect(document.activeElement).toBe(field);
    expect(vi.mocked(listAdminUsers).mock.lastCall?.[0]).toEqual({ limit: 80, handle: undefined });
  });
});
