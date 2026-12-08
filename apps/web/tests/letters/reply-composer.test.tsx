// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot } from "react-dom/client";

vi.mock("@/lib/api/endpoints", () => ({
  coachReply: vi.fn(),
  getPublicConfig: vi.fn(),
  submitReply: vi.fn()
}));
const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
vi.mock("next/navigation", () => ({
  useRouter: () => router
}));

import { ReplyComposer, coachErrorKey } from "@/components/reply-composer";
import { ApiError } from "@/lib/api/client";
import { coachReply, getPublicConfig, submitReply } from "@/lib/api/endpoints";
import { ConfigValidationDefaults, type PublicConfig } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, translate } from "@/lib/i18n";

const LABELS = {
  coach: "coach",
  coachSuggestions: "suggestions",
  finalReply: "final",
  flags: "flags: {flags}",
  placeholder: "placeholder",
  send: "send",
  startOver: "start over",
  yourReply: "your reply"
};

afterEach(() => {
  vi.clearAllMocks();
  document.body.innerHTML = "";
});

describe("coachErrorKey (§5.5 mapping)", () => {
  const bounds = { replyMin: 10, replyMax: 20 };

  it.each([
    ["RATE_LIMITED", 429, "reply.errorNotAvailable"],
    ["NOT_FOUND", 404, "reply.errorNotAvailable"],
    ["INELIGIBLE_LETTER", 409, "reply.errorNotAvailable"],
    ["CANNOT_REPLY_OWN_LETTER", 403, "reply.errorNotAvailable"],
    ["ALREADY_REPLIED", 409, "reply.errorAlreadyReplied"],
    ["RESONANCE_LIMIT_REACHED", 409, "reply.errorResonanceFull"],
    ["LOCKED_BY_ANOTHER", 423, "reply.errorLockedByOther"],
    ["LEASE_REQUIRED", 409, "error.LEASE_REQUIRED"],
    ["AI_UNAVAILABLE", 503, "error.AI_UNAVAILABLE"]
  ] as const)("%s → %s", (code, status, key) => {
    expect(coachErrorKey(new ApiError(status, code), "a".repeat(15), bounds)).toBe(key);
  });

  it("names the length bound a rejected draft missed, counted like the server (trimmed UTF-16 units)", () => {
    const rejected = new ApiError(422, "VALIDATION_FAILED");
    expect(coachErrorKey(rejected, "", bounds)).toBe("reply.errorTooShort");
    expect(coachErrorKey(rejected, `  ${"a".repeat(9)}\n\n  `, bounds)).toBe("reply.errorTooShort");
    expect(coachErrorKey(rejected, "a".repeat(21), bounds)).toBe("reply.errorTooLong");
    // 11 code points, 22 UTF-16 units: over the maximum for the server.
    expect(coachErrorKey(rejected, "\u{1F600}".repeat(11), bounds)).toBe("reply.errorTooLong");
    // Within both bounds the server rejected something else: the generic copy, never "write a little more".
    expect(coachErrorKey(rejected, "a".repeat(10), bounds)).toBe("error.VALIDATION_FAILED");
    expect(coachErrorKey(rejected, "a".repeat(20), bounds)).toBe("error.VALIDATION_FAILED");
  });

  it("maps non-API failures to error.INTERNAL", () => {
    expect(coachErrorKey(new Error("boom"), "", bounds)).toBe("error.INTERNAL");
  });
});

async function setValue(element: HTMLTextAreaElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, "value")?.set;
  await act(async () => {
    setter?.call(element, value);
    element.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function submit(form: HTMLFormElement) {
  await act(async () => {
    form.requestSubmit();
  });
  await act(async () => {
    await Promise.resolve();
  });
}

describe("ReplyComposer", () => {
  it("counts against the generated default, then the minimum from /config/public", async () => {
    const counter = (min: number) => translate("en_US", "reply.counter", { current: "0", min: String(min) });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <I18nProvider locale="en_US">
          <ReplyComposer letterId="l1" locale="en_US" labels={LABELS} />
        </I18nProvider>
      );
    });
    expect(container.textContent).toContain(counter(ConfigValidationDefaults.replyMin));

    const replyMin = ConfigValidationDefaults.replyMin + 5;
    vi.mocked(getPublicConfig).mockResolvedValue({
      validation: { ...ConfigValidationDefaults, replyMin }
    } as unknown as PublicConfig);
    await act(async () => {
      root.render(
        <ConfigProvider>
          <I18nProvider locale="en_US">
            <ReplyComposer letterId="l1" locale="en_US" labels={LABELS} />
          </I18nProvider>
        </ConfigProvider>
      );
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(getPublicConfig).toHaveBeenCalledTimes(1);
    expect(container.textContent).toContain(counter(replyMin));
    act(() => root.unmount());
  });

  it("renders the mapped coach error inline with the minimum from /config/public and keeps the draft", async () => {
    const replyMin = ConfigValidationDefaults.replyMin + 5;
    vi.mocked(getPublicConfig).mockResolvedValue({
      validation: { ...ConfigValidationDefaults, replyMin }
    } as unknown as PublicConfig);
    vi.mocked(coachReply).mockRejectedValueOnce(new ApiError(422, "VALIDATION_FAILED"));
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <ConfigProvider>
          <I18nProvider locale="en_US">
            <ReplyComposer letterId="l1" locale="en_US" labels={LABELS} />
          </I18nProvider>
        </ConfigProvider>
      );
    });
    await act(async () => {
      await Promise.resolve();
    });
    const draft = container.querySelector("textarea#replyText") as HTMLTextAreaElement;
    await setValue(draft, "short draft");
    await submit(draft.form as HTMLFormElement);
    const alert = container.querySelector("#reply-error");
    expect(alert?.textContent).toBe(`Please write a little more (at least ${replyMin} characters).`);
    expect(draft.getAttribute("aria-invalid")).toBe("true");
    expect(draft.value).toBe("short draft");
    act(() => root.unmount());
  });

  it("says coaching is unavailable when no model coached the draft, shows no tone scores, and sends the typed reply", async () => {
    // The server's fallback returns the draft unchanged with placeholder scores: they are not an AI diagnosis.
    vi.mocked(getPublicConfig).mockResolvedValue({ validation: ConfigValidationDefaults } as unknown as PublicConfig);
    const text = "Moving somewhere new for work is lonely, and I am glad you wrote it down.";
    vi.mocked(coachReply).mockResolvedValueOnce({
      aiMode: "OFFLINE_FALLBACK",
      coachedText: text,
      flags: [],
      letterId: "l1",
      metrics: { empathy: 85, gentleness: 85, nonJudgmental: 85 },
      rawText: text,
      reframings: [],
      suggestions: []
    });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <ConfigProvider>
          <I18nProvider locale="en_US">
            <ReplyComposer letterId="l1" locale="en_US" labels={LABELS} />
          </I18nProvider>
        </ConfigProvider>
      );
    });
    const draft = container.querySelector("textarea#replyText") as HTMLTextAreaElement;
    const coachButton = draft.form?.querySelector('button[type="submit"]');
    await setValue(draft, text);
    await submit(draft.form as HTMLFormElement);
    expect(container.querySelector("#reply-coach-notice")?.textContent).toBe(translate("en_US", "reply.coachUnavailable"));
    expect(container.textContent).not.toContain(translate("en_US", "reply.toneRadar"));
    expect(container.textContent).not.toContain("85%");
    expect(draft.value).toBe(text);
    expect(draft.getAttribute("aria-invalid")).toBeNull();

    // The notice promises the reply can go for review as it is: the draft form's button now sends it. It is the same
    // button element (focus stays on it), and it sends the draft as it reads when pressed.
    expect(container.querySelector("textarea#coachedText")).toBeNull();
    const button = draft.form?.querySelector('button[type="submit"]') as HTMLButtonElement;
    expect(button).toBe(coachButton);
    expect(button.textContent).toBe(LABELS.send);
    expect(button.getAttribute("aria-describedby")).toBe("reply-draft-origin-notice");
    expect(container.querySelector("#reply-draft-origin-notice")).not.toBeNull();
    const edited = `${text} Take care of yourself this week.`;
    await setValue(draft, edited);
    vi.mocked(submitReply).mockResolvedValueOnce({
      reply: { id: "r1", letterId: "l1", status: "PENDING", coachedText: edited, createdAt: "2026-11-26T00:00:00Z" },
      routedToSupport: false
    });
    await submit(draft.form as HTMLFormElement);
    expect(coachReply).toHaveBeenCalledTimes(1);
    expect(submitReply).toHaveBeenCalledWith({ letterId: "l1", rawText: edited, coachedText: edited });
    expect(router.push).toHaveBeenCalledWith("/inbox?replySubmitted=1");
    act(() => root.unmount());
  });

  it("asks a draft over the maximum from /config/public to be shorter, not longer", async () => {
    // Well inside the generated bounds, so only the live maximum makes this draft too long.
    const replyMax = ConfigValidationDefaults.replyMin + 10;
    vi.mocked(getPublicConfig).mockResolvedValue({
      validation: { ...ConfigValidationDefaults, replyMax }
    } as unknown as PublicConfig);
    vi.mocked(coachReply).mockRejectedValueOnce(new ApiError(422, "VALIDATION_FAILED"));
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <ConfigProvider>
          <I18nProvider locale="en_US">
            <ReplyComposer letterId="l1" locale="en_US" labels={LABELS} />
          </I18nProvider>
        </ConfigProvider>
      );
    });
    await act(async () => {
      await Promise.resolve();
    });
    const draft = container.querySelector("textarea#replyText") as HTMLTextAreaElement;
    const longDraft = "A reply that keeps going a little past the limit.";
    expect(longDraft.length).toBeGreaterThan(replyMax);
    await setValue(draft, longDraft);
    await submit(draft.form as HTMLFormElement);
    expect(coachReply).toHaveBeenCalledWith(expect.objectContaining({ replyText: longDraft }));
    expect(container.querySelector("#reply-error")?.textContent).toBe(
      `Please shorten your reply a little (at most ${replyMax} characters).`
    );
    expect(draft.getAttribute("aria-invalid")).toBe("true");
    expect(draft.value).toBe(longDraft);
    act(() => root.unmount());
  });

  it("disables coach/send while the lease is over and reports LEASE_REQUIRED from submit", async () => {
    vi.mocked(coachReply).mockResolvedValueOnce({
      aiMode: "ONLINE",
      coachedText: "A coached reply that is long enough.",
      flags: [],
      letterId: "l1",
      metrics: { empathy: 80, gentleness: 70, nonJudgmental: 90 },
      rawText: "A raw reply that is long enough.",
      reframings: [],
      suggestions: ["keep it gentle"]
    });
    vi.mocked(submitReply).mockRejectedValueOnce(new ApiError(409, "LEASE_REQUIRED"));
    const onLeaseRequired = vi.fn();
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    const render = async (disabled: boolean) =>
      act(async () => {
        root.render(
          <I18nProvider locale="en_US">
            <ReplyComposer letterId="l1" locale="en_US" labels={LABELS} disabled={disabled} onLeaseRequired={onLeaseRequired} />
          </I18nProvider>
        );
      });
    await render(false);
    const draft = container.querySelector("textarea#replyText") as HTMLTextAreaElement;
    await setValue(draft, "A raw reply that is long enough.");
    await submit(draft.form as HTMLFormElement);
    const coached = container.querySelector("textarea#coachedText") as HTMLTextAreaElement;
    expect(coached.value).toBe("A coached reply that is long enough.");

    await submit(coached.form as HTMLFormElement);
    expect(onLeaseRequired).toHaveBeenCalledTimes(1);
    expect(container.querySelector("#reply-submit-error")?.textContent).toBe(
      "Your reply window has closed. Please open the letter again."
    );

    await render(true);
    const buttons = Array.from(container.querySelectorAll('button[type="submit"]')) as HTMLButtonElement[];
    expect(buttons.length).toBe(2);
    expect(buttons.every((button) => button.disabled)).toBe(true);
    // Drafts survive the lease expiry.
    expect((container.querySelector("textarea#replyText") as HTMLTextAreaElement).value).toBe(
      "A raw reply that is long enough."
    );
    act(() => root.unmount());
  });

  it.each([
    ["held back by the screen", { routedToSupport: true }, "/support-resources?routed=reply"],
    ["passed on to moderation", { routedToSupport: false }, "/inbox?replySubmitted=1"],
    ["answered by an older server without the flag", {}, "/inbox?replySubmitted=1"]
  ] as const)("goes where the server's answer says after sending a reply %s", async (_case, extra, destination) => {
    vi.mocked(coachReply).mockResolvedValueOnce({
      aiMode: "ONLINE",
      coachedText: "A coached reply that is long enough.",
      flags: [],
      letterId: "l1",
      metrics: { empathy: 80, gentleness: 70, nonJudgmental: 90 },
      rawText: "A raw reply that is long enough.",
      reframings: [],
      suggestions: []
    });
    vi.mocked(submitReply).mockResolvedValueOnce({
      reply: {
        id: "r1",
        letterId: "l1",
        status: "PENDING",
        coachedText: "A coached reply that is long enough.",
        createdAt: "2026-11-22T00:00:00Z"
      },
      ...extra
    });
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <I18nProvider locale="en_US">
          <ReplyComposer letterId="l1" locale="en_US" labels={LABELS} />
        </I18nProvider>
      );
    });
    const draft = container.querySelector("textarea#replyText") as HTMLTextAreaElement;
    await setValue(draft, "A raw reply that is long enough.");
    await submit(draft.form as HTMLFormElement);
    const coached = container.querySelector("textarea#coachedText") as HTMLTextAreaElement;
    await submit(coached.form as HTMLFormElement);
    await act(async () => {
      await Promise.resolve();
    });
    expect(submitReply).toHaveBeenCalledWith(
      expect.objectContaining({ letterId: "l1", rawText: "A raw reply that is long enough.", coachedText: "A coached reply that is long enough." })
    );
    expect(router.push).toHaveBeenCalledTimes(1);
    expect(router.push).toHaveBeenCalledWith(destination);
    // Nothing of the screened text is shown back.
    expect(container.querySelector("#reply-submit-error")).toBeNull();
    act(() => root.unmount());
  });

  // Last in this file: the provider keeps the AI-off config in its tab-wide cache.
  it("offers no coaching when /config/public says the reply coach is off and sends the typed reply for review", async () => {
    vi.mocked(getPublicConfig).mockResolvedValue({
      validation: ConfigValidationDefaults,
      ai: { enabled: false, replyCoach: false, resonanceMatch: false, writingSparks: false }
    } as unknown as PublicConfig);
    const text = "Starting somewhere new is hard, and it makes sense that you miss home.";
    vi.mocked(submitReply)
      .mockRejectedValueOnce(new ApiError(409, "LEASE_REQUIRED"))
      .mockResolvedValueOnce({
        reply: { id: "r1", letterId: "l1", status: "PENDING", coachedText: text, createdAt: "2026-11-26T00:00:00Z" },
        routedToSupport: true
      });
    const onLeaseRequired = vi.fn();
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <ConfigProvider>
          <I18nProvider locale="en_US">
            <ReplyComposer letterId="l1" locale="en_US" labels={LABELS} onLeaseRequired={onLeaseRequired} />
          </I18nProvider>
        </ConfigProvider>
      );
    });
    await act(async () => {
      await Promise.resolve();
    });
    const buttons = Array.from(container.querySelectorAll('button[type="submit"]')) as HTMLButtonElement[];
    expect(buttons.map((button) => button.textContent)).toEqual([LABELS.send]);
    expect(container.textContent).not.toContain(translate("en_US", "reply.aiHint"));
    expect(container.querySelector("#reply-draft-origin-notice")).not.toBeNull();

    const draft = container.querySelector("textarea#replyText") as HTMLTextAreaElement;
    await setValue(draft, text);
    await submit(draft.form as HTMLFormElement);
    expect(onLeaseRequired).toHaveBeenCalledTimes(1);
    expect(container.querySelector("#reply-error")?.textContent).toBe(translate("en_US", "error.LEASE_REQUIRED"));
    expect(draft.value).toBe(text);

    await submit(draft.form as HTMLFormElement);
    expect(coachReply).not.toHaveBeenCalled();
    expect(submitReply).toHaveBeenLastCalledWith({ letterId: "l1", rawText: text, coachedText: text });
    expect(router.push).toHaveBeenCalledWith("/support-resources?routed=reply");
    expect(container.querySelector("#reply-error")).toBeNull();
    act(() => root.unmount());
  });

  async function renderWithConfig(ai: Record<string, boolean>, props: { disabled?: boolean } = {}) {
    vi.mocked(getPublicConfig).mockResolvedValue({ validation: ConfigValidationDefaults, ai } as unknown as PublicConfig);
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <ConfigProvider>
          <I18nProvider locale="en_US">
            <ReplyComposer letterId="l1" locale="en_US" labels={LABELS} {...props} />
          </I18nProvider>
        </ConfigProvider>
      );
    });
    await act(async () => {
      await Promise.resolve();
    });
    const draft = container.querySelector("textarea#replyText") as HTMLTextAreaElement;
    return { container, root, draft };
  }

  const AI_OFF = { enabled: false, replyCoach: false, resonanceMatch: false, writingSparks: false };
  const LONG_ENOUGH = "Starting somewhere new is hard, and it makes sense that you miss home.";

  it("sends the typed reply when AI is on but its reply coach is off", async () => {
    const { container, root, draft } = await renderWithConfig({ ...AI_OFF, enabled: true });
    const buttons = Array.from(container.querySelectorAll('button[type="submit"]')) as HTMLButtonElement[];
    expect(buttons.map((button) => button.textContent)).toEqual([LABELS.send]);
    vi.mocked(submitReply).mockResolvedValueOnce({
      reply: { id: "r1", letterId: "l1", status: "PENDING", coachedText: LONG_ENOUGH, createdAt: "2026-11-26T00:00:00Z" },
      routedToSupport: false
    });
    await setValue(draft, LONG_ENOUGH);
    await submit(draft.form as HTMLFormElement);
    expect(coachReply).not.toHaveBeenCalled();
    expect(submitReply).toHaveBeenCalledWith({ letterId: "l1", rawText: LONG_ENOUGH, coachedText: LONG_ENOUGH });
    act(() => root.unmount());
  });

  it("does not send the typed reply while the lease is over", async () => {
    const { container, root, draft } = await renderWithConfig(AI_OFF, { disabled: true });
    const button = container.querySelector('button[type="submit"]') as HTMLButtonElement;
    expect(button.textContent).toBe(LABELS.send);
    expect(button.disabled).toBe(true);
    await setValue(draft, LONG_ENOUGH);
    await submit(draft.form as HTMLFormElement);
    expect(submitReply).not.toHaveBeenCalled();
    expect(draft.value).toBe(LONG_ENOUGH);
    act(() => root.unmount());
  });

  it("checks the length before sending the typed reply, so a short draft never reaches the server", async () => {
    const { container, root, draft } = await renderWithConfig(AI_OFF);
    await setValue(draft, "  too short  ");
    await submit(draft.form as HTMLFormElement);
    expect(submitReply).not.toHaveBeenCalled();
    expect(container.querySelector("#reply-error")?.textContent).toBe(
      translate("en_US", "reply.errorTooShort", { min: String(ConfigValidationDefaults.replyMin) })
    );
    expect(draft.getAttribute("aria-invalid")).toBe("true");
    act(() => root.unmount());
  });

  it("says a sending limit is a sending limit, not an unavailable letter", async () => {
    const { container, root, draft } = await renderWithConfig(AI_OFF);
    vi.mocked(submitReply).mockRejectedValueOnce(new ApiError(429, "RATE_LIMITED"));
    await setValue(draft, LONG_ENOUGH);
    await submit(draft.form as HTMLFormElement);
    expect(container.querySelector("#reply-error")?.textContent).toBe(translate("en_US", "error.RATE_LIMITED"));
    expect(draft.value).toBe(LONG_ENOUGH);
    act(() => root.unmount());
  });

  it("blocks an empty reply with a clear inline error, focuses the textarea, and clears the error on typing", async () => {
    const { container, root, draft } = await renderWithConfig({
      enabled: true,
      replyCoach: true,
      resonanceMatch: false,
      writingSparks: false
    });
    expect(draft.form?.noValidate).toBe(true);
    await submit(draft.form as HTMLFormElement);
    expect(coachReply).not.toHaveBeenCalled();
    expect(container.querySelector("#reply-error")?.textContent).toBe(
      translate("en_US", "reply.errorTooShort", { min: String(ConfigValidationDefaults.replyMin) })
    );
    expect(draft.getAttribute("aria-invalid")).toBe("true");
    expect(document.activeElement).toBe(draft);

    await setValue(draft, "Starting a warm reply");
    expect(container.querySelector("#reply-error")).toBeNull();
    expect(draft.getAttribute("aria-invalid")).toBeNull();
    act(() => root.unmount());
  });
});
