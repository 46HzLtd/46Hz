"use client";

import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { ChevronDown, Eye, EyeOff } from "lucide-react";
import { AiModelSelector, PROVIDER_DEFAULT_MODELS, modelName } from "@/components/ai-model-selector";
import { buttonVariants, smallTextLinkClassName } from "@/components/ui/button";
import { WaveLine } from "@/components/ui/wave-line";
import { errorKey } from "@/lib/api/client";
import { testAiConnection } from "@/lib/api/endpoints";
import {
  type AdminSettingsResponse,
  type AiConnectionTestResult,
  AiRefusalValues,
  type AiTestConnectionRequest,
  type Bounds,
  type SystemSettings
} from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

/** `GET /admin/settings` shows a stored AI key as this mask; sending it back (or omitting the key) keeps the key. */
export const REDACTED_KEY = "********";

type FieldElement = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;

/** What the settings form lends to a part of it that lives in a file of its own. */
export interface SettingsFields {
  /** What the server runs with. */
  baseline: SystemSettings;
  /** What is being edited. */
  draft: SystemSettings;
  disabled: boolean;
  /** Changes values of the draft. */
  patch: (values: Partial<SystemSettings>) => void;
  bound: (name: keyof SystemSettings) => Bounds | undefined;
  /** `{min}` and `{max}` for copy that states a bound. */
  replacements: (name: keyof SystemSettings, step?: number) => Record<string, string>;
  isInvalid: (name: string) => boolean;
  /** Validates a field when it is left, and while it is marked invalid also when it changes. */
  events: (name: string) => {
    onBlur: (event: React.FocusEvent<FieldElement>) => void;
    onInput: (event: React.FormEvent<FieldElement>) => void;
    "aria-invalid": true | undefined;
  };
}

/** Probe body: the unsaved draft; `apiKey` only when typed (mask/blank ⇒ the stored or environment key), `baseUrl` as it stands (blank ⇒ the provider's own address, not the live one). */
export function buildTestConnectionPayload(draft: SystemSettings): AiTestConnectionRequest {
  const key = draft.aiApiKey.trim();
  return {
    provider: draft.aiDefaultProvider,
    apiKey: key && key !== REDACTED_KEY ? key : null,
    baseUrl: draft.aiBaseUrl.trim(),
    model: draft.aiModel,
    thinkingLevel: draft.aiThinkingLevel,
    storeInteractions: draft.aiStoreInteractions,
    maxTokens: draft.aiMaxTokens,
    timeoutMs: draft.aiTimeoutMs,
    systemPrompt: draft.aiSystemPrompt
  };
}

/** What a status says by itself. A 403 is not always the key: the account may be closed to the model. */
const STATUS_REASONS: Record<string, string> = {
  "401": "KEY_REFUSED",
  "403": "FORBIDDEN",
  "404": "NOT_FOUND",
  "429": "LIMIT_REACHED"
};

/** Why the AI did not answer: what the server read from its refusal (`reason`), else what the code tells (`TIMEOUT`, `HTTP_503`, …). */
export function silenceReason({ message, reason }: Pick<AiConnectionTestResult, "message" | "reason">): { key: string; values?: Record<string, string> } {
  const status = /^HTTP_(\d{3})$/.exec(message)?.[1];
  if (status) {
    const read = reason && AiRefusalValues.includes(reason) ? reason : undefined;
    return { key: `ai.testConnection.${read ?? STATUS_REASONS[status] ?? "HTTP"}`, values: { status } };
  }
  if (["UNCONFIGURED", "TIMEOUT", "NETWORK", "INVALID_RESPONSE"].includes(message)) return { key: `ai.testConnection.${message}` };
  return { key: "error.INTERNAL" };
}

type FlagKey = { [K in keyof SystemSettings]: SystemSettings[K] extends boolean ? K : never }[keyof SystemSettings];
type PromptKey = Extract<keyof SystemSettings, `aiPrompt${string}` | "aiSystemPrompt">;
type NumberKey = "aiTimeoutMs" | "aiMaxTokens" | "aiTemperature";

interface Task {
  flag: FlagKey;
  prompt: PromptKey;
  labelKey: string;
  descKey: string;
  /** What happens instead while it is off. */
  offKey: string;
}

/** What the AI may do, by the moment of a letter's way in which it does it. */
const MOMENTS: ReadonlyArray<{ whenKey: string; tasks: readonly Task[] }> = [
  {
    whenKey: "admin.ai.whenWriting",
    tasks: [
      { flag: "enableAiWritingSparks", prompt: "aiPromptWritingSparks", labelKey: "admin.settingsAiWritingSparksLabel", descKey: "admin.settingsAiPromptWritingSparksDesc", offKey: "admin.ai.sparksOff" }
    ]
  },
  {
    whenKey: "admin.ai.whenArriving",
    tasks: [
      { flag: "enableAiAnonymization", prompt: "aiPromptAnonymization", labelKey: "admin.settingsAiAnonymizationLabel", descKey: "admin.settingsAiPromptAnonymizationDesc", offKey: "admin.ai.maskingOff" },
      { flag: "enableAiRiskSafety", prompt: "aiPromptRiskSafety", labelKey: "admin.settingsAiRiskSafetyLabel", descKey: "admin.settingsAiPromptRiskSafetyDesc", offKey: "admin.ai.riskOff" }
    ]
  },
  {
    whenKey: "admin.ai.whenReplying",
    tasks: [
      { flag: "enableAiResonanceMatch", prompt: "aiPromptResonanceMatch", labelKey: "admin.settingsAiResonanceMatchLabel", descKey: "admin.settingsAiPromptResonanceMatchDesc", offKey: "admin.ai.matchOff" },
      { flag: "enableAiReplyCoach", prompt: "aiPromptReplyCoach", labelKey: "admin.settingsAiReplyCoachLabel", descKey: "admin.settingsAiPromptReplyCoachDesc", offKey: "admin.ai.coachOff" }
    ]
  },
  {
    whenKey: "admin.ai.whenReading",
    tasks: [
      { flag: "enableAiTranslation", prompt: "aiPromptTranslation", labelKey: "admin.settingsAiTranslationLabel", descKey: "admin.settingsAiPromptTranslationDesc", offKey: "admin.ai.translationOff" }
    ]
  }
];

const PROVIDERS: Record<string, { labelKey: string; hintKey?: string; keyVariable: string; keyLooksLike: string }> = {
  gemini: {
    labelKey: "admin.settingsAiProviderGemini",
    keyVariable: "GEMINI_API_KEY",
    keyLooksLike: "AIzaSy…"
  },
  openai: {
    labelKey: "admin.settingsAiProviderOpenAi",
    hintKey: "admin.settingsAiOpenAiHint",
    keyVariable: "OPENAI_API_KEY",
    keyLooksLike: "sk-…"
  },
  bedrock: {
    labelKey: "admin.settingsAiProviderBedrock",
    hintKey: "admin.settingsAiBedrockHint",
    keyVariable: "BEDROCK_API_KEY",
    keyLooksLike: "ABSK…"
  }
};

const THINKING_LABELS: Record<string, string> = {
  minimal: "admin.settingsAiThinkingMinimal",
  low: "admin.settingsAiThinkingLow",
  medium: "admin.settingsAiThinkingMedium",
  high: "admin.settingsAiThinkingHigh"
};

const INPUT =
  "w-full min-h-[48px] rounded-xl border border-input bg-surface px-3.5 py-2.5 text-base text-foreground transition-colors hover:border-accent/55 focus:border-accent disabled:cursor-not-allowed disabled:opacity-60 validated-field";
const HINT = "text-sm leading-relaxed text-muted-foreground";
/** A button that is busy keeps the focus: it is `aria-disabled`, and pressing it does nothing. */
const BUSY = "aria-disabled:cursor-default aria-disabled:opacity-60";
const QUIET_LINK = cn(smallTextLinkClassName, "text-foreground disabled:cursor-not-allowed disabled:opacity-60", BUSY);
/** The name of a thing in the margin, the thing itself beside it; on a phone below it. */
const MARGIN_GRID = "grid gap-x-10 gap-y-1.5 md:grid-cols-[9rem_minmax(0,1fr)]";

const sameAddress = (a: string, b: string) => a.trim().replace(/\/+$/, "") === b.trim().replace(/\/+$/, "");

/** `htmlFor`: the control the name belongs to, when there is one. */
function Row({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) {
  const Name = htmlFor ? "label" : "p";
  return (
    <div className={MARGIN_GRID}>
      <Name htmlFor={htmlFor} className="text-base text-foreground md:pt-3">
        {label}
      </Name>
      <div className="min-w-0 max-w-xl space-y-2">{children}</div>
    </div>
  );
}

type Probe = { kind: "asking" } | { kind: "told"; result: AiConnectionTestResult } | { kind: "failed"; error: unknown };
/** A model call test; without a key there is nothing to call with. */
type Call = Probe | { kind: "keyless" };

/** Asks the AI that letters really go to, whenever this part is on screen and what the server runs with has changed. */
function useLiveProbe(asks: boolean, baseline: SystemSettings) {
  const [probe, setProbe] = useState<Probe | null>(null);
  const [round, setRound] = useState(0);
  const askedFor = useRef<{ baseline: SystemSettings; round: number } | null>(null);

  useEffect(() => {
    if (!asks) return;
    if (askedFor.current?.baseline === baseline && askedFor.current.round === round) return;
    askedFor.current = { baseline, round };
    const controller = new AbortController();
    setProbe({ kind: "asking" });
    testAiConnection({}, { signal: controller.signal }).then(
      (result) => setProbe({ kind: "told", result }),
      (error: unknown) => {
        if (!controller.signal.aborted) setProbe({ kind: "failed", error });
      }
    );
    return () => {
      controller.abort();
      askedFor.current = null;
    };
  }, [asks, baseline, round]);

  return { probe, askAgain: () => setRound((value) => value + 1) };
}

/** The instructions of one task, folded. They come back to the original with one press. */
function Instructions({
  fields,
  name,
  original,
  labelledBy,
  describe
}: {
  fields: SettingsFields;
  name: PromptKey;
  original: string;
  labelledBy: string;
  describe?: string;
}) {
  const { t } = useI18n();
  const changed = fields.draft[name] !== original;
  return (
    <details className="group">
      <summary className="inline-flex min-h-[44px] cursor-pointer list-none items-center gap-1 text-sm text-muted-foreground hover:text-foreground [&::-webkit-details-marker]:hidden">
        <span>{t("admin.settingsAiEditFunctionPrompt")}</span>
        <ChevronDown className="h-4 w-4 transition-transform group-open:rotate-180" aria-hidden="true" />
      </summary>
      <div className="space-y-2 pb-2 pt-1">
        {describe ? <p className={HINT}>{describe}</p> : null}
        <textarea
          id={name}
          name={name}
          rows={6}
          lang="en"
          maxLength={fields.bound(name)?.max}
          disabled={fields.disabled}
          value={fields.draft[name]}
          aria-label={labelledBy}
          onChange={(event) => fields.patch({ [name]: event.target.value })}
          {...fields.events(name)}
          className={cn(INPUT, "max-h-[28rem] text-sm! leading-relaxed! [field-sizing:content]", fields.isInvalid(name) && "user-invalid-fallback")}
        />
        {changed ? (
          <p className="flex flex-wrap items-center gap-x-4">
            <span className={HINT}>{t("admin.ai.promptChanged")}</span>
            <button
              type="button"
              disabled={fields.disabled}
              onClick={() => {
                // The button goes away with the change it takes back: the text it was about is next.
                flushSync(() => fields.patch({ [name]: original }));
                document.getElementById(name)?.focus();
              }}
              className={QUIET_LINK}
            >
              {t("admin.settingsAiResetPrompt")}
            </button>
          </p>
        ) : null}
      </div>
    </details>
  );
}

/**
 * The AI part of the settings, in the order an operator asks: does it answer, what does it do for a letter, which one is
 * it. What is rarely changed stays folded. Everything edits the draft of the form; only the probes talk to the server.
 */
export function AdminAiSettings({
  fields,
  response,
  active
}: {
  fields: SettingsFields;
  response: AdminSettingsResponse;
  /** This part is on screen: the AI is asked then, never from another tab. */
  active: boolean;
}) {
  const { t, locale } = useI18n();
  const { baseline, draft, disabled, patch } = fields;
  const { options, factoryDefaults, aiEnvironment } = response;
  const live = baseline.enableAi;
  const { probe, askAgain } = useLiveProbe(active && live && !disabled, baseline);
  /** The model call tests, by the values each was made with. A save ends them: the same mask may stand for another key then. */
  const [tests, setTests] = useState<{ since: SystemSettings; calls: Record<string, Call> }>({ since: baseline, calls: {} });
  /** The settings whose stored key is being replaced: once others are saved, their key is the stored one. */
  const [replacedIn, setReplacedIn] = useState<SystemSettings | null>(null);
  const [showKey, setShowKey] = useState(false);
  const ids = useId();
  // The staff's name for that level, without the English in brackets behind it.
  const sensitive = t("admin.riskSensitive").replace(/\s*\(.*\)$/, "");

  const seconds = (ms: number) =>
    new Intl.NumberFormat(locale === "debug" ? "en" : locale.replace("_", "-"), { maximumFractionDigits: 1 }).format(Math.max(0.1, ms / 1000));
  const providerLabel = (id: string) => (PROVIDERS[id] ? t(PROVIDERS[id].labelKey) : id);
  const answer = (result: AiConnectionTestResult) =>
    t("admin.ai.answered", { model: modelName(result.provider, result.model), seconds: seconds(result.latencyMs) });
  const silence = (result: AiConnectionTestResult) => {
    const { key, values } = silenceReason(result);
    return t(key, values);
  };

  // ── Does it answer? ──
  const told = live && probe?.kind === "told" ? probe.result : null;
  const answers = told?.ok === true;
  const noKey = told?.message === "UNCONFIGURED";
  const asking = live && probe?.kind === "asking";
  const titleKey = !live
    ? "admin.ai.stateOff"
    : told === null
      ? "admin.ai.stateOn"
      : answers
        ? "admin.ai.stateAnswers"
        : noKey
          ? "admin.ai.stateNoKey"
          : "admin.ai.stateSilent";

  // ── Which AI is it? ──
  const provider = PROVIDERS[draft.aiDefaultProvider] ?? PROVIDERS.gemini;
  /** The service the server's environment has fixed, when this form names another one. */
  const usedInstead = aiEnvironment.provider && aiEnvironment.provider !== draft.aiDefaultProvider ? aiEnvironment.provider : null;
  const isGemini = draft.aiDefaultProvider === "gemini";
  const stored = baseline.aiApiKey === REDACTED_KEY;
  const keeps = draft.aiApiKey === REDACTED_KEY;
  const sameService = draft.aiDefaultProvider === baseline.aiDefaultProvider;
  const addressChanged = !sameAddress(draft.aiBaseUrl, baseline.aiBaseUrl);
  const moved = !sameService || addressChanged;
  const keyIsOpen = !stored || moved || !keeps || replacedIn === baseline;
  const typedKey = keeps ? "" : draft.aiApiKey;
  const hasAddress = draft.aiBaseUrl.trim() !== "";
  const removesKey = stored && !moved && !keeps && typedKey.trim() === "";
  const environmentKey = t("admin.ai.keyFromEnvironment", { name: provider.keyVariable });
  /** What becomes of the stored key, and what an empty field means; an environment key is only sent where the environment says. */
  const keyHint = () => {
    if (stored && keeps && !moved) return t("admin.ai.keyKeptIfEmpty");
    const fate = removesKey ? t("admin.ai.keyGoes") : stored ? t("admin.ai.keyMoves") : hasAddress && addressChanged ? t("admin.ai.keyNotSent") : null;
    const empty = !hasAddress ? environmentKey : removesKey ? null : t("admin.ai.keyForAddress");
    return [fate, empty].filter(Boolean).join(" ");
  };

  // ── Can this key and account call the model? ──
  const callId = JSON.stringify([
    draft.aiDefaultProvider,
    draft.aiBaseUrl.trim(),
    draft.aiApiKey,
    draft.aiModel,
    draft.aiThinkingLevel,
    draft.aiMaxTokens,
    draft.aiTimeoutMs
  ]);
  const call: Call | undefined = tests.since === baseline ? tests.calls[callId] : undefined;
  const callOk = call?.kind === "told" && call.result.ok;
  const callSays = () => {
    if (call?.kind === "keyless") return `${t("admin.ai.testCallNeedsKey")}${hasAddress ? "" : ` ${t("admin.ai.testCallEnvironmentKey")}`}`;
    if (call?.kind === "failed") return t(errorKey(call.error));
    if (call?.kind === "told") return call.result.ok ? answer(call.result) : silence(call.result);
    return null;
  };

  async function testCall() {
    if (call?.kind === "asking") return;
    const say = (next: Call) =>
      setTests(({ since, calls }) => ({ since: baseline, calls: { ...(since === baseline ? calls : {}), [callId]: next } }));
    // Without a key typed here the server may call with the stored one, which saving this draft removes.
    if (stored && typedKey.trim() === "" && (moved || removesKey)) return say({ kind: "keyless" });
    say({ kind: "asking" });
    try {
      const result = await testAiConnection(buildTestConnectionPayload(draft));
      say(result.message === "UNCONFIGURED" ? { kind: "keyless" } : { kind: "told", result });
    } catch (error) {
      say({ kind: "failed", error });
    }
  }

  /** Changes what stands in the key's place; the button that was pressed is gone then, so the focus goes on to `next`. */
  const changeKey = (change: () => void, next: string) => {
    flushSync(change);
    document.getElementById(next)?.focus();
  };
  const openKey = () =>
    changeKey(() => {
      setReplacedIn(baseline);
      setShowKey(false);
    }, "aiApiKey");

  function pickProvider(id: string) {
    setReplacedIn(null);
    // Not every service has a field for these: what cannot be seen any more is not changed either.
    const ownToAService = {
      aiTemperature: baseline.aiTemperature,
      aiThinkingLevel: baseline.aiThinkingLevel,
      aiStoreInteractions: baseline.aiStoreInteractions
    };
    if (id === baseline.aiDefaultProvider) {
      // Back to the service in use: its model, address and stored key come back with it.
      patch({ aiDefaultProvider: id, aiModel: baseline.aiModel, aiBaseUrl: baseline.aiBaseUrl, aiApiKey: baseline.aiApiKey, ...ownToAService });
      return;
    }
    patch({ aiDefaultProvider: id, aiModel: PROVIDER_DEFAULT_MODELS[id] ?? draft.aiModel, aiBaseUrl: "", aiApiKey: "", ...ownToAService });
  }

  const numberRow = (name: NumberKey, labelKey: string, hint: string, step = 1) => {
    const range = fields.bound(name);
    return (
      <Row label={t(labelKey, fields.replacements(name, step))} htmlFor={name}>
        <input
          id={name}
          name={name}
          type="number"
          required
          min={range?.min}
          max={range?.max}
          step={step}
          disabled={disabled}
          value={draft[name]}
          onChange={(event) => patch({ [name]: Number(event.target.value) || (range?.min ?? 0) })}
          aria-describedby={cn(`${name}-desc`, fields.isInvalid(name) && `${name}-error`)}
          {...fields.events(name)}
          className={cn(INPUT, "max-w-[12rem] tabular-nums", fields.isInvalid(name) && "user-invalid-fallback")}
        />
        {/* Right after the input: the stylesheet shows `.field-error-msg` only as the invalid field's next sibling. */}
        <p id={`${name}-error`} className="field-error-msg text-sm text-danger">
          {t("admin.settingsNumberRangeError", fields.replacements(name, step))}
        </p>
        <p id={`${name}-desc`} className={HINT}>
          {hint}
        </p>
      </Row>
    );
  };

  const address = (
    <Row label={t("admin.ai.addressLabel")} htmlFor="aiBaseUrl">
      <input
        id="aiBaseUrl"
        name="aiBaseUrl"
        type="url"
        autoCorrect="off"
        autoCapitalize="none"
        spellCheck={false}
        maxLength={fields.bound("aiBaseUrl")?.max}
        disabled={disabled}
        value={draft.aiBaseUrl}
        onChange={(event) => patch({ aiBaseUrl: event.target.value })}
        aria-describedby="aiBaseUrl-desc"
        {...fields.events("aiBaseUrl")}
        className={cn(INPUT, fields.isInvalid("aiBaseUrl") && "user-invalid-fallback")}
      />
      <p id="aiBaseUrl-desc" className={cn(HINT, "break-words")}>
        {t("admin.ai.addressHint", { url: aiEnvironment.baseUrls[draft.aiDefaultProvider] ?? "" })}
      </p>
      {/* Seen where the key stands far from here (folded, for Gemini), heard in either case. */}
      <p role="status" className={isGemini ? "text-sm leading-relaxed text-foreground" : "sr-only"}>
        {stored && addressChanged ? t("admin.ai.keyMoves") : null}
      </p>
    </Row>
  );

  return (
    <div className="space-y-12 text-base">
      <section aria-labelledby={`${ids}-state`}>
        <div className="flex flex-wrap items-start justify-between gap-x-8 gap-y-2">
          <div role="status" className="min-w-0 max-w-2xl flex-1 basis-72">
            <h2 id={`${ids}-state`} className="text-2xl font-bold leading-snug text-foreground">
              {t(titleKey)}
            </h2>
            {!live ? <p className="mt-1.5 leading-relaxed text-muted-foreground">{t("admin.ai.offMeans", { level: sensitive })}</p> : null}
            {asking ? <p className="mt-1.5 leading-relaxed text-muted-foreground">{t("admin.ai.asking")}</p> : null}
            {answers && told ? <p className="mt-1.5 leading-relaxed text-muted-foreground">{answer(told)}</p> : null}
            {told && !answers ? (
              <p className="mt-1.5 leading-relaxed text-foreground">
                {silence(told)} <span className="text-muted-foreground">{t("admin.ai.without", { level: sensitive })}</span>
              </p>
            ) : null}
            {live && probe?.kind === "failed" ? <p className="mt-1.5 leading-relaxed text-foreground">{t(errorKey(probe.error))}</p> : null}
            {draft.enableAi !== live ? (
              <p className="mt-1.5 font-bold text-warning-text">{t(draft.enableAi ? "admin.ai.turnsOn" : "admin.ai.turnsOff")}</p>
            ) : null}
          </div>
          <label htmlFor="enableAi" className="inline-flex min-h-[44px] cursor-pointer items-center gap-3 font-bold text-foreground">
            <input
              id="enableAi"
              name="enableAi"
              type="checkbox"
              disabled={disabled}
              checked={draft.enableAi}
              onChange={(event) => patch({ enableAi: event.target.checked })}
              className="h-[1.375rem] w-[1.375rem] shrink-0 accent-accent"
            />
            {t("admin.ai.use")}
          </label>
        </div>
        {live && !disabled ? (
          <div className="flex flex-wrap gap-x-6">
            {noKey && !usedInstead ? (
              <button type="button" onClick={openKey} className={cn(QUIET_LINK, "font-bold")}>
                {t("admin.ai.addKey")}
              </button>
            ) : null}
            <button type="button" onClick={() => (asking ? undefined : askAgain())} aria-disabled={asking || undefined} className={QUIET_LINK}>
              {t("admin.ai.askAgain")}
            </button>
          </div>
        ) : null}
        <WaveLine state={asking ? "travels" : answers ? "waves" : "flat"} className="mt-3" />
      </section>

      <section aria-labelledby={`${ids}-tasks`}>
        <h2 id={`${ids}-tasks`} className="text-xl font-bold text-foreground">
          {t("admin.ai.tasksTitle")}
        </h2>
        <p className="mt-1.5 max-w-2xl leading-relaxed text-muted-foreground">{t("admin.ai.tasksDesc")}</p>

        <ol className="mt-6">
          {MOMENTS.map(({ whenKey, tasks }) => (
            <li key={whenKey} className={cn(MARGIN_GRID, "border-t border-border/70 py-5")}>
              <p id={`${ids}-${whenKey}`} className="text-base text-muted-foreground md:pt-2.5">
                {t(whenKey)}
              </p>
              <div role="group" aria-labelledby={`${ids}-${whenKey}`} className="max-w-xl space-y-4">
                {tasks.map(({ flag, prompt, labelKey, descKey, offKey }) => (
                  <div key={flag}>
                    <label htmlFor={flag} className="flex min-h-[44px] cursor-pointer items-center gap-3 font-bold text-foreground">
                      <input
                        id={flag}
                        name={flag}
                        type="checkbox"
                        disabled={disabled || !draft.enableAi}
                        checked={draft[flag]}
                        onChange={(event) => patch({ [flag]: event.target.checked })}
                        aria-describedby={`${flag}-desc`}
                        className="h-[1.375rem] w-[1.375rem] shrink-0 accent-accent disabled:opacity-60"
                      />
                      {t(labelKey)}
                    </label>
                    <div className="-mt-1 pl-[2.125rem]">
                      <p id={`${flag}-desc`} className="leading-relaxed">
                        <span className="block text-foreground">{t(descKey)}</span>
                        <span className="block text-muted-foreground">{t(offKey, { level: sensitive })}</span>
                      </p>
                      <Instructions
                        fields={fields}
                        name={prompt}
                        original={factoryDefaults[prompt]}
                        labelledBy={t("admin.ai.promptFor", { task: t(labelKey) })}
                      />
                    </div>
                  </div>
                ))}
              </div>
            </li>
          ))}
          <li className={cn(MARGIN_GRID, "border-y border-border/70 py-5")}>
            <p className="text-base text-muted-foreground md:pt-2.5">{t("admin.settingsAiSystemPromptLabel")}</p>
            <div className="max-w-xl md:pl-[2.125rem]">
              <Instructions
                fields={fields}
                name="aiSystemPrompt"
                original={factoryDefaults.aiSystemPrompt}
                labelledBy={t("admin.settingsAiSystemPromptLabel")}
                describe={t("admin.settingsAiSystemPromptDesc")}
              />
            </div>
          </li>
        </ol>
      </section>

      <section aria-labelledby={`${ids}-which`} className="space-y-6">
        <h2 id={`${ids}-which`} className="text-xl font-bold text-foreground">
          {t("admin.settingsAiConnectionGroup")}
        </h2>

        <Row label={t("admin.settingsAiProviderLabel")} htmlFor="aiDefaultProvider">
          <select
            id="aiDefaultProvider"
            name="aiDefaultProvider"
            disabled={disabled}
            value={draft.aiDefaultProvider}
            onChange={(event) => pickProvider(event.target.value)}
            aria-describedby={provider.hintKey ? "aiDefaultProvider-desc" : undefined}
            {...fields.events("aiDefaultProvider")}
            className={cn("hz-select validated-field text-base!", fields.isInvalid("aiDefaultProvider") && "user-invalid-fallback")}
          >
            {(options.aiProviders.length > 0 ? options.aiProviders : ["gemini"]).map((value) => (
              <option key={value} value={value}>
                {providerLabel(value)}
              </option>
            ))}
          </select>
          {provider.hintKey ? (
            <p id="aiDefaultProvider-desc" className={HINT}>
              {t(provider.hintKey)}
            </p>
          ) : null}
          <p role="status" className="leading-relaxed text-foreground">
            {usedInstead ? t("admin.ai.environmentChose", { provider: providerLabel(usedInstead) }) : null}
          </p>
        </Row>

        {isGemini ? null : address}

        <Row label={t("admin.ai.keyLabel")} htmlFor={keyIsOpen ? "aiApiKey" : undefined}>
          {keyIsOpen ? (
            <>
              <div className="flex items-stretch gap-2">
                <input
                  id="aiApiKey"
                  name="aiApiKey"
                  type={showKey ? "text" : "password"}
                  autoComplete="off"
                  autoCorrect="off"
                  autoCapitalize="none"
                  spellCheck={false}
                  maxLength={fields.bound("aiApiKey")?.max}
                  disabled={disabled}
                  value={typedKey}
                  placeholder={provider.keyLooksLike}
                  onChange={(event) =>
                    // While the stored key is only being replaced, an emptied field keeps it: "Remove the key" is another button.
                    patch({ aiApiKey: event.target.value === "" && replacedIn === baseline && !moved ? REDACTED_KEY : event.target.value })
                  }
                  aria-describedby="aiApiKey-desc"
                  {...fields.events("aiApiKey")}
                  className={cn(INPUT, fields.isInvalid("aiApiKey") && "user-invalid-fallback")}
                />
                <button
                  type="button"
                  onClick={() => setShowKey((value) => !value)}
                  disabled={disabled}
                  aria-pressed={showKey}
                  aria-label={showKey ? t("admin.settingsAiHideKey") : t("admin.settingsAiShowKey")}
                  className="inline-flex min-w-[48px] shrink-0 items-center justify-center rounded-xl border border-input bg-surface text-muted-foreground transition-colors hover:border-accent/55 hover:text-foreground disabled:opacity-60"
                >
                  {showKey ? <EyeOff className="h-5 w-5" aria-hidden="true" /> : <Eye className="h-5 w-5" aria-hidden="true" />}
                </button>
              </div>
              <p id="aiApiKey-desc" className={HINT}>
                {keyHint()}
              </p>
              {stored && !moved ? (
                <button
                  type="button"
                  disabled={disabled}
                  onClick={() =>
                    changeKey(() => {
                      setReplacedIn(null);
                      patch({ aiApiKey: REDACTED_KEY });
                    }, `${ids}-replace`)
                  }
                  className={QUIET_LINK}
                >
                  {t("admin.ai.keyKeep")}
                </button>
              ) : null}
            </>
          ) : (
            <>
              <p className="text-foreground md:pt-3">{t("admin.settingsAiKeyStored")}</p>
              <div className="flex flex-wrap gap-x-6">
                <button type="button" id={`${ids}-replace`} disabled={disabled} onClick={openKey} className={QUIET_LINK}>
                  {t("admin.ai.keyReplace")}
                </button>
                <button type="button" disabled={disabled} onClick={() => changeKey(() => patch({ aiApiKey: "" }), "aiApiKey")} className={QUIET_LINK}>
                  {t("admin.ai.keyRemove")}
                </button>
              </div>
            </>
          )}
          {!response.encryptsAtRest && (typedKey.trim() !== "" || (stored && keeps && !moved)) ? (
            <p className={cn(HINT, "text-warning-text")}>{t("admin.ai.keyUntilRestart")}</p>
          ) : null}
        </Row>

        <Row label={t("admin.settingsAiModelLabel")} htmlFor="aiModelSelect">
          <AiModelSelector
            provider={draft.aiDefaultProvider}
            value={draft.aiModel}
            apiKey={typedKey || null}
            baseUrl={draft.aiBaseUrl.trim()}
            serverGeminiModels={options.geminiModels}
            disabled={disabled}
            minLength={fields.bound("aiModel")?.min}
            maxLength={fields.bound("aiModel")?.max}
            invalid={fields.isInvalid("aiModel")}
            inputClassName={INPUT}
            actions={
              disabled ? null : (
                <button
                  type="button"
                  onClick={() => void testCall()}
                  disabled={draft.aiModel.trim() === ""}
                  aria-disabled={call?.kind === "asking" || undefined}
                  aria-describedby={call ? undefined : `${ids}-call`}
                  className={cn(buttonVariants("secondary"), BUSY)}
                >
                  {t("admin.ai.testCall")}
                </button>
              )
            }
            onChange={(id) => patch({ aiModel: id })}
            onBlur={fields.events("aiModel").onBlur}
            onInput={fields.events("aiModel").onInput}
          />
          {call || disabled ? null : (
            <p id={`${ids}-call`} className={HINT}>
              {t("admin.ai.testCallHint")}
            </p>
          )}
          <div role="status" data-testid="ai-model-call" className="leading-relaxed text-foreground">
            {call?.kind === "asking" ? <p className="text-muted-foreground">{t("admin.ai.testCalling")}</p> : null}
            {call && call.kind !== "asking" ? (
              <p>
                <strong className={callOk ? "text-accent" : "text-danger"}>{t(callOk ? "admin.ai.testCallOk" : "admin.ai.testCallFailed")}</strong> {callSays()}
              </p>
            ) : null}
          </div>
        </Row>
      </section>

      <details className="group border-t border-border/70 pt-3">
        <summary className="flex min-h-[48px] cursor-pointer list-none items-center gap-2 text-xl font-bold text-foreground [&::-webkit-details-marker]:hidden">
          <span>{t("admin.settingsAiAdvancedSection")}</span>
          <ChevronDown className="h-5 w-5 transition-transform group-open:rotate-180" aria-hidden="true" />
        </summary>
        <div className="space-y-6 pt-4">
          {numberRow("aiTimeoutMs", "admin.settingsAiTimeoutLabel", t("admin.ai.timeoutHint", { seconds: seconds(draft.aiTimeoutMs) }), 500)}
          {numberRow("aiMaxTokens", "admin.settingsAiMaxTokensLabel", t("admin.ai.maxTokensHint"))}
          {/* Gemini takes no temperature, and the others neither a depth nor a wish about storing. */}
          {isGemini
            ? null
            : numberRow(
                "aiTemperature",
                "admin.settingsAiTemperatureLabel",
                [t("admin.ai.temperatureHint"), draft.aiDefaultProvider === "bedrock" ? t("admin.ai.temperatureUnused") : ""].join(" ").trim(),
                0.1
              )}
          {isGemini ? (
            <>
              <Row label={t("admin.settingsAiThinkingLevelLabel")} htmlFor="aiThinkingLevel">
                <select
                  id="aiThinkingLevel"
                  name="aiThinkingLevel"
                  disabled={disabled}
                  value={draft.aiThinkingLevel}
                  onChange={(event) => patch({ aiThinkingLevel: event.target.value })}
                  {...fields.events("aiThinkingLevel")}
                  className={cn("hz-select validated-field text-base!", fields.isInvalid("aiThinkingLevel") && "user-invalid-fallback")}
                >
                  {(options.thinkingLevels.length > 0 ? options.thinkingLevels : Object.keys(THINKING_LABELS)).map((value) => (
                    <option key={value} value={value}>
                      {THINKING_LABELS[value] ? t(THINKING_LABELS[value]) : value}
                    </option>
                  ))}
                </select>
              </Row>
              <div className={MARGIN_GRID}>
                <div className="max-w-xl md:col-start-2">
                  <label htmlFor="aiStoreInteractions" className="flex min-h-[44px] cursor-pointer items-center gap-3 font-bold text-foreground">
                    <input
                      id="aiStoreInteractions"
                      name="aiStoreInteractions"
                      type="checkbox"
                      disabled={disabled}
                      checked={draft.aiStoreInteractions}
                      onChange={(event) => patch({ aiStoreInteractions: event.target.checked })}
                      aria-describedby="aiStoreInteractions-desc"
                      className="h-[1.375rem] w-[1.375rem] shrink-0 accent-accent"
                    />
                    {t("admin.settingsAiStoreInteractionsLabel")}
                  </label>
                  <p id="aiStoreInteractions-desc" className={cn(HINT, "pl-[2.125rem]")}>
                    {t("admin.settingsAiStoreInteractionsDesc")}
                  </p>
                </div>
              </div>
              {address}
            </>
          ) : null}
        </div>
      </details>
    </div>
  );
}
