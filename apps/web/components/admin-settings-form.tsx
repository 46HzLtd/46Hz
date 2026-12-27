"use client";

import { useEffect, useMemo, useRef, useState, useTransition } from "react";
import { flushSync } from "react-dom";
import Link from "next/link";
import {
  ArrowRight,
  Check,
  Copy,
  Database,
  FileCode2,
  Globe,
  Loader2,
  Mail,
  Save,
  Scale,
  ShieldCheck,
  Waves
} from "lucide-react";
import { AdminAiSettings, REDACTED_KEY } from "@/components/admin-ai-settings";
import { AdminReadingHours } from "@/components/admin-reading-hours";
import type { NumberSetting, SettingsFieldElement, SettingsFields } from "@/components/admin-settings-fields";
import { ExitIsoIcon } from "@/components/exit-sign-emblem";
import type { TactileIconName } from "@/components/ui/icon";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubTabPanel, SubTabs, type SubTab } from "@/components/ui/sub-tabs";
import { buttonVariants, smallTextLinkClassName } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { NumberInput } from "@/components/ui/number-input";
import { ApiError, errorKey } from "@/lib/api/client";
import { resetAdminSettings, updateAdminSettings } from "@/lib/api/endpoints";
import type {
  AdminSettingsResponse,
  Bounds,
  EditableSystemSettings,
  SystemSettings
} from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

type StringKey = {
  [K in keyof SystemSettings]: SystemSettings[K] extends string ? K : never;
}[keyof SystemSettings];

/** A numeric setting; its `min`/`max` come from `GET /admin/settings` `bounds` (what `PUT` validates). */
interface NumberField {
  name: NumberSetting;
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

const SECURITY_TRUST_FIELDS: NumberField[] = [
  {
    name: "trustCautionThreshold",
    labelKey: "admin.settingsTrustCautionThresholdLabel",
    descKey: "admin.settingsTrustCautionThresholdDesc"
  },
  {
    name: "trustReplyBlockThreshold",
    labelKey: "admin.settingsTrustReplyBlockThresholdLabel",
    descKey: "admin.settingsTrustReplyBlockThresholdDesc"
  }
];

const SECURITY_RETENTION_FIELDS: NumberField[] = [
  // Staff sign-in: how long a console may be left alone before it locks, and how long newly issued or reset three-word
  // passphrases remain valid until first sign-in.
  {
    name: "staffIdleLockMinutes",
    labelKey: "admin.settingsStaffIdleLockMinutesLabel",
    descKey: "admin.settingsStaffIdleLockMinutesDesc"
  },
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
  // Letters never sent, letters of a letterbox left without any device session, that letterbox itself, the staff's
  // review history and database backup copies (the policy states them all).
  {
    name: "draftRetentionDays",
    labelKey: "admin.settingsDraftRetentionDaysLabel",
    descKey: "admin.settingsDraftRetentionDaysDesc"
  },
  {
    name: "expiredMailboxLetterDays",
    labelKey: "admin.settingsExpiredMailboxLetterDaysLabel",
    descKey: "admin.settingsExpiredMailboxLetterDaysDesc"
  },
  {
    name: "mailboxRetentionMonths",
    labelKey: "admin.settingsMailboxRetentionMonthsLabel",
    descKey: "admin.settingsMailboxRetentionMonthsDesc"
  },
  {
    name: "moderationLogRetentionMonths",
    labelKey: "admin.settingsModerationLogRetentionMonthsLabel",
    descKey: "admin.settingsModerationLogRetentionMonthsDesc"
  },
  {
    name: "backupRetentionDays",
    labelKey: "admin.settingsBackupRetentionDaysLabel",
    descKey: "admin.settingsBackupRetentionDaysDesc"
  }
];

const SECURITY_COMPLIANCE_FIELDS: NumberField[] = [
  // Requests from authorities (P9): how long a preservation request holds, and its one extension.
  {
    name: "preservationHoldDays",
    labelKey: "admin.settingsPreservationHoldDaysLabel",
    descKey: "admin.settingsPreservationHoldDaysDesc"
  },
  {
    name: "preservationExtensionDays",
    labelKey: "admin.settingsPreservationExtensionDaysLabel",
    descKey: "admin.settingsPreservationExtensionDaysDesc"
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
  readingDays: "letters",
  readingStart: "letters",
  readingEnd: "letters",
  commentMaxPerUser: "letters",
  enableAi: "ai",
  enableAiRiskSafety: "ai",
  enableAiAnonymization: "ai",
  enableAiReplyCoach: "ai",
  enableAiWritingSparks: "ai",
  enableAiResonanceMatch: "ai",
  enableAiTranslation: "ai",
  aiDefaultProvider: "ai",
  aiModel: "ai",
  aiThinkingLevel: "ai",
  aiStoreInteractions: "ai",
  aiTemperature: "ai",
  aiMaxTokens: "ai",
  aiTimeoutMs: "ai",
  aiMonthlyBudgetUsd: "ai",
  aiInputPriceUsd: "ai",
  aiOutputPriceUsd: "ai",
  aiMaxPerUserDaily: "ai",
  aiApiKey: "ai",
  aiBaseUrl: "ai",
  aiSystemPrompt: "ai",
  aiPromptRiskSafety: "ai",
  aiPromptAnonymization: "ai",
  aiPromptReplyCoach: "ai",
  aiPromptWritingSparks: "ai",
  aiPromptResonanceMatch: "ai",
  aiPromptTranslation: "ai",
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
  trustCautionThreshold: "security",
  trustReplyBlockThreshold: "security",
  staffEnrollmentDays: "security",
  staffIdleLockMinutes: "security",
  originRetentionMonths: "security",
  troublingRetentionMonths: "security",
  staffAccessLogRetentionMonths: "security",
  draftRetentionDays: "security",
  expiredMailboxLetterDays: "security",
  mailboxRetentionMonths: "security",
  moderationLogRetentionMonths: "security",
  backupRetentionDays: "security",
  preservationHoldDays: "security",
  preservationExtensionDays: "security",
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

const LOCALE_LABELS: Record<string, string> = { ko_KR: "common.langKo", en_US: "common.langEn", zh_CN: "common.langZh" };
const THEME_LABELS: Record<string, string> = { system: "theme.system", light: "theme.light", dark: "theme.dark" };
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

const toml = (value: string | number | boolean) => (typeof value === "string" ? JSON.stringify(value) : String(value));
const snake = (key: string) => key.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);

/**
 * The key a setting has inside its table: `[privacy]`, `[staff]`, `[trust]` and `[reading]` drop their prefix
 * (`privacyOperatorName` → `operator_name`, `staffEnrollmentDays` → `enrollment_days`).
 */
function tomlKey(section: string, key: string): string {
  if (
    (section === "privacy" || section === "staff" || section === "trust" || section === "reading") &&
    key.startsWith(section) &&
    key.length > section.length
  ) {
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
    ["reading", ["readingDays", "readingStart", "readingEnd"]],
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
    ["trust", ["trustCautionThreshold", "trustReplyBlockThreshold"]],
    ["staff", ["staffEnrollmentDays", "staffIdleLockMinutes"]],
    [
      "compliance",
      [
        "originRetentionMonths",
        "troublingRetentionMonths",
        "staffAccessLogRetentionMonths",
        "draftRetentionDays",
        "expiredMailboxLetterDays",
        "mailboxRetentionMonths",
        "moderationLogRetentionMonths",
        "backupRetentionDays",
        "preservationHoldDays",
        "preservationExtensionDays",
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
        "enableAiTranslation",
        "aiDefaultProvider",
        "aiModel",
        "aiThinkingLevel",
        "aiStoreInteractions",
        "aiTemperature",
        "aiMaxTokens",
        "aiTimeoutMs",
        "aiMonthlyBudgetUsd",
        "aiInputPriceUsd",
        "aiOutputPriceUsd",
        "aiMaxPerUserDaily",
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
  const [invalid, setInvalid] = useState<ReadonlySet<string>>(new Set());
  const [submitError, setSubmitError] = useState<unknown>(null);
  const [saving, setSaving] = useState(false);
  const [isResetting, startReset] = useTransition();
  const [asksReset, setAsksReset] = useState(false);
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
  const events: SettingsFields["events"] = (name) => ({
    onBlur: (event) => markInvalid(name, blocksSave(event.currentTarget.validity)),
    onInput: (event) => {
      if (invalid.has(name)) markInvalid(name, blocksSave(event.currentTarget.validity));
    },
    "aria-invalid": invalid.has(name) ? true : undefined
  });
  const fieldEvents = (name: string, kind: "input" | "select" = "input") => ({
    ...events(name),
    className: cn(kind === "select" ? SELECT : INPUT, invalid.has(name) && "user-invalid-fallback")
  });
  const fields: SettingsFields = {
    baseline,
    draft,
    disabled,
    patch: (values) => setDraft((previous) => ({ ...previous, ...values })),
    bound,
    replacements: (name, step) => boundReplacements(bound(name), step),
    isInvalid: (name) => invalid.has(name),
    events
  };

  const focusField = (name: string) => {
    const element = formRef.current?.querySelector<HTMLElement>(`[name="${name.replace(/[^A-Za-z0-9_]/g, "")}"]`);
    // A folded part opens first: nothing in it could take the focus.
    for (let part = element?.closest("details"); part; part = part.parentElement?.closest("details")) part.open = true;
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
    for (const element of Array.from(form.elements) as SettingsFieldElement[]) {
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
    flushSync(() => {
      setDraft(baseline);
      setInvalid(new Set());
      setSubmitError(null);
    });
    // The button that was pressed is gone with the changes: the keyboard stays in the same bar.
    formRef.current?.querySelector<HTMLElement>('button[type="submit"]')?.focus({ preventScroll: true });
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
        <NumberInput
          id={field.name}
          name={field.name}
          required
          min={range?.min}
          max={range?.max}
          step={field.step ?? 1}
          disabled={disabled}
          value={draft[field.name]}
          emptyValue={range?.min}
          onValueChange={(value) => set(field.name, value)}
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

  const panel = (id: SettingsTab) => ({ idPrefix: SETTINGS_TAB_PREFIX, id, selected: activeTab === id });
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

              <fieldset className="space-y-3 border-0 border-t border-border/50 p-0 pt-5">
                <legend className={LEGEND}>{t("admin.settingsReadingGroup")}</legend>
                <AdminReadingHours fields={fields} timeZone={options.timeZone} inputClassName={INPUT} />
              </fieldset>
            </div>
          </section>
        </SubTabPanel>

        <SubTabPanel {...panel("ai")} className="animate-entry pt-3">
          <AdminAiSettings fields={fields} response={initial} active={activeTab === "ai"} />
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
                <legend className={LEGEND}>{t("admin.settingsTrustGroup")}</legend>
                <div className="grid gap-x-6 gap-y-5 sm:grid-cols-2">{SECURITY_TRUST_FIELDS.map(numberInput)}</div>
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
          // It floats only while there is something to save, so it never covers a page that is just being read.
          <div
            className={cn(
              "flex flex-wrap items-center gap-x-5 gap-y-2",
              dirtyFields.size > 0
                ? "sticky bottom-20 z-20 rounded-2xl border border-border bg-surface/95 px-4 py-3 shadow-tactile backdrop-blur-md sm:bottom-4"
                : "border-t border-border/70 pt-5"
            )}
          >
            <button type="submit" disabled={saving} aria-busy={saving} className={buttonVariants("primary")}>
              {saving ? <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" /> : <Save className="h-4 w-4" aria-hidden="true" />}
              <span>{t("admin.settingsSaveButton")}</span>
            </button>
            {dirtyFields.size > 0 ? (
              <>
                <span role="status" className="text-sm font-bold tabular-nums text-warning-text">
                  {t("admin.settingsUnsavedCount", { count: String(dirtyFields.size) })}
                </span>
                <button type="button" onClick={handleDiscard} disabled={saving} className={cn(smallTextLinkClassName, "text-foreground disabled:opacity-60")}>
                  {t("admin.settingsDiscardButton")}
                </button>
              </>
            ) : (
              <button
                type="button"
                onClick={() => setAsksReset(true)}
                disabled={isResetting}
                aria-busy={isResetting}
                className={cn(smallTextLinkClassName, "text-muted-foreground disabled:opacity-60")}
              >
                {t("admin.settingsResetButton")}
              </button>
            )}
          </div>
        ) : null}
      </form>
      <ConfirmDialog
        open={asksReset}
        onClose={(confirmed) => {
          setAsksReset(false);
          if (confirmed) handleReset();
        }}
        title={t("admin.settingsResetConfirmTitle")}
        description={t("admin.settingsResetConfirmDesc")}
        confirmLabel={t("admin.settingsResetConfirmYes")}
      />
    </div>
  );
}
