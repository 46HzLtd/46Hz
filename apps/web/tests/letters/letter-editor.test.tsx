// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from "vitest";
import React, { act } from "react";
import { createRoot } from "react-dom/client";
import { LetterEditor } from "@/components/letter-editor";
import { ApiError } from "@/lib/api/client";
import { getPublicConfig, previewLetter } from "@/lib/api/endpoints";
import { ConfigValidationDefaults, type PublicConfig } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { translate } from "@/lib/i18n";
import { forgetUnsentLetter } from "@/lib/unsent-letter";

afterEach(() => {
  vi.clearAllMocks();
  forgetUnsentLetter();
});

// The editor posts through the typed API client and navigates with the app router.
vi.mock("@/lib/api/endpoints", () => ({
  getPublicConfig: vi.fn(),
  previewLetter: vi.fn(),
  writingSparks: vi.fn()
}));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() })
}));

describe("LetterEditor length rules", () => {
  const labels = { title: "t", subtitle: "s", label: "l", placeholder: "p", review: "r" };
  const counter = (min: number) => translate("en_US", "write.counter", { current: "0", min: String(min) });

  it("counts against the generated default, then the minimum from /config/public", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(<LetterEditor locale="en_US" labels={labels} />);
    });
    expect((container.querySelector("textarea") as HTMLTextAreaElement).minLength).toBe(ConfigValidationDefaults.letterMin);
    expect(container.textContent).toContain(counter(ConfigValidationDefaults.letterMin));

    const letterMin = ConfigValidationDefaults.letterMin + 15;
    vi.mocked(getPublicConfig).mockResolvedValue({
      ai: { enabled: false, replyCoach: false, resonanceMatch: false, writingSparks: false },
      validation: { ...ConfigValidationDefaults, letterMin }
    } as unknown as PublicConfig);
    await act(async () => {
      root.render(
        <ConfigProvider>
          <LetterEditor locale="en_US" labels={labels} />
        </ConfigProvider>
      );
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(getPublicConfig).toHaveBeenCalledTimes(1);
    expect((container.querySelector("textarea") as HTMLTextAreaElement).minLength).toBe(letterMin);
    expect(container.textContent).toContain(counter(letterMin));
    act(() => root.unmount());
    container.remove();
  });
});

describe("LetterEditor Prompt Replacement UX", () => {
  const defaultLabels = {
    title: "편지 쓰기",
    subtitle: "익명으로 따뜻한 마음을 전해보세요.",
    label: "마음 담기",
    placeholder: "솔직한 마음을 적어보세요...",
    review: "검토하기"
  };

  it("replaces starter prompt when another prompt is clicked before typing custom text", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);

    await act(async () => {
      root.render(<LetterEditor locale="ko_KR" labels={defaultLabels} />);
    });

    const textarea = container.querySelector("textarea") as HTMLTextAreaElement;
    expect(textarea.value).toBe("");

    // Find all prompt buttons in the sparks section
    const promptButtons = Array.from(container.querySelectorAll("button")).filter(
      (btn) =>
        btn.textContent?.includes("이야기") ||
        btn.textContent?.includes("속마음") ||
        btn.textContent?.includes("위로") ||
        btn.textContent?.includes("마음에게")
    );

    expect(promptButtons.length).toBe(4);

    const btn1 = promptButtons[0] as HTMLButtonElement;
    const btn2 = promptButtons[1] as HTMLButtonElement;
    const btn3 = promptButtons[2] as HTMLButtonElement;

    // 1. Click first prompt button
    await act(async () => {
      btn1.click();
    });
    expect(textarea.value).toContain(btn1.textContent?.trim());
    expect(btn1.getAttribute("aria-pressed")).toBe("true");
    expect(btn2.getAttribute("aria-pressed")).toBe("false");

    // 2. Click second prompt button without typing -> Replaces first
    await act(async () => {
      btn2.click();
    });
    expect(textarea.value).not.toContain(btn1.textContent?.trim());
    expect(textarea.value).toContain(btn2.textContent?.trim());
    expect(btn2.getAttribute("aria-pressed")).toBe("true");
    expect(btn1.getAttribute("aria-pressed")).toBe("false");

    // 3. Click third prompt button without typing -> Replaces second
    await act(async () => {
      btn3.click();
    });
    expect(textarea.value).not.toContain(btn2.textContent?.trim());
    expect(textarea.value).toContain(btn3.textContent?.trim());
    expect(btn3.getAttribute("aria-pressed")).toBe("true");
    expect(btn2.getAttribute("aria-pressed")).toBe("false");

    // 4. User types custom content into the textarea
    await act(async () => {
      const nativeSetter = Object.getOwnPropertyDescriptor(
        window.HTMLTextAreaElement.prototype,
        "value"
      )?.set;
      nativeSetter?.call(textarea, `${textarea.value} 오늘 정말 힘든 하루였어.`);
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
      textarea.dispatchEvent(new Event("change", { bubbles: true }));
    });

    const typedContent = textarea.value;

    // 5. Click the first prompt again after typing custom content -> Protected
    await act(async () => {
      btn1.click();
    });
    expect(textarea.value).toBe(typedContent);

    // 6. User clears the textarea completely
    await act(async () => {
      const nativeSetter = Object.getOwnPropertyDescriptor(
        window.HTMLTextAreaElement.prototype,
        "value"
      )?.set;
      nativeSetter?.call(textarea, "");
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
      textarea.dispatchEvent(new Event("change", { bubbles: true }));
    });

    expect(textarea.value).toBe("");

    // 7. Clicking prompt on cleared textarea works again
    await act(async () => {
      btn1.click();
    });
    expect(textarea.value).toContain(btn1.textContent?.trim());
    expect(btn1.getAttribute("aria-pressed")).toBe("true");
    act(() => root.unmount());
    container.remove();
  });
});

describe("LetterEditor inline validation feedback", () => {
  const koLabels = {
    title: "편지 쓰기",
    subtitle: "익명으로 따뜻한 마음을 전해보세요.",
    label: "편지 내용",
    placeholder: "솔직한 마음을 적어보세요...",
    review: "편지 검토하기"
  };

  async function typeText(textarea: HTMLTextAreaElement, value: string) {
    const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, "value")?.set;
    await act(async () => {
      setter?.call(textarea, value);
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
    });
  }

  it("shows no premature error on load, then explains exact remaining chars in red on blocked submit and clears once valid", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    const min = ConfigValidationDefaults.letterMin;

    await act(async () => {
      root.render(<LetterEditor locale="ko_KR" labels={koLabels} />);
    });

    const form = container.querySelector("form") as HTMLFormElement;
    const textarea = container.querySelector("textarea#rawText") as HTMLTextAreaElement;

    // Initial load: required badge visible, no premature invalid state.
    expect(form.noValidate).toBe(true);
    expect(textarea.getAttribute("aria-invalid")).toBe("false");
    expect(container.querySelector("#rawText-error")).toBeNull();
    expect(container.textContent).toContain(translate("ko_KR", "common.requiredTag"));

    // Submitting empty blocks API call and explains minimum required characters.
    await act(async () => {
      form.requestSubmit();
    });
    expect(previewLetter).not.toHaveBeenCalled();
    expect(textarea.getAttribute("aria-invalid")).toBe("true");
    expect(textarea.getAttribute("aria-describedby")).toBe("rawText-counter rawText-error");
    expect(document.activeElement).toBe(textarea);
    expect(container.querySelector("#rawText-error")?.getAttribute("role")).toBe("alert");
    expect(container.querySelector("#rawText-error")?.textContent).toBe(
      translate("ko_KR", "write.errorEmpty", { min: String(min) })
    );

    // Typing a short draft updates the exact remaining count, and submitting keeps it blocked.
    const shortText = "열 글자 짧은 편지";
    const shortLen = [...shortText.trim()].length;
    await typeText(textarea, shortText);
    await act(async () => {
      form.requestSubmit();
    });
    expect(previewLetter).not.toHaveBeenCalled();
    expect(container.querySelector("#rawText-error")?.textContent).toBe(
      translate("ko_KR", "write.errorTooShort", {
        current: String(shortLen),
        min: String(min),
        remaining: String(min - shortLen)
      })
    );
    expect(container.querySelector('[data-testid="rawText-remaining-badge"]')?.textContent).toBe(
      translate("ko_KR", "write.remainingBadge", { remaining: String(min - shortLen) })
    );

    // Reaching minLength clears the invalid state immediately while typing.
    await typeText(textarea, "가".repeat(min));
    expect(textarea.getAttribute("aria-invalid")).toBe("false");
    expect(textarea.getAttribute("aria-describedby")).toBe("rawText-counter");
    expect(container.querySelector("#rawText-error")).toBeNull();

    // Exceeding maxLength blocks submission with a clear over-limit explanation.
    const max = ConfigValidationDefaults.letterMax;
    await typeText(textarea, "가".repeat(max + 3));
    await act(async () => {
      form.requestSubmit();
    });
    expect(previewLetter).not.toHaveBeenCalled();
    expect(textarea.getAttribute("aria-invalid")).toBe("true");
    expect(container.querySelector("#rawText-error")?.textContent).toBe(
      translate("ko_KR", "write.errorTooLong", {
        current: String(max + 3),
        max: String(max),
        excess: "3"
      })
    );

    act(() => root.unmount());
    container.remove();
  });

  it("stays quiet when blurring an untouched empty textarea, and warns politely on blur after typing short text", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);

    await act(async () => {
      root.render(<LetterEditor locale="ko_KR" labels={koLabels} />);
    });

    const textarea = container.querySelector("textarea#rawText") as HTMLTextAreaElement;
    await act(async () => {
      textarea.focus();
      textarea.blur();
    });
    expect(textarea.getAttribute("aria-invalid")).toBe("false");
    expect(container.querySelector("#rawText-error")).toBeNull();

    await typeText(textarea, "짧은 글");
    await act(async () => {
      textarea.focus();
      textarea.blur();
    });
    expect(textarea.getAttribute("aria-invalid")).toBe("true");
    expect(container.querySelector("#rawText-error")?.getAttribute("role")).toBe("status");

    act(() => root.unmount());
    container.remove();
  });
});

describe("LetterEditor spam protection & clipboard preservation", () => {
  const koLabels = {
    title: "편지 쓰기",
    subtitle: "익명으로 따뜻한 마음을 전해보세요.",
    label: "편지 내용",
    placeholder: "솔직한 마음을 적어보세요...",
    review: "편지 검토하기"
  };

  async function typeText(textarea: HTMLTextAreaElement, value: string) {
    const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, "value")?.set;
    await act(async () => {
      setter?.call(textarea, value);
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
    });
  }

  it.each([
    ["spam_links", "write.spamReasonLinks"],
    ["spam_repetitive", "write.spamReasonRepetitive"],
    ["spam_duplicate", "write.spamReasonDuplicate"],
    ["spam_ai", "write.spamReasonAi"]
  ] as const)(
    "preserves the original letter, auto-copies to clipboard, and explains %s on SPAM_DETECTED",
    async (fieldCode, reasonKey) => {
      const writeText = vi.fn().mockResolvedValue(undefined);
      Object.defineProperty(navigator, "clipboard", {
        value: { writeText },
        configurable: true
      });
      vi.mocked(previewLetter).mockRejectedValueOnce(
        new ApiError(422, "SPAM_DETECTED", [{ field: "rawText", code: fieldCode }])
      );

      const container = document.createElement("div");
      document.body.appendChild(container);
      const root = createRoot(container);
      await act(async () => {
        root.render(<LetterEditor locale="ko_KR" labels={koLabels} />);
      });

      const original =
        "오늘 마음이 너무 무거워서 누군가에게 진심을 털어놓고 싶었는데 우연히 링크가 들어갔어요.";
      const textarea = container.querySelector("textarea#rawText") as HTMLTextAreaElement;
      const form = container.querySelector("form") as HTMLFormElement;
      await typeText(textarea, original);

      await act(async () => {
        form.requestSubmit();
      });
      await act(async () => {
        await Promise.resolve();
      });

      // Original text MUST stay intact in the editor AND be auto-copied to clipboard.
      expect(textarea.value).toBe(original);
      expect(writeText).toHaveBeenCalledWith(original);

      const notice = container.querySelector('[data-testid="spam-blocked-notice"]');
      expect(notice?.getAttribute("role")).toBe("alert");
      expect(notice?.textContent).toContain(translate("ko_KR", "write.spamNoticeTitle"));
      expect(container.querySelector('[data-testid="spam-blocked-reason"]')?.textContent).toBe(
        translate("ko_KR", reasonKey)
      );
      expect(container.querySelector('[data-testid="spam-clipboard-status"]')?.textContent).toContain(
        translate("ko_KR", "write.spamClipboardCopied")
      );
      expect(notice?.textContent).toContain(translate("ko_KR", "write.spamReassurance"));

      // Manual copy button copies again and confirms feedback.
      const copyBtn = container.querySelector('[data-testid="spam-copy-button"]') as HTMLButtonElement;
      await act(async () => {
        copyBtn.click();
      });
      expect(writeText).toHaveBeenCalledTimes(2);
      expect(copyBtn.textContent).toContain(translate("ko_KR", "write.spamCopiedButton"));

      act(() => root.unmount());
      container.remove();
    }
  );

  it("shows calm clipboard fallback when browser clipboard write is denied while keeping original text", async () => {
    const writeText = vi.fn().mockRejectedValue(new Error("permission denied"));
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true
    });
    vi.mocked(previewLetter).mockRejectedValueOnce(
      new ApiError(422, "SPAM_DETECTED", [{ field: "rawText", code: "spam_duplicate" }])
    );

    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(<LetterEditor locale="ko_KR" labels={koLabels} />);
    });

    const original = "방금 보낸 편지를 조금 고쳐서 다시 보내려던 참이었는데 내용이 거의 같았어요.";
    const textarea = container.querySelector("textarea#rawText") as HTMLTextAreaElement;
    const form = container.querySelector("form") as HTMLFormElement;
    await typeText(textarea, original);

    await act(async () => {
      form.requestSubmit();
    });
    await act(async () => {
      await Promise.resolve();
    });

    expect(textarea.value).toBe(original);
    expect(container.querySelector('[data-testid="spam-clipboard-status"]')?.textContent).toContain(
      translate("ko_KR", "write.spamClipboardFallback")
    );

    act(() => root.unmount());
    container.remove();
  });
});
