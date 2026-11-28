// @vitest-environment jsdom
import { describe, it, expect, vi } from "vitest";
import React, { act } from "react";
import { createRoot } from "react-dom/client";
import {
  SessionRecoveryForm,
  formatMigrationCodePart
} from "@/components/session-recovery-form";
import { I18nProvider, translate } from "@/lib/i18n";

// Recovery goes through the typed API client and the app router (no Server Actions).
vi.mock("@/lib/api/endpoints", () => ({
  recoverSession: vi.fn()
}));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() })
}));

describe("SessionRecoveryForm Component", () => {
  it("formats migration code parts with uppercase, strips 46HZ- prefix, and auto-hyphenates", () => {
    expect(formatMigrationCodePart("abcd")).toBe("ABCD");
    expect(formatMigrationCodePart("abcde")).toBe("ABCD-E");
    expect(formatMigrationCodePart("46HZ-ABCD-EFGH")).toBe("ABCD-EFGH");
    expect(formatMigrationCodePart("46hz-1234-5678")).toBe("1234-5678");
    expect(formatMigrationCodePart("12345678")).toBe("1234-5678");
  });

  it("renders with 46HZ- prefix badge and hidden input with canonical code via I18nProvider", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);

    await act(async () => {
      root.render(
        <I18nProvider locale="ko_KR">
          <SessionRecoveryForm />
        </I18nProvider>
      );
    });

    const prefixBadge = container.querySelector("span");
    expect(prefixBadge?.textContent).toContain("46HZ-");

    const input = container.querySelector("input#migrationCodeInput") as HTMLInputElement;
    const hiddenInput = container.querySelector("input[name='migrationCode']") as HTMLInputElement;
    expect(input).not.toBeNull();
    expect(hiddenInput).not.toBeNull();
    expect(hiddenInput.value).toBe("");

    // Simulate user typing
    await act(async () => {
      input.value = "abcd";
      input.dispatchEvent(new Event("input", { bubbles: true }));
      const nativeInputValueSetter = Object.getOwnPropertyDescriptor(
        window.HTMLInputElement.prototype,
        "value"
      )?.set;
      nativeInputValueSetter?.call(input, "abcd1234");
      input.dispatchEvent(new Event("change", { bubbles: true }));
    });

    // Directly test handler formatting
    expect(formatMigrationCodePart("abcd1234")).toBe("ABCD-1234");
  });

  it("takes a pasted full code with its prefix and keeps XXXX-XXXX", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);

    await act(async () => {
      root.render(
        <I18nProvider locale="ko_KR">
          <SessionRecoveryForm />
        </I18nProvider>
      );
    });

    const input = container.querySelector("input#migrationCodeInput") as HTMLInputElement;
    const hiddenInput = container.querySelector("input[name='migrationCode']") as HTMLInputElement;

    // A browser cuts pasted text to maxLength before onChange runs, so the full code has to fit.
    expect(input.maxLength).toBeGreaterThanOrEqual("46HZ-ABCD-EFGH".length);

    await act(async () => {
      const setValue = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")?.set;
      setValue?.call(input, "46hz-abcd-efgh");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });

    expect(input.value).toBe("ABCD-EFGH");
    expect(hiddenInput.value).toBe("46HZ-ABCD-EFGH");
  });

  it("names the code field by the visible heading, links the help text and marks a malformed code invalid", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);

    await act(async () => {
      root.render(
        <I18nProvider locale="en_US">
          <h2 id="restore-title">{translate("en_US", "onboarding.restoreTitle")}</h2>
          <p id="restore-help">{translate("en_US", "onboarding.restoreHelp")}</p>
          <SessionRecoveryForm labelledBy="restore-title" describedBy="restore-help" />
        </I18nProvider>
      );
    });

    const input = container.querySelector("input#migrationCodeInput") as HTMLInputElement;
    const [heading, prefix] = (input.getAttribute("aria-labelledby") ?? "").split(" ");
    expect(heading).toBe("restore-title");
    expect(document.getElementById(prefix)?.textContent).toContain("46HZ-");
    expect(input.hasAttribute("aria-label")).toBe(false);
    expect(input.getAttribute("aria-describedby")).toBe("restore-help");
    expect(input.getAttribute("aria-invalid")).toBe("false");
    expect(input.getAttribute("autocapitalize")).toBe("characters");
    expect(input.getAttribute("autocorrect")).toBe("off");

    // A code too short to be one: the error is linked to the field, which is marked invalid and focused again.
    await act(async () => {
      const setValue = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")?.set;
      setValue?.call(input, "abc");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    (container.querySelector("button[type='submit']") as HTMLButtonElement).focus();
    await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
    await act(async () => {
      await Promise.resolve();
    });
    const alert = container.querySelector('[role="alert"]') as HTMLElement;
    expect(alert.textContent).toContain(translate("en_US", "onboarding.errorInvalidCode"));
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(input.getAttribute("aria-describedby")).toBe(`restore-help ${alert.id}`);
    expect(document.activeElement).toBe(input);

    // Typing again clears the error and the invalid state.
    await act(async () => {
      const setValue = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")?.set;
      setValue?.call(input, "abcd");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(input.getAttribute("aria-invalid")).toBe("false");
    expect(input.getAttribute("aria-describedby")).toBe("restore-help");

    act(() => root.unmount());
    container.remove();
  });
});
