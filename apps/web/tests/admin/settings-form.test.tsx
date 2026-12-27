// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("@/lib/api/endpoints", () => ({
  listAdminAiModels: vi.fn(),
  updateAdminSettings: vi.fn(),
  resetAdminSettings: vi.fn(),
  // The AI settings ask when they are on screen; here the answer never comes.
  getAiUsage: vi.fn(() => new Promise(() => {})),
  testAiConnection: vi.fn(() => new Promise(() => {}))
}));

import { REDACTED_KEY } from "@/components/admin-ai-settings";
import {
  AdminSettingsForm,
  SETTINGS_TABS,
  boundReplacements,
  buildSettingsPayload,
  factoryReplacements,
  fieldTab,
  settingsTabParam,
  type SettingsTab
} from "@/components/admin-settings-form";
import { ApiError } from "@/lib/api/client";
import { resetAdminSettings, updateAdminSettings } from "@/lib/api/endpoints";
import type { AdminSettingsResponse, SystemSettings } from "@/lib/api/types.gen";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";
import { installDialogPolyfill } from "../ui/dialog-polyfill";
import { BOUNDS, RESPONSE, SETTINGS, withoutServed } from "./settings-fixtures";

installDialogPolyfill();

let root: Root;
let container: HTMLDivElement;

async function renderForm(
  canEdit: boolean,
  handlers: Partial<{
    onSaved: () => void;
    onReset: () => void;
    onValidationError: (tab?: SettingsTab) => void;
    onTabChange: (tab: SettingsTab) => void;
  }> = {},
  initial: AdminSettingsResponse = RESPONSE,
  locale: StandardLocale = "en_US",
  initialTab?: SettingsTab
) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(
      <I18nProvider locale={locale}>
        <AdminSettingsForm
          initial={initial}
          canEdit={canEdit}
          initialTab={initialTab}
          onTabChange={handlers.onTabChange}
          onSaved={handlers.onSaved ?? vi.fn()}
          onReset={handlers.onReset ?? vi.fn()}
          onValidationError={handlers.onValidationError ?? vi.fn()}
        />
      </I18nProvider>
    );
  });
}

async function submitForm() {
  const form = container.querySelector("form") as HTMLFormElement;
  await act(async () => {
    form.requestSubmit();
  });
  await act(async () => {
    await Promise.resolve();
  });
}

function unmountForm() {
  act(() => root?.unmount());
  container?.remove();
}

afterEach(() => {
  unmountForm();
  window.history.replaceState(null, "", "/admin/settings");
  vi.clearAllMocks();
});

describe("settings payload helpers", () => {
  it("omits the redacted AI key from the PUT body but sends a typed or cleared one", () => {
    expect("aiApiKey" in buildSettingsPayload(SETTINGS)).toBe(false);
    expect(buildSettingsPayload({ ...SETTINGS, aiApiKey: "new-key" }).aiApiKey).toBe("new-key");
    expect(buildSettingsPayload({ ...SETTINGS, aiApiKey: "" }).aiApiKey).toBe("");
  });

  it("formats bounds for copy, with one decimal when the input steps below 1", () => {
    expect(boundReplacements({ min: 1, max: 40 })).toEqual({ min: "1", max: "40" });
    expect(boundReplacements({ min: 0, max: 2 }, 0.1)).toEqual({ min: "0.0", max: "2.0" });
    expect(boundReplacements(undefined)).toEqual({});
  });

  it("turns the factory defaults into {<setting>} replacements, the delivery delay also in minutes", () => {
    const values = factoryReplacements(SETTINGS);
    expect(values).toMatchObject({
      defaultMaxReplies: "7",
      expandedMaxReplies: "15",
      leaseDurationMinutes: "15",
      deliveryDelaySeconds: "2760",
      deliveryDelayMinutes: "46",
      originRetentionMonths: "3",
      troublingRetentionMonths: "12",
      aiTemperature: "0.7"
    });
    expect(values).not.toHaveProperty("brandName");
    expect(values).not.toHaveProperty("enableAi");
    expect(factoryReplacements({ ...SETTINGS, deliveryDelaySeconds: 1830 }).deliveryDelayMinutes).toBe("30.5");
  });
});

describe("AdminSettingsForm", () => {
  it("takes every number and text constraint from the response bounds", async () => {
    await renderForm(true);
    const numbers = Array.from(container.querySelectorAll('input[type="number"]')) as HTMLInputElement[];
    expect(numbers.length).toBeGreaterThan(15);
    for (const input of numbers) {
      const bounds = BOUNDS[input.name];
      expect(bounds, input.name).toBeDefined();
      expect(input.min, input.name).toBe(String(bounds.min));
      expect(input.max, input.name).toBe(String(bounds.max));
      expect(input.labels?.[0]?.textContent?.trim().length).toBeGreaterThan(1);
    }
    for (const name of [
      "deliveryDelaySeconds",
      "claimMaxPerClient",
      "sseMaxStreamsPerIp",
      "aiMaxTokens",
      "staffEnrollmentDays",
      "originRetentionMonths",
      "troublingRetentionMonths",
      "staffAccessLogRetentionMonths",
      "preservationHoldDays",
      "preservationExtensionDays"
    ]) {
      expect(numbers.some((input) => input.name === name), name).toBe(true);
    }
    const appealContact = container.querySelector('input[name="retentionAppealContact"]') as HTMLInputElement | null;
    expect(appealContact).not.toBeNull();
    expect(appealContact?.required).toBe(false);
    expect(appealContact?.maxLength).toBe(BOUNDS.retentionAppealContact.max);
    expect(appealContact?.placeholder).toBe(translate("en_US", "admin.settingsRetentionAppealContactPlaceholder"));
    const texts = Array.from(container.querySelectorAll('input[type="text"], input[type="url"], input[type="password"], textarea')) as Array<
      HTMLInputElement | HTMLTextAreaElement
    >;
    expect(texts.length).toBeGreaterThan(10);
    for (const field of texts) {
      const bounds = BOUNDS[field.name];
      expect(bounds, field.name).toBeDefined();
      expect(field.maxLength, field.name).toBe(bounds.max);
    }
    const brand = container.querySelector('input[name="brandName"]') as HTMLInputElement;
    expect(brand.minLength).toBe(BOUNDS.brandName.min);
  });

  it("states the served bounds in the copy that mentions them", async () => {
    await renderForm(true);
    const { min, max } = BOUNDS.brandName;
    expect(container.querySelector("#brandName-error")?.textContent).toBe(
      translate("en_US", "admin.settingsBrandNameError", { min: String(min), max: String(max) })
    );
    expect(container.querySelector("#brandName-error")?.textContent).toContain(`${min} and ${max}`);
  });

  it("states the response's factory defaults, and no number by hand, in every locale", async () => {
    // Unlike the live SETTINGS and the server's factory values, so every number visibly comes from `factoryDefaults`.
    const factoryDefaults: SystemSettings = {
      ...RESPONSE.factoryDefaults,
      defaultMaxReplies: 9,
      expandedMaxReplies: 21,
      leaseDurationMinutes: 25,
      deliveryDelaySeconds: 1830,
      staffEnrollmentDays: 13,
      originRetentionMonths: 6,
      troublingRetentionMonths: 24,
      staffAccessLogRetentionMonths: 36,
      preservationHoldDays: 61,
      preservationExtensionDays: 29
    };
    const values = factoryReplacements(factoryDefaults);
    for (const locale of locales) {
      await renderForm(true, {}, { ...RESPONSE, factoryDefaults }, locale);
      const resonance = translate(locale, "admin.settingsSecResonanceDesc", values);
      expect(container.textContent, locale).toContain(resonance);
      for (const value of ["9", "21", "25"]) expect(resonance, `${locale} states ${value}`).toContain(value);
      expect(withoutServed(resonance, "21", "25", "9"), locale).not.toMatch(/\d/);

      const delivery = container.querySelector("#deliveryDelaySeconds-desc")?.textContent ?? "";
      expect(delivery, locale).toBe(translate(locale, "admin.settingsDeliveryDelayDesc", values));
      expect(delivery, locale).toContain("1830");
      expect(delivery, locale).toContain("30.5");
      expect(withoutServed(delivery, "1830", "30.5"), locale).not.toMatch(/\d/);

      for (const name of [
        "staffEnrollmentDays",
        "originRetentionMonths",
        "troublingRetentionMonths",
        "staffAccessLogRetentionMonths",
        "preservationHoldDays",
        "preservationExtensionDays"
      ] as const) {
        const desc = container.querySelector(`#${name}-desc`)?.textContent ?? "";
        const key = `admin.settings${name[0].toUpperCase()}${name.slice(1)}Desc`;
        expect(desc, `${locale} ${name}`).toBe(translate(locale, key, values));
        expect(desc, `${locale} ${name}`).toContain(String(factoryDefaults[name]));
        expect(withoutServed(desc, String(factoryDefaults[name])), `${locale} ${name}`).not.toMatch(/\d/);
      }

      expect(container.textContent, `${locale}: every placeholder is filled`).not.toMatch(/\{[A-Za-z]+\}/);
      unmountForm();
    }
  });

  it("PUTs the draft without the redacted key and reports success", async () => {
    const onSaved = vi.fn();
    vi.mocked(updateAdminSettings).mockResolvedValueOnce({
      aiApiKeyConfigured: true,
      encryptsAtRest: false,
      settings: SETTINGS
    });
    await renderForm(true, { onSaved });
    await submitForm();
    expect(updateAdminSettings).toHaveBeenCalledTimes(1);
    const body = vi.mocked(updateAdminSettings).mock.calls[0][0];
    expect("aiApiKey" in body).toBe(false);
    expect(body.claimMaxRequests).toBe(20);
    expect(body.deliveryDelaySeconds).toBe(2760);
    expect(body.troublingRetentionMonths).toBe(12);
    expect(body.retentionAppealContact).toBe("");
    expect(onSaved).toHaveBeenCalledTimes(1);
  });

  it("saves a value between two spinner steps (PUT checks bounds, not steps)", async () => {
    vi.mocked(updateAdminSettings).mockResolvedValueOnce({ aiApiKeyConfigured: true, encryptsAtRest: false, settings: SETTINGS });
    const offStep = { ...SETTINGS, aiTimeoutMs: 1250 };
    await renderForm(true, {}, { ...RESPONSE, settings: offStep });
    const timeout = container.querySelector('input[name="aiTimeoutMs"]') as HTMLInputElement;
    // Nor does the browser call it wrong, which would paint the field red.
    expect(timeout.validity.valid).toBe(true);
    await submitForm();
    expect(updateAdminSettings).toHaveBeenCalledTimes(1);
    expect(vi.mocked(updateAdminSettings).mock.calls[0][0].aiTimeoutMs).toBe(1250);
    expect(timeout.getAttribute("aria-invalid")).toBeNull();
  });

  it("marks 422 fields aria-invalid and asks for the validation banner", async () => {
    const onValidationError = vi.fn();
    vi.mocked(updateAdminSettings).mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", [
        { field: "brandName", code: "length_1_40" },
        { field: "claimWindowSeconds", code: "range_10_86400" }
      ])
    );
    await renderForm(true, { onValidationError });
    await submitForm();
    expect(onValidationError).toHaveBeenCalledTimes(1);
    const brand = container.querySelector('input[name="brandName"]') as HTMLInputElement;
    const window = container.querySelector('input[name="claimWindowSeconds"]') as HTMLInputElement;
    expect(brand.getAttribute("aria-invalid")).toBe("true");
    expect(brand.className).toContain("user-invalid-fallback");
    expect(window.getAttribute("aria-invalid")).toBe("true");
    expect(document.activeElement).toBe(brand);
  });

  it("is read-only for a MODERATOR (disabled controls, no save/reset)", async () => {
    await renderForm(false);
    const fields = Array.from(container.querySelectorAll("input:not([type=hidden]), select, textarea")) as HTMLInputElement[];
    expect(fields.length).toBeGreaterThan(30);
    expect(fields.every((field) => field.disabled)).toBe(true);
    expect(container.querySelector('button[type="submit"]')).toBeNull();
  });

  it("never prints the stored AI key in the settings.toml preview", async () => {
    await renderForm(true);
    const preview = container.querySelector("pre")?.textContent ?? "";
    expect(preview).toContain("[ai]\nenabled = true\n");
    expect(preview).toContain("[staff]\nenrollment_days = 7\nidle_lock_minutes = 30\ncode_alone = true\ncode_ban_device = 3\n");
    expect(preview).not.toContain(REDACTED_KEY);
    expect(preview).not.toContain("api_key");
  });

  it("edits the privacy policy facts (P12): optional, bounded, the region from a fixed list, the date as YYYY-MM-DD", async () => {
    const onSaved = vi.fn();
    vi.mocked(updateAdminSettings).mockResolvedValueOnce({ aiApiKeyConfigured: true, encryptsAtRest: false, settings: SETTINGS });
    const facts = {
      privacyOperatorName: "46Hz LLC",
      privacyOfficerName: "Representative",
      privacyContact: "privacy@46hz.example",
      privacyAiProcessorName: "Example AI Inc. (ai@example.com)",
      privacyAiProcessingRegion: "overseas",
      privacyAiProcessingCountry: "United States",
      privacyPolicyEffectiveDate: "2026-12-01"
    };
    await renderForm(true, { onSaved }, { ...RESPONSE, settings: { ...SETTINGS, ...facts } });
    for (const name of [
      "privacyOperatorName",
      "privacyOfficerName",
      "privacyContact",
      "privacyAiProcessorName",
      "privacyAiProcessingCountry",
      "privacyPolicyEffectiveDate"
    ] as const) {
      const input = container.querySelector(`input[name="${name}"]`) as HTMLInputElement | null;
      expect(input, name).not.toBeNull();
      expect(input?.required, name).toBe(false);
      expect(input?.maxLength, name).toBe(BOUNDS[name].max);
      expect(input?.value, name).toBe(facts[name]);
      expect(input?.labels?.[0]?.textContent, name).toContain(
        translate("en_US", `admin.settings${name[0].toUpperCase()}${name.slice(1)}Label`)
      );
      expect(container.querySelector(`#${name}-desc`)?.textContent, name).toBe(
        translate("en_US", `admin.settings${name[0].toUpperCase()}${name.slice(1)}Desc`)
      );
    }
    expect((container.querySelector('input[name="privacyContact"]') as HTMLInputElement).placeholder).toBe(
      translate("en_US", "admin.settingsPrivacyContactPlaceholder")
    );

    const region = container.querySelector('select[name="privacyAiProcessingRegion"]') as HTMLSelectElement;
    expect(Array.from(region.options).map((option) => option.value)).toEqual(["", "domestic", "overseas"]);
    expect(Array.from(region.options).map((option) => option.textContent)).toEqual(
      ["admin.settingsPrivacyAiRegionUnset", "admin.settingsPrivacyAiRegionDomestic", "admin.settingsPrivacyAiRegionOverseas"].map(
        (key) => translate("en_US", key)
      )
    );
    expect(region.value).toBe("overseas");

    // The date takes YYYY-MM-DD or nothing, and its error message is the field's next sibling (the stylesheet shows it
    // only there).
    const date = container.querySelector('input[name="privacyPolicyEffectiveDate"]') as HTMLInputElement;
    expect(date.pattern).toBe("\\d{4}-\\d{2}-\\d{2}");
    expect(date.nextElementSibling?.id).toBe("privacyPolicyEffectiveDate-error");
    expect(date.nextElementSibling?.textContent).toBe(translate("en_US", "admin.settingsPrivacyPolicyEffectiveDateError"));
    // A valid field is described by its hint only: an error that is referenced is read even while it is hidden.
    expect(date.getAttribute("aria-describedby")).toBe("privacyPolicyEffectiveDate-desc");

    // A way to the public page the facts are printed on.
    expect(container.querySelector('a[href="/privacy"]')?.textContent).toContain(translate("en_US", "privacy.link"));

    await act(async () => {
      region.value = "domestic";
      region.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await submitForm();
    expect(updateAdminSettings).toHaveBeenCalledTimes(1);
    const body = vi.mocked(updateAdminSettings).mock.calls[0][0];
    expect(body).toMatchObject({ ...facts, privacyAiProcessingRegion: "domestic" });
    expect(onSaved).toHaveBeenCalledTimes(1);
  });

  it("blocks saving an effective date that is not YYYY-MM-DD and marks it invalid", async () => {
    await renderForm(true, {}, { ...RESPONSE, settings: { ...SETTINGS, privacyPolicyEffectiveDate: "1 Dec 2026" } });
    await submitForm();
    expect(updateAdminSettings).not.toHaveBeenCalled();
    const date = container.querySelector('input[name="privacyPolicyEffectiveDate"]') as HTMLInputElement;
    expect(date.getAttribute("aria-invalid")).toBe("true");
    expect(date.getAttribute("aria-describedby")).toBe("privacyPolicyEffectiveDate-desc privacyPolicyEffectiveDate-error");
    expect(document.activeElement).toBe(date);
  });

  it("gives a number field its own error text, linked only while the field is invalid", async () => {
    await renderForm(true);
    const lease = container.querySelector('input[name="leaseDurationMinutes"]') as HTMLInputElement;
    const bounds = BOUNDS.leaseDurationMinutes;
    // Right after the input (the stylesheet shows `.field-error-msg` only there), with the served bounds.
    expect(lease.nextElementSibling?.id).toBe("leaseDurationMinutes-error");
    expect(lease.nextElementSibling?.classList.contains("field-error-msg")).toBe(true);
    expect(lease.nextElementSibling?.textContent).toBe(
      translate("en_US", "admin.settingsNumberRangeError", { min: String(bounds.min), max: String(bounds.max) })
    );
    expect(lease.getAttribute("aria-describedby") ?? "").not.toContain("leaseDurationMinutes-error");

    await act(async () => {
      const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
      setValue?.call(lease, String(bounds.max + 1));
      lease.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await submitForm();
    expect(updateAdminSettings).not.toHaveBeenCalled();
    expect(lease.getAttribute("aria-invalid")).toBe("true");
    expect(lease.getAttribute("aria-describedby")).toContain("leaseDurationMinutes-error");
  });

  it("marks a 422 on the privacy facts like any other field", async () => {
    const onValidationError = vi.fn();
    vi.mocked(updateAdminSettings).mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", [
        { field: "privacyPolicyEffectiveDate", code: "pattern" },
        { field: "privacyAiProcessingRegion", code: "unsupported" }
      ])
    );
    await renderForm(true, { onValidationError });
    await submitForm();
    expect(onValidationError).toHaveBeenCalledTimes(1);
    expect(container.querySelector('input[name="privacyPolicyEffectiveDate"]')?.getAttribute("aria-invalid")).toBe("true");
    expect(container.querySelector('select[name="privacyAiProcessingRegion"]')?.getAttribute("aria-invalid")).toBe("true");
  });

  it("sends the requests settings (P9) with the draft", async () => {
    vi.mocked(updateAdminSettings).mockResolvedValueOnce({ aiApiKeyConfigured: true, encryptsAtRest: false, settings: SETTINGS });
    await renderForm(true, {}, { ...RESPONSE, settings: { ...SETTINGS, preservationHoldDays: 75 } });
    const hold = container.querySelector('input[name="preservationHoldDays"]') as HTMLInputElement;
    expect(hold.value).toBe("75");
    expect(hold.labels?.[0]?.textContent).toContain(translate("en_US", "admin.settingsPreservationHoldDaysLabel"));
    await submitForm();
    const body = vi.mocked(updateAdminSettings).mock.calls[0][0];
    expect(body.preservationHoldDays).toBe(75);
    expect(body.preservationExtensionDays).toBe(30);
  });

  it("organizes settings into six accessible sub-tabs and switches panels cleanly", async () => {
    for (const key of Object.keys(SETTINGS)) {
      const owner = fieldTab(key);
      expect(owner, key).not.toBeNull();
      expect(SETTINGS_TABS).toContain(owner!);
    }
    expect(fieldTab("nonexistent")).toBeNull();
    expect(settingsTabParam("ai")).toBe("ai");
    expect(settingsTabParam("unknown")).toBe("general");
    expect(settingsTabParam(null)).toBe("general");

    const onTabChange = vi.fn();
    await renderForm(true, { onTabChange });
    const tablist = container.querySelector('[role="tablist"]');
    expect(tablist).not.toBeNull();
    const tabs = Array.from(container.querySelectorAll('[role="tab"]')) as HTMLButtonElement[];
    expect(tabs.map((tab) => tab.id)).toEqual(SETTINGS_TABS.map((id) => `settings-tab-${id}`));
    expect(tabs[0].getAttribute("aria-selected")).toBe("true");
    expect((container.querySelector("#settings-panel-general") as HTMLElement).hidden).toBe(false);
    expect((container.querySelector("#settings-panel-ai") as HTMLElement).hidden).toBe(true);

    const aiTab = container.querySelector("#settings-tab-ai") as HTMLButtonElement;
    await act(async () => {
      aiTab.click();
    });
    expect(aiTab.getAttribute("aria-selected")).toBe("true");
    expect((container.querySelector("#settings-panel-ai") as HTMLElement).hidden).toBe(false);
    expect((container.querySelector("#settings-panel-general") as HTMLElement).hidden).toBe(true);
    expect(onTabChange).toHaveBeenCalledWith("ai");
    expect(window.location.search).toBe("?tab=ai");
  });

  it("shows unsaved change counts on tabs and discards edits back to baseline", async () => {
    await renderForm(true);
    expect(container.textContent).not.toContain(translate("en_US", "admin.settingsDiscardButton"));

    const brand = container.querySelector('input[name="brandName"]') as HTMLInputElement;
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    await act(async () => {
      setValue?.call(brand, "Zetin Studio");
      brand.dispatchEvent(new Event("input", { bubbles: true }));
    });

    const generalTab = container.querySelector("#settings-tab-general") as HTMLButtonElement;
    expect(generalTab.textContent).toContain("1");
    expect(container.textContent).toContain(translate("en_US", "admin.settingsUnsavedCount", { count: "1" }));

    const discardBtn = Array.from(container.querySelectorAll("button")).find((button) =>
      button.textContent?.includes(translate("en_US", "admin.settingsDiscardButton"))
    ) as HTMLButtonElement;
    expect(discardBtn).toBeDefined();

    await act(async () => {
      discardBtn.click();
    });
    expect(brand.value).toBe(SETTINGS.brandName);
    expect(container.textContent).not.toContain(translate("en_US", "admin.settingsDiscardButton"));
    // The pressed button is gone; the focus stays in the bar.
    expect(document.activeElement).toBe(container.querySelector('button[type="submit"]'));
  });

  it("switches to the owning sub-tab and reports it when server 422 marks a hidden-tab field invalid", async () => {
    const onValidationError = vi.fn();
    vi.mocked(updateAdminSettings).mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "privacyPolicyEffectiveDate", code: "pattern" }])
    );
    await renderForm(true, { onValidationError });
    expect((container.querySelector("#settings-panel-general") as HTMLElement).hidden).toBe(false);
    expect((container.querySelector("#settings-panel-privacy") as HTMLElement).hidden).toBe(true);

    await submitForm();

    expect(onValidationError).toHaveBeenCalledWith("privacy");
    expect((container.querySelector("#settings-panel-privacy") as HTMLElement).hidden).toBe(false);
    const privacyTab = container.querySelector("#settings-tab-privacy") as HTMLButtonElement;
    expect(privacyTab.getAttribute("aria-selected")).toBe("true");
    expect(privacyTab.textContent).toContain("1");
    expect(document.activeElement).toBe(container.querySelector('input[name="privacyPolicyEffectiveDate"]'));
  });

  it("asks before it resets the settings of every tab", async () => {
    vi.mocked(resetAdminSettings).mockResolvedValue({ aiApiKeyConfigured: false, encryptsAtRest: false, settings: SETTINGS });
    const onReset = vi.fn();
    await renderForm(true, { onReset });
    const button = (name: string) => Array.from(container.querySelectorAll("button")).find((b) => b.textContent === translate("en_US", name)) as HTMLButtonElement;
    const dialog = () => container.querySelector("dialog") as HTMLDialogElement | null;

    await act(async () => button("admin.settingsResetButton").click());
    expect(dialog()?.textContent).toContain(translate("en_US", "admin.settingsResetConfirmDesc"));
    await act(async () => button("common.cancel").click());
    expect(dialog()).toBeNull();
    expect(resetAdminSettings).not.toHaveBeenCalled();

    await act(async () => button("admin.settingsResetButton").click());
    await act(async () => button("admin.settingsResetConfirmYes").click());
    expect(resetAdminSettings).toHaveBeenCalledTimes(1);
    expect(onReset).toHaveBeenCalledTimes(1);
  });

  it("turns signing in with the code alone off, and its limits with it", async () => {
    vi.mocked(updateAdminSettings).mockResolvedValueOnce({ ...RESPONSE, message: "ok" } as never);
    await renderForm(true, {}, RESPONSE, "en_US", "security");
    const limits = ["staffCodeBanDevice", "staffCodeBanAddress", "staffCodeBanTotal", "staffCodeBanDays"];
    const input = (name: string) => container.querySelector(`input[name="${name}"]`) as HTMLInputElement | null;
    for (const name of limits) expect(input(name), name).not.toBeNull();
    const alone = input("staffCodeAlone")!;
    expect(alone.checked).toBe(true);
    expect(document.getElementById(alone.getAttribute("aria-describedby")!)?.textContent).toBe(
      translate("en_US", "admin.settingsStaffCodeAloneDesc")
    );
    await act(async () => alone.click());
    for (const name of limits) expect(input(name), name).toBeNull();
    await submitForm();
    expect(vi.mocked(updateAdminSettings).mock.calls[0][0]).toMatchObject({ staffCodeAlone: false, staffCodeBanTotal: 10 });
  });

  it("does not let a wrong limit nobody can see any more stop the save", async () => {
    vi.mocked(updateAdminSettings).mockResolvedValueOnce({ ...RESPONSE, message: "ok" } as never);
    await renderForm(true, {}, RESPONSE, "en_US", "security");
    const input = (name: string) => container.querySelector(`input[name="${name}"]`) as HTMLInputElement;
    const total = input("staffCodeBanTotal");
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    await act(async () => {
      setter?.call(total, String(BOUNDS.staffCodeBanTotal.max + 1));
      total.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await submitForm();
    expect(updateAdminSettings).not.toHaveBeenCalled();
    expect(input("staffCodeBanTotal").getAttribute("aria-invalid")).toBe("true");
    await act(async () => input("staffCodeAlone").click());
    await submitForm();
    expect(vi.mocked(updateAdminSettings).mock.calls[0][0]).toMatchObject({ staffCodeAlone: false, staffCodeBanTotal: 10 });
  });

  it("copies the settings.toml preview to the clipboard from the preview sub-tab", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    await renderForm(true, {}, RESPONSE, "en_US", "preview");
    expect((container.querySelector("#settings-panel-preview") as HTMLElement).hidden).toBe(false);

    const copyBtn = Array.from(container.querySelectorAll("button")).find((button) =>
      button.textContent?.includes(translate("en_US", "admin.settingsCodePreviewCopy"))
    ) as HTMLButtonElement;
    expect(copyBtn).toBeDefined();

    await act(async () => {
      copyBtn.click();
    });
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText.mock.calls[0][0]).toContain("[brand]");
    expect(copyBtn.textContent).toContain(translate("en_US", "admin.settingsCodePreviewCopied"));
  });

  it("takes the days and times letters are read, and shows the sentence a writer gets", async () => {
    vi.mocked(updateAdminSettings).mockImplementation(async (patch) => ({
      aiApiKeyConfigured: true,
      encryptsAtRest: false,
      settings: { ...SETTINGS, ...patch } as SystemSettings
    }));
    await renderForm(true, {}, RESPONSE, "ko_KR", "letters");
    const shown = () => container.querySelector('[data-testid="reading-preview"]')?.textContent;
    const boxes = () => [...container.querySelectorAll<HTMLInputElement>('[role="group"] input[type="checkbox"]')].filter((box) => box.closest("fieldset"));
    const time = async (name: string, value: string) => {
      const input = container.querySelector(`input[name="${name}"]`) as HTMLInputElement;
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
      return input;
    };
    expect(shown()).toBe(translate("ko_KR", "admin.settingsReadingUnset"));
    expect(boxes().map((box) => box.closest("label")?.textContent)).toEqual(["월요일", "화요일", "수요일", "목요일", "금요일", "토요일", "일요일"]);
    // Whatever the order they are chosen in.
    for (const index of [4, 0, 2]) await act(async () => boxes()[index].click());
    await time("readingStart", "09:30");
    expect(shown()).toContain("운영진은 월요일, 수요일, 금요일 오전 9:30부터 오후 6:00까지");

    // Ending before it begins is refused here already.
    const end = await time("readingEnd", "08:00");
    expect(shown()).toBe("");
    await submitForm();
    expect(updateAdminSettings).not.toHaveBeenCalled();
    expect(end.getAttribute("aria-invalid")).toBe("true");
    expect(container.querySelector("#readingEnd-error")?.textContent).toBe(translate("ko_KR", "admin.settingsReadingEndError"));

    await time("readingEnd", "17:00");
    await submitForm();
    expect(vi.mocked(updateAdminSettings).mock.calls[0][0]).toMatchObject({ readingDays: "MON,WED,FRI", readingStart: "09:30", readingEnd: "17:00" });
    expect(container.querySelector("pre")?.textContent).toContain('[reading]\ndays = "MON,WED,FRI"\nstart = "09:30"\nend = "17:00"');
  });
});
