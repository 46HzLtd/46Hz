"use client";

import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { smallTextLinkClassName } from "@/components/ui/button";
import { listAdminAiModels } from "@/lib/api/endpoints";
import type { AiModelOption } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

const CUSTOM_MODEL = "__custom__";

export const PROVIDER_DEFAULT_MODELS: Record<string, string> = {
  gemini: "gemini-3.8-flash",
  openai: "gpt-4o-mini",
  bedrock: "anthropic.claude-sonnet-5"
};

/** The same as `curated_models_for` in hz-ai, which says why these. */
const CURATED_BY_PROVIDER: Record<string, ReadonlyArray<AiModelOption>> = {
  gemini: [
    { id: "gemini-3.8-flash", label: "Gemini 3.8 Flash", tier: "balanced", source: "curated" },
    { id: "gemini-3.5-flash-lite", label: "Gemini 3.5 Flash-Lite", tier: "fast", source: "curated" },
    { id: "gemini-4-argon", label: "Gemini 4 Argon", tier: "flagship", source: "curated" },
    { id: "gemini-3.1-flash-lite", label: "Gemini 3.1 Flash-Lite", tier: "fast", source: "curated" },
    { id: "gemma-4-31b-it", label: "Gemma 4 31B", tier: "fast", source: "curated" }
  ],
  bedrock: [
    { id: "anthropic.claude-sonnet-5", label: "Claude Sonnet 5", tier: "balanced", source: "curated" },
    { id: "anthropic.claude-opus-5-5", label: "Claude Opus 5.5", tier: "flagship", source: "curated" },
    { id: "apac.amazon.nova-lite-v1:0", label: "Amazon Nova Lite", tier: "fast", source: "curated" },
    { id: "apac.amazon.nova-pro-v1:0", label: "Amazon Nova Pro", tier: "balanced", source: "curated" },
    { id: "global.anthropic.claude-haiku-5-5", label: "Claude Haiku 5.5", tier: "fast", source: "curated" }
  ],
  openai: [
    { id: "gpt-4o-mini", label: "GPT-4o mini", tier: "fast", source: "curated" },
    { id: "gpt-4.1-mini", label: "GPT-4.1 mini", tier: "balanced", source: "curated" },
    { id: "gpt-4.1", label: "GPT-4.1", tier: "flagship", source: "curated" }
  ]
};

const TIER_LABEL_KEYS: Record<string, string> = {
  fast: "admin.settingsAiModelTierFast",
  balanced: "admin.settingsAiModelTierBalanced",
  flagship: "admin.settingsAiModelTierFlagship"
};

/** Where Amazon Bedrock processes a text beyond the chosen Region: the first part of the model's id says so. */
const PLACE_KEYS: Record<string, string> = {
  apac: "admin.ai.placeApac",
  global: "admin.ai.placeGlobal"
};

/** The name people know a model by, or its id. */
export function modelName(provider: string, id: string): string {
  return CURATED_BY_PROVIDER[provider]?.find((item) => item.id === id)?.label ?? id;
}

export interface AiModelSelectorProps {
  provider: string;
  value: string;
  apiKey?: string | null;
  baseUrl?: string | null;
  serverGeminiModels?: readonly string[];
  disabled?: boolean;
  minLength?: number;
  maxLength?: number;
  invalid?: boolean;
  /** The class of a text input of the form. */
  inputClassName: string;
  /** What else can be done with the chosen model, before the search for newer ones. */
  actions?: ReactNode;
  onChange: (modelId: string) => void;
  onBlur?: React.FocusEventHandler<HTMLInputElement>;
  onInput?: React.FormEventHandler<HTMLInputElement>;
}

/**
 * The model of any provider: the known ones right away, newer ones from the provider on request
 * (`POST /api/v1/admin/ai/models`), or an id typed by hand. The label is the caller's (`htmlFor="aiModelSelect"`).
 */
export function AiModelSelector({
  provider,
  value,
  apiKey,
  baseUrl,
  serverGeminiModels,
  disabled = false,
  minLength,
  maxLength,
  invalid = false,
  inputClassName,
  actions,
  onChange,
  onBlur,
  onInput
}: AiModelSelectorProps) {
  const { t } = useI18n();
  const [liveByProvider, setLiveByProvider] = useState<Record<string, AiModelOption[]>>({});
  const [fetching, setFetching] = useState(false);
  const [fetchStatus, setFetchStatus] = useState<{ provider: string; text: string } | null>(null);

  const curatedModels = useMemo<AiModelOption[]>(() => {
    const base = CURATED_BY_PROVIDER[provider] ?? CURATED_BY_PROVIDER.gemini;
    if (provider !== "gemini" || !serverGeminiModels?.length) return [...base];
    const merged = [...base];
    for (const id of serverGeminiModels) {
      if (!merged.some((item) => item.id === id)) {
        merged.push({ id, label: id, tier: "balanced", source: "curated" });
      }
    }
    return merged;
  }, [provider, serverGeminiModels]);

  const notCurated = (models: AiModelOption[]) => models.filter((item) => !curatedModels.some((curated) => curated.id === item.id));
  const liveModels = notCurated(liveByProvider[provider] ?? []);
  const allModels = [...curatedModels, ...liveModels];
  const isKnownModel = allModels.some((item) => item.id === value);
  const [customMode, setCustomMode] = useState(false);
  const typedHere = useRef<string | null>(null);

  // A known model from elsewhere (another service, a discarded change) goes back to the list. One that was just typed
  // stays in the field: `gpt-4.1` may be on its way to `gpt-4.1-nano`.
  useEffect(() => {
    if (value !== typedHere.current) setCustomMode(false);
  }, [provider, value]);

  const typed = customMode || !isKnownModel;
  const statusForProvider = fetchStatus?.provider === provider ? fetchStatus.text : null;

  function optionText(option: AiModelOption): string {
    const place = provider === "bedrock" ? PLACE_KEYS[option.id.split(".")[0]] : undefined;
    const notes = [option.tier ? TIER_LABEL_KEYS[option.tier] : undefined, place].filter((key) => key !== undefined).map((key) => t(key));
    return notes.length > 0 ? `${option.label} (${notes.join(", ")})` : option.label;
  }

  async function handleFetchLive() {
    if (disabled || fetching) return;
    setFetching(true);
    setFetchStatus(null);
    const say = (key: string, values?: Record<string, string>) => setFetchStatus({ provider, text: t(key, values) });
    try {
      const result = await listAdminAiModels({ provider, apiKey: apiKey ?? null, baseUrl: baseUrl ?? null });
      setLiveByProvider((previous) => ({ ...previous, [provider]: result.models }));
      const found = notCurated(result.models).length;
      if (result.liveFetched) {
        if (found > 0) say("admin.settingsAiModelFetchSuccess", { count: String(found) });
        else say("admin.ai.noNewModels");
      } else if (result.message === "UNCONFIGURED") say("admin.settingsAiModelFetchUnconfigured");
      else say("admin.settingsAiModelFetchFallback", { code: result.message });
    } catch {
      say("admin.settingsAiModelFetchFallback", { code: "NETWORK" });
    } finally {
      setFetching(false);
    }
  }

  const customPlaceholder =
    provider === "bedrock"
      ? t("admin.settingsAiBedrockModelPlaceholder")
      : provider === "openai"
        ? t("admin.settingsAiOpenAiModelPlaceholder")
        : t("admin.settingsAiCustomModelPlaceholder");

  return (
    <div className="space-y-2">
      <select
        id="aiModelSelect"
        disabled={disabled}
        value={typed ? CUSTOM_MODEL : value}
        onChange={(event) => {
          const next = event.target.value;
          if (next === CUSTOM_MODEL) {
            setCustomMode(true);
            return;
          }
          setCustomMode(false);
          onChange(next);
        }}
        className="hz-select text-base!"
      >
        <optgroup label={t("admin.settingsAiModelGroupCurated")}>
          {curatedModels.map((item) => (
            <option key={item.id} value={item.id}>
              {optionText(item)}
            </option>
          ))}
        </optgroup>
        {liveModels.length > 0 ? (
          <optgroup label={t("admin.settingsAiModelGroupLive")}>
            {liveModels.map((item) => (
              <option key={item.id} value={item.id}>
                {optionText(item)}
              </option>
            ))}
          </optgroup>
        ) : null}
        <option value={CUSTOM_MODEL}>{t("admin.settingsAiModelCustom")}</option>
      </select>

      {typed ? (
        <input
          id="aiModel"
          name="aiModel"
          type="text"
          required
          minLength={minLength}
          maxLength={maxLength}
          disabled={disabled}
          value={value}
          aria-label={t("admin.settingsAiModelLabel")}
          aria-invalid={invalid ? true : undefined}
          autoCorrect="off"
          autoCapitalize="none"
          spellCheck={false}
          placeholder={customPlaceholder}
          onChange={(event) => {
            typedHere.current = event.target.value;
            setCustomMode(true);
            onChange(event.target.value);
          }}
          onBlur={onBlur}
          onInput={onInput}
          className={cn(inputClassName, "font-mono", invalid && "user-invalid-fallback")}
        />
      ) : (
        <input type="hidden" name="aiModel" value={value} />
      )}

      <div className="flex flex-wrap items-center gap-x-5 gap-y-1">
        {actions}
        <button
          type="button"
          data-testid="ai-model-fetch-btn"
          onClick={() => void handleFetchLive()}
          disabled={disabled}
          aria-disabled={fetching || undefined}
          aria-busy={fetching}
          className={cn(smallTextLinkClassName, "text-foreground disabled:cursor-not-allowed disabled:opacity-60 aria-disabled:cursor-default aria-disabled:opacity-60")}
        >
          {fetching ? t("admin.settingsAiModelFetching") : t("admin.settingsAiModelFetchBtn")}
        </button>
        <p role="status" data-testid="ai-model-fetch-status" className="text-sm text-muted-foreground">
          {statusForProvider}
        </p>
      </div>
    </div>
  );
}
