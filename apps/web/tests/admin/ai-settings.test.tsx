// @vitest-environment jsdom
// The AI part of /admin/settings: it says whether the AI answers and why not, what it does for a letter, and what
// becomes of the stored key.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("@/lib/api/endpoints", () => ({
  listAdminAiModels: vi.fn(),
  updateAdminSettings: vi.fn(),
  resetAdminSettings: vi.fn(),
  getAiUsage: vi.fn(),
  testAiConnection: vi.fn()
}));

import { REDACTED_KEY, buildTestConnectionPayload, silenceReason } from "@/components/admin-ai-settings";
import { AdminSettingsForm, type SettingsTab } from "@/components/admin-settings-form";
import { ApiError } from "@/lib/api/client";
import { getAiUsage, listAdminAiModels, testAiConnection, updateAdminSettings } from "@/lib/api/endpoints";
import {
  type AdminSettingsResponse,
  type AiConnectionTestResult,
  AiRefusalValues,
  type AiUsageResponse,
  type SystemSettings
} from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";
import { BOUNDS, RESPONSE, SETTINGS } from "./settings-fixtures";

const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const probe = (over: Partial<AiConnectionTestResult> = {}): AiConnectionTestResult => ({
  ok: true,
  provider: "gemini",
  model: "gemini-3.8-flash",
  endpoint: "https://ai.example/v1",
  thinkingLevel: "low",
  storeInteractions: false,
  latencyMs: 812,
  message: "OK",
  ...over
});
const NO_CALL = { calls: 0, inputTokens: 0, outputTokens: 0, costUsd: 0 };
const usage = (over: Partial<AiUsageResponse> = {}, month: Partial<AiUsageResponse["thisMonth"]> = {}): AiUsageResponse => ({
  thisMonth: { month: "2026-12", ...NO_CALL, ...month },
  budgetUsd: 0,
  spent: false,
  resetsAt: "2027-01-01T00:00:00.000Z",
  earlier: [],
  ...over
});
const silent = (message: string, over: Partial<AiConnectionTestResult> = {}) => probe({ ok: false, message, latencyMs: 0, ...over });

let root: Root;
let container: HTMLDivElement;
let visits = 0;

const settle = async () => {
  for (let turn = 0; turn < 3; turn++) await act(async () => void (await Promise.resolve()));
};

/** Opens the page afresh with these settings on the server. */
async function open(settings: Partial<SystemSettings> = {}, over: Partial<AdminSettingsResponse> = {}, tab: SettingsTab = "ai") {
  await act(async () =>
    root.render(
      <I18nProvider key={++visits} locale="en_US">
        <AdminSettingsForm
          initial={{ ...RESPONSE, encryptsAtRest: true, ...over, settings: { ...SETTINGS, ...settings } }}
          canEdit={over.canEdit ?? true}
          initialTab={tab}
          onSaved={vi.fn()}
          onReset={vi.fn()}
          onValidationError={vi.fn()}
        />
      </I18nProvider>
    )
  );
  await settle();
}

const panel = () => container.querySelector("#settings-panel-ai") as HTMLElement;
const state = () => panel().querySelector("h2")?.textContent;
const text = () => panel().textContent ?? "";
const callSays = () => panel().querySelector('[data-testid="ai-model-call"]')?.textContent ?? "";
const field = <T extends HTMLElement = HTMLInputElement>(name: string) => panel().querySelector<T>(`[name="${name}"]`);
const button = (key: string) => [...panel().querySelectorAll("button")].find((b) => b.textContent === en(key));
const press = async (key: string) => {
  await act(async () => button(key)?.click());
  await settle();
};
const pick = async (name: string, value: string) => {
  const select = panel().querySelector(name.startsWith("#") ? name : `select[name="${name}"]`) as HTMLSelectElement;
  await act(async () => {
    select.value = value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
};
const type = async (name: string, value: string) => {
  const input = field(name) as HTMLInputElement;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
};
const save = async () => {
  await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
  await settle();
};
const sent = () => vi.mocked(updateAdminSettings).mock.calls.at(-1)?.[0] as Partial<SystemSettings>;

beforeEach(() => {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  vi.mocked(testAiConnection).mockResolvedValue(probe());
  vi.mocked(getAiUsage).mockResolvedValue(usage());
  let served = SETTINGS;
  vi.mocked(updateAdminSettings).mockImplementation(async (patch) => {
    const next = { ...served, ...patch } as SystemSettings;
    served = { ...next, aiApiKey: next.aiApiKey ? REDACTED_KEY : "" };
    return { aiApiKeyConfigured: Boolean(served.aiApiKey), encryptsAtRest: true, settings: served };
  });
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  window.history.replaceState(null, "", "/admin/settings");
  vi.clearAllMocks();
});

describe("whether the AI answers", () => {
  it("asks the AI in use once this part is on screen, and names what answered", async () => {
    await open();
    expect(testAiConnection).toHaveBeenCalledTimes(1);
    // Nothing of the form: the server asks as it would for a letter.
    expect(vi.mocked(testAiConnection).mock.calls[0][0]).toEqual({});
    expect(state()).toBe(en("admin.ai.stateAnswers"));
    expect(text()).toContain(en("admin.ai.answered", { model: "Gemini 3.8 Flash", seconds: "0.8" }));
    expect(panel().querySelector(".wave-line")?.getAttribute("data-state")).toBe("waves");

    await press("admin.ai.askAgain");
    expect(testAiConnection).toHaveBeenCalledTimes(2);
  });

  it("keeps the focus on a button that is busy, and takes no second press", async () => {
    await open();
    vi.mocked(testAiConnection).mockImplementation(() => new Promise(() => {}));
    vi.mocked(listAdminAiModels).mockImplementation(() => new Promise(() => {}));
    for (const [key, asked] of [
      ["admin.ai.askAgain", testAiConnection],
      ["admin.ai.testCall", testAiConnection],
      ["admin.settingsAiModelFetchBtn", listAdminAiModels]
    ] as const) {
      vi.mocked(asked).mockClear();
      button(key)?.focus();
      const pressed = document.activeElement as HTMLButtonElement;
      await act(async () => pressed.click());
      await settle();
      expect(pressed.getAttribute("aria-disabled"), key).toBe("true");
      expect(document.activeElement, key).toBe(pressed);
      expect(pressed.disabled, key).toBe(false);
      await act(async () => pressed.click());
      expect(asked, key).toHaveBeenCalledTimes(1);
    }
  });

  it("never asks from another tab, while the AI is off, or for someone who may not edit", async () => {
    await open({}, {}, "general");
    await open({ enableAi: false });
    expect(state()).toBe(en("admin.ai.stateOff"));
    expect(text()).toContain(en("admin.ai.offMeans", { level: en("admin.riskSensitive") }));
    expect(panel().querySelector(".wave-line")?.getAttribute("data-state")).toBe("flat");
    await open({}, { canEdit: false });
    expect(testAiConnection).not.toHaveBeenCalled();
  });

  it("says why there is no answer, and what happens to letters meanwhile", async () => {
    for (const [code, title, reason] of [
      ["UNCONFIGURED", "admin.ai.stateNoKey", en("ai.testConnection.UNCONFIGURED")],
      ["HTTP_401", "admin.ai.stateSilent", en("ai.testConnection.KEY_REFUSED", { status: "401" })],
      ["HTTP_503", "admin.ai.stateSilent", en("ai.testConnection.HTTP", { status: "503" })],
      ["TIMEOUT", "admin.ai.stateSilent", en("ai.testConnection.TIMEOUT")]
    ]) {
      vi.mocked(testAiConnection).mockResolvedValue(silent(code));
      await open();
      expect(state(), code).toBe(en(title));
      expect(text(), code).toContain(reason);
      expect(text(), code).toContain(en("admin.ai.without", { level: en("admin.riskSensitive") }));
      expect(panel().querySelector(".wave-line")?.getAttribute("data-state"), code).toBe("flat");
    }
  });

  it("leads from the missing key to its field", async () => {
    vi.mocked(testAiConnection).mockResolvedValue(silent("UNCONFIGURED"));
    await open({ aiApiKey: "" });
    await press("admin.ai.addKey");
    expect(document.activeElement).toBe(field("aiApiKey"));
  });

  it("does not claim silence when the server itself could not be reached", async () => {
    vi.mocked(testAiConnection).mockRejectedValue(new ApiError(0, "INTERNAL"));
    await open();
    expect(state()).toBe(en("admin.ai.stateOn"));
    expect(text()).toContain(en("error.INTERNAL"));
  });

  it("tells where a service is picked that the environment has fixed another one", async () => {
    const notice = en("admin.ai.environmentChose", { provider: en("admin.settingsAiProviderGemini") });
    await open({}, { aiEnvironment: { ...RESPONSE.aiEnvironment, provider: "gemini" } });
    expect(text()).not.toContain(notice);
    // Before anything is saved, and not only when the AI has already stopped.
    await pick("aiDefaultProvider", "bedrock");
    expect(text()).toContain(notice);
    // A key for a service that is not in use would not help.
    vi.mocked(testAiConnection).mockResolvedValue(silent("UNCONFIGURED"));
    await press("admin.ai.askAgain");
    expect(button("admin.ai.addKey")).toBeUndefined();
    await pick("aiDefaultProvider", "gemini");
    expect(text()).not.toContain(notice);
    expect(button("admin.ai.addKey")).toBeDefined();
  });

  it("speaks of what the server runs with until the switch is saved", async () => {
    await open();
    await act(async () => field("enableAi")?.click());
    expect(state()).toBe(en("admin.ai.stateAnswers"));
    expect(text()).toContain(en("admin.ai.turnsOff"));
    expect(field("enableAiTranslation")?.disabled).toBe(true);

    await save();
    expect(sent().enableAi).toBe(false);
    expect(state()).toBe(en("admin.ai.stateOff"));
    expect(text()).not.toContain(en("admin.ai.turnsOff"));
  });

  it("gives every code and every refusal of the server words of its own", () => {
    const reason = (message: string, read?: AiConnectionTestResult["reason"]) => silenceReason({ message, reason: read });
    // The status alone never blames the key for a 403: the account may be closed to the model.
    expect(reason("HTTP_403")).toEqual({ key: "ai.testConnection.FORBIDDEN", values: { status: "403" } });
    expect(reason("HTTP_401").key).toBe("ai.testConnection.KEY_REFUSED");
    expect(reason("HTTP_404").key).toBe("ai.testConnection.NOT_FOUND");
    expect(reason("HTTP_429").key).toBe("ai.testConnection.LIMIT_REACHED");
    expect(reason("HTTP_500")).toEqual({ key: "ai.testConnection.HTTP", values: { status: "500" } });
    for (const code of ["UNCONFIGURED", "TIMEOUT", "NETWORK", "INVALID_RESPONSE"]) expect(reason(code).key).toBe(`ai.testConnection.${code}`);
    expect(reason("whatever").key).toBe("error.INTERNAL");
    // What the server read from the refusal goes before the status.
    for (const read of AiRefusalValues) {
      const { key, values } = reason("HTTP_403", read);
      expect(key).toBe(`ai.testConnection.${read}`);
      for (const locale of ["ko_KR", "en_US", "zh_CN"] as const) expect(translate(locale, key, values), `${locale} ${read}`).toContain("403");
    }
    // A newer server's reason falls back to the status.
    expect(reason("HTTP_403", "NOT_KNOWN_YET" as never).key).toBe("ai.testConnection.FORBIDDEN");
  });
});

describe("what the AI does", () => {
  it("lists the six tasks in the order a letter travels, each with what happens without it", async () => {
    await open();
    const boxes = [...panel().querySelectorAll<HTMLInputElement>('li input[type="checkbox"]')];
    expect(boxes.map((box) => box.name)).toEqual([
      "enableAiWritingSparks",
      "enableAiAnonymization",
      "enableAiRiskSafety",
      "enableAiResonanceMatch",
      "enableAiReplyCoach",
      "enableAiTranslation"
    ]);
    for (const [name, off] of [
      ["enableAiWritingSparks", "admin.ai.sparksOff"],
      ["enableAiAnonymization", "admin.ai.maskingOff"],
      ["enableAiRiskSafety", "admin.ai.riskOff"],
      ["enableAiResonanceMatch", "admin.ai.matchOff"],
      ["enableAiReplyCoach", "admin.ai.coachOff"],
      ["enableAiTranslation", "admin.ai.translationOff"]
    ]) {
      expect(panel().querySelector(`#${name}-desc`)?.textContent, name).toContain(en(off, { level: en("admin.riskSensitive") }));
    }
    expect(panel().querySelector("ol")?.textContent).not.toMatch(/\{\w+\}/);
  });

  it("marks changed instructions and brings the original back", async () => {
    await open({ aiPromptTranslation: "translate, but shorter" });
    const box = field<HTMLTextAreaElement>("aiPromptTranslation") as HTMLTextAreaElement;
    expect(box.getAttribute("aria-label")).toBe(en("admin.ai.promptFor", { task: en("admin.settingsAiTranslationLabel") }));
    const fold = box.closest("details") as HTMLDetailsElement;
    expect(fold.textContent).toContain(en("admin.ai.promptChanged"));
    await act(async () => [...fold.querySelectorAll("button")][0].click());
    expect(box.value).toBe(RESPONSE.factoryDefaults.aiPromptTranslation);
    // The pressed button is gone: the text it was about has the focus.
    expect(document.activeElement).toBe(box);
    expect(fold.textContent).not.toContain(en("admin.ai.promptChanged"));
  });
});

describe("which AI it is", () => {
  it("offers the services, their models and only the settings each one takes", async () => {
    await open();
    const service = field<HTMLSelectElement>("aiDefaultProvider") as HTMLSelectElement;
    expect([...service.options].map((option) => option.value)).toEqual(["gemini", "openai", "bedrock"]);
    expect(service.classList.contains("hz-select")).toBe(true);
    expect(field("aiThinkingLevel")).not.toBeNull();
    expect(field("aiTemperature")).toBeNull();

    await pick("aiDefaultProvider", "bedrock");
    const models = panel().querySelector("#aiModelSelect") as HTMLSelectElement;
    expect(models.value).toBe("anthropic.claude-sonnet-5");
    expect(field("aiModel")?.type).toBe("hidden");
    expect(field("aiModel")?.value).toBe("anthropic.claude-sonnet-5");
    // A model that is processed beyond the chosen Region says so where it is picked.
    for (const option of [...models.options].slice(0, -1)) {
      const place = { apac: "admin.ai.placeApac", global: "admin.ai.placeGlobal" }[option.value.split(".")[0]];
      for (const key of ["admin.ai.placeApac", "admin.ai.placeGlobal"]) expect(option.text.includes(en(key)), `${option.value} ${key}`).toBe(key === place);
    }
    expect(panel().querySelector("#aiDefaultProvider-desc")?.textContent).toBe(en("admin.settingsAiBedrockHint"));
    expect(panel().querySelector("#aiBaseUrl-desc")?.textContent).toContain("https://bedrock-runtime.ap-northeast-2.amazonaws.com");
    expect(field("aiThinkingLevel")).toBeNull();
    expect(field("aiStoreInteractions")).toBeNull();
    const temperature = field("aiTemperature") as HTMLInputElement;
    expect(temperature.max).toBe(String(BOUNDS.aiTemperature.max));
    expect(temperature.labels?.[0]?.textContent).toContain(`(${BOUNDS.aiTemperature.min.toFixed(1)} ~ ${BOUNDS.aiTemperature.max.toFixed(1)})`);

    // A model that is not in the list is typed.
    await pick("#aiModelSelect", "__custom__");
    expect(field("aiModel")?.type).toBe("text");
    expect(field("aiModel")?.placeholder).toBe(en("admin.settingsAiBedrockModelPlaceholder"));
    expect(field("aiModel")?.maxLength).toBe(BOUNDS.aiModel.max);

    await pick("aiDefaultProvider", "openai");
    expect((panel().querySelector("#aiModelSelect") as HTMLSelectElement).value).toBe("gpt-4o-mini");
    expect(panel().querySelector("#aiDefaultProvider-desc")?.textContent).toBe(en("admin.settingsAiOpenAiHint"));
  });

  it("lets a longer model name be typed past a known one", async () => {
    await open({ aiDefaultProvider: "openai", aiModel: "gpt-4.1" });
    expect(field("aiModel")?.type).toBe("hidden");
    await pick("#aiModelSelect", "__custom__");
    const input = field("aiModel") as HTMLInputElement;
    for (const typed of ["gpt-4", "gpt-4.1", "gpt-4.1-nano"]) {
      await type("aiModel", typed);
      expect(field("aiModel"), typed).toBe(input);
    }
    expect(input.value).toBe("gpt-4.1-nano");
    // What comes from elsewhere is shown in the list again.
    await act(async () => [...container.querySelectorAll("button")].find((b) => b.textContent === en("admin.settingsDiscardButton"))?.click());
    expect((panel().querySelector("#aiModelSelect") as HTMLSelectElement).value).toBe("gpt-4.1");
  });

  it("says where an empty address leads on this server", async () => {
    const baseUrls = { ...RESPONSE.aiEnvironment.baseUrls, bedrock: "https://bedrock-runtime.us-east-1.amazonaws.com" };
    await open({}, { aiEnvironment: { baseUrls } });
    await pick("aiDefaultProvider", "bedrock");
    expect(panel().querySelector("#aiBaseUrl-desc")?.textContent).toBe(en("admin.ai.addressHint", { url: baseUrls.bedrock }));
  });

  it("saves nothing that went out of sight with its service or model", async () => {
    await open({ aiDefaultProvider: "openai", aiModel: "gpt-4.1" });
    await type("aiTemperature", "1.5");
    await pick("aiDefaultProvider", "gemini");
    // The server raises the limits of the large Gemini model by itself.
    await pick("#aiModelSelect", "gemini-4-argon");
    await pick("aiThinkingLevel", "high");
    await act(async () => field("aiStoreInteractions")?.click());
    await pick("aiDefaultProvider", "bedrock");
    await save();
    const { aiTemperature, aiThinkingLevel, aiStoreInteractions, aiMaxTokens } = SETTINGS;
    expect(sent()).toMatchObject({ aiDefaultProvider: "bedrock", aiModel: "anthropic.claude-sonnet-5", aiTemperature, aiThinkingLevel, aiStoreInteractions, aiMaxTokens });
  });

  it("adds newer models from the service to the list and says how many", async () => {
    vi.mocked(listAdminAiModels).mockResolvedValue({
      ok: true,
      provider: "gemini",
      liveFetched: true,
      message: "OK",
      models: [
        { id: "gemini-3.8-flash", label: "Gemini 3.8 Flash", tier: "balanced", source: "curated" },
        { id: "gemini-5-flash", label: "Gemini 5 Flash", tier: "live", source: "live" }
      ]
    });
    await open();
    await press("admin.settingsAiModelFetchBtn");
    expect(listAdminAiModels).toHaveBeenCalledWith({ provider: "gemini", apiKey: null, baseUrl: "" });
    const options = [...(panel().querySelector("#aiModelSelect") as HTMLSelectElement).options].map((option) => option.value);
    expect(options).toContain("gemini-5-flash");
    expect(panel().querySelector('[data-testid="ai-model-fetch-status"]')?.textContent).toBe(en("admin.settingsAiModelFetchSuccess", { count: "1" }));
  });

  it("opens the folded part for a field that cannot be saved", async () => {
    await open();
    const timeout = field("aiTimeoutMs") as HTMLInputElement;
    expect(timeout.closest("details")?.open).toBe(false);
    await type("aiTimeoutMs", String(BOUNDS.aiTimeoutMs.max + 1));
    await save();
    expect(updateAdminSettings).not.toHaveBeenCalled();
    expect(timeout.closest("details")?.open).toBe(true);
    expect(document.activeElement).toBe(timeout);
    expect(timeout.getAttribute("aria-describedby")).toContain("aiTimeoutMs-error");
  });
});

describe("the model call test", () => {
  const asked = () => vi.mocked(testAiConnection).mock.calls.at(-1)?.[0];

  it("calls the chosen model before anything is saved", async () => {
    await open();
    expect(text()).toContain(en("admin.ai.testCallHint"));
    await pick("#aiModelSelect", "gemini-3.5-flash-lite");
    vi.mocked(testAiConnection).mockResolvedValue(probe({ model: "gemini-3.5-flash-lite", latencyMs: 1500 }));
    await press("admin.ai.testCall");
    expect(asked()).toMatchObject({ provider: "gemini", model: "gemini-3.5-flash-lite", apiKey: null, baseUrl: "" });
    expect(callSays()).toBe(`${en("admin.ai.testCallOk")} ${en("admin.ai.answered", { model: "Gemini 3.5 Flash-Lite", seconds: "1.5" })}`);
    expect(updateAdminSettings).not.toHaveBeenCalled();
  });

  it("says that the account may not use the model, not that the key is wrong", async () => {
    await open();
    await pick("aiDefaultProvider", "bedrock");
    await type("aiApiKey", "ABSK typed");
    vi.mocked(testAiConnection).mockResolvedValue(silent("HTTP_403", { provider: "bedrock", reason: "MODEL_NOT_ALLOWED" }));
    await press("admin.ai.testCall");
    expect(asked()).toMatchObject({ provider: "bedrock", model: "anthropic.claude-sonnet-5", apiKey: "ABSK typed" });
    expect(callSays()).toBe(`${en("admin.ai.testCallFailed")} ${en("ai.testConnection.MODEL_NOT_ALLOWED", { status: "403" })}`);
    expect(callSays()).not.toContain(en("ai.testConnection.KEY_REFUSED", { status: "403" }));
  });

  it("never lets an answer speak for another model, also one that comes late", async () => {
    await open();
    let answerLate = (_: AiConnectionTestResult) => {};
    vi.mocked(testAiConnection).mockImplementationOnce(() => new Promise((resolve) => (answerLate = resolve)));
    await pick("#aiModelSelect", "gemini-4-argon");
    await press("admin.ai.testCall");
    expect(callSays()).toBe(en("admin.ai.testCalling"));
    expect(button("admin.ai.testCall")?.getAttribute("aria-disabled")).toBe("true");

    await pick("#aiModelSelect", "gemini-3.5-flash-lite");
    expect(button("admin.ai.testCall")?.getAttribute("aria-disabled")).toBeNull();
    await act(async () => answerLate(silent("HTTP_404", { reason: "MODEL_NOT_FOUND" })));
    expect(callSays()).toBe("");
    // Back at the first model its answer is there.
    await pick("#aiModelSelect", "gemini-4-argon");
    expect(callSays()).toContain(en("ai.testConnection.MODEL_NOT_FOUND", { status: "404" }));
  });

  it("forgets its answers when the settings are saved, for another key may be stored then", async () => {
    await open();
    await press("admin.ai.testCall");
    expect(callSays()).toContain(en("admin.ai.testCallOk"));
    await press("admin.ai.keyReplace");
    await type("aiApiKey", "another key");
    expect(callSays()).toBe("");
    await save();
    expect(text()).toContain(en("admin.settingsAiKeyStored"));
    expect(callSays()).toBe("");
  });

  it("asks for a key where there is none to call with", async () => {
    await open();
    // Another service is only called with a key typed here, whatever the environment holds.
    await pick("aiDefaultProvider", "openai");
    vi.mocked(testAiConnection).mockResolvedValue(silent("UNCONFIGURED", { provider: "openai" }));
    await press("admin.ai.testCall");
    expect(callSays()).toContain(en("admin.ai.testCallNeedsKey"));
    expect(callSays()).toContain(en("admin.ai.testCallEnvironmentKey"));
    // To an address typed here the environment's key never goes: nothing is promised.
    await type("aiBaseUrl", "https://ai.example/v1");
    await press("admin.ai.testCall");
    expect(callSays()).toContain(en("admin.ai.testCallNeedsKey"));
    expect(callSays()).not.toContain(en("admin.ai.testCallEnvironmentKey"));
  });

  it("does not test with the stored key when saving would remove it", async () => {
    // The provider's own address, spelled out: the server would take it for the same one, saving would not.
    await open({ aiDefaultProvider: "openai", aiModel: "gpt-4.1" });
    await type("aiBaseUrl", "https://api.openai.com/v1");
    vi.mocked(testAiConnection).mockClear();
    await press("admin.ai.testCall");
    expect(testAiConnection).not.toHaveBeenCalled();
    expect(callSays()).toContain(en("admin.ai.testCallNeedsKey"));
  });

  it("cannot call a model without a name", async () => {
    await open();
    await pick("#aiModelSelect", "__custom__");
    await type("aiModel", " ");
    expect(button("admin.ai.testCall")?.disabled).toBe(true);
  });

  it("is not offered to someone who may not edit", async () => {
    await open({}, { canEdit: false });
    expect(button("admin.ai.testCall")).toBeUndefined();
    expect(text()).not.toContain(en("admin.ai.testCallHint"));
  });

  it("sends the key only when it was typed, and an empty address as empty", () => {
    expect(buildTestConnectionPayload(SETTINGS).apiKey).toBeNull();
    expect(buildTestConnectionPayload({ ...SETTINGS, aiApiKey: " " }).apiKey).toBeNull();
    expect(buildTestConnectionPayload({ ...SETTINGS, aiApiKey: "typed" }).apiKey).toBe("typed");
    // Null would mean the live address, which this draft may just have emptied.
    expect(buildTestConnectionPayload({ ...SETTINGS, aiBaseUrl: " " }).baseUrl).toBe("");
  });
});

describe("the stored key", () => {
  it("shows that one is stored, never the mask, and keeps it when nothing is changed", async () => {
    await open();
    expect(field("aiApiKey")).toBeNull();
    expect(text()).toContain(en("admin.settingsAiKeyStored"));
    expect(panel().innerHTML).not.toContain(REDACTED_KEY);
    await save();
    expect(sent()).not.toHaveProperty("aiApiKey");
  });

  it("is replaced only by a typed one, and can be kept after all", async () => {
    await open();
    await press("admin.ai.keyReplace");
    expect(document.activeElement).toBe(field("aiApiKey"));
    expect(field("aiApiKey")?.value).toBe("");
    // Opening the field changes nothing yet, nor does emptying it again.
    const hint = () => panel().querySelector("#aiApiKey-desc")?.textContent;
    expect(hint()).toBe(en("admin.ai.keyKeptIfEmpty"));
    await type("aiApiKey", "a");
    await type("aiApiKey", "");
    expect(hint()).toBe(en("admin.ai.keyKeptIfEmpty"));
    await save();
    expect(sent()).not.toHaveProperty("aiApiKey");

    await press("admin.ai.keyReplace");
    await type("aiApiKey", "a new key");
    await press("admin.ai.keyKeep");
    expect(document.activeElement?.textContent).toBe(en("admin.ai.keyReplace"));
    await save();
    expect(sent()).not.toHaveProperty("aiApiKey");

    await press("admin.ai.keyReplace");
    await type("aiApiKey", "a new key");
    await save();
    expect(sent().aiApiKey).toBe("a new key");
  });

  it("says before saving that it will be removed, and makes no test that would still use it", async () => {
    await open();
    await press("admin.ai.keyRemove");
    expect(document.activeElement).toBe(field("aiApiKey"));
    expect(text()).toContain(en("admin.ai.keyGoes"));
    vi.mocked(testAiConnection).mockClear();
    await press("admin.ai.testCall");
    expect(testAiConnection).not.toHaveBeenCalled();
    expect(callSays()).toContain(en("admin.ai.testCallNeedsKey"));
    await save();
    expect(sent().aiApiKey).toBe("");
  });

  it("warns that another service or address loses it, and gives everything back on the way back", async () => {
    await open({ aiBaseUrl: "https://ai.example/v1", aiModel: "gemini-4-argon" });
    await pick("aiDefaultProvider", "openai");
    expect(text()).toContain(en("admin.ai.keyMoves"));
    expect(field("aiBaseUrl")?.value).toBe("");
    await pick("aiDefaultProvider", "gemini");
    expect(text()).not.toContain(en("admin.ai.keyMoves"));
    expect(field("aiBaseUrl")?.value).toBe("https://ai.example/v1");
    expect(field("aiModel")?.value).toBe("gemini-4-argon");
    await save();
    expect(sent()).not.toHaveProperty("aiApiKey");

    await type("aiBaseUrl", "https://other.example/v1");
    expect(text()).toContain(en("admin.ai.keyMoves"));
    // A slash at the end is the same address.
    await type("aiBaseUrl", "https://ai.example/v1/");
    expect(text()).not.toContain(en("admin.ai.keyMoves"));
  });

  it("promises the environment's key only where the server sends it", async () => {
    const hint = () => panel().querySelector("#aiApiKey-desc")?.textContent;
    const environment = en("admin.ai.keyFromEnvironment", { name: "OPENAI_API_KEY" });
    await open({ aiDefaultProvider: "openai", aiModel: "gpt-4.1", aiApiKey: "" });
    expect(hint()).toBe(environment);
    await type("aiBaseUrl", "https://ai.example/v1");
    expect(hint()).toBe(`${en("admin.ai.keyNotSent")} ${en("admin.ai.keyForAddress")}`);
    // A saved address of its own, its key being removed.
    await open({ aiDefaultProvider: "openai", aiModel: "gpt-4.1", aiBaseUrl: "https://ai.example/v1" });
    await press("admin.ai.keyRemove");
    expect(hint()).toBe(en("admin.ai.keyGoes"));
    // Another service, without an address of its own.
    await open();
    await pick("aiDefaultProvider", "openai");
    expect(hint()).toBe(`${en("admin.ai.keyMoves")} ${environment}`);
  });

  it("says that a key is gone after a restart when the server cannot store it encrypted", async () => {
    await open({}, { encryptsAtRest: false });
    expect(text()).toContain(en("admin.ai.keyUntilRestart"));
    await open({}, { encryptsAtRest: true });
    expect(text()).not.toContain(en("admin.ai.keyUntilRestart"));
  });
});

describe("what the AI may cost in a month", () => {
  const says = () => panel().querySelector('[data-testid="ai-usage"]')?.textContent ?? "";
  const errorOf = (name: string) => panel().querySelector(`#${name}-error`)?.textContent;

  it("states the month's calls and cost, against the limit when there is one", async () => {
    await open();
    expect(says()).toBe(en("admin.ai.usedWithoutPrice", { calls: "0" }));

    vi.mocked(getAiUsage).mockResolvedValue(usage({}, { calls: 1234, costUsd: 5.678 }));
    await open({ aiInputPriceUsd: 3.3, aiOutputPriceUsd: 16.5 });
    expect(says()).toBe(`${en("admin.ai.usedWithoutLimit", { calls: "1,234", cost: "$5.68" })} ${en("admin.ai.usedHow")}`);

    // A handful of calls is less than a cent, and says so.
    vi.mocked(getAiUsage).mockResolvedValue(
      usage(
        { budgetUsd: 70, earlier: [{ month: "2026-11", ...NO_CALL, calls: 41, costUsd: 1.5 }] },
        { calls: 1, costUsd: 0.0049 }
      )
    );
    await open({ aiMonthlyBudgetUsd: 70, aiInputPriceUsd: 3.3, aiOutputPriceUsd: 16.5 });
    expect(says()).toContain(en("admin.ai.usedWithLimit", { calls: "1", cost: "$0.0049", limit: "$70.00" }));
    expect(panel().querySelector("table")?.textContent).toContain("November 202641$1.50");
  });

  it("asks nobody once the limit is used up, says until when, and comes back with a higher limit", async () => {
    vi.mocked(getAiUsage).mockResolvedValue(usage({ budgetUsd: 1, spent: true }, { calls: 90, costUsd: 1.002 }));
    await open({ aiMonthlyBudgetUsd: 1, aiInputPriceUsd: 3.3, aiOutputPriceUsd: 16.5 });
    expect(testAiConnection).not.toHaveBeenCalled();
    expect(state()).toBe(en("admin.ai.statePaused"));
    expect(text()).toMatch(/starts again on Jan 1, 2027|starts again on Dec 31, 2026/);
    expect(text()).toContain(en("admin.ai.offMeans", { level: en("admin.riskSensitive") }));
    expect(button("admin.ai.askAgain")).toBeUndefined();
    expect(panel().querySelector(".wave-line")?.getAttribute("data-state")).toBe("flat");

    vi.mocked(getAiUsage).mockResolvedValue(usage({ budgetUsd: 20 }, { calls: 90, costUsd: 1.002 }));
    await type("aiMonthlyBudgetUsd", "20");
    await save();
    expect(sent().aiMonthlyBudgetUsd).toBe(20);
    expect(testAiConnection).toHaveBeenCalledTimes(1);
    expect(state()).toBe(en("admin.ai.stateAnswers"));
  });

  it("saves a limit only with the prices it is counted with", async () => {
    await open();
    await type("aiMonthlyBudgetUsd", "70");
    await save();
    expect(updateAdminSettings).not.toHaveBeenCalled();
    for (const name of ["aiInputPriceUsd", "aiOutputPriceUsd"]) {
      expect(field(name)?.getAttribute("aria-invalid"), name).toBe("true");
      expect(errorOf(name), name).toBe(en("admin.ai.priceNeeded"));
    }
    expect(document.activeElement).toBe(field("aiInputPriceUsd"));
    await type("aiInputPriceUsd", "3.3");
    await type("aiOutputPriceUsd", "16.5");
    await save();
    expect(sent()).toMatchObject({ aiMonthlyBudgetUsd: 70, aiInputPriceUsd: 3.3, aiOutputPriceUsd: 16.5 });
    // Without a limit nothing has to be priced.
    await type("aiMonthlyBudgetUsd", "0");
    await type("aiInputPriceUsd", "0");
    await save();
    expect(sent()).toMatchObject({ aiMonthlyBudgetUsd: 0, aiInputPriceUsd: 0 });
  });

  it("asks the AI all the same when the account cannot be read", async () => {
    vi.mocked(getAiUsage).mockRejectedValue(new ApiError(0, "INTERNAL"));
    await open();
    expect(says()).toBe("");
    expect(state()).toBe(en("admin.ai.stateAnswers"));
  });

  it("speaks every language without a leftover placeholder", () => {
    const values = { calls: "9", cost: "US$1", limit: "US$2", when: "1월 1일" };
    for (const locale of ["ko_KR", "en_US", "zh_CN"] as const) {
      for (const key of ["usedWithLimit", "usedWithoutLimit", "usedWithoutPrice", "usedHow", "budgetResets", "pausedMeans", "personHint"]) {
        expect(translate(locale, `admin.ai.${key}`, values), `${locale} ${key}`).not.toMatch(/\{\w+\}|^admin\./);
      }
    }
  });
});
