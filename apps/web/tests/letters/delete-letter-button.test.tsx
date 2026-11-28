// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const push = vi.fn();
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push, replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/letters/l1/"
}));
vi.mock("@/lib/api/endpoints", () => ({
  deleteLetter: vi.fn(),
  getLetter: vi.fn(),
  submitFeedback: vi.fn()
}));
const session = {
  status: "ready",
  me: null,
  user: { id: "u1", suspended: false },
  staffRole: null,
  isSysAdmin: false,
  localeOptions: [{ value: "ko_KR", label: "한국어" }],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { DeleteLetterButton } from "@/components/delete-letter-button";
import { LetterDetailView } from "@/components/views/LetterDetailView";
import { ApiError } from "@/lib/api/client";
import { deleteLetter, getLetter } from "@/lib/api/endpoints";
import type { LetterDetailResponse } from "@/lib/api/types.gen";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";
import { formatDate } from "@/lib/utils";
import { clickDialogButton, installDialogPolyfill, pressEscape } from "../ui/dialog-polyfill";

installDialogPolyfill();

let root: Root | undefined;
let container: HTMLDivElement;

/** The confirmation is a native modal <dialog> (no role="dialog"), mounted while it is open. */
const dialogEl = () => container.querySelector("dialog");
const trigger = () => container.querySelector("button[aria-haspopup='dialog']") as HTMLButtonElement;

async function render(node: React.ReactNode, locale: StandardLocale = "en_US") {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(<I18nProvider locale={locale}>{node}</I18nProvider>);
  });
  await act(async () => {
    await Promise.resolve();
  });
}

function unmount() {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
}

function baseDetail(overrides: Partial<LetterDetailResponse> = {}): LetterDetailResponse {
  return {
    availableAt: "2026-11-05T00:00:00Z",
    comments: [],
    createdAt: "2026-11-05T00:00:00Z",
    desiredReplyType: "COMFORT",
    emotionTags: [],
    id: "l1",
    isAuthor: true,
    language: "en_US",
    masked: false,
    maxReplies: 7,
    processedText: "Someone quiet left this letter.",
    rawText: "Someone quiet left this letter.",
    replies: [],
    resonance: {
      canExpand: false,
      current: 0,
      defaultMaxReplies: 7,
      expanded: false,
      expandedMaxReplies: 15,
      fulfilled: false,
      max: 7,
      nodeLabels: []
    },
    riskLevel: "NORMAL",
    situationTags: [],
    status: "APPROVED",
    ...overrides
  };
}

beforeEach(() => {
  window.history.pushState({}, "", "/letters/l1/");
  push.mockReset();
});

afterEach(() => {
  unmount();
  vi.clearAllMocks();
});

describe("DeleteLetterButton", () => {
  it("shows the standard confirmation copy for an ordinary letter", async () => {
    await render(<DeleteLetterButton letterId="l1" retainedOnDelete={false} />);
    expect(dialogEl()).toBeNull();
    await act(async () => trigger().click());

    const dialog = dialogEl();
    expect(dialog?.open).toBe(true);
    expect(dialog?.textContent).toContain(translate("en_US", "letter.deleteConfirmTitle"));
    expect(dialog?.textContent).toContain(translate("en_US", "letter.deleteConfirmDesc"));
    expect(dialog?.textContent).not.toContain(translate("en_US", "letter.deleteRetainedTitle"));
  });

  it("shows sealed-copy retention reason, expiry date and configured appeal contact for troubling letters", async () => {
    const retainedUntil = "2027-11-15T00:00:00.000Z";
    for (const locale of locales) {
      await render(
        <DeleteLetterButton
          letterId="l1"
          retainedOnDelete={true}
          retainedUntil={retainedUntil}
          retainedReason="LETTER_HIGH_RISK"
          appealContact="privacy@46hz.example"
        />,
        locale
      );
      await act(async () => trigger().click());

      const text = dialogEl()?.textContent ?? "";
      expect(text, locale).toContain(translate(locale, "letter.deleteRetainedTitle"));
      expect(text, locale).toContain(translate(locale, "letter.deleteRetainedDesc"));
      expect(text, locale).toContain(
        translate(locale, "letter.deleteRetainedReason", {
          reason: translate(locale, "admin.originTroublingReason.LETTER_HIGH_RISK")
        })
      );
      expect(text, locale).toContain(
        translate(locale, "letter.deleteRetainedUntil", { date: formatDate(retainedUntil, locale) })
      );
      expect(text, locale).toContain(
        translate(locale, "letter.deleteRetainedAppeal", { contact: "privacy@46hz.example" })
      );
      expect(text, `${locale}: raw enum hidden`).not.toContain("LETTER_HIGH_RISK");
      expect(text, `${locale}: no unfilled placeholders`).not.toMatch(/\{[A-Za-z]+\}/);
      unmount();
    }
  });

  it("falls back cleanly when appealContact is blank and reason is unknown", async () => {
    await render(
      <DeleteLetterButton
        letterId="l1"
        retainedOnDelete={true}
        retainedUntil={null}
        retainedReason="FUTURE_REASON"
        appealContact="   "
      />
    );
    await act(async () => trigger().click());

    const dialog = dialogEl() as HTMLDialogElement;
    const text = dialog.textContent ?? "";
    expect(text).toContain(
      translate("en_US", "letter.deleteRetainedReason", {
        reason: translate("en_US", "admin.originTroublingReasonUnknown")
      })
    );
    expect(text).toContain(translate("en_US", "letter.deleteRetainedAppealFallback"));
    expect(text).not.toContain("FUTURE_REASON");
    expect(text).not.toContain("Invalid Date");
    // The fallback points to the privacy policy's contact: the dialog links the policy, outside its description.
    const link = dialog.querySelector('a[href="/privacy"]');
    expect(link?.textContent).toBe(translate("en_US", "privacy.link"));
    const description = dialog.querySelector(`#${CSS.escape(dialog.getAttribute("aria-describedby") ?? "")}`);
    expect(description).not.toBeNull();
    expect(description?.contains(link as Node)).toBe(false);
  });

  it("links no policy when an appeal contact is set, or for an ordinary letter", async () => {
    await render(<DeleteLetterButton letterId="l1" retainedOnDelete={true} appealContact="privacy@46hz.example" />);
    await act(async () => trigger().click());
    expect(container.querySelector('dialog a[href="/privacy"]')).toBeNull();
    unmount();

    await render(<DeleteLetterButton letterId="l1" retainedOnDelete={false} />);
    await act(async () => trigger().click());
    expect(container.querySelector('dialog a[href="/privacy"]')).toBeNull();
  });

  it("opens a native modal dialog named by its title, with focus on Cancel, and closes it with Escape", async () => {
    await render(<DeleteLetterButton letterId="l1" retainedOnDelete={true} retainedReason="REPLY_REJECTED" />);
    const button = trigger();
    button.focus();
    await act(async () => button.click());

    const dialog = dialogEl() as HTMLDialogElement;
    expect(dialog.open).toBe(true);
    // The native modal brings its own semantics: no role="dialog", aria-modal or hand-made focus trap.
    expect(dialog.getAttribute("role")).toBeNull();
    expect(dialog.hasAttribute("aria-modal")).toBe(false);
    const title = dialog.querySelector(`#${CSS.escape(dialog.getAttribute("aria-labelledby") ?? "")}`);
    expect(title?.tagName).toBe("H1");
    expect(title?.textContent).toBe(translate("en_US", "letter.deleteRetainedTitle"));
    // Cancel and Confirm close the dialog through <form method="dialog">; the safe action has the first focus.
    const cancel = dialog.querySelector('form[method="dialog"] button[value="cancel"]') as HTMLButtonElement;
    expect(cancel.textContent).toBe(translate("en_US", "common.cancel"));
    expect(cancel.hasAttribute("autofocus")).toBe(true);
    expect(document.activeElement).toBe(cancel);

    await act(async () => pressEscape(dialog));
    expect(dialogEl()).toBeNull();
    expect(document.activeElement).toBe(button);
    expect(deleteLetter).not.toHaveBeenCalled();

    await act(async () => button.click());
    await act(async () => clickDialogButton(dialogEl() as HTMLDialogElement, "cancel"));
    expect(dialogEl()).toBeNull();
    expect(document.activeElement).toBe(button);
    expect(deleteLetter).not.toHaveBeenCalled();
  });

  it("deletes via the API once the dialog is confirmed", async () => {
    vi.mocked(deleteLetter).mockResolvedValueOnce(undefined);
    await render(<DeleteLetterButton letterId="l1" retainedOnDelete={false} />);
    await act(async () => trigger().click());
    const dialog = dialogEl() as HTMLDialogElement;
    expect((dialog.querySelector('button[value="confirm"]') as HTMLButtonElement).textContent).toBe(
      translate("en_US", "letter.deleteConfirmButton")
    );
    await act(async () => clickDialogButton(dialog, "confirm"));
    await act(async () => {
      await Promise.resolve();
    });
    expect(dialogEl()).toBeNull();
    expect(deleteLetter).toHaveBeenCalledWith("l1");
    expect(push).toHaveBeenCalledWith("/inbox?deleted=1");
  });

  it("says next to the button when the deletion fails, and keeps the button focusable", async () => {
    vi.mocked(deleteLetter).mockRejectedValueOnce(new ApiError(500, "INTERNAL"));
    await render(<DeleteLetterButton letterId="l1" retainedOnDelete={false} />);
    await act(async () => trigger().click());
    await act(async () => clickDialogButton(dialogEl() as HTMLDialogElement, "confirm"));
    await act(async () => {
      await Promise.resolve();
    });
    expect(push).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(translate("en_US", "error.INTERNAL"));
    expect(trigger().disabled).toBe(false);
    expect(trigger().hasAttribute("aria-disabled")).toBe(false);
  });

  it("wires troubling retention metadata through LetterDetailView for the author only", async () => {
    const retainedUntil = "2027-11-15T00:00:00.000Z";
    vi.mocked(getLetter).mockResolvedValueOnce(
      baseDetail({
        retainedOnDelete: true,
        retainedUntil,
        retainedReason: "AUTHOR_SUSPENDED",
        appealContact: "help@46hz.example"
      })
    );
    await render(<LetterDetailView />);
    const button = container.querySelector("button[aria-haspopup='dialog']") as HTMLButtonElement | null;
    expect(button).not.toBeNull();
    await act(async () => button!.click());
    const dialogText = dialogEl()?.textContent ?? "";
    expect(dialogText).toContain(translate("en_US", "letter.deleteRetainedTitle"));
    expect(dialogText).toContain("help@46hz.example");
    unmount();

    vi.mocked(getLetter).mockResolvedValueOnce(baseDetail({ isAuthor: false }));
    await render(<LetterDetailView />);
    expect(container.querySelector("button[aria-haspopup='dialog']")).toBeNull();
  });
});
