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
  getMe: vi.fn(),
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
import { deleteMailbox, getMailbox, getMe, recoverSession } from "@/lib/api/endpoints";
import type { MailboxResponse, MeResponse, RecoverResponse } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";
import { formatDateWithYear } from "@/lib/utils";
import { clickDialogButton, installDialogPolyfill } from "../ui/dialog-polyfill";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
installDialogPolyfill();

const ko = (key: Parameters<typeof translate>[1], values?: Record<string, string>) => translate("ko_KR", key, values);

const CONTENTS: MailboxResponse = {
  anonymousHandle: "Letter ABCDE",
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

function tree() {
  return (
    <I18nProvider locale="ko_KR">
      <DeleteMailboxView />
    </I18nProvider>
  );
}

/** The real session provider renders the page again when the person changes; the mocked one needs a push. */
async function rerender() {
  await act(async () => root?.render(tree()));
  await settle();
}

async function render() {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(tree());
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
  session.clear.mockReset();
  session.setUser.mockReset();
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

  it("names the letterbox on the page, in the question and in the request", async () => {
    await render();
    const which = ko("mailbox.which", { handle: "Letter ABCDE" });
    expect(container.textContent).toContain(which);
    await act(async () => checkbox().click());
    await act(async () => deleteButton().click());
    expect(document.querySelector("dialog")!.textContent).toContain(which);
    await act(async () => clickDialogButton(document.querySelector("dialog")!, "confirm"));
    await settle();
    expect(deleteMailbox).toHaveBeenCalledWith({ anonymousHandle: "Letter ABCDE" });
  });

  it("deletes nothing when another tab opened another letterbox, and shows that one", async () => {
    vi.mocked(deleteMailbox).mockRejectedValue(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "anonymousHandle", code: "mismatch" }])
    );
    await render();
    vi.mocked(getMailbox).mockResolvedValue({ ...CONTENTS, anonymousHandle: "Letter FGHIJ" });
    await confirmDeletion();
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(ko("mailbox.another"));
    expect(container.textContent).toContain(ko("mailbox.which", { handle: "Letter FGHIJ" }));
    expect(checkbox().checked).toBe(false);
    expect(deleteButton().disabled).toBe(true);
    expect(document.activeElement?.textContent).toBe(ko("mailbox.which", { handle: "Letter FGHIJ" }));
    expect(session.clear).not.toHaveBeenCalled();
  });

  it("keeps the page and says so when the deletion fails", async () => {
    vi.mocked(deleteMailbox).mockRejectedValue(new ApiError(500, "INTERNAL"));
    vi.mocked(getMe).mockResolvedValue({ user: USER } as unknown as MeResponse);
    await render();
    await confirmDeletion();
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(ko("error.INTERNAL"));
    expect(session.clear).not.toHaveBeenCalled();
    expect(deleteButton().getAttribute("aria-busy")).toBeNull();

    // Offline: not even the session can be asked about.
    vi.mocked(deleteMailbox).mockRejectedValue(new ApiError(0, "INTERNAL"));
    vi.mocked(getMe).mockRejectedValue(new ApiError(0, "INTERNAL"));
    await act(async () => deleteButton().click());
    await act(async () => clickDialogButton(document.querySelector("dialog")!, "confirm"));
    await settle();
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    expect(session.clear).not.toHaveBeenCalled();

    // The network is back and the session turns out to be gone: the answer that was lost may have been "deleted".
    session.user = null;
    await rerender();
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(ko("mailbox.sessionEnded"));
  });

  it("does not call a code wrong when only the connection failed", async () => {
    session.user = null;
    await render();
    const input = container.querySelector<HTMLInputElement>("#migrationCodeInput")!;
    for (const [failure, said, invalid] of [
      [new ApiError(0, "INTERNAL"), ko("error.INTERNAL"), "false"],
      [new ApiError(429, "RATE_LIMITED"), ko("error.RATE_LIMITED"), "false"],
      [new ApiError(401, "INVALID_CODE"), ko("onboarding.errorInvalidCode"), "true"]
    ] as const) {
      vi.mocked(recoverSession).mockRejectedValue(failure);
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "K7QXM2PA");
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
      await act(async () => input.form!.requestSubmit());
      await settle();
      const alert = container.querySelector('[role="alert"]');
      expect(alert?.textContent).toBe(said);
      expect(input.getAttribute("aria-invalid")).toBe(invalid);
      expect(input.getAttribute("aria-describedby")).toContain(alert!.id);
    }
  });

  it.each([
    ["the session had already ended", new ApiError(401, "UNAUTHENTICATED")],
    ["the answer was lost and the session is gone", new ApiError(0, "INTERNAL")]
  ])("never looks like a deletion when %s", async (_, failure) => {
    vi.mocked(deleteMailbox).mockRejectedValue(failure);
    vi.mocked(getMe).mockResolvedValue({ user: null } as unknown as MeResponse);
    session.clear.mockImplementation(() => {
      session.user = null;
    });
    await render();
    await confirmDeletion();
    expect(router.replace).not.toHaveBeenCalled();
    expect(container.textContent).not.toContain(ko("mailbox.deletedTitle"));
    const alert = container.querySelector('[role="alert"]');
    expect(alert?.textContent).toBe(ko("mailbox.sessionEnded"));
    expect(document.activeElement).toBe(alert);
    expect(container.querySelector("#migrationCodeInput")).not.toBeNull();
  });

  it("asks for the code when the session had ended before the page was opened", async () => {
    vi.mocked(getMailbox).mockRejectedValue(new ApiError(401, "UNAUTHENTICATED"));
    await render();
    expect(session.clear).toHaveBeenCalledWith("user");
    expect(router.replace).not.toHaveBeenCalled();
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
    await rerender();
    expect(recoverSession).toHaveBeenCalledTimes(1);
    expect(router.replace).not.toHaveBeenCalled();
    expect(checkbox()).not.toBeNull();
    expect(document.activeElement).toBe(container.querySelector("h1"));
  });
});
