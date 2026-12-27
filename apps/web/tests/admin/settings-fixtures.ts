import { REDACTED_KEY } from "@/components/admin-ai-settings";
import type { AdminSettingsResponse, Bounds, SystemSettings } from "@/lib/api/types.gen";

/** `GET /admin/settings` for the settings form and view tests. */
export const SETTINGS: SystemSettings = {
  adminLoginMaxRequests: 5,
  adminLoginWindowSeconds: 300,
  aiApiKey: REDACTED_KEY,
  aiBaseUrl: "",
  aiDefaultProvider: "gemini",
  aiInputPriceUsd: 0,
  aiMaxPerUserDaily: 60,
  aiMaxTokens: 2048,
  aiModel: "gemini-3.8-flash",
  aiMonthlyBudgetUsd: 0,
  aiOutputPriceUsd: 0,
  aiPromptAnonymization: "anonymize",
  aiPromptReplyCoach: "coach",
  aiPromptResonanceMatch: "match",
  aiPromptRiskSafety: "risk",
  aiPromptTranslation: "translate",
  aiPromptWritingSparks: "sparks",
  aiStoreInteractions: false,
  aiSystemPrompt: "system",
  aiTemperature: 0.7,
  aiThinkingLevel: "low",
  aiTimeoutMs: 15000,
  backupRetentionDays: 30,
  brandName: "46Hz",
  brandReading: "",
  brandTagline: "A quiet anonymous letterbox.",
  brandTitle: "46Hz Letterbox",
  brandVersion: "1.0.0",
  claimMaxActivePerResponder: 2,
  claimMaxPerClient: 12,
  claimMaxRequests: 20,
  claimWindowSeconds: 300,
  coachReplyMaxRequests: 10,
  coachReplyWindowSeconds: 60,
  commentMaxPerUser: 20,
  cookieMaxAgeDays: 180,
  dataMinimizationNotice: "We keep only what is needed.",
  defaultLocale: "ko_KR",
  defaultMaxReplies: 7,
  defaultTheme: "system",
  deliveryDelaySeconds: 2760,
  enableAi: true,
  enableAiAnonymization: true,
  enableAiReplyCoach: true,
  enableAiResonanceMatch: true,
  enableAiRiskSafety: true,
  enableAiTranslation: true,
  enableAiWritingSparks: true,
  enableChinaSupportInfo: false,
  expandedMaxReplies: 15,
  draftRetentionDays: 7,
  expiredMailboxLetterDays: 180,
  leaseDurationMinutes: 15,
  legalBasis: "Legitimate interest",
  mailboxRetentionMonths: 12,
  migrationCodePrefix: "46HZ-",
  moderationLogRetentionMonths: 24,
  originRetentionMonths: 3,
  preservationExtensionDays: 30,
  preservationHoldDays: 60,
  privacyAiProcessingCountry: "",
  privacyAiProcessingRegion: "",
  privacyAiProcessorName: "",
  privacyContact: "",
  privacyOfficerName: "",
  privacyOperatorName: "",
  privacyPolicyEffectiveDate: "",
  readingDays: "",
  readingEnd: "18:00",
  readingStart: "09:00",
  retentionAppealContact: "",
  sseMaxStreamsPerIp: 128,
  staffAccessLogRetentionMonths: 24,
  staffEnrollmentDays: 7,
  staffIdleLockMinutes: 30,
  staffCodeAlone: true,
  staffCodeBanDevice: 3,
  staffCodeBanAddress: 3,
  staffCodeBanTotal: 10,
  staffCodeBanDays: 30,
  troublingRetentionMonths: 12,
  trustCautionThreshold: 30,
  trustReplyBlockThreshold: 15,
  writeLetterMaxRequests: 10,
  writeLetterWindowSeconds: 60
};

/**
 * Unlike the server's bounds (a distinct `max` per key), so every attribute visibly comes from the response, and wide
 * enough that SETTINGS passes the browser's constraint validation on submit.
 */
export const BOUNDS: Record<string, Bounds> = Object.fromEntries(
  Object.entries(SETTINGS)
    .filter(([, value]) => typeof value !== "boolean")
    .map(([key], index) => [key, { min: 0, max: 100_000 + index }])
);

export const RESPONSE: AdminSettingsResponse = {
  aiApiKeyConfigured: true,
  bounds: BOUNDS,
  canEdit: true,
  encryptsAtRest: false,
  aiEnvironment: {
    baseUrls: {
      bedrock: "https://bedrock-runtime.ap-northeast-2.amazonaws.com",
      gemini: "https://generativelanguage.googleapis.com/v1beta",
      openai: "https://api.openai.com/v1"
    }
  },
  factoryDefaults: { ...SETTINGS, aiApiKey: "" },
  options: {
    aiProviders: ["gemini", "openai", "bedrock"],
    geminiModels: ["gemini-3.8-flash", "gemini-4-argon"],
    locales: ["ko_KR", "en_US", "zh_CN"],
    themes: ["system", "light", "dark"],
    thinkingLevels: ["minimal", "low", "medium", "high"],
    timeZone: "Asia/Seoul"
  },
  settings: SETTINGS
};

/** `text` without the given served values: whatever digits remain were written into the copy by hand. */
export function withoutServed(text: string, ...values: string[]): string {
  return values.reduce((rest, value) => rest.replaceAll(value, ""), text);
}
