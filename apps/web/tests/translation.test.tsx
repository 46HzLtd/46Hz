// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("@/lib/api/endpoints", () => ({
  translateContent: vi.fn(),
  translateAdminContent: vi.fn()
}));
vi.mock("@/lib/guards", () => ({
  useAuthErrorHandler: () => () => false
}));

import { TranslatedContentBox } from "@/components/translated-content-box";
import { ApiError } from "@/lib/api/client";
import { translateAdminContent, translateContent } from "@/lib/api/endpoints";
import { I18nProvider, translate } from "@/lib/i18n";
import { detectTextLocale, needsTranslationClient, toBcp47 } from "@/lib/translation-locale";

let container: HTMLDivElement | null = null;
let root: Root | null = null;

function mount(node: React.ReactElement, locale: "ko_KR" | "en_US" | "zh_CN" = "ko_KR") {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  act(() => {
    root?.render(<I18nProvider locale={locale}>{node}</I18nProvider>);
  });
  return container;
}

afterEach(() => {
  if (root) {
    act(() => root?.unmount());
    root = null;
  }
  if (container) {
    container.remove();
    container = null;
  }
  vi.clearAllMocks();
});

describe("translation-locale helpers", () => {
  it("detects Korean, English, Chinese, and Japanese while ignoring [...] redaction tokens", () => {
    expect(detectTextLocale("오늘 마음이 참 무거웠어요.")).toBe("ko_KR");
    expect(detectTextLocale("Today I met [이름] at [장소] and felt overwhelmed by everything.")).toBe("en_US");
    expect(detectTextLocale("今天在[장소]遇到了很多困难，心里很难过。")).toBe("zh_CN");
    expect(detectTextLocale("今日は本当に疲れました。")).toBe("ja_JP");
    expect(detectTextLocale("12345 !!! ...")).toBeNull();
  });

  it("checks whether a text needs translation into a target locale", () => {
    expect(needsTranslationClient("Today was genuinely exhausting.", "ko_KR")).toBe(true);
    expect(needsTranslationClient("오늘 하루가 너무 길고 힘들었어요.", "ko_KR")).toBe(false);
    expect(needsTranslationClient("오늘 하루가 너무 길고 힘들었어요.", "en_US")).toBe(true);
    expect(needsTranslationClient("今天心里很乱，不知道该怎么说。", "ko_KR")).toBe(true);
    expect(needsTranslationClient("...", "ko_KR")).toBe(false);
    expect(needsTranslationClient("Hello world", "debug")).toBe(false);
  });

  it("maps 46Hz locales to BCP 47 lang tags", () => {
    expect(toBcp47("ko_KR")).toBe("ko");
    expect(toBcp47("en_US")).toBe("en");
    expect(toBcp47("zh_CN")).toBe("zh-Hans");
    expect(toBcp47("ja_JP")).toBe("ja");
    expect(toBcp47(null)).toBeUndefined();
  });
});

describe("TranslatedContentBox", () => {
  it("renders pre-loaded auto-translation primary with a native <details> dropdown for original text", () => {
    const el = mount(
      <TranslatedContentBox
        variant="card"
        originalText="I felt really lonely this week after moving to a new city."
        initialTranslation={{
          sourceLocale: "en_US",
          targetLocale: "ko_KR",
          translatedText: "새 도시로 이사 온 뒤 이번 주 내내 참 외로웠어요."
        }}
        autoBadge
        headerTitle={translate("ko_KR", "translation.koreanPreviewTitle")}
        headerHint={translate("ko_KR", "translation.koreanPreviewHint")}
      />
    );

    const translated = el.querySelector('[data-testid="translated-text"]');
    expect(translated?.textContent).toBe("새 도시로 이사 온 뒤 이번 주 내내 참 외로웠어요.");
    expect(translated?.getAttribute("lang")).toBe("ko");
    expect(el.textContent).toContain(translate("ko_KR", "translation.autoTranslatedBadge"));
    expect(el.textContent).toContain("영어 → 한국어");

    // Native <details> disclosure with <summary> as first child and zero nested interactive controls.
    const details = el.querySelector('details[data-testid="translation-original-details"]');
    expect(details).not.toBeNull();
    expect(details?.firstElementChild?.tagName).toBe("SUMMARY");
    expect(details?.firstElementChild?.querySelector("button, a, input")).toBeNull();
    expect(details?.firstElementChild?.textContent).toContain("원문 보기 (영어)");

    const original = el.querySelector('[data-testid="translation-original-text"]');
    expect(original?.textContent).toBe("I felt really lonely this week after moving to a new city.");
    expect(original?.getAttribute("lang")).toBe("en");
    expect(translateContent).not.toHaveBeenCalled();
  });

  it("shows no translate button for same-language text", () => {
    const el = mount(
      <TranslatedContentBox
        originalText="오늘 밤은 조금 차분하게 숨을 고르고 싶어요."
        targetType="LETTER"
        targetId="letter-1"
        targetLocale="ko_KR"
        scope="user"
        translationEnabled
      />
    );

    expect(el.textContent).toContain("오늘 밤은 조금 차분하게 숨을 고르고 싶어요.");
    expect(el.querySelector('[data-testid="translate-action-button"]')).toBeNull();
  });

  it("translates foreign text on click (user scope) and shows cached badge + <details> original", async () => {
    vi.mocked(translateContent).mockResolvedValueOnce({
      targetType: "LETTER",
      targetId: "letter-en-1",
      cached: true,
      translation: {
        sourceLocale: "en_US",
        targetLocale: "ko_KR",
        translatedText: "요즘 밤마다 잠들기가 쉽지 않아요."
      }
    });

    const el = mount(
      <TranslatedContentBox
        originalText="Lately it has been hard to fall asleep at night."
        targetType="LETTER"
        targetId="letter-en-1"
        targetLocale="ko_KR"
        scope="user"
        translationEnabled
      />
    );

    const button = el.querySelector('[data-testid="translate-action-button"]') as HTMLButtonElement;
    expect(button).not.toBeNull();
    expect(button.type).toBe("button");
    expect(button.textContent).toContain(translate("ko_KR", "translation.translateButton"));

    await act(async () => {
      button.click();
    });
    await act(async () => {
      await Promise.resolve();
    });

    expect(translateContent).toHaveBeenCalledTimes(1);
    expect(translateContent).toHaveBeenCalledWith({
      targetType: "LETTER",
      targetId: "letter-en-1",
      targetLocale: "ko_KR"
    });
    expect(el.querySelector('[data-testid="translated-text"]')?.textContent).toBe("요즘 밤마다 잠들기가 쉽지 않아요.");
    expect(el.textContent).toContain(translate("ko_KR", "translation.cachedBadge"));
    expect(el.querySelector('[data-testid="translation-original-text"]')?.textContent).toBe(
      "Lately it has been hard to fall asleep at night."
    );
  });

  it("uses admin endpoint and Korean label in admin scope, and recovers cleanly on retry after AI_UNAVAILABLE", async () => {
    vi.mocked(translateAdminContent)
      .mockRejectedValueOnce(new ApiError(503, "AI_UNAVAILABLE"))
      .mockResolvedValueOnce({
        targetType: "REPLY",
        targetId: "reply-zh-1",
        cached: false,
        translation: {
          sourceLocale: "zh_CN",
          targetLocale: "ko_KR",
          translatedText: "당신의 마음이 조금이라도 가벼워지길 바라요."
        }
      });

    const el = mount(
      <TranslatedContentBox
        originalText="希望你的心情能稍微轻松一点。"
        targetType="REPLY"
        targetId="reply-zh-1"
        targetLocale="ko_KR"
        scope="admin"
        translationEnabled
      />
    );

    const button = el.querySelector('[data-testid="translate-action-button"]') as HTMLButtonElement;
    expect(button.textContent).toContain(translate("ko_KR", "translation.translateToKoreanButton"));

    // First click fails with 503 AI_UNAVAILABLE.
    await act(async () => {
      button.click();
    });
    await act(async () => {
      await Promise.resolve();
    });

    const alert = el.querySelector('[data-testid="translation-error"]');
    expect(alert?.getAttribute("role")).toBe("alert");
    expect(alert?.textContent).toBe(translate("ko_KR", "translation.unavailable"));
    expect(button.textContent).toContain(translate("ko_KR", "translation.retryButton"));

    // Retry succeeds.
    await act(async () => {
      button.click();
    });
    await act(async () => {
      await Promise.resolve();
    });

    expect(translateAdminContent).toHaveBeenCalledTimes(2);
    expect(el.querySelector('[data-testid="translation-error"]')).toBeNull();
    expect(el.querySelector('[data-testid="translated-text"]')?.textContent).toBe(
      "당신의 마음이 조금이라도 가벼워지길 바라요."
    );
    expect(el.querySelector('[data-testid="translation-original-text"]')?.getAttribute("lang")).toBe("zh-Hans");
  });

  it("renders nothing for same-language text and only the translate button for foreign text when hideOriginalWhenUntranslated is set", () => {
    const sameLang = mount(
      <TranslatedContentBox
        originalText="이미 한국어로 작성된 편지예요."
        targetType="LETTER"
        targetId="letter-ko"
        targetLocale="ko_KR"
        scope="user"
        translationEnabled
        hideOriginalWhenUntranslated
      />
    );
    expect(sameLang.innerHTML).toBe("");

    act(() => root?.unmount());
    sameLang.remove();
    root = null;
    container = null;

    const foreign = mount(
      <TranslatedContentBox
        originalText="This letter is written in English and needs a button only."
        targetType="LETTER"
        targetId="letter-en"
        targetLocale="ko_KR"
        scope="user"
        translationEnabled
        hideOriginalWhenUntranslated
      />
    );
    expect(foreign.textContent).not.toContain("This letter is written in English");
    expect(foreign.querySelector('[data-testid="translate-action-button"]')).not.toBeNull();
  });
});
