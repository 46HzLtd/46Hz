"use client";

import { useEffect, useMemo, useRef, useState, useTransition } from "react";
import Link from "next/link";
import {
  Activity,
  AlertCircle,
  ArrowRight,
  Bot,
  Check,
  CheckCircle2,
  ChevronDown,
  Copy,
  Database,
  Eye,
  EyeOff,
  FileCode2,
  Globe,
  Loader2,
  Mail,
  RotateCcw,
  Save,
  Scale,
  ShieldCheck,
  Sliders,
  Undo2,
  Waves
} from "lucide-react";
import { ExitIsoIcon } from "@/components/exit-sign-emblem";
import type { TactileIconName } from "@/components/ui/icon";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubTabPanel, SubTabs, type SubTab } from "@/components/ui/sub-tabs";
import { buttonVariants } from "@/components/ui/button";
import { ApiError, errorKey } from "@/lib/api/client";
import { resetAdminSettings, testAiConnection, updateAdminSettings } from "@/lib/api/endpoints";
import type {
  AdminSettingsResponse,
  AiConnectionTestResult,
  AiTestConnectionRequest,
  Bounds,
  EditableSystemSettings,
  SystemSettings
} from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

/** `GET /admin/settings` shows a stored AI key as this mask; sending it back (or omitting the key) keeps the key. */
export const REDACTED_KEY = "********";

type NumberKey = {
  [K in keyof SystemSettings]: SystemSettings[K] extends number ? K : never;
}[keyof SystemSettings];
type StringKey = {
  [K in keyof SystemSettings]: SystemSettings[K] extends string ? K : never;
}[keyof SystemSettings];
type BooleanKey = {
  [K in keyof SystemSettings]: SystemSettings[K] extends boolean ? K : never;
}[keyof SystemSettings];

/** A numeric setting; its `min`/`max` come from `GET /admin/settings` `bounds` (what `PUT` validates). */
interface NumberField {
  name: NumberKey;
  labelKey: string;
  step?: number;
  descKey?: string;
}

const RESONANCE_CAP_FIELDS: NumberField[] = [
  { name: "defaultMaxReplies", labelKey: "admin.settingsDefaultMaxRepliesLabel" },
  { name: "expandedMaxReplies", labelKey: "admin.settingsExpandedMaxRepliesLabel" },
  { name: "leaseDurationMinutes", labelKey: "admin.settingsLeaseDurationLabel" },
  { name: "claimMaxActivePerResponder", labelKey: "admin.settingsClaimActiveLimitLabel" }
];

const RESONANCE_DELIVERY_FIELDS: NumberField[] = [
  { name: "deliveryDelaySeconds", labelKey: "admin.settingsDeliveryDelayLabel", descKey: "admin.settingsDeliveryDelayDesc" },
  {
    name: "commentMaxPerUser",
    labelKey: "admin.settingsCommentMaxPerUserLabel",
    descKey: "admin.settingsCommentMaxPerUserDesc"
  }
];

const SECURITY_RATE_FIELDS: NumberField[] = [
  { name: "adminLoginMaxRequests", labelKey: "admin.settingsAdminLoginMaxLabel" },
  { name: "adminLoginWindowSeconds", labelKey: "admin.settingsAdminLoginWindowLabel" },
  { name: "writeLetterMaxRequests", labelKey: "admin.settingsWriteLetterMaxLabel" },
  { name: "writeLetterWindowSeconds", labelKey: "admin.settingsWriteLetterWindowLabel" },
  { name: "coachReplyMaxRequests", labelKey: "admin.settingsCoachReplyMaxLabel" },
  { name: "coachReplyWindowSeconds", labelKey: "admin.settingsCoachReplyWindowLabel" },
  { name: "claimMaxRequests", labelKey: "admin.settingsClaimMaxLabel" },
  { name: "claimWindowSeconds", labelKey: "admin.settingsClaimWindowLabel" },
  { name: "claimMaxPerClient", labelKey: "admin.settingsClaimMaxPerClientLabel", descKey: "admin.settingsClaimMaxPerClientDesc" },
  { name: "sseMaxStreamsPerIp", labelKey: "admin.settingsSseMaxStreamsPerIpLabel", descKey: "admin.settingsSseMaxStreamsPerIpDesc" }
];

const SECURITY_RETENTION_FIELDS: NumberField[] = [
  // Staff sign-in: how long newly issued or reset three-word passphrases remain valid until first sign-in.
  {
    name: "staffEnrollmentDays",
    labelKey: "admin.settingsStaffEnrollmentDaysLabel",
    descKey: "admin.settingsStaffEnrollmentDaysDesc"
  },
  {
    name: "originRetentionMonths",
    labelKey: "admin.settingsOriginRetentionMonthsLabel",
    descKey: "admin.settingsOriginRetentionMonthsDesc"
  },
  {
    name: "troublingRetentionMonths",
    labelKey: "admin.settingsTroublingRetentionMonthsLabel",
    descKey: "admin.settingsTroublingRetentionMonthsDesc"
  },
  {
    name: "staffAccessLogRetentionMonths",
    labelKey: "admin.settingsStaffAccessLogRetentionMonthsLabel",
    descKey: "admin.settingsStaffAccessLogRetentionMonthsDesc"
  },
  // Letters of a letterbox left without any device session, and database backup copies (the policy states both).
  {
    name: "expiredMailboxLetterDays",
    labelKey: "admin.settingsExpiredMailboxLetterDaysLabel",
    descKey: "admin.settingsExpiredMailboxLetterDaysDesc"
  },
  {
    name: "backupRetentionDays",
    labelKey: "admin.settingsBackupRetentionDaysLabel",
    descKey: "admin.settingsBackupRetentionDaysDesc"
  }
];

const SECURITY_COMPLIANCE_FIELDS: NumberField[] = [
  // Requests from authorities (P9): how long a preservation request holds, its one extension, and the default notice
  // date of an emergency provision (the representative sets the date on each provision).
  {
    name: "preservationHoldDays",
    labelKey: "admin.settingsPreservationHoldDaysLabel",
    descKey: "admin.settingsPreservationHoldDaysDesc"
  },
  {
    name: "preservationExtensionDays",
    labelKey: "admin.settingsPreservationExtensionDaysLabel",
    descKey: "admin.settingsPreservationExtensionDaysDesc"
  },
  {
    name: "disclosureNoticeDelayDays",
    labelKey: "admin.settingsDisclosureNoticeDelayDaysLabel",
    descKey: "admin.settingsDisclosureNoticeDelayDaysDesc"
  }
];

/** Sub-tabs of `/admin/settings` (`?tab=`, omitted for `general`). */
export const SETTINGS_TABS = ["general", "letters", "ai", "security", "privacy", "preview"] as const;
export type SettingsTab = (typeof SETTINGS_TABS)[number];

/** Parses `?tab=` (unknown or missing values land on `general`). */
export function settingsTabParam(raw: string | null | undefined): SettingsTab {
  return raw && (SETTINGS_TABS as readonly string[]).includes(raw) ? (raw as SettingsTab) : "general";
}

const SETTINGS_TAB_META: Record<SettingsTab, { labelKey: string; icon: TactileIconName }> = {
  general: { labelKey: "admin.settingsTabGeneral", icon: "waves" },
  letters: { labelKey: "admin.settingsTabLetters", icon: "mail" },
  ai: { labelKey: "admin.settingsTabAi", icon: "bot" },
  security: { labelKey: "admin.settingsTabSecurity", icon: "shield-check" },
  privacy: { labelKey: "admin.settingsTabPrivacy", icon: "scale" },
  preview: { labelKey: "admin.settingsTabPreview", icon: "file-code" }
};

const FIELD_TABS: Record<keyof SystemSettings, SettingsTab> = {
  brandName: "general",
  brandReading: "general",
  brandVersion: "general",
  brandTitle: "general",
  brandTagline: "general",
  defaultLocale: "general",
  defaultTheme: "general",
  cookieMaxAgeDays: "general",
  migrationCodePrefix: "general",
  enableChinaSupportInfo: "general",
  defaultMaxReplies: "letters",
  expandedMaxReplies: "letters",
  leaseDurationMinutes: "letters",
  claimMaxActivePerResponder: "letters",
  deliveryDelaySeconds: "letters",
  commentMaxPerUser: "letters",
  enableAi: "ai",
  enableAiRiskSafety: "ai",
  enableAiAnonymization: "ai",
  enableAiReplyCoach: "ai",
  enableAiWritingSparks: "ai",
  enableAiResonanceMatch: "ai",
  aiDefaultProvider: "ai",
  aiModel: "ai",
  aiThinkingLevel: "ai",
  aiStoreInteractions: "ai",
  aiTemperature: "ai",
  aiMaxTokens: "ai",
  aiTimeoutMs: "ai",
  aiApiKey: "ai",
  aiBaseUrl: "ai",
  aiSystemPrompt: "ai",
  aiPromptRiskSafety: "ai",
  aiPromptAnonymization: "ai",
  aiPromptReplyCoach: "ai",
  aiPromptWritingSparks: "ai",
  aiPromptResonanceMatch: "ai",
  adminLoginMaxRequests: "security",
  adminLoginWindowSeconds: "security",
  writeLetterMaxRequests: "security",
  writeLetterWindowSeconds: "security",
  coachReplyMaxRequests: "security",
  coachReplyWindowSeconds: "security",
  claimMaxRequests: "security",
  claimWindowSeconds: "security",
  claimMaxPerClient: "security",
  sseMaxStreamsPerIp: "security",
  staffEnrollmentDays: "security",
  originRetentionMonths: "security",
  troublingRetentionMonths: "security",
  staffAccessLogRetentionMonths: "security",
  expiredMailboxLetterDays: "security",
  backupRetentionDays: "security",
  preservationHoldDays: "security",
  preservationExtensionDays: "security",
  disclosureNoticeDelayDays: "security",
  retentionAppealContact: "security",
  legalBasis: "security",
  dataMinimizationNotice: "security",
  privacyOperatorName: "privacy",
  privacyOfficerName: "privacy",
  privacyContact: "privacy",
  privacyAiProcessorName: "privacy",
  privacyAiProcessingRegion: "privacy",
  privacyAiProcessingCountry: "privacy",
  privacyPolicyEffectiveDate: "privacy"
};

/** Owning sub-tab for a settings field name, or `null` when unknown. */
export function fieldTab(name: string): SettingsTab | null {
  return Object.prototype.hasOwnProperty.call(FIELD_TABS, name) ? FIELD_TABS[name as keyof SystemSettings] : null;
}

const SETTINGS_TAB_PREFIX = "settings";

function writeSettingsTabParam(tab: SettingsTab): void {
  if (typeof window === "undefined") return;
  const params = new URLSearchParams(window.location.search);
  if (tab === "general") params.delete("tab");
  else params.set("tab", tab);
  const query = params.toString();
  window.history.replaceState(null, "", `${window.location.pathname}${query ? `?${query}` : ""}${window.location.hash}`);
}

/**
 * Whether a control's validity blocks saving. `step` only paces the number spinners while `PUT` checks the bounds, so a
 * value the server accepts between two steps (temperature 0.75, timeout 1200 ms) must not block the form.
 */
export function blocksSave(validity: ValidityState): boolean {
  return (
    validity.valueMissing ||
    validity.typeMismatch ||
    validity.patternMismatch ||
    validity.tooLong ||
    validity.tooShort ||
    validity.rangeUnderflow ||
    validity.rangeOverflow ||
    validity.badInput ||
    validity.customError
  );
}

/** `{min}`/`{max}` replacements for copy that states a bound (one decimal when the input steps below 1). */
export function boundReplacements(bounds: Bounds | undefined, step = 1): Record<string, string> {
  if (!bounds) return {};
  const digits = step < 1 ? 1 : 0;
  return { min: bounds.min.toFixed(digits), max: bounds.max.toFixed(digits) };
}

/**
 * `{<setting>}` replacements (`{leaseDurationMinutes}`, …) for copy that states a factory default, plus
 * `{deliveryDelayMinutes}` (one decimal when not whole): the copy takes every such number from `factoryDefaults`.
 */
export function factoryReplacements(defaults: SystemSettings): Record<string, string> {
  const values: Record<string, string> = {};
  for (const [key, value] of Object.entries(defaults)) {
    if (typeof value === "number") values[key] = String(value);
  }
  const minutes = defaults.deliveryDelaySeconds / 60;
  values.deliveryDelayMinutes = Number.isInteger(minutes) ? String(minutes) : minutes.toFixed(1);
  return values;
}

const AI_FUNCTIONS: ReadonlyArray<{ flag: BooleanKey; prompt: StringKey; labelKey: string; descKey: string }> = [
  { flag: "enableAiRiskSafety", prompt: "aiPromptRiskSafety", labelKey: "admin.settingsAiRiskSafetyLabel", descKey: "admin.settingsAiPromptRiskSafetyDesc" },
  { flag: "enableAiAnonymization", prompt: "aiPromptAnonymization", labelKey: "admin.settingsAiAnonymizationLabel", descKey: "admin.settingsAiPromptAnonymizationDesc" },
  { flag: "enableAiReplyCoach", prompt: "aiPromptReplyCoach", labelKey: "admin.settingsAiReplyCoachLabel", descKey: "admin.settingsAiPromptReplyCoachDesc" },
  { flag: "enableAiWritingSparks", prompt: "aiPromptWritingSparks", labelKey: "admin.settingsAiWritingSparksLabel", descKey: "admin.settingsAiPromptWritingSparksDesc" },
  { flag: "enableAiResonanceMatch", prompt: "aiPromptResonanceMatch", labelKey: "admin.settingsAiResonanceMatchLabel", descKey: "admin.settingsAiPromptResonanceMatchDesc" }
];

const MODEL_LABELS: Record<string, string> = {
  "gemini-3.8-flash": "admin.settingsAiModelFlash",
  "gemini-3.5-flash-lite": "admin.settingsAiModelFlashLite",
  "gemini-4-argon": "admin.settingsAiModelArgon",
  "gemini-3.1-flash-lite": "admin.settingsAiModelFlashLite31",
  "gemma-4-31b-it": "admin.settingsAiModelGemma"
};

const THINKING_LABELS: Record<string, string> = {
  minimal: "admin.settingsAiThinkingMinimal",
  low: "admin.settingsAiThinkingLow",
  medium: "admin.settingsAiThinkingMedium",
  high: "admin.settingsAiThinkingHigh"
};

const LOCALE_LABELS: Record<string, string> = { ko_KR: "common.langKo", en_US: "common.langEn", zh_CN: "common.langZh" };
const THEME_LABELS: Record<string, string> = { system: "theme.system", light: "theme.light", dark: "theme.dark" };
const PROVIDER_LABELS: Record<string, string> = {
  gemini: "admin.settingsAiProviderGemini",
  openai: "admin.settingsAiProviderOpenAi",
  bedrock: "admin.settingsAiProviderBedrock"
};
const CUSTOM_MODEL = "custom";

const PROVIDER_DEFAULT_MODELS: Record<string, string> = {
  gemini: "gemini-3.8-flash",
  openai: "gpt-4o-mini",
  bedrock: "amazon.nova-lite-v1:0"
};

const BEDROCK_MODEL_SUGGESTIONS = [
  "amazon.nova-lite-v1:0",
  "amazon.nova-micro-v1:0",
  "amazon.nova-pro-v1:0",
  "google.gemma-3-27b-it",
  "apac.anthropic.claude-sonnet-4-20250514-v1:0"
] as const;

const OPENAI_MODEL_SUGGESTIONS = ["gpt-4o-mini", "gpt-4.1-mini"] as const;

/**
 * `privacyAiProcessingRegion`: the values `PUT /admin/settings` accepts (hz-core `SUPPORTED_PRIVACY_AI_REGIONS`; empty
 * = not published) and their labels. The public policy states the region from it, never from fixed copy.
 */
export const PRIVACY_AI_REGIONS: ReadonlyArray<{ value: string; labelKey: string }> = [
  { value: "", labelKey: "admin.settingsPrivacyAiRegionUnset" },
  { value: "domestic", labelKey: "admin.settingsPrivacyAiRegionDomestic" },
  { value: "overseas", labelKey: "admin.settingsPrivacyAiRegionOverseas" }
];

/** `privacyPolicyEffectiveDate`: `YYYY-MM-DD` or blank (a pattern does not apply to an empty field); the server also checks the date exists. */
export const POLICY_DATE_PATTERN = "\\d{4}-\\d{2}-\\d{2}";

/** The company facts the public privacy policy (`/privacy`) states, in the order of the `[privacy]` table. */
const PRIVACY_FACT_KEYS: Array<keyof SystemSettings> = [
  "privacyOperatorName",
  "privacyOfficerName",
  "privacyContact",
  "privacyAiProcessorName",
  "privacyAiProcessingRegion",
  "privacyAiProcessingCountry",
  "privacyPolicyEffectiveDate"
];

/** PUT body: the whole draft; the AI key only when it was actually changed (never the redaction mask). */
export function buildSettingsPayload(draft: SystemSettings): EditableSystemSettings {
  const { aiApiKey, ...rest } = draft;
  return aiApiKey === REDACTED_KEY ? rest : { ...rest, aiApiKey };
}

/** Probe body: the unsaved draft; `apiKey` only when typed (mask/blank ⇒ the stored or environment key). */
export function buildTestConnectionPayload(draft: SystemSettings): AiTestConnectionRequest {
  const key = draft.aiApiKey.trim();
  return {
    provider: draft.aiDefaultProvider,
    apiKey: key && key !== REDACTED_KEY ? key : null,
    baseUrl: draft.aiBaseUrl.trim() || null,
    model: draft.aiModel,
    thinkingLevel: draft.aiThinkingLevel,
    storeInteractions: draft.aiStoreInteractions,
    maxTokens: draft.aiMaxTokens,
    timeoutMs: draft.aiTimeoutMs,
    systemPrompt: draft.aiSystemPrompt
  };
}

/** Locale key for a probe status code (`OK`, `UNCONFIGURED`, `TIMEOUT`, `HTTP_401`, `NETWORK`, `INVALID_RESPONSE`). */
export function aiTestMessage(code: string): { key: string; values?: Record<string, string> } {
  const http = /^HTTP_(\d{3})$/.exec(code);
  if (http) return { key: "ai.testConnection.HTTP", values: { status: http[1] } };
  if (["OK", "UNCONFIGURED", "TIMEOUT", "NETWORK", "INVALID_RESPONSE"].includes(code)) {
    return { key: `ai.testConnection.${code}` };
  }
  return { key: "error.INTERNAL" };
}

const toml = (value: string | number | boolean) => (typeof value === "string" ? JSON.stringify(value) : String(value));
const snake = (key: string) => key.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);

/**
 * The key a setting has inside its table: `[privacy]` and `[staff]` drop their prefix (`privacyOperatorName` →
 * `operator_name`, `staffEnrollmentDays` → `enrollment_days`).
 */
function tomlKey(section: string, key: string): string {
  if ((section === "privacy" || section === "staff") && key.startsWith(section) && key.length > section.length) {
    const rest = key.slice(section.length);
    return snake(rest.charAt(0).toLowerCase() + rest.slice(1));
  }
  return snake(key);
}

/** `settings.toml`-style preview of the draft; the AI key is always masked. */
export function settingsPreview(draft: SystemSettings): string {
  const sections: Array<[string, Array<keyof SystemSettings>]> = [
    ["brand", ["brandName", "brandReading", "brandVersion", "brandTitle", "brandTagline"]],
    ["resonance", ["defaultMaxReplies", "expandedMaxReplies", "deliveryDelaySeconds"]],
    ["comments", ["commentMaxPerUser"]],
    [
      "claiming",
      ["leaseDurationMinutes", "claimMaxActivePerResponder", "claimMaxRequests", "claimWindowSeconds", "claimMaxPerClient"]
    ],
    ["streaming", ["sseMaxStreamsPerIp"]],
    ["i18n", ["defaultLocale", "defaultTheme", "cookieMaxAgeDays", "migrationCodePrefix", "enableChinaSupportInfo"]],
    [
      "security",
      [
        "adminLoginMaxRequests",
        "adminLoginWindowSeconds",
        "writeLetterMaxRequests",
        "writeLetterWindowSeconds",
        "coachReplyMaxRequests",
        "coachReplyWindowSeconds"
      ]
    ],
    ["staff", ["staffEnrollmentDays"]],
    [
      "compliance",
      [
        "originRetentionMonths",
        "troublingRetentionMonths",
        "staffAccessLogRetentionMonths",
        "expiredMailboxLetterDays",
        "backupRetentionDays",
        "preservationHoldDays",
        "preservationExtensionDays",
        "disclosureNoticeDelayDays",
        "retentionAppealContact",
        "legalBasis",
        "dataMinimizationNotice"
      ]
    ],
    ["privacy", PRIVACY_FACT_KEYS],
    [
      "ai",
      [
        "enableAi",
        "enableAiRiskSafety",
        "enableAiAnonymization",
        "enableAiReplyCoach",
        "enableAiWritingSparks",
        "enableAiResonanceMatch",
        "aiDefaultProvider",
        "aiModel",
        "aiThinkingLevel",
        "aiStoreInteractions",
        "aiTemperature",
        "aiMaxTokens",
        "aiTimeoutMs",
        "aiBaseUrl",
        "aiApiKey"
      ]
    ]
  ];
  return sections
    .map(([name, keys]) => {
      const lines = keys.map((key) => {
        const value = key === "aiApiKey" ? (draft.aiApiKey ? REDACTED_KEY : "") : draft[key];
        return `${tomlKey(name, key)} = ${toml(value)}`;
      });
      return `[${name}]\n${lines.join("\n")}`;
    })
    .join("\n\n");
}

const INPUT =
  "w-full min-h-[44px] rounded-xl border border-input bg-background/85 px-3.5 py-2.5 text-sm text-foreground transition-colors hover:border-accent/55 hover:bg-surface focus:border-accent focus:bg-surface disabled:cursor-not-allowed disabled:opacity-60 validated-field";

const SELECT = "hz-select validated-field";

const LEGEND = "text-xs font-bold tracking-wide text-muted-foreground";

type FieldElement = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;

function SectionHeader({
  icon: Icon,
  title,
  desc,
  action
}: {
  icon: typeof Waves;
  title: string;
  desc: string;
  action?: React.ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-start justify-between gap-3 border-b border-border/60 pb-4">
      <div className="flex items-start gap-3 min-w-0">
        <div className="grid h-10 w-10 shrink-0 place-items-center rounded-xl bg-accent/10 text-accent">
          <Icon className="h-5 w-5" aria-hidden="true" />
        </div>
        <div className="min-w-0">
          <h2 className="text-base font-bold text-foreground">{title}</h2>
          <p className="mt-0.5 text-xs leading-relaxed text-muted-foreground">{desc}</p>
        </div>
      </div>
      {action ? <div className="shrink-0">{action}</div> : null}
    </div>
  );
}

/**
 * Settings studio (§5.3). Edits a full draft of the live settings and saves it as JSON (`PUT /admin/settings`); 422
 * `fields[]` mark the matching inputs `aria-invalid`. Read-only (every control disabled) unless `canEdit`.
 */
export function AdminSettingsForm({
  initial,
  canEdit,
  initialTab = "general",
  onTabChange,
  onSaved,
  onReset,
  onValidationError
}: {
  initial: AdminSettingsResponse;
  canEdit: boolean;
  initialTab?: SettingsTab;
  onTabChange?: (tab: SettingsTab) => void;
  onSaved: (settings: SystemSettings) => void;
  onReset: (settings: SystemSettings) => void;
  onValidationError: (tab?: SettingsTab) => void;
}) {
  const { t } = useI18n();
  const { config } = useConfig();
  const [baseline, setBaseline] = useState<SystemSettings>(initial.settings);
  const [draft, setDraft] = useState<SystemSettings>(initial.settings);
  const [activeTab, setActiveTab] = useState<SettingsTab>(initialTab);
  const [copiedPreview, setCopiedPreview] = useState(false);
  // `{brand}` in the descriptions below: the name being typed, or the live one while that field is empty.
  const brand = { brand: draft.brandName.trim() || config.brand.name };
  const options = initial.options;
  /** What `PUT` validates for `name`: the value range of a number, the trimmed length of a text. */
  const bound = (name: keyof SystemSettings): Bounds | undefined => initial.bounds?.[name];
  const models = options.geminiModels.length > 0 ? options.geminiModels : Object.keys(MODEL_LABELS);
  const [customModel, setCustomModel] = useState(!models.includes(initial.settings.aiModel));
  const [showApiKey, setShowApiKey] = useState(false);
  const [testingAi, setTestingAi] = useState(false);
  const [aiTest, setAiTest] = useState<AiConnectionTestResult | null>(null);
  const [aiTestError, setAiTestError] = useState<unknown>(null);
  const [invalid, setInvalid] = useState<ReadonlySet<string>>(new Set());
  const [submitError, setSubmitError] = useState<unknown>(null);
  const [saving, setSaving] = useState(false);
  const [isResetting, startReset] = useTransition();
  const formRef = useRef<HTMLFormElement>(null);
  const pendingFocusRef = useRef<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);
  const preview = useMemo(() => settingsPreview(draft), [draft]);
  const factory = useMemo(() => factoryReplacements(initial.factoryDefaults), [initial.factoryDefaults]);
  const disabled = !canEdit;

  const dirtyFields = useMemo(() => {
    const changed = new Set<keyof SystemSettings>();
    for (const key of Object.keys(FIELD_TABS) as Array<keyof SystemSettings>) {
      if (draft[key] !== baseline[key]) changed.add(key);
    }
    return changed;
  }, [draft, baseline]);

  const tabList: SubTab[] = useMemo(() => {
    return SETTINGS_TABS.map((id) => {
      const meta = SETTINGS_TAB_META[id];
      const base: SubTab = { id, label: t(meta.labelKey), icon: meta.icon };
      let errorCount = 0;
      for (const name of invalid) {
        if (fieldTab(name) === id) errorCount++;
      }
      if (errorCount > 0) {
        const count = String(errorCount);
        return { ...base, badge: count, badgeLabel: t("admin.settingsTabErrorsLabel", { count }), badgeTone: "danger" };
      }
      let changeCount = 0;
      for (const key of dirtyFields) {
        if (FIELD_TABS[key] === id) changeCount++;
      }
      if (changeCount > 0) {
        const count = String(changeCount);
        return { ...base, badge: count, badgeLabel: t("admin.settingsTabChangesLabel", { count }), badgeTone: "warning" };
      }
      return base;
    });
  }, [dirtyFields, invalid, t]);

  useEffect(() => {
    setActiveTab(initialTab);
  }, [initialTab]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
    };
  }, []);

  const selectTab = (next: SettingsTab) => {
    setActiveTab(next);
    onTabChange?.(next);
    writeSettingsTabParam(next);
  };

  const set = <K extends keyof SystemSettings>(key: K, value: SystemSettings[K]) =>
    setDraft((previous) => ({ ...previous, [key]: value }));

  const markInvalid = (name: string, isInvalid: boolean) =>
    setInvalid((previous) => {
      if (previous.has(name) === isInvalid) return previous;
      const next = new Set(previous);
      if (isInvalid) next.add(name);
      else next.delete(name);
      return next;
    });

  // Required-field feedback bridge: blur validates, input re-validates only fields already marked invalid.
  const fieldEvents = (name: string, kind: "input" | "select" = "input") => ({
    onBlur: (event: React.FocusEvent<FieldElement>) => markInvalid(name, blocksSave(event.currentTarget.validity)),
    onInput: (event: React.FormEvent<FieldElement>) => {
      if (invalid.has(name)) markInvalid(name, blocksSave(event.currentTarget.validity));
    },
    "aria-invalid": invalid.has(name) ? true : undefined,
    className: cn(kind === "select" ? SELECT : INPUT, invalid.has(name) && "user-invalid-fallback")
  });

  const focusField = (name: string) => {
    const element = formRef.current?.querySelector<HTMLElement>(`[name="${name.replace(/[^A-Za-z0-9_]/g, "")}"]`);
    element?.focus();
  };

  // Reveal the owning sub-tab before moving focus so invalid controls on hidden tabs become focusable.
  const focusFieldAcrossTabs = (name: string): SettingsTab => {
    const owner = fieldTab(name);
    if (owner && owner !== activeTab) {
      pendingFocusRef.current = name;
      selectTab(owner);
      return owner;
    }
    focusField(name);
    return owner ?? activeTab;
  };

  useEffect(() => {
    if (!pendingFocusRef.current) return;
    const target = pendingFocusRef.current;
    pendingFocusRef.current = null;
    focusField(target);
  }, [activeTab]);

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!canEdit || saving) return;
    const form = event.currentTarget;
    setSubmitError(null);
    const blocked: string[] = [];
    for (const element of Array.from(form.elements) as FieldElement[]) {
      if ("validity" in element && element.name && blocksSave(element.validity)) blocked.push(element.name);
    }
    if (blocked.length > 0) {
      setInvalid(new Set(blocked));
      focusFieldAcrossTabs(blocked[0]);
      return;
    }
    setSaving(true);
    try {
      const saved = await updateAdminSettings(buildSettingsPayload(draft));
      setInvalid(new Set());
      setBaseline(saved.settings);
      setDraft(saved.settings);
      onSaved(saved.settings);
    } catch (failure) {
      if (failure instanceof ApiError && failure.code === "VALIDATION_FAILED") {
        const names = (failure.fields ?? []).map((field) => field.field);
        setInvalid(new Set(names));
        const targetTab = names[0] ? focusFieldAcrossTabs(names[0]) : activeTab;
        onValidationError(targetTab);
      } else {
        setSubmitError(failure);
      }
    } finally {
      setSaving(false);
    }
  }

  function handleDiscard() {
    setDraft(baseline);
    setInvalid(new Set());
    setSubmitError(null);
    setCustomModel(!models.includes(baseline.aiModel));
  }

  function handleReset() {
    if (!canEdit) return;
    setSubmitError(null);
    startReset(async () => {
      try {
        const saved = await resetAdminSettings();
        setInvalid(new Set());
        setBaseline(saved.settings);
        setDraft(saved.settings);
        setCustomModel(!models.includes(saved.settings.aiModel));
        onReset(saved.settings);
      } catch (failure) {
        setSubmitError(failure);
      }
    });
  }

  async function handleCopyPreview() {
    try {
      await navigator.clipboard?.writeText(preview);
      setCopiedPreview(true);
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => {
        copyTimerRef.current = null;
        setCopiedPreview(false);
      }, 2000);
    } catch {
      // Clipboard may be unavailable in restricted contexts; keep preview selectable.
    }
  }

  async function handleTestAi() {
    setTestingAi(true);
    setAiTest(null);
    setAiTestError(null);
    try {
      setAiTest(await testAiConnection(buildTestConnectionPayload(draft)));
    } catch (failure) {
      setAiTestError(failure);
    } finally {
      setTestingAi(false);
    }
  }

  /**
   * A field's `aria-describedby`: its hint, then its error only while the field is marked invalid (a referenced error is
   * read even while it is hidden).
   */
  const describedBy = (name: string, hasDesc: boolean, hasError: boolean) =>
    [hasDesc ? `${name}-desc` : null, hasError && invalid.has(name) ? `${name}-error` : null].filter(Boolean).join(" ") ||
    undefined;

  const numberInput = (field: NumberField) => {
    const range = bound(field.name);
    return (
      <div key={field.name} className="flex flex-col gap-1.5">
        <label htmlFor={field.name} className="block text-xs font-semibold leading-snug text-foreground">
          {t(field.labelKey, boundReplacements(range, field.step))} <span className="text-danger" aria-hidden="true">*</span>
        </label>
        <input
          id={field.name}
          name={field.name}
          type="number"
          required
          min={range?.min}
          max={range?.max}
          step={field.step ?? 1}
          disabled={disabled}
          value={draft[field.name]}
          onChange={(event) => set(field.name, Number(event.target.value) || (range?.min ?? 0))}
          aria-describedby={describedBy(field.name, Boolean(field.descKey), true)}
          {...fieldEvents(field.name)}
        />
        {/* Right after the input: the stylesheet shows `.field-error-msg` only as the invalid field's next sibling. */}
        <p id={`${field.name}-error`} className="field-error-msg text-2xs text-danger">
          {range ? t("admin.settingsNumberRangeError", boundReplacements(range, field.step)) : t("admin.settingsValidationError")}
        </p>
        {field.descKey ? (
          <p id={`${field.name}-desc`} className="text-2xs leading-relaxed text-muted-foreground">
            {t(field.descKey, factory)}
          </p>
        ) : null}
      </div>
    );
  };

  const textInput = (
    name: StringKey,
    labelKey: string,
    opts: {
      pattern?: string;
      errorKey?: string;
      descKey?: string;
      placeholderKey?: string;
      wide?: boolean;
      required?: boolean;
    } = {}
  ) => {
    const length = bound(name);
    return (
      <div key={name} className={cn("flex flex-col gap-1.5", opts.wide && "sm:col-span-2")}>
        <label htmlFor={name} className="block text-xs font-semibold leading-snug text-foreground">
          {t(labelKey)} {opts.required === false ? null : <span className="text-danger" aria-hidden="true">*</span>}
        </label>
        <input
          id={name}
          name={name}
          type="text"
          required={opts.required !== false}
          minLength={length?.min}
          maxLength={length?.max}
          pattern={opts.pattern}
          placeholder={opts.placeholderKey ? t(opts.placeholderKey) : undefined}
          disabled={disabled}
          value={draft[name]}
          onChange={(event) => set(name, event.target.value)}
          aria-describedby={describedBy(name, Boolean(opts.descKey), Boolean(opts.errorKey))}
          {...fieldEvents(name)}
        />
        {/* Right after the input: the stylesheet shows `.field-error-msg` only as the invalid field's next sibling. */}
        {opts.errorKey ? (
          <p id={`${name}-error`} className="field-error-msg text-2xs text-danger">
            {t(opts.errorKey, boundReplacements(length))}
          </p>
        ) : null}
        {opts.descKey ? (
          <p id={`${name}-desc`} className="text-2xs leading-relaxed text-muted-foreground">
            {t(opts.descKey, factory)}
          </p>
        ) : null}
      </div>
    );
  };

  const promptEditor = (name: StringKey, rows: number) => (
    <textarea
      id={name}
      name={name}
      rows={rows}
      maxLength={bound(name)?.max}
      disabled={disabled}
      value={draft[name]}
      onChange={(event) => set(name, event.target.value)}
      {...fieldEvents(name)}
      className={cn(INPUT, "text-xs font-mono leading-relaxed", invalid.has(name) && "user-invalid-fallback")}
    />
  );

  const aiMessage = aiTest ? aiTestMessage(aiTest.message) : null;
  const selectValue = customModel ? CUSTOM_MODEL : draft.aiModel;
  const panel = (id: SettingsTab) => ({ idPrefix: SETTINGS_TAB_PREFIX, id, selected: activeTab === id });
  const isGemini = draft.aiDefaultProvider === "gemini";
  const isBedrock = draft.aiDefaultProvider === "bedrock";
  const isOpenAi = draft.aiDefaultProvider === "openai";
  const modelSuggestions = isBedrock ? BEDROCK_MODEL_SUGGESTIONS : isOpenAi ? OPENAI_MODEL_SUGGESTIONS : [];

  function handleProviderChange(provider: string) {
    const builtInDefaults = new Set([...models, ...Object.values(PROVIDER_DEFAULT_MODELS)]);
    const suggested = PROVIDER_DEFAULT_MODELS[provider];
    const current = draft.aiModel.trim();
    const nextModel = suggested && (!current || builtInDefaults.has(current)) ? suggested : draft.aiModel;
    setDraft((previous) => ({
      ...previous,
      aiDefaultProvider: provider,
      aiModel: nextModel
    }));
    setCustomModel(provider === "gemini" ? !models.includes(nextModel) : true);
  }

  return (
    <div className="space-y-4">
      <SubTabs
        idPrefix={SETTINGS_TAB_PREFIX}
        label={t("admin.settingsTabsLabel")}
        tabs={tabList}
        selected={activeTab}
        onSelect={(id) => selectTab(settingsTabParam(id))}
        className="w-full sm:w-auto"
      />

      <form ref={formRef} onSubmit={handleSubmit} noValidate className="space-y-5">
        <SubTabPanel {...panel("general")} className="space-y-5">
          <section className="stationery-card p-6 animate-entry">
            <SectionHeader icon={Waves} title={t("admin.settingsSecBrandTitle")} desc={t("admin.settingsSecBrandDesc")} />
            <div className="mt-5 grid gap-x-6 gap-y-5 sm:grid-cols-2">
              {textInput("brandName", "admin.settingsBrandNameLabel", { errorKey: "admin.settingsBrandNameError" })}
              {textInput("brandReading", "admin.settingsBrandReadingLabel", {
                errorKey: "admin.settingsBrandReadingError",
                descKey: "admin.settingsBrandReadingDesc",
                required: false
              })}
              {textInput("brandVersion", "admin.settingsBrandVersionLabel", { errorKey: "admin.settingsBrandVersionError" })}
              {textInput("brandTitle", "admin.settingsBrandTitleLabel", { errorKey: "admin.settingsBrandTitleError" })}
              {textInput("brandTagline", "admin.settingsBrandTaglineLabel", { errorKey: "admin.settingsBrandTaglineError", wide: true })}
            </div>
          </section>

          <section className="stationery-card p-6 animate-entry">
            <SectionHeader icon={Globe} title={t("admin.settingsSecI18nTitle")} desc={t("admin.settingsSecI18nDesc")} />
            <div className="mt-5 grid gap-x-6 gap-y-5 sm:grid-cols-2">
              <div className="flex flex-col gap-1.5">
                <label htmlFor="defaultLocale" className="block text-xs font-semibold leading-snug text-foreground">
                  {t("admin.settingsDefaultLocaleLabel")}
                </label>
                <select
                  id="defaultLocale"
                  name="defaultLocale"
                  disabled={disabled}
                  value={draft.defaultLocale}
                  onChange={(event) => set("defaultLocale", event.target.value)}
                  {...fieldEvents("defaultLocale", "select")}
                >
                  {options.locales.map((value) => (
                    <option key={value} value={value}>
                      {LOCALE_LABELS[value] ? `${t(LOCALE_LABELS[value])} (${value})` : value}
                    </option>
                  ))}
                </select>
              </div>
              <div className="flex flex-col gap-1.5">
                <label htmlFor="defaultTheme" className="block text-xs font-semibold leading-snug text-foreground">
                  {t("admin.settingsDefaultThemeLabel")}
                </label>
                <select
                  id="defaultTheme"
                  name="defaultTheme"
                  disabled={disabled}
                  value={draft.defaultTheme}
                  onChange={(event) => set("defaultTheme", event.target.value)}
                  {...fieldEvents("defaultTheme", "select")}
                >
                  {options.themes.map((value) => (
                    <option key={value} value={value}>
                      {THEME_LABELS[value] ? t(THEME_LABELS[value]) : value}
                    </option>
                  ))}
                </select>
              </div>
              {numberInput({ name: "cookieMaxAgeDays", labelKey: "admin.settingsCookieDaysLabel" })}
              {textInput("migrationCodePrefix", "admin.settingsMigrationPrefixLabel", { pattern: "[A-Z0-9\\-]+" })}
            </div>

            <div className="mt-5 border-t border-border/50 pt-5">
              <label
                htmlFor="enableChinaSupportInfo"
                className="brand-checkbox-label flex min-h-[44px] cursor-pointer items-center justify-between gap-4 rounded-xl border border-border/70 bg-background/60 p-4 transition-colors hover:border-accent/40"
              >
                <span className="flex items-center gap-3 min-w-0">
                  <span className="grid h-10 w-10 shrink-0 place-items-center rounded-xl bg-exit/15 p-1.5">
                    <ExitIsoIcon className="h-7 w-7" />
                  </span>
                  <span className="min-w-0">
                    <span className="block text-sm font-semibold text-foreground">{t("admin.settingsChinaSupportTitle")}</span>
                    <span className="mt-0.5 block text-xs leading-relaxed text-muted-foreground">{t("admin.settingsChinaSupportDesc")}</span>
                  </span>
                </span>
                <input
                  id="enableChinaSupportInfo"
                  name="enableChinaSupportInfo"
                  type="checkbox"
                  disabled={disabled}
                  checked={draft.enableChinaSupportInfo}
                  onChange={(event) => set("enableChinaSupportInfo", event.target.checked)}
                  className="h-5 w-5 shrink-0 rounded border-border text-accent"
                />
                <span className="sr-only">{t("admin.settingsChinaSupportSrOnly")}</span>
              </label>
            </div>
          </section>
        </SubTabPanel>

        <SubTabPanel {...panel("letters")} className="space-y-5">
          <section className="stationery-card p-6 animate-entry">
            <SectionHeader
              icon={Mail}
              title={t("admin.settingsSecResonanceTitle")}
              desc={t("admin.settingsSecResonanceDesc", factory)}
            />
            <div className="mt-5 space-y-6">
              <fieldset className="space-y-3 border-0 p-0">
                <legend className={LEGEND}>{t("admin.settingsLettersResonanceGroup")}</legend>
                <div className="grid gap-x-6 gap-y-5 sm:grid-cols-2">{RESONANCE_CAP_FIELDS.map(numberInput)}</div>
              </fieldset>

              <fieldset className="space-y-3 border-0 border-t border-border/50 p-0 pt-5">
                <legend className={LEGEND}>{t("admin.settingsLettersDeliveryGroup")}</legend>
                <div className="grid gap-x-6 gap-y-5 sm:grid-cols-2">{RESONANCE_DELIVERY_FIELDS.map(numberInput)}</div>
              </fieldset>
            </div>
          </section>
        </SubTabPanel>

        <SubTabPanel {...panel("ai")} className="space-y-5">
          <section className="stationery-card p-6 animate-entry">
            <SectionHeader
              icon={Bot}
              title={t("admin.settingsSecAiTitle")}
              desc={t("admin.settingsSecAiDesc")}
              action={
                <button
                  type="button"
                  onClick={() => void handleTestAi()}
                  disabled={testingAi || disabled}
                  aria-busy={testingAi}
                  className="inline-flex min-h-[44px] items-center gap-1.5 rounded-xl border border-accent/35 bg-accent/10 px-3.5 py-2 text-xs font-bold text-accent transition-colors hover:bg-accent/15 disabled:cursor-not-allowed disabled:opacity-50"
                >
                  {testingAi ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                  ) : (
                    <Activity className="h-3.5 w-3.5" aria-hidden="true" />
                  )}
                  <span>{testingAi ? t("admin.settingsAiTestingConnection") : t("admin.settingsAiTestConnectionBtn")}</span>
                </button>
              }
            />

            <div role="status" aria-live="polite">
              {aiTest && aiMessage ? (
                <div
                  className={`mt-4 rounded-xl border p-3.5 text-xs ${
                    aiTest.ok ? "border-emerald-500/40 bg-emerald-500/10" : "border-danger/40 bg-danger/10"
                  } text-foreground`}
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2 font-bold">
                      {aiTest.ok ? (
                        <CheckCircle2 className="h-4 w-4 text-emerald-600 dark:text-emerald-400" aria-hidden="true" />
                      ) : (
                        <AlertCircle className="h-4 w-4 text-danger" aria-hidden="true" />
                      )}
                      <span>{t(aiMessage.key, aiMessage.values)}</span>
                    </div>
                    <span className="rounded-full bg-background/80 px-2.5 py-0.5 font-mono text-2xs text-muted-foreground">
                      {aiTest.provider.toUpperCase()} · {aiTest.model} · {aiTest.latencyMs}ms
                    </span>
                  </div>
                  <p className="mt-1 font-mono text-2xs text-muted-foreground break-all">
                    {t("admin.aiTestEndpointLine", {
                      endpoint: aiTest.endpoint,
                      thinking: aiTest.thinkingLevel,
                      store: String(aiTest.storeInteractions)
                    })}
                  </p>
                </div>
              ) : aiTestError ? (
                <p className="mt-4 rounded-xl border border-danger/40 bg-danger/10 p-3.5 text-xs font-semibold text-danger">
                  {t(errorKey(aiTestError))}
                </p>
              ) : null}
            </div>

            <div className="mt-5 flex min-h-[44px] items-center justify-between gap-4 rounded-xl border border-border/70 bg-background/60 p-4">
              <label htmlFor="enableAi" className="flex-1 cursor-pointer">
                <span className="block text-sm font-semibold text-foreground">{t("admin.settingsAiEnabledLabel")}</span>
                <span className="mt-0.5 block text-xs leading-relaxed text-muted-foreground">{t("admin.settingsAiEnabledDesc")}</span>
              </label>
              <input
                id="enableAi"
                name="enableAi"
                type="checkbox"
                disabled={disabled}
                checked={draft.enableAi}
                onChange={(event) => set("enableAi", event.target.checked)}
                className="h-5 w-5 shrink-0 rounded border-border text-accent"
              />
            </div>

            <fieldset className="mt-6 space-y-3 border-0 p-0">
              <legend className={LEGEND}>{t("admin.settingsAiConnectionGroup")}</legend>
              <div className="grid gap-x-6 gap-y-5 sm:grid-cols-2">
                <div className="flex flex-col gap-1.5">
                  <label htmlFor="aiDefaultProvider" className="block text-xs font-semibold leading-snug text-foreground">
                    {t("admin.settingsAiProviderLabel")}
                  </label>
                  <select
                    id="aiDefaultProvider"
                    name="aiDefaultProvider"
                    disabled={disabled}
                    value={draft.aiDefaultProvider}
                    onChange={(event) => handleProviderChange(event.target.value)}
                    aria-describedby="aiDefaultProvider-desc"
                    {...fieldEvents("aiDefaultProvider", "select")}
                  >
                    {(options.aiProviders.length > 0 ? options.aiProviders : ["gemini"]).map((value) => (
                      <option key={value} value={value}>
                        {PROVIDER_LABELS[value] ? t(PROVIDER_LABELS[value]) : value}
                      </option>
                    ))}
                  </select>
                  <p id="aiDefaultProvider-desc" className="text-2xs leading-relaxed text-muted-foreground">
                    {isBedrock
                      ? t("admin.settingsAiBedrockHint")
                      : isOpenAi
                        ? t("admin.settingsAiOpenAiHint")
                        : t("admin.settingsAiEngineDesc", brand)}
                  </p>
                </div>

                <div className="flex flex-col gap-1.5">
                  <label
                    htmlFor={isGemini ? "aiModelSelect" : "aiModel"}
                    className="block text-xs font-semibold leading-snug text-foreground"
                  >
                    {t("admin.settingsAiModelLabel")}
                  </label>
                  {isGemini ? (
                    <>
                      <select
                        id="aiModelSelect"
                        disabled={disabled}
                        value={selectValue}
                        onChange={(event) => {
                          const value = event.target.value;
                          if (value === CUSTOM_MODEL) {
                            setCustomModel(true);
                            return;
                          }
                          setCustomModel(false);
                          setDraft((previous) => ({
                            ...previous,
                            aiModel: value,
                            // v0.2.2: the large model needs a bigger budget and at least `low` thinking.
                            ...(value === "gemini-4-argon"
                              ? {
                                  aiMaxTokens: Math.max(32768, previous.aiMaxTokens),
                                  aiThinkingLevel: previous.aiThinkingLevel === "minimal" ? "low" : previous.aiThinkingLevel
                                }
                              : {})
                          }));
                        }}
                        className={SELECT}
                      >
                        {models.map((value) => (
                          <option key={value} value={value}>
                            {MODEL_LABELS[value] ? t(MODEL_LABELS[value]) : value}
                          </option>
                        ))}
                        <option value={CUSTOM_MODEL}>{t("admin.settingsAiModelCustom")}</option>
                      </select>
                      {customModel ? (
                        <input
                          id="aiModel"
                          name="aiModel"
                          type="text"
                          required
                          minLength={bound("aiModel")?.min}
                          maxLength={bound("aiModel")?.max}
                          disabled={disabled}
                          value={draft.aiModel}
                          aria-label={t("admin.settingsAiModelLabel")}
                          autoCorrect="off"
                          autoCapitalize="none"
                          spellCheck={false}
                          placeholder={t("admin.settingsAiCustomModelPlaceholder")}
                          onChange={(event) => set("aiModel", event.target.value)}
                          {...fieldEvents("aiModel")}
                        />
                      ) : (
                        <input type="hidden" name="aiModel" value={draft.aiModel} />
                      )}
                    </>
                  ) : (
                    <>
                      <input
                        id="aiModel"
                        name="aiModel"
                        type="text"
                        required
                        list="ai-model-suggestions"
                        minLength={bound("aiModel")?.min}
                        maxLength={bound("aiModel")?.max}
                        disabled={disabled}
                        value={draft.aiModel}
                        autoCorrect="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        placeholder={
                          isBedrock
                            ? t("admin.settingsAiBedrockModelPlaceholder")
                            : t("admin.settingsAiOpenAiModelPlaceholder")
                        }
                        onChange={(event) => set("aiModel", event.target.value)}
                        {...fieldEvents("aiModel")}
                      />
                      <datalist id="ai-model-suggestions">
                        {modelSuggestions.map((modelId) => (
                          <option key={modelId} value={modelId} />
                        ))}
                      </datalist>
                    </>
                  )}
                </div>

                <div className="flex flex-col gap-1.5">
                  <label htmlFor="aiApiKey" className="block text-xs font-semibold leading-snug text-foreground">
                    {isBedrock
                      ? t("admin.settingsAiBedrockApiKeyLabel")
                      : isOpenAi
                        ? t("admin.settingsAiOpenAiApiKeyLabel")
                        : t("admin.settingsAiApiKeyLabel")}
                  </label>
                  <div className="flex items-stretch gap-2">
                    <input
                      id="aiApiKey"
                      name="aiApiKey"
                      type={showApiKey ? "text" : "password"}
                      autoComplete="off"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      maxLength={bound("aiApiKey")?.max}
                      disabled={disabled}
                      value={draft.aiApiKey}
                      placeholder={
                        isBedrock ? "ABSK..." : isOpenAi ? "sk-..." : t("admin.aiApiKeyPlaceholder")
                      }
                      onFocus={(event) => {
                        // Typing replaces the selected mask; leaving it untouched keeps the stored key.
                        if (draft.aiApiKey === REDACTED_KEY) event.currentTarget.select();
                      }}
                      onChange={(event) => set("aiApiKey", event.target.value)}
                      aria-describedby="aiApiKey-desc"
                      {...fieldEvents("aiApiKey")}
                    />
                    <button
                      type="button"
                      onClick={() => setShowApiKey((value) => !value)}
                      disabled={disabled}
                      aria-pressed={showApiKey}
                      aria-label={showApiKey ? t("admin.settingsAiHideKey") : t("admin.settingsAiShowKey")}
                      className="inline-flex min-h-[44px] min-w-[44px] shrink-0 items-center justify-center rounded-xl border border-input bg-background/85 text-muted-foreground transition-colors hover:border-accent/55 hover:bg-surface hover:text-foreground disabled:opacity-50"
                    >
                      {showApiKey ? <EyeOff className="h-4 w-4" aria-hidden="true" /> : <Eye className="h-4 w-4" aria-hidden="true" />}
                    </button>
                  </div>
                  <p id="aiApiKey-desc" className="text-2xs leading-relaxed text-muted-foreground">
                    {initial.aiApiKeyConfigured && draft.aiApiKey === REDACTED_KEY
                      ? t("admin.settingsAiKeyStored")
                      : isBedrock
                        ? t("admin.settingsAiBedrockApiKeyDesc")
                        : isOpenAi
                          ? t("admin.settingsAiOpenAiApiKeyDesc")
                          : t("admin.settingsAiApiKeyDesc")}
                  </p>
                </div>

                <div className="flex flex-col gap-1.5">
                  <label htmlFor="aiBaseUrl" className="block text-xs font-semibold leading-snug text-foreground">
                    {isBedrock
                      ? t("admin.settingsAiBedrockBaseUrlLabel")
                      : isOpenAi
                        ? t("admin.settingsAiOpenAiBaseUrlLabel")
                        : t("admin.settingsAiBaseUrlLabel")}
                  </label>
                  <input
                    id="aiBaseUrl"
                    name="aiBaseUrl"
                    type="url"
                    autoCorrect="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    maxLength={bound("aiBaseUrl")?.max}
                    disabled={disabled}
                    value={draft.aiBaseUrl}
                    placeholder={
                      isBedrock
                        ? "https://bedrock-runtime.ap-northeast-2.amazonaws.com"
                        : isOpenAi
                          ? "https://api.openai.com/v1"
                          : "https://generativelanguage.googleapis.com/v1beta"
                    }
                    onChange={(event) => set("aiBaseUrl", event.target.value)}
                    aria-describedby="aiBaseUrl-desc"
                    {...fieldEvents("aiBaseUrl")}
                  />
                  <p id="aiBaseUrl-desc" className="text-2xs leading-relaxed text-muted-foreground">
                    {isBedrock
                      ? t("admin.settingsAiBedrockBaseUrlDesc")
                      : isOpenAi
                        ? t("admin.settingsAiOpenAiBaseUrlDesc")
                        : t("admin.settingsAiBaseUrlDesc")}
                  </p>
                </div>
              </div>
            </fieldset>

            <fieldset className="mt-6 space-y-3 border-0 border-t border-border/50 p-0 pt-5">
              <legend className={LEGEND}>{t("admin.settingsAiGenerationGroup")}</legend>
              <div className="grid gap-x-6 gap-y-5 sm:grid-cols-3">
                {numberInput({ name: "aiTemperature", labelKey: "admin.settingsAiTemperatureLabel", step: 0.1 })}
                {numberInput({ name: "aiMaxTokens", labelKey: "admin.settingsAiMaxTokensLabel" })}
                {numberInput({ name: "aiTimeoutMs", labelKey: "admin.settingsAiTimeoutLabel", step: 500 })}
              </div>
            </fieldset>

            <fieldset
              hidden={!isGemini}
              className="mt-6 space-y-3 border-0 border-t border-border/50 p-0 pt-5"
            >
              <legend className={LEGEND}>{t("admin.settingsAiGeminiOptionsGroup")}</legend>
              <div className="grid items-start gap-x-6 gap-y-5 sm:grid-cols-2">
                <div className="flex flex-col gap-1.5">
                  <label htmlFor="aiThinkingLevel" className="block text-xs font-semibold leading-snug text-foreground">
                    {t("admin.settingsAiThinkingLevelLabel")}
                  </label>
                  <select
                    id="aiThinkingLevel"
                    name="aiThinkingLevel"
                    disabled={disabled}
                    value={draft.aiThinkingLevel}
                    onChange={(event) => set("aiThinkingLevel", event.target.value)}
                    {...fieldEvents("aiThinkingLevel", "select")}
                  >
                    {(options.thinkingLevels.length > 0 ? options.thinkingLevels : Object.keys(THINKING_LABELS)).map((value) => (
                      <option key={value} value={value}>
                        {THINKING_LABELS[value] ? t(THINKING_LABELS[value]) : value}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="flex min-h-[44px] items-center justify-between gap-3 rounded-xl border border-border/70 bg-background/60 p-3.5 sm:mt-5">
                  <label htmlFor="aiStoreInteractions" className="flex-1 cursor-pointer">
                    <span className="block text-xs font-semibold text-foreground">{t("admin.settingsAiStoreInteractionsLabel")}</span>
                    <span className="mt-0.5 block text-2xs leading-relaxed text-muted-foreground">{t("admin.settingsAiStoreInteractionsDesc", brand)}</span>
                  </label>
                  <input
                    id="aiStoreInteractions"
                    name="aiStoreInteractions"
                    type="checkbox"
                    disabled={disabled}
                    checked={draft.aiStoreInteractions}
                    onChange={(event) => set("aiStoreInteractions", event.target.checked)}
                    className="h-5 w-5 shrink-0 rounded border-border text-accent"
                  />
                </div>
              </div>
            </fieldset>
          </section>

          <section className="stationery-card p-6 animate-entry space-y-5">
            <SectionHeader
              icon={Sliders}
              title={t("admin.settingsAiFunctionPromptsTitle")}
              desc={t("admin.settingsAiFunctionPromptsDesc")}
            />

            <div className="flex flex-col gap-1.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <label htmlFor="aiSystemPrompt" className="block text-xs font-semibold text-foreground">
                    {t("admin.settingsAiSystemPromptLabel")}
                  </label>
                  <span className="rounded-md bg-muted/70 px-1.5 py-0.5 font-mono text-3xs text-muted-foreground tabular-nums">
                    {t("common.characterCount", { count: String(draft.aiSystemPrompt.length) })}
                  </span>
                </div>
                <button
                  type="button"
                  disabled={disabled}
                  onClick={() => set("aiSystemPrompt", initial.factoryDefaults.aiSystemPrompt)}
                  className="inline-flex min-h-[44px] items-center text-2xs font-semibold text-accent hover:underline disabled:opacity-50"
                >
                  {t("admin.settingsAiResetPrompt")}
                </button>
              </div>
              <p className="text-2xs leading-relaxed text-muted-foreground">{t("admin.settingsAiSystemPromptDesc", brand)}</p>
              {promptEditor("aiSystemPrompt", 4)}
            </div>

            <div className="divide-y divide-border/60 overflow-hidden rounded-xl border border-border/70 bg-background/50">
              {AI_FUNCTIONS.map(({ flag, prompt, labelKey, descKey }) => (
                <div key={flag} className="p-4">
                  <div className="flex min-h-[44px] items-center justify-between gap-4">
                    <label htmlFor={flag} className="flex-1 cursor-pointer">
                      <span className="block text-xs font-semibold text-foreground">{t(labelKey)}</span>
                      <span className="mt-0.5 block text-2xs leading-relaxed text-muted-foreground">{t(descKey)}</span>
                    </label>
                    <input
                      id={flag}
                      name={flag}
                      type="checkbox"
                      disabled={disabled || !draft.enableAi}
                      checked={draft[flag]}
                      onChange={(event) => set(flag, event.target.checked)}
                      className="h-5 w-5 shrink-0 rounded border-border text-accent"
                    />
                  </div>
                  <details name="ai-function-prompt-accordion" className="group mt-2">
                    <summary className="inline-flex min-h-[44px] cursor-pointer list-none items-center gap-1.5 text-2xs font-semibold text-accent hover:underline">
                      <span>{t("admin.settingsAiEditFunctionPrompt")}</span>
                      <ChevronDown className="h-3.5 w-3.5 transition-transform group-open:rotate-180" aria-hidden="true" />
                    </summary>
                    <div className="mt-2 space-y-1.5 border-t border-border/40 pt-3">
                      <div className="flex items-center justify-between gap-2">
                        <label htmlFor={prompt} className="font-mono text-3xs text-muted-foreground tabular-nums">
                          {t("common.characterCount", { count: String(draft[prompt].length) })}
                        </label>
                        <button
                          type="button"
                          disabled={disabled}
                          onClick={() => set(prompt, initial.factoryDefaults[prompt])}
                          className="inline-flex min-h-[44px] items-center text-2xs font-semibold text-accent hover:underline disabled:opacity-50"
                        >
                          {t("admin.settingsAiResetPrompt")}
                        </button>
                      </div>
                      {promptEditor(prompt, 4)}
                    </div>
                  </details>
                </div>
              ))}
            </div>
          </section>
        </SubTabPanel>

        <SubTabPanel {...panel("security")} className="space-y-5">
          <section className="stationery-card p-6 animate-entry">
            <SectionHeader icon={ShieldCheck} title={t("admin.settingsSecSecurityTitle")} desc={t("admin.settingsSecSecurityDesc")} />

            <div className="mt-5 space-y-6">
              <fieldset className="space-y-3 border-0 p-0">
                <legend className={LEGEND}>{t("admin.settingsSecSecurityRatesGroup")}</legend>
                <div className="grid gap-x-6 gap-y-5 sm:grid-cols-2">{SECURITY_RATE_FIELDS.map(numberInput)}</div>
              </fieldset>

              <fieldset className="space-y-3 border-0 border-t border-border/50 p-0 pt-5">
                <legend className={LEGEND}>{t("admin.settingsSecSecurityRetentionGroup")}</legend>
                <div className="grid gap-x-6 gap-y-5 sm:grid-cols-2">{SECURITY_RETENTION_FIELDS.map(numberInput)}</div>
              </fieldset>

              <fieldset className="space-y-3 border-0 border-t border-border/50 p-0 pt-5">
                <legend className={LEGEND}>{t("admin.settingsSecSecurityComplianceGroup")}</legend>
                <div className="grid gap-x-6 gap-y-5 sm:grid-cols-2">
                  {SECURITY_COMPLIANCE_FIELDS.map(numberInput)}
                  {textInput("retentionAppealContact", "admin.settingsRetentionAppealContactLabel", {
                    wide: true,
                    required: false,
                    placeholderKey: "admin.settingsRetentionAppealContactPlaceholder",
                    descKey: "admin.settingsRetentionAppealContactDesc"
                  })}
                  {textInput("legalBasis", "admin.settingsLegalBasisLabel", { wide: true })}
                  <div className="flex flex-col gap-1.5 sm:col-span-2">
                    <label htmlFor="dataMinimizationNotice" className="block text-xs font-semibold leading-snug text-foreground">
                      {t("admin.settingsDataMinimizationLabel")} <span className="text-danger" aria-hidden="true">*</span>
                    </label>
                    <textarea
                      id="dataMinimizationNotice"
                      name="dataMinimizationNotice"
                      rows={3}
                      required
                      minLength={bound("dataMinimizationNotice")?.min}
                      maxLength={bound("dataMinimizationNotice")?.max}
                      disabled={disabled}
                      value={draft.dataMinimizationNotice}
                      onChange={(event) => set("dataMinimizationNotice", event.target.value)}
                      {...fieldEvents("dataMinimizationNotice")}
                    />
                  </div>
                </div>
              </fieldset>
            </div>
          </section>
        </SubTabPanel>

        {/* Company facts printed on the public privacy policy (/privacy); a blank one reads "not published yet" there. */}
        <SubTabPanel {...panel("privacy")} className="space-y-5">
          <section className="stationery-card p-6 animate-entry">
            <SectionHeader
              icon={Scale}
              title={t("admin.settingsSecPrivacyTitle")}
              desc={t("admin.settingsSecPrivacyDesc")}
              action={
                <Link
                  href="/privacy"
                  className="inline-flex min-h-[44px] items-center gap-1.5 rounded-xl border border-border/80 bg-background/70 px-3 py-2 text-xs font-semibold text-accent transition-colors hover:border-accent/40 hover:bg-accent/5"
                >
                  <span>{t("privacy.link")}</span>
                  <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
                </Link>
              }
            />
            <div className="mt-5 grid gap-x-6 gap-y-5 sm:grid-cols-2">
              {textInput("privacyOperatorName", "admin.settingsPrivacyOperatorNameLabel", {
                required: false,
                descKey: "admin.settingsPrivacyOperatorNameDesc"
              })}
              {textInput("privacyOfficerName", "admin.settingsPrivacyOfficerNameLabel", {
                required: false,
                descKey: "admin.settingsPrivacyOfficerNameDesc"
              })}
              {textInput("privacyContact", "admin.settingsPrivacyContactLabel", {
                wide: true,
                required: false,
                placeholderKey: "admin.settingsPrivacyContactPlaceholder",
                descKey: "admin.settingsPrivacyContactDesc"
              })}
              {textInput("privacyAiProcessorName", "admin.settingsPrivacyAiProcessorNameLabel", {
                wide: true,
                required: false,
                descKey: "admin.settingsPrivacyAiProcessorNameDesc"
              })}
              <div className="flex flex-col gap-1.5">
                <label htmlFor="privacyAiProcessingRegion" className="block text-xs font-semibold leading-snug text-foreground">
                  {t("admin.settingsPrivacyAiProcessingRegionLabel")}
                </label>
                <select
                  id="privacyAiProcessingRegion"
                  name="privacyAiProcessingRegion"
                  disabled={disabled}
                  value={draft.privacyAiProcessingRegion}
                  onChange={(event) => set("privacyAiProcessingRegion", event.target.value)}
                  aria-describedby="privacyAiProcessingRegion-desc"
                  {...fieldEvents("privacyAiProcessingRegion", "select")}
                >
                  {PRIVACY_AI_REGIONS.map(({ value, labelKey }) => (
                    <option key={value || "unset"} value={value}>
                      {t(labelKey)}
                    </option>
                  ))}
                </select>
                <p id="privacyAiProcessingRegion-desc" className="text-2xs leading-relaxed text-muted-foreground">
                  {t("admin.settingsPrivacyAiProcessingRegionDesc")}
                </p>
              </div>
              {textInput("privacyAiProcessingCountry", "admin.settingsPrivacyAiProcessingCountryLabel", {
                required: false,
                descKey: "admin.settingsPrivacyAiProcessingCountryDesc"
              })}
              {textInput("privacyPolicyEffectiveDate", "admin.settingsPrivacyPolicyEffectiveDateLabel", {
                required: false,
                pattern: POLICY_DATE_PATTERN,
                errorKey: "admin.settingsPrivacyPolicyEffectiveDateError",
                descKey: "admin.settingsPrivacyPolicyEffectiveDateDesc"
              })}
            </div>
          </section>
        </SubTabPanel>

        <SubTabPanel {...panel("preview")} className="space-y-5">
          <section className="stationery-card p-6 animate-entry" aria-labelledby="settings-preview-title">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/60 pb-3.5">
              <div className="flex items-center gap-2">
                <FileCode2 className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
                <h2 id="settings-preview-title" className="text-sm font-bold text-foreground">
                  {t("admin.settingsCodePreviewTitle")}
                </h2>
                <StatusBadge tone="good">{t("admin.settingsCodePreviewBadge")}</StatusBadge>
              </div>
              <button
                type="button"
                onClick={() => void handleCopyPreview()}
                className="inline-flex min-h-[44px] items-center gap-1.5 rounded-xl border border-border bg-surface px-3 py-2 text-xs font-semibold text-foreground transition-colors hover:bg-muted/70"
              >
                {copiedPreview ? (
                  <Check className="h-3.5 w-3.5 text-emerald-600 dark:text-emerald-400" aria-hidden="true" />
                ) : (
                  <Copy className="h-3.5 w-3.5" aria-hidden="true" />
                )}
                <span>{copiedPreview ? t("admin.settingsCodePreviewCopied") : t("admin.settingsCodePreviewCopy")}</span>
              </button>
            </div>
            <p className="mt-2.5 text-xs leading-relaxed text-muted-foreground">{t("admin.settingsCodePreviewDesc")}</p>
            <pre className="mt-3 max-h-[540px] overflow-auto rounded-xl border border-border/60 bg-background p-4 text-2xs leading-5 text-foreground font-mono">
              <code>{preview}</code>
            </pre>
            <p className="mt-3 flex items-center gap-1.5 text-2xs text-muted-foreground">
              <Database className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span>{t("admin.settingsSyncNote")}</span>
            </p>
          </section>
        </SubTabPanel>

        {submitError ? (
          <p role="alert" className="text-sm font-semibold text-danger">
            {t(errorKey(submitError))}
          </p>
        ) : null}

        {canEdit ? (
          <div className="sticky bottom-20 z-20 flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-border bg-surface/95 px-5 py-3.5 shadow-tactile backdrop-blur-md sm:bottom-4">
            <div className="flex flex-wrap items-center gap-3">
              <button type="submit" disabled={saving} aria-busy={saving} className={buttonVariants("primary")}>
                {saving ? <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" /> : <Save className="h-4 w-4" aria-hidden="true" />}
                <span>{t("admin.settingsSaveButton")}</span>
              </button>
              {dirtyFields.size > 0 ? (
                <>
                  <span role="status" className="rounded-full border border-amber-500/30 bg-amber-500/10 px-3 py-1 text-xs font-semibold text-amber-800 dark:text-amber-300 tabular-nums">
                    {t("admin.settingsUnsavedCount", { count: String(dirtyFields.size) })}
                  </span>
                  <button
                    type="button"
                    onClick={handleDiscard}
                    disabled={saving}
                    className="inline-flex min-h-[44px] items-center gap-1.5 rounded-xl border border-border px-3 py-2 text-xs font-semibold text-muted-foreground transition-colors hover:bg-muted/70 hover:text-foreground disabled:opacity-50"
                  >
                    <Undo2 className="h-3.5 w-3.5" aria-hidden="true" />
                    <span>{t("admin.settingsDiscardButton")}</span>
                  </button>
                </>
              ) : null}
            </div>
            <button
              type="button"
              onClick={handleReset}
              disabled={isResetting}
              aria-busy={isResetting}
              className={buttonVariants("secondary")}
            >
              <RotateCcw className={`h-4 w-4 ${isResetting ? "animate-spin" : ""}`} aria-hidden="true" />
              <span>{t("admin.settingsResetButton")}</span>
            </button>
          </div>
        ) : null}
      </form>
    </div>
  );
}
