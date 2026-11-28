// @vitest-environment jsdom
import { describe, it, expect, vi } from "vitest";
import React, { act } from "react";
import { createRoot } from "react-dom/client";
import { LetterEditor } from "@/components/letter-editor";
import { getPublicConfig } from "@/lib/api/endpoints";
import { ConfigValidationDefaults, type PublicConfig } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { translate } from "@/lib/i18n";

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
  });
});
