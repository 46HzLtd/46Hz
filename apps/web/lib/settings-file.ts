// The settings page shows its draft as the `settings.toml` that says the same. The server refuses a file with a name it
// does not know and does not start (`SettingsFile` in crates/hz-core/src/settings.rs), so every setting has its name in
// that file written down here: it cannot be worked out from the name the API uses.
import type { SystemSettings } from "@/lib/api/types.gen";

/** The AI key is a secret: it comes from the environment or from this page, and the file has no place for it. */
type FileSetting = Exclude<keyof SystemSettings, "aiApiKey">;

/** Table and key of every setting, in the order of the file. */
export const SETTINGS_FILE_NAMES: Record<FileSetting, string> = {
  brandName: "brand.name",
  brandTitle: "brand.title",
  brandTagline: "brand.tagline",
  brandReading: "brand.reading",
  brandVersion: "brand.version",
  defaultLocale: "i18n.default_locale",
  defaultTheme: "i18n.default_theme",
  cookieMaxAgeDays: "session.cookie_max_age_days",
  migrationCodePrefix: "session.migration_code_prefix",
  defaultMaxReplies: "resonance.default_max_replies",
  expandedMaxReplies: "resonance.expanded_max_replies",
  commentMaxPerUser: "comments.max_per_user",
  leaseDurationMinutes: "claiming.lease_duration_minutes",
  claimMaxActivePerResponder: "claiming.max_active_per_responder",
  claimMaxRequests: "claiming.max_requests",
  claimWindowSeconds: "claiming.window_seconds",
  claimMaxPerClient: "claiming.max_per_client",
  sseMaxStreamsPerIp: "streaming.max_streams_per_ip",
  deliveryDelaySeconds: "delivery.delivery_delay_seconds",
  readingDays: "reading.days",
  readingStart: "reading.start",
  readingEnd: "reading.end",
  adminLoginMaxRequests: "security.admin_login.max_requests",
  adminLoginWindowSeconds: "security.admin_login.window_seconds",
  writeLetterMaxRequests: "security.write_letter.max_requests",
  writeLetterWindowSeconds: "security.write_letter.window_seconds",
  coachReplyMaxRequests: "security.coach_reply.max_requests",
  coachReplyWindowSeconds: "security.coach_reply.window_seconds",
  trustCautionThreshold: "trust.caution_threshold",
  trustReplyBlockThreshold: "trust.reply_block_threshold",
  staffEnrollmentDays: "staff.enrollment_days",
  staffIdleLockMinutes: "staff.idle_lock_minutes",
  staffCodeAlone: "staff.code_alone",
  staffCodeBanDevice: "staff.code_ban_device",
  staffCodeBanAddress: "staff.code_ban_address",
  staffCodeBanTotal: "staff.code_ban_total",
  staffCodeBanDays: "staff.code_ban_days",
  originRetentionMonths: "compliance.origin_retention_months",
  troublingRetentionMonths: "compliance.troubling_retention_months",
  staffAccessLogRetentionMonths: "compliance.staff_access_log_retention_months",
  draftRetentionDays: "compliance.draft_retention_days",
  expiredMailboxLetterDays: "compliance.expired_mailbox_letter_days",
  mailboxRetentionMonths: "compliance.mailbox_retention_months",
  moderationLogRetentionMonths: "compliance.moderation_log_retention_months",
  backupRetentionDays: "compliance.backup_retention_days",
  preservationHoldDays: "compliance.preservation_hold_days",
  preservationExtensionDays: "compliance.preservation_extension_days",
  retentionAppealContact: "compliance.retention_appeal_contact",
  legalBasis: "compliance.legal_basis",
  dataMinimizationNotice: "compliance.data_minimization_notice",
  privacyOperatorName: "privacy.operator_name",
  privacyOfficerName: "privacy.officer_name",
  privacyContact: "privacy.contact",
  privacyAiProcessorName: "privacy.ai_processor_name",
  privacyAiProcessingRegion: "privacy.ai_processing_region",
  privacyAiProcessingCountry: "privacy.ai_processing_country",
  privacyPolicyEffectiveDate: "privacy.policy_effective_date",
  enableAi: "ai.enabled",
  enableAiRiskSafety: "ai.enable_risk_safety",
  enableAiAnonymization: "ai.enable_anonymization",
  enableAiReplyCoach: "ai.enable_reply_coach",
  enableAiWritingSparks: "ai.enable_writing_sparks",
  enableAiResonanceMatch: "ai.enable_resonance_match",
  enableAiTranslation: "ai.enable_translation",
  aiDefaultProvider: "ai.default_provider",
  aiModel: "ai.model",
  aiBaseUrl: "ai.base_url",
  aiTimeoutMs: "ai.timeout_ms",
  aiTemperature: "ai.temperature",
  aiMaxTokens: "ai.max_tokens",
  aiMonthlyBudgetUsd: "ai.monthly_budget_usd",
  aiInputPriceUsd: "ai.input_price_usd",
  aiOutputPriceUsd: "ai.output_price_usd",
  aiMaxPerUserDaily: "ai.max_per_user_daily",
  aiThinkingLevel: "ai.thinking_level",
  aiStoreInteractions: "ai.store_interactions",
  aiSystemPrompt: "ai.system_prompt",
  aiPromptRiskSafety: "ai.prompt_risk_safety",
  aiPromptAnonymization: "ai.prompt_anonymization",
  aiPromptReplyCoach: "ai.prompt_reply_coach",
  aiPromptWritingSparks: "ai.prompt_writing_sparks",
  aiPromptResonanceMatch: "ai.prompt_resonance_match",
  aiPromptTranslation: "ai.prompt_translation",
  enableChinaSupportInfo: "support_resources.enable_china_support_info"
};

/** These follow the release while nobody changed them: written into the file, the next release could not renew them. */
export const NAMED_WHEN_CHANGED: ReadonlySet<FileSetting> = new Set([
  "brandVersion",
  "aiBaseUrl",
  "aiSystemPrompt",
  "aiPromptRiskSafety",
  "aiPromptAnonymization",
  "aiPromptReplyCoach",
  "aiPromptWritingSparks",
  "aiPromptResonanceMatch",
  "aiPromptTranslation"
]);

/** `draft` as a `settings.toml` the server takes. */
export function settingsFile(draft: SystemSettings, factory: SystemSettings): string {
  const tables = new Map<string, string[]>();
  for (const [setting, name] of Object.entries(SETTINGS_FILE_NAMES) as Array<[FileSetting, string]>) {
    const value = draft[setting];
    if (NAMED_WHEN_CHANGED.has(setting) && value === factory[setting]) continue;
    const dot = name.lastIndexOf(".");
    const table = name.slice(0, dot);
    // A JSON string is a TOML basic string.
    const line = `${name.slice(dot + 1)} = ${typeof value === "string" ? JSON.stringify(value) : value}`;
    tables.set(table, [...(tables.get(table) ?? []), line]);
  }
  return [...tables].map(([table, lines]) => `[${table}]\n${lines.join("\n")}`).join("\n\n");
}
