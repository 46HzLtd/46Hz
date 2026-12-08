"use client";

import { useEffect, useMemo, useState } from "react";
import { Loader2, RefreshCw } from "lucide-react";
import { listAdminAiModels } from "@/lib/api/endpoints";
import type { AiModelOption, AiModelsListResult } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

const CUSTOM_MODEL = "__custom__";

export const PROVIDER_DEFAULT_MODELS: Record<string, string> = {
  gemini: "gemini-3.8-flash",
  openai: "gpt-4o-mini",
  bedrock: "amazon.nova-lite-v1:0"
};

const CURATED_BY_PROVIDER: Record<string, ReadonlyArray<AiModelOption>> = {
  gemini: [
    { id: "gemini-3.8-flash", label: "Gemini 3.8 Flash", tier: "balanced", source: "curated" },
    { id: "gemini-3.5-flash-lite", label: "Gemini 3.5 Flash-Lite", tier: "fast", source: "curated" },
    { id: "gemini-4-argon", label: "Gemini 4 Argon", tier: "flagship", source: "curated" },
    { id: "gemini-3.1-flash-lite", label: "Gemini 3.1 Flash-Lite", tier: "fast", source: "curated" },
    { id: "gemma-4-31b-it", label: "Gemma 4 31B", tier: "fast", source: "curated" }
  ],
  bedrock: [
    { id: "amazon.nova-lite-v1:0", label: "Amazon Nova Lite", tier: "balanced", source: "curated" },
    { id: "amazon.nova-micro-v1:0", label: "Amazon Nova Micro", tier: "fast", source: "curated" },
    { id: "amazon.nova-pro-v1:0", label: "Amazon Nova Pro", tier: "flagship", source: "curated" },
    { id: "apac.amazon.nova-lite-v1:0", label: "Amazon Nova Lite (APAC CRIS)", tier: "balanced", source: "curated" },
    { id: "apac.amazon.nova-pro-v1:0", label: "Amazon Nova Pro (APAC CRIS)", tier: "flagship", source: "curated" },
    { id: "apac.anthropic.claude-sonnet-4-20250514-v1:0", label: "Claude Sonnet 4 (APAC CRIS)", tier: "flagship", source: "curated" },
    { id: "apac.anthropic.claude-3-5-sonnet-20241022-v2:0", label: "Claude 3.5 Sonnet v2 (APAC CRIS)", tier: "balanced", source: "curated" },
    { id: "google.gemma-3-27b-it", label: "Gemma 3 27B (Bedrock)", tier: "fast", source: "curated" }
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
  flagship: "admin.settingsAiModelTierFlagship",
  live: "admin.settingsAiModelTierLive"
};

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
  onChange: (modelId: string) => void;
  onBlur?: React.FocusEventHandler<HTMLInputElement>;
  onInput?: React.FormEventHandler<HTMLInputElement>;
}

const INPUT_CLASS =
  "min-h-[44px] w-full rounded-xl border border-input bg-background/85 px-3.5 py-2.5 text-sm font-mono text-foreground transition-colors focus:border-accent focus:bg-surface disabled:cursor-not-allowed disabled:opacity-60";

/**
 * Unified model picker for Gemini, Amazon Bedrock and OpenAI-compatible providers.
 * Always shows provider-curated presets immediately, supports fetching the live
 * provider model catalog via `POST /api/v1/admin/ai/models`, and toggles cleanly
 * into custom model ID input without clunky browser `<datalist>` menus.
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
  onChange,
  onBlur,
  onInput
}: AiModelSelectorProps) {
  const { t } = useI18n();
  const [liveByProvider, setLiveByProvider] = useState<Record<string, AiModelOption[]>>({});
  const [fetching, setFetching] = useState(false);
  const [fetchStatus, setFetchStatus] = useState<{
    provider: string;
    tone: "good" | "muted" | "warning";
    text: string;
  } | null>(null);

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

  const liveModels = useMemo<AiModelOption[]>(() => {
    const fetched = liveByProvider[provider] ?? [];
    return fetched.filter((item) => !curatedModels.some((curated) => curated.id === item.id));
  }, [curatedModels, liveByProvider, provider]);

  const allModels = useMemo(() => [...curatedModels, ...liveModels], [curatedModels, liveModels]);
  const isKnownModel = allModels.some((item) => item.id === value);
  const [customMode, setCustomMode] = useState(!isKnownModel);

  // When switching providers or loading a saved preset, keep custom mode in sync with the known catalog.
  useEffect(() => {
    if (isKnownModel) setCustomMode(false);
    else if (value.trim().length > 0) setCustomMode(true);
  }, [provider, isKnownModel, value]);

  const activeOption = allModels.find((item) => item.id === value) ?? null;
  const selectValue = customMode || !isKnownModel ? CUSTOM_MODEL : value;
  const statusForProvider = fetchStatus?.provider === provider ? fetchStatus : null;

  function formatOptionText(option: AiModelOption): string {
    const tierKey = option.tier ? TIER_LABEL_KEYS[option.tier] : undefined;
    const tierLabel = tierKey ? t(tierKey) : null;
    const title = option.label === option.id ? option.id : `${option.label} (${option.id})`;
    return tierLabel ? `${title} · ${tierLabel}` : title;
  }

  async function handleFetchLive() {
    if (disabled || fetching) return;
    setFetching(true);
    setFetchStatus(null);
    try {
      const result: AiModelsListResult = await listAdminAiModels({
        provider,
        apiKey: apiKey ?? null,
        baseUrl: baseUrl ?? null
      });
      setLiveByProvider((previous) => ({ ...previous, [provider]: result.models }));
      if (result.liveFetched) {
        const liveCount = result.models.filter((item) => item.source === "live").length;
        setFetchStatus({
          provider,
          tone: "good",
          text: t("admin.settingsAiModelFetchSuccess", { count: String(liveCount || result.models.length) })
        });
      } else if (result.message === "UNCONFIGURED") {
        setFetchStatus({
          provider,
          tone: "muted",
          text: t("admin.settingsAiModelFetchUnconfigured")
        });
      } else {
        setFetchStatus({
          provider,
          tone: "warning",
          text: t("admin.settingsAiModelFetchFallback", { code: result.message })
        });
      }
    } catch {
      setFetchStatus({
        provider,
        tone: "warning",
        text: t("admin.settingsAiModelFetchFallback", { code: "NETWORK" })
      });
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
    <div className="flex flex-col gap-1.5">
      <label htmlFor="aiModelSelect" className="block text-xs font-semibold leading-snug text-foreground">
        {t("admin.settingsAiModelLabel")}
      </label>

      <div className="flex items-stretch gap-2">
        <select
          id="aiModelSelect"
          disabled={disabled}
          value={selectValue}
          onChange={(event) => {
            const next = event.target.value;
            if (next === CUSTOM_MODEL) {
              setCustomMode(true);
              return;
            }
            setCustomMode(false);
            onChange(next);
          }}
          className="hz-select flex-1 min-w-0"
        >
          <optgroup label={t("admin.settingsAiModelGroupCurated")}>
            {curatedModels.map((item) => (
              <option key={item.id} value={item.id}>
                {formatOptionText(item)}
              </option>
            ))}
          </optgroup>
          {liveModels.length > 0 ? (
            <optgroup label={t("admin.settingsAiModelGroupLive")}>
              {liveModels.map((item) => (
                <option key={item.id} value={item.id}>
                  {formatOptionText(item)}
                </option>
              ))}
            </optgroup>
          ) : null}
          <option value={CUSTOM_MODEL}>{t("admin.settingsAiModelCustom")}</option>
        </select>

        <button
          type="button"
          data-testid="ai-model-fetch-btn"
          onClick={() => void handleFetchLive()}
          disabled={disabled || fetching}
          aria-busy={fetching}
          className="inline-flex min-h-[44px] shrink-0 items-center gap-1.5 rounded-xl border border-border/80 bg-surface px-3 text-xs font-semibold text-foreground transition-colors hover:border-accent/40 hover:bg-muted/40 disabled:cursor-not-allowed disabled:opacity-50"
        >
          {fetching ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin text-accent" aria-hidden="true" />
          ) : (
            <RefreshCw className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
          )}
          <span className="hidden sm:inline">
            {fetching ? t("admin.settingsAiModelFetching") : t("admin.settingsAiModelFetchBtn")}
          </span>
        </button>
      </div>

      {customMode || !isKnownModel ? (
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
          onChange={(event) => onChange(event.target.value)}
          onBlur={onBlur}
          onInput={onInput}
          className={cn(INPUT_CLASS, invalid && "user-invalid-fallback")}
        />
      ) : (
        <>
          <input type="hidden" name="aiModel" value={value} />
          <p className="flex flex-wrap items-center gap-1.5 text-2xs text-muted-foreground">
            <span>{t("admin.settingsAiModelSelectedId")}:</span>
            <code className="rounded bg-muted/70 px-1.5 py-0.5 font-mono text-2xs text-foreground">{value}</code>
            {activeOption?.tier && TIER_LABEL_KEYS[activeOption.tier] ? (
              <span className="rounded-full bg-accent/12 px-2 py-0.5 font-semibold text-accent">
                {t(TIER_LABEL_KEYS[activeOption.tier])}
              </span>
            ) : null}
          </p>
        </>
      )}

      {provider === "bedrock" ? (
        <p className="text-2xs leading-relaxed text-muted-foreground">{t("admin.settingsAiModelBedrockHint")}</p>
      ) : null}

      <div role="status" aria-live="polite">
        {statusForProvider ? (
          <p
            data-testid="ai-model-fetch-status"
            className={cn(
              "text-2xs leading-relaxed",
              statusForProvider.tone === "good"
                ? "font-semibold text-emerald-700 dark:text-emerald-400"
                : statusForProvider.tone === "warning"
                  ? "font-semibold text-warning-text"
                  : "text-muted-foreground"
            )}
          >
            {statusForProvider.text}
          </p>
        ) : null}
      </div>
    </div>
  );
}
