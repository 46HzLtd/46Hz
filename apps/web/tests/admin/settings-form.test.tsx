// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("@/lib/api/endpoints", () => ({
  listAdminAiModels: vi.fn(),
  updateAdminSettings: vi.fn(),
  resetAdminSettings: vi.fn(),
  testAiConnection: vi.fn()
}));

import {
  AdminSettingsForm,
  REDACTED_KEY,
  SETTINGS_TABS,
  aiTestMessage,
  boundReplacements,
  buildSettingsPayload,
  buildTestConnectionPayload,
  factoryReplacements,
  fieldTab,
  settingsTabParam,
  type SettingsTab
} from "@/components/admin-settings-form";
import { ApiError } from "@/lib/api/client";
import { listAdminAiModels, updateAdminSettings } from "@/lib/api/endpoints";
import type { AdminSettingsResponse, SystemSettings } from "@/lib/api/types.gen";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";
import { BOUNDS, RESPONSE, SETTINGS, withoutServed } from "./settings-fixtures";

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

  it("sends the probe key only when it was typed", () => {
    expect(buildTestConnectionPayload(SETTINGS).apiKey).toBeNull();
    expect(buildTestConnectionPayload({ ...SETTINGS, aiApiKey: " " }).apiKey).toBeNull();
    expect(buildTestConnectionPayload({ ...SETTINGS, aiApiKey: "typed" }).apiKey).toBe("typed");
  });

  it("maps probe codes onto ai.testConnection.* keys", () => {
    expect(aiTestMessage("OK")).toEqual({ key: "ai.testConnection.OK" });
    expect(aiTestMessage("HTTP_401")).toEqual({ key: "ai.testConnection.HTTP", values: { status: "401" } });
    expect(aiTestMessage("INVALID_RESPONSE").key).toBe("ai.testConnection.INVALID_RESPONSE");
    expect(aiTestMessage("whatever").key).toBe("error.INTERNAL");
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
      "aiTemperature",
      "staffEnrollmentDays",
      "originRetentionMonths",
      "troublingRetentionMonths",
      "staffAccessLogRetentionMonths",
      "preservationHoldDays",
      "preservationExtensionDays",
      "disclosureNoticeDelayDays"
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
    const temperature = container.querySelector('input[name="aiTemperature"]') as HTMLInputElement;
    const t = BOUNDS.aiTemperature;
    expect(temperature.labels?.[0]?.textContent).toContain(`(${t.min.toFixed(1)} ~ ${t.max.toFixed(1)})`);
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
      preservationExtensionDays: 29,
      disclosureNoticeDelayDays: 33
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
        "preservationExtensionDays",
        "disclosureNoticeDelayDays"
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
    const offStep = { ...SETTINGS, aiTemperature: 0.75, aiTimeoutMs: 1250 };
    await renderForm(true, {}, { ...RESPONSE, settings: offStep });
    const temperature = container.querySelector('input[name="aiTemperature"]') as HTMLInputElement;
    expect(temperature.validity.stepMismatch).toBe(true);
    await submitForm();
    expect(updateAdminSettings).toHaveBeenCalledTimes(1);
    expect(vi.mocked(updateAdminSettings).mock.calls[0][0].aiTemperature).toBe(0.75);
    expect(temperature.getAttribute("aria-invalid")).toBeNull();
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
    expect(preview).toContain(`ai_api_key = "${REDACTED_KEY}"`);
    expect(preview).toContain("claim_window_seconds = 300");
    expect(preview).toContain("claim_max_per_client = 12");
    expect(preview).toContain("sse_max_streams_per_ip = 128");
    expect(preview).toContain("troubling_retention_months = 12");
    expect(preview).toContain('retention_appeal_contact = ""');
    expect(preview).toContain("preservation_hold_days = 60");
    expect(preview).toContain("preservation_extension_days = 30");
    expect(preview).toContain("disclosure_notice_delay_days = 30");
    // The retention numbers sit in [compliance] and the policy facts in [privacy], as in settings.toml.
    expect(preview).toMatch(/\[compliance\]\norigin_retention_months = 3\n/);
    expect(preview).toContain('[privacy]\noperator_name = ""\nofficer_name = ""\ncontact = ""\nai_processor_name = ""');
    expect(preview).toContain('ai_processing_region = ""\nai_processing_country = ""\npolicy_effective_date = ""');
    expect(preview).not.toContain("privacy_operator_name");
    // [staff] drops its prefix too ("enrollment_days", not "staff_enrollment_days"); the lockout and passkey keys are gone.
    expect(preview).toContain("[staff]\nenrollment_days = 7\n");
    expect(preview).not.toContain("staff_enrollment_days");
    expect(preview).not.toContain("passkeys_max");
    expect(preview).not.toMatch(/lock_minutes|login_max_failures/);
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
    await renderForm(true, {}, { ...RESPONSE, settings: { ...SETTINGS, preservationHoldDays: 75, disclosureNoticeDelayDays: 0 } });
    const hold = container.querySelector('input[name="preservationHoldDays"]') as HTMLInputElement;
    expect(hold.value).toBe("75");
    expect(hold.labels?.[0]?.textContent).toContain(translate("en_US", "admin.settingsPreservationHoldDaysLabel"));
    await submitForm();
    const body = vi.mocked(updateAdminSettings).mock.calls[0][0];
    expect(body.preservationHoldDays).toBe(75);
    expect(body.preservationExtensionDays).toBe(30);
    // Zero is a valid notice delay (the person may see an emergency provision at once), not "empty".
    expect(body.disclosureNoticeDelayDays).toBe(0);
  });

  it("offers Amazon Bedrock and OpenAI with branded selects, provider-specific fields, and hidden Gemini-only options", async () => {
    await renderForm(true);
    const selects = Array.from(container.querySelectorAll("select"));
    expect(selects.length).toBeGreaterThanOrEqual(5);
    expect(selects.every((select) => select.classList.contains("hz-select"))).toBe(true);

    const provider = container.querySelector('select[name="aiDefaultProvider"]') as HTMLSelectElement;
    expect(Array.from(provider.options).map((option) => option.value)).toEqual(["gemini", "openai", "bedrock"]);
    const geminiFieldset = container.querySelector('select[name="aiThinkingLevel"]')?.closest("fieldset") as HTMLFieldSetElement;
    expect(geminiFieldset.hidden).toBe(false);

    await act(async () => {
      provider.value = "bedrock";
      provider.dispatchEvent(new Event("change", { bubbles: true }));
    });

    const bedrockSelect = container.querySelector("#aiModelSelect") as HTMLSelectElement | null;
    expect(bedrockSelect).not.toBeNull();
    expect(bedrockSelect?.classList.contains("hz-select")).toBe(true);
    expect(bedrockSelect?.value).toBe("amazon.nova-lite-v1:0");
    expect(Array.from(bedrockSelect?.options ?? []).some((opt) => opt.value === "apac.amazon.nova-lite-v1:0")).toBe(true);
    expect(geminiFieldset.hidden).toBe(true);
    expect(container.querySelector("#aiDefaultProvider-desc")?.textContent).toBe(
      translate("en_US", "admin.settingsAiBedrockHint")
    );
    const modelHidden = container.querySelector('input[name="aiModel"]') as HTMLInputElement;
    expect(modelHidden.type).toBe("hidden");
    expect(modelHidden.value).toBe("amazon.nova-lite-v1:0");
    const baseUrl = container.querySelector('input[name="aiBaseUrl"]') as HTMLInputElement;
    expect(baseUrl.placeholder).toBe("https://bedrock-runtime.ap-northeast-2.amazonaws.com");
    expect(container.querySelector("#aiBaseUrl-desc")?.textContent).toBe(
      translate("en_US", "admin.settingsAiBedrockBaseUrlDesc")
    );
    expect(buildTestConnectionPayload({ ...SETTINGS, aiDefaultProvider: "bedrock", aiModel: "amazon.nova-lite-v1:0" })).toMatchObject({
      provider: "bedrock",
      model: "amazon.nova-lite-v1:0"
    });

    // Choosing custom reveals the bounded monospace model ID input with provider-specific placeholder.
    await act(async () => {
      bedrockSelect!.value = "__custom__";
      bedrockSelect!.dispatchEvent(new Event("change", { bubbles: true }));
    });
    const customInput = container.querySelector('input[name="aiModel"]') as HTMLInputElement;
    expect(customInput.type).toBe("text");
    expect(customInput.placeholder).toBe(translate("en_US", "admin.settingsAiBedrockModelPlaceholder"));
    expect(customInput.maxLength).toBe(BOUNDS.aiModel.max);

    // Fetching live models populates a live optgroup cleanly and reports the count.
    vi.mocked(listAdminAiModels).mockResolvedValueOnce({
      ok: true,
      provider: "bedrock",
      liveFetched: true,
      message: "OK",
      models: [
        { id: "amazon.nova-lite-v1:0", label: "Amazon Nova Lite", tier: "balanced", source: "curated" },
        { id: "amazon.nova-2-lite-v1:0", label: "Nova 2 Lite", tier: "live", source: "live" }
      ]
    });
    const fetchBtn = container.querySelector('[data-testid="ai-model-fetch-btn"]') as HTMLButtonElement;
    await act(async () => {
      fetchBtn.click();
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(listAdminAiModels).toHaveBeenCalledWith({
      provider: "bedrock",
      apiKey: null,
      baseUrl: null
    });
    expect(Array.from(bedrockSelect?.options ?? []).some((opt) => opt.value === "amazon.nova-2-lite-v1:0")).toBe(true);
    expect(container.querySelector('[data-testid="ai-model-fetch-status"]')?.textContent).toBe(
      translate("en_US", "admin.settingsAiModelFetchSuccess", { count: "1" })
    );

    await act(async () => {
      provider.value = "openai";
      provider.dispatchEvent(new Event("change", { bubbles: true }));
    });
    const openAiSelect = container.querySelector("#aiModelSelect") as HTMLSelectElement | null;
    expect(openAiSelect?.value).toBe("gpt-4o-mini");
    expect(geminiFieldset.hidden).toBe(true);
    expect((container.querySelector('input[name="aiModel"]') as HTMLInputElement).value).toBe("gpt-4o-mini");
    expect(container.querySelector('label[for="aiApiKey"]')?.textContent).toBe(
      translate("en_US", "admin.settingsAiOpenAiApiKeyLabel")
    );
    expect(container.querySelector("#aiBaseUrl-desc")?.textContent).toBe(
      translate("en_US", "admin.settingsAiOpenAiBaseUrlDesc")
    );

    await act(async () => {
      provider.value = "gemini";
      provider.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect((container.querySelector("#aiModelSelect") as HTMLSelectElement | null)?.value).toBe("gemini-3.8-flash");
    expect(geminiFieldset.hidden).toBe(false);
    expect((container.querySelector('input[name="aiModel"]') as HTMLInputElement).value).toBe("gemini-3.8-flash");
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
});
