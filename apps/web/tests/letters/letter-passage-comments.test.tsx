// @vitest-environment jsdom
import { describe, it, expect, vi } from "vitest";
import React, { act } from "react";
import { createRoot } from "react-dom/client";
import { LetterPassageComments } from "@/components/letter-passage-comments";
import { createComment, deleteComment } from "@/lib/api/endpoints";
import { ApiError } from "@/lib/api/client";
import { createTranslator } from "@/lib/i18n/translator";
import { clickDialogButton, installDialogPolyfill } from "../ui/dialog-polyfill";

vi.mock("@/lib/api/endpoints", () => ({
  createComment: vi.fn(),
  deleteComment: vi.fn()
}));

/** Types into a controlled field the way a user does (React listens for `input`). */
function typeInto(field: HTMLTextAreaElement, text: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
  setter?.call(field, text);
  field.dispatchEvent(new Event("input", { bubbles: true }));
}

describe("LetterPassageComments", () => {
  it("keeps what the user wrote when the server refuses the comment", async () => {
    const t = createTranslator("ko_KR");
    vi.mocked(createComment).mockRejectedValue(new ApiError(409, "COMMENT_LIMIT_REACHED"));
    const changed = vi.fn();
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(<LetterPassageComments letterId="l1" comments={[]} onChanged={changed} t={t} />);
    });
    const add = [...container.querySelectorAll("button")].find((b) => b.textContent === t("comment.add"));
    await act(async () => add?.click());
    const quote = container.querySelector("#comment-selectedText") as HTMLInputElement;
    const setQuote = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    await act(async () => {
      setQuote?.call(quote, "마음");
      quote.dispatchEvent(new Event("input", { bubbles: true }));
    });

    const content = container.querySelector("textarea") as HTMLTextAreaElement;
    await act(async () => typeInto(content, "이 문장에 오래 머물렀어요."));
    await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
    await act(async () => {
      await Promise.resolve();
    });

    // Only what the user wrote: no origin probe id travels with the comment any more.
    expect(createComment).toHaveBeenCalledWith("l1", {
      content: "이 문장에 오래 머물렀어요.",
      selectedText: "마음"
    });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(t("error.COMMENT_LIMIT_REACHED"));
    // Only a comment the crisis screen kept back points to the support resources.
    expect(container.querySelector('[role="alert"] a')).toBeNull();
    expect((container.querySelector("textarea") as HTMLTextAreaElement).value).toBe("이 문장에 오래 머물렀어요.");
    expect((container.querySelector("#comment-selectedText") as HTMLInputElement).value).toBe("마음");
    expect(changed).not.toHaveBeenCalled();

    // Accepted: the composer closes and the letter refetches.
    vi.mocked(createComment).mockResolvedValue({
      id: "c1",
      isMine: true,
      canDelete: true,
      selectedText: "마음",
      content: "이 문장에 오래 머물렀어요.",
      createdAt: "2026-11-13T00:00:00Z"
    });
    await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
    await act(async () => {
      await Promise.resolve();
    });
    expect(container.querySelector("textarea")).toBeNull();
    expect(changed).toHaveBeenCalledTimes(1);

    act(() => root.unmount());
    container.remove();
  });

  it("moves focus into the composer when it opens and back to the Add button when it closes", async () => {
    const t = createTranslator("en_US");
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(<LetterPassageComments letterId="l1" comments={[]} t={t} />);
    });
    const add = [...container.querySelectorAll("button")].find((b) => b.textContent === t("comment.add")) as HTMLButtonElement;
    expect(add.getAttribute("aria-expanded")).toBe("false");
    add.focus();
    await act(async () => add.click());
    // No passage quoted yet: the quote field comes first.
    expect(document.activeElement?.id).toBe("comment-selectedText");
    // The Add button stays on the page while the composer is open.
    expect(add.isConnected).toBe(true);
    expect(add.getAttribute("aria-expanded")).toBe("true");

    const cancel = [...container.querySelectorAll("form button")].find(
      (b) => b.textContent === t("common.cancel")
    ) as HTMLButtonElement;
    await act(async () => cancel.click());
    expect(container.querySelector("form")).toBeNull();
    expect(document.activeElement).toBe(add);

    // A passage chosen in the letter ("Comment on selection") opens the composer on the comment field.
    await act(async () => {
      root.render(<LetterPassageComments letterId="l1" comments={[]} prefilledSelectedText="a quiet line" t={t} />);
    });
    expect(document.activeElement?.id).toBe("comment-content");

    act(() => root.unmount());
    container.remove();
  });

  it("deletes a comment only after the confirmation dialog, then focuses the section heading and says so", async () => {
    installDialogPolyfill();
    const t = createTranslator("en_US");
    vi.mocked(deleteComment).mockResolvedValue(undefined);
    const changed = vi.fn();
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    const comment = {
      id: "c1",
      isMine: true,
      canDelete: true,
      selectedText: "",
      content: "Stayed with me.",
      createdAt: "2026-11-13T00:00:00Z"
    };
    await act(async () => {
      root.render(<LetterPassageComments letterId="l1" comments={[comment]} onChanged={changed} t={t} />);
    });
    // The count is read with its unit.
    expect(container.querySelector(".sr-only")?.textContent).toBe(t("comment.countLabel", { count: "1" }));

    const remove = [...container.querySelectorAll("button")].find((b) => b.textContent === t("comment.delete")) as HTMLButtonElement;
    remove.focus();
    await act(async () => remove.click());
    const dialog = container.querySelector("dialog") as HTMLDialogElement;
    expect(dialog.textContent).toContain(t("comment.deleteConfirmTitle"));
    expect(dialog.textContent).toContain(t("comment.deleteConfirmDesc"));
    expect(deleteComment).not.toHaveBeenCalled();

    await act(async () => clickDialogButton(dialog, "cancel"));
    expect(deleteComment).not.toHaveBeenCalled();

    await act(async () => remove.click());
    await act(async () => clickDialogButton(container.querySelector("dialog") as HTMLDialogElement, "confirm"));
    await act(async () => {
      await Promise.resolve();
    });
    expect(deleteComment).toHaveBeenCalledWith("c1");
    expect(changed).toHaveBeenCalledTimes(1);
    expect(document.activeElement?.tagName).toBe("H2");
    expect(document.activeElement?.textContent).toBe(t("comment.title"));
    expect(container.querySelector('[role="status"]')?.textContent).toBe(t("comment.deleted"));

    act(() => root.unmount());
    container.remove();
  });

  it.each(["COMMENT_CRISIS_SIGNAL", "COMMENT_BLOCKED"] as const)(
    "points the writer to the support resources when the crisis screen keeps a comment back (%s)",
    async (code) => {
      const t = createTranslator("ko_KR");
      vi.mocked(createComment).mockRejectedValue(new ApiError(422, code));
      const container = document.createElement("div");
      document.body.appendChild(container);
      const root = createRoot(container);
      await act(async () => {
        root.render(<LetterPassageComments letterId="l1" comments={[]} t={t} />);
      });
      const add = [...container.querySelectorAll("button")].find((b) => b.textContent === t("comment.add"));
      await act(async () => add?.click());
      const content = container.querySelector("textarea") as HTMLTextAreaElement;
      await act(async () => typeInto(content, "요즘은 정말 버티기 힘들어요."));
      await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
      await act(async () => {
        await Promise.resolve();
      });

      const alert = container.querySelector('[role="alert"]');
      expect(alert?.querySelector("p")?.textContent).toBe(t(`error.${code}`));
      const link = alert?.querySelector("a");
      expect(link?.getAttribute("href")).toBe("/support-resources");
      expect(link?.textContent).toBe(t("home.crisisButton"));
      expect(link?.className).toContain("min-h-[44px]");
      // What the writer typed stays, as with any refused comment.
      expect((container.querySelector("textarea") as HTMLTextAreaElement).value).toBe("요즘은 정말 버티기 힘들어요.");

      act(() => root.unmount());
      container.remove();
    }
  );
});
