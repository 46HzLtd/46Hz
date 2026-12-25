// @vitest-environment jsdom
// Back from the check page used to empty the editor: 81 characters became 0. What was typed now stays in the tab's
// memory until the letter is sent or thrown away, or its letterbox closes.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
vi.mock("next/navigation", () => ({ useRouter: () => router }));
vi.mock("@/lib/api/endpoints", () => ({
  cancelLetterDraft: vi.fn(() => Promise.resolve({})),
  getAdminSession: vi.fn(),
  getMe: vi.fn(),
  getPublicConfig: vi.fn(),
  previewLetter: vi.fn(),
  writingSparks: vi.fn()
}));

import { LetterEditor } from "@/components/letter-editor";
import { cancelLetterDraft, getMe, previewLetter, writingSparks } from "@/lib/api/endpoints";
import type { MeResponse } from "@/lib/api/types.gen";
import { translate } from "@/lib/i18n";
import { SessionProvider, useSession, type SessionContextValue } from "@/lib/session/provider";
import { forgetUnsentLetter, keepUnsentLetter, unsentLetter } from "@/lib/unsent-letter";

const LETTER = "I moved last month, and the evenings feel long in a street I do not know yet.";
const labels = { title: "t", subtitle: "s", label: "l", placeholder: "p", review: "r" };

let root: Root | undefined;
let container: HTMLDivElement;
const settle = () => act(async () => void (await Promise.resolve()));

async function open(node: React.ReactNode) {
  root = createRoot(container);
  await act(async () => root?.render(node));
  await settle();
}

function leave() {
  act(() => root?.unmount());
  root = undefined;
}

const editor = () => container.querySelector("textarea") as HTMLTextAreaElement;

async function type(text: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(editor(), text);
    editor().dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function check(draftId: string) {
  vi.mocked(previewLetter).mockResolvedValueOnce({ id: draftId } as never);
  await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
  await settle();
  expect(router.push).toHaveBeenLastCalledWith(`/write/review?id=${draftId}`);
}

beforeEach(() => {
  container = document.createElement("div");
  document.body.appendChild(container);
});

afterEach(() => {
  leave();
  container.remove();
  forgetUnsentLetter();
  vi.clearAllMocks();
});

describe("a letter that was not sent yet", () => {
  it("is in the editor again after Back, and its new version replaces the draft of the old one", async () => {
    await open(<LetterEditor locale="en_US" labels={labels} />);
    await type(LETTER);
    await check("d1");
    leave();

    await open(<LetterEditor locale="en_US" labels={labels} />);
    expect(editor().value).toBe(LETTER);
    expect(cancelLetterDraft).not.toHaveBeenCalled();
    await type(`${LETTER} Do you know the feeling?`);
    await check("d2");
    expect(cancelLetterDraft).toHaveBeenCalledExactlyOnceWith("d1");
    expect(unsentLetter()).toEqual({ text: `${LETTER} Do you know the feeling?`, draftId: "d2" });
  });

  it("is in the editor again after a look at another page", async () => {
    await open(<LetterEditor locale="en_US" labels={labels} />);
    await type("I moved last");
    leave();
    await open(<LetterEditor locale="en_US" labels={labels} />);
    expect(editor().value).toBe("I moved last");
  });

  it("stays out of the browser's storage", async () => {
    await open(<LetterEditor locale="en_US" labels={labels} />);
    await type(LETTER);
    expect(JSON.stringify({ ...localStorage, ...sessionStorage })).not.toContain("evenings");
  });

  it("goes when its letterbox closes", async () => {
    vi.mocked(getMe).mockResolvedValue({ user: { id: "u1" }, staffRole: null, availableLocales: [] } as unknown as MeResponse);
    let session: SessionContextValue | undefined;
    function Probe() {
      session = useSession();
      return null;
    }
    await open(<SessionProvider><Probe /></SessionProvider>);
    keepUnsentLetter(LETTER);
    await act(async () => session?.clear("staff"));
    expect(unsentLetter()?.text).toBe(LETTER);
    await act(async () => session?.clear("user"));
    expect(unsentLetter()).toBeNull();
  });
});

describe("asking for a first line", () => {
  const ask = () =>
    act(async () => {
      [...container.querySelectorAll("button")].find((b) => b.textContent === translate("en_US", "write.aiSparksGet"))?.click();
    });

  it.each([
    ["none came", () => vi.mocked(writingSparks).mockResolvedValueOnce({ aiMode: "OFFLINE_FALLBACK", sparks: [], suggestedEmotionTags: [] } as never)],
    ["the server failed", () => vi.mocked(writingSparks).mockRejectedValueOnce(new Error("down"))]
  ])("says so when %s", async (_, answer) => {
    await open(<LetterEditor locale="en_US" labels={labels} />);
    answer();
    await ask();
    await settle();
    const status = [...container.querySelectorAll('[role="status"]')].map((node) => node.textContent);
    expect(status).toContain(translate("en_US", "write.aiSparksNone"));
  });
});
