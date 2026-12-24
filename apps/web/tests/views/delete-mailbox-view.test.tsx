// @vitest-environment jsdom
// `/settings/delete`: the whole letterbox goes for good, after the page said what goes and what stays. Open to a
// suspended user and, with the migration code, to someone without a session.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/settings/delete"
}));
vi.mock("@/lib/api/endpoints", () => ({
  deleteMailbox: vi.fn(),
  getMailbox: vi.fn(),
  getPublicConfig: vi.fn(),
  recoverSession: vi.fn(),
  updatePreferences: vi.fn(() => Promise.resolve({}))
}));
const USER = { id: "u1", anonymousHandle: "Letter ABCDE", suspended: false };
const session = {
  status: "ready",
  user: USER as typeof USER | null,
  error: null as unknown,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { DeleteMailboxView } from "@/components/views/DeleteMailboxView";
import { ApiError } from "@/lib/api/client";
import { deleteMailbox, getMailbox, recoverSession } from "@/lib/api/endpoints";
import type { MailboxResponse, RecoverResponse } from "@/lib/api/types.gen";
import { ONBOARDING_PATH } from "@/lib/guards";
import { I18nProvider, translate } from "@/lib/i18n";
import { formatDateWithYear } from "@/lib/utils";
import { clickDialogButton, installDialogPolyfill } from "../ui/dialog-polyfill";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
installDialogPolyfill();

const ko = (key: Parameters<typeof translate>[1], values?: Record<string, string>) => translate("ko_KR", key, values);

const CONTENTS: MailboxResponse = {
  letters: 3,
  replies: 2,
  comments: 0,
  retainedLetters: 0,
  retainedUntil: null,
  contact: null
};

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let i = 0; i < 5; i++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

async function render() {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <I18nProvider locale="ko_KR">
        <DeleteMailboxView />
      </I18nProvider>
    );
  });
  await settle();
}

const checkbox = () => container.querySelector<HTMLInputElement>('input[name="acceptDeletion"]')!;
const deleteButton = () => container.querySelector<HTMLButtonElement>('button[aria-haspopup="dialog"]')!;

async function confirmDeletion() {
  await act(async () => checkbox().click());
  await act(async () => deleteButton().click());
  await act(async () => clickDialogButton(document.querySelector("dialog")!, "confirm"));
  await settle();
}

beforeEach(() => {
  session.status = "ready";
  session.user = USER;
  vi.mocked(getMailbox).mockResolvedValue(CONTENTS);
  vi.mocked(deleteMailbox).mockResolvedValue(undefined);
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

describe("deleting the letterbox", () => {
  it("says what goes and what stays, and leaves out what there is none of", async () => {
    await render();
    const text = container.textContent ?? "";
    expect(text).toContain(ko("mailbox.goesLetters", { count: "3" }));
    expect(text).toContain(ko("mailbox.goesReplies", { count: "2" }));
    expect(text).not.toContain(ko("mailbox.goesComments", { count: "0" }));
    for (const key of ["mailbox.goesProfile", "mailbox.staysOrigins", "mailbox.staysLaw", "mailbox.supportHint"] as const) {
      expect(text).toContain(ko(key));
    }
    // No letter was held for a safety review: neither a copy nor an appeal is mentioned.
    expect(text).not.toContain(ko("letter.deleteRetainedAppealFallback"));
  });

  it("names the kept copies, their date and the contact", async () => {
    const until = "2027-12-20T03:00:00Z";
    vi.mocked(getMailbox).mockResolvedValue({
      ...CONTENTS,
      retainedLetters: 1,
      retainedUntil: until,
      contact: "privacy@example.com"
    });
    await render();
    const text = container.textContent ?? "";
    expect(text).toContain(ko("mailbox.staysRetained", { count: "1", date: formatDateWithYear(until, "ko_KR") }));
    expect(text).toContain(ko("letter.deleteRetainedAppeal", { contact: "privacy@example.com" }));
  });

  it("deletes only after the box is ticked and the dialog confirmed", async () => {
    await render();
    expect(deleteButton().disabled).toBe(true);
    await act(async () => checkbox().click());
    expect(deleteButton().disabled).toBe(false);

    await act(async () => deleteButton().click());
    const dialog = document.querySelector("dialog")!;
    expect(dialog.textContent).toContain(ko("mailbox.confirmTitle"));
    await act(async () => clickDialogButton(dialog, "cancel"));
    await settle();
    expect(deleteMailbox).not.toHaveBeenCalled();

    await act(async () => deleteButton().click());
    await act(async () => clickDialogButton(document.querySelector("dialog")!, "confirm"));
    await settle();
    expect(deleteMailbox).toHaveBeenCalledTimes(1);
    expect(session.clear).toHaveBeenCalledWith("user");
    // The closing words stay, without a session, and nobody is sent to the onboarding page.
    expect(container.querySelector("h1")?.textContent).toBe(ko("mailbox.deletedTitle"));
    expect(document.activeElement).toBe(container.querySelector("h1"));
    expect(container.querySelector('a[href="/support-resources"]')).not.toBeNull();
    expect(router.replace).not.toHaveBeenCalled();
  });

  it("keeps the page and says so when the deletion fails", async () => {
    vi.mocked(deleteMailbox).mockRejectedValue(new ApiError(500, "INTERNAL"));
    await render();
    await confirmDeletion();
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(ko("error.INTERNAL"));
    expect(session.clear).not.toHaveBeenCalled();
    expect(deleteButton().getAttribute("aria-busy")).toBeNull();
  });

  it("goes to the onboarding page when the session had already ended", async () => {
    vi.mocked(deleteMailbox).mockRejectedValue(new ApiError(401, "UNAUTHENTICATED"));
    await render();
    await confirmDeletion();
    expect(router.replace).toHaveBeenCalledWith(ONBOARDING_PATH);
  });

  it("offers a retry when the summary cannot be read", async () => {
    vi.mocked(getMailbox).mockRejectedValueOnce(new ApiError(500, "INTERNAL"));
    await render();
    const alert = container.querySelector('[role="alert"]')!;
    expect(alert.textContent).toContain(ko("mailbox.loadError"));
    expect(container.querySelector('input[name="acceptDeletion"]')).toBeNull();
    await act(async () => alert.querySelector("button")!.click());
    await settle();
    expect(checkbox()).not.toBeNull();
  });

  it("is open to a suspended user, without the way back into the settings", async () => {
    session.user = { ...USER, suspended: true };
    await render();
    expect(router.replace).not.toHaveBeenCalled();
    expect(checkbox()).not.toBeNull();
    expect(container.querySelector('a[href="/settings"]')).toBeNull();
    expect(container.querySelector('a[href="/support-resources?suspended=1"]')).not.toBeNull();
  });

  it("asks someone without a session for the migration code first", async () => {
    session.user = null;
    await render();
    expect(router.replace).not.toHaveBeenCalled();
    expect(getMailbox).not.toHaveBeenCalled();
    expect(container.textContent).toContain(ko("mailbox.signedOut"));
    expect(container.querySelector("form input")).not.toBeNull();
    expect(container.querySelector('a[href="/privacy"]')).not.toBeNull();
  });

  it("stays on the page once the code opened the letterbox", async () => {
    session.user = null;
    session.setUser.mockImplementation((user: typeof USER) => {
      session.user = user;
    });
    vi.mocked(recoverSession).mockResolvedValue({ user: { ...USER, language: "ko_KR" } } as unknown as RecoverResponse);
    await render();
    const input = container.querySelector<HTMLInputElement>("#migrationCodeInput")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "K7QXM2PA");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => input.form!.requestSubmit());
    await settle();
    // The real session provider renders the page again; the mocked one needs a push.
    await act(async () => {
      root?.render(
        <I18nProvider locale="ko_KR">
          <DeleteMailboxView />
        </I18nProvider>
      );
    });
    await settle();
    expect(recoverSession).toHaveBeenCalledTimes(1);
    expect(router.replace).not.toHaveBeenCalled();
    expect(checkbox()).not.toBeNull();
    expect(document.activeElement).toBe(container.querySelector("h1"));
  });
});
