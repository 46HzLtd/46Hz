// One typed function per hz-server operation the web UI uses (operationIds from shared/openapi/openapi.v1.json).
// Types come from ./types.gen.ts (generated; the OpenAPI document is the server truth).
import { api, type RequestOptions } from "./client";
import type {
  AccessLogListResponse,
  AccessLogReviewItem,
  AddPasskeyOptionsResponse,
  AddPasskeyRequest,
  AdminLetterDetail,
  AdminLetterListResponse,
  AdminLoginRequest,
  AdminLoginResponse,
  AdminReplyDetail,
  AdminReplyListResponse,
  AdminSessionResponse,
  AdminSettingsResponse,
  AdminUserListResponse,
  AiConnectionTestResult,
  AiTestConnectionRequest,
  ClaimResponse,
  CoachRequest,
  CoachResponse,
  CommentView,
  ComplianceIncidentPacket,
  ComplianceOverviewResponse,
  CompliancePacketRequest,
  ConfirmRequest,
  ConfirmResponse,
  CounselLetterDetailResponse,
  CounselLetterListResponse,
  CounselReplyRequest,
  CounselReplyResponse,
  CreateAccessLogReviewRequest,
  CreateCommentRequest,
  CreatePreservationHoldRequest,
  CreateProvisionRequest,
  CreateStaffRequest,
  DashboardResponse,
  DiagnosisPing,
  DiagnosisResponse,
  DisclosureCaseDto,
  EditableSystemSettings,
  EnrollOptionsRequest,
  EnrollRequest,
  ExpandResponse,
  FeedbackRequest,
  FeedbackResponse,
  HealthResponse,
  InboxResponse,
  LetterDetailResponse,
  LetterDraft,
  MeResponse,
  ModerateRequest,
  ModerateResponse,
  ModerationLogResponse,
  MyRecordsResponse,
  OnboardRequest,
  OnboardResponse,
  PasskeyCreationOptions,
  PasskeyRequestOptions,
  PoolResponse,
  PreferencesRequest,
  PreferencesResponse,
  PreservationHoldDto,
  PreviewRequest,
  ProvisionDetailResponse,
  ProvisionResponse,
  PublicConfig,
  RecordReceiptRequest,
  RecoverRequest,
  RecoverResponse,
  RegisterListResponse,
  RenamePasskeyRequest,
  ReplyContextResponse,
  ReplyTypeRequest,
  ReplyTypeResponse,
  ReportListResponse,
  RequestsOverviewResponse,
  RequestsReportResponse,
  RiskOverrideRequest,
  RotateCodeResponse,
  SettingsSavedResponse,
  StaffAccountSummary,
  StaffEventListResponse,
  StaffListResponse,
  StaffOwnAccountResponse,
  StaffPasskeyDto,
  StaffPasskeyListResponse,
  StaffPassphraseResponse,
  SubmitReplyRequest,
  SubmitReplyResponse,
  SupportResourceAdmin,
  SupportResourceListResponse,
  SupportResourceRequest,
  SupportResourcesResponse,
  SuspensionRequest,
  SuspensionResponse,
  UpdateNoticeRequest,
  UpdateStaffRequest,
  WritingSparksRequest,
  WritingSparksResponse
} from "./types.gen";

const seg = (id: string): string => encodeURIComponent(id);

// ---------------------------------------------------------------------------------------------------------------
// Platform

/** `GET /health` */
export const getHealth = (o?: RequestOptions) => api<HealthResponse>("/health", o);

/** `GET /config/public` — public live settings (brand, locales, caps, lease, validation bounds, AI flags). */
export const getPublicConfig = (o?: RequestOptions) => api<PublicConfig>("/config/public", o);

/** `GET /support-resources` — public; never fails because of the database (`degraded`). */
export const getSupportResources = (query: { region?: "KR" | "CN" } = {}, o?: RequestOptions) =>
  api<SupportResourcesResponse>("/support-resources", { ...o, query });

/** `GET /diagnosis` — public self-echo of what the server sees now (never 401, `Cache-Control: no-store`). */
export const getDiagnosis = (o?: RequestOptions) => api<DiagnosisResponse>("/diagnosis", o);

/** `GET /diagnosis/ping` — lightweight uncached server timestamp for latency and clock-offset checks. */
export const pingDiagnosis = (o?: RequestOptions) => api<DiagnosisPing>("/diagnosis/ping", o);

// ---------------------------------------------------------------------------------------------------------------
// Session (user)

/** `GET /session/me` — never 401; `user`/`staffRole` are null when absent. */
export const getMe = (o?: RequestOptions) => api<MeResponse>("/session/me", o);

/**
 * `POST /session/onboard` → 201, sets the HttpOnly session cookie; `migrationCode` is shown exactly once. Needs the
 * consent (`sensitiveConsent: true`, else 422) and its wording's version. `ageRange: "UNDER_14"` is refused with
 * `403 UNDER_14` and nothing is stored: the onboarding view never sends it (see lib/under14.ts).
 */
export const onboard = (body: OnboardRequest, o?: RequestOptions) =>
  api<OnboardResponse>("/session/onboard", { ...o, method: "POST", body });

/**
 * `GET /session/records` — what is kept about the caller (answered for a suspended user too): the consent, the
 * origin records with their clear columns and keep-until dates, sealed copies of deleted letters and visible
 * provisions. What is sealed never leaves the server.
 */
export const getMyRecords = (o?: RequestOptions) => api<MyRecordsResponse>("/session/records", o);

/** `POST /session/recover` — migration code → new device session (cookie). */
export const recoverSession = (body: RecoverRequest, o?: RequestOptions) =>
  api<RecoverResponse>("/session/recover", { ...o, method: "POST", body });

/** `POST /session/rotate-code` — returns the new plaintext code once. */
export const rotateMigrationCode = (o?: RequestOptions) =>
  api<RotateCodeResponse>("/session/rotate-code", { ...o, method: "POST" });

/** `POST /session/logout` → 204 (`all: true` revokes every device session). */
export const logout = (options: { all?: boolean } = {}, o?: RequestOptions) =>
  api<void>("/session/logout", { ...o, method: "POST", body: options.all ? { all: true } : {} });

/** `PATCH /session/preferences` — anonymous-capable; re-emits the locale/theme cookies. */
export const updatePreferences = (body: PreferencesRequest, o?: RequestOptions) =>
  api<PreferencesResponse>("/session/preferences", { ...o, method: "PATCH", body });

// ---------------------------------------------------------------------------------------------------------------
// Letters

/** `POST /letters/preview` → 201 draft (AI-processed, not yet submitted). */
export const previewLetter = (body: PreviewRequest, o?: RequestOptions) =>
  api<LetterDraft>("/letters/preview", { ...o, method: "POST", body });

/** `GET /letters/{id}/draft` — the author's DRAFT. */
export const getLetterDraft = (id: string, o?: RequestOptions) => api<LetterDraft>(`/letters/${seg(id)}/draft`, o);

/** `DELETE /letters/{id}/draft` → 204 (no moderation event). */
export const cancelLetterDraft = (id: string, o?: RequestOptions) =>
  api<void>(`/letters/${seg(id)}/draft`, { ...o, method: "DELETE" });

/** `POST /letters` — confirm a draft (`routedToSupport` decides the next page). */
export const confirmLetter = (body: ConfirmRequest, o?: RequestOptions) =>
  api<ConfirmResponse>("/letters", { ...o, method: "POST", body });

/** `GET /letters/inbox` */
export const getInbox = (query: { sentLimit?: number; receivedLimit?: number } = {}, o?: RequestOptions) =>
  api<InboxResponse>("/letters/inbox", { ...o, query });

/** `GET /letters/{id}` — author or responder view. */
export const getLetter = (id: string, o?: RequestOptions) => api<LetterDetailResponse>(`/letters/${seg(id)}`, o);

/** `DELETE /letters/{id}` → 204 (author). */
export const deleteLetter = (id: string, o?: RequestOptions) =>
  api<void>(`/letters/${seg(id)}`, { ...o, method: "DELETE" });

/** `POST /letters/{id}/claim` — idempotent lease refresh; safe under StrictMode double effects. */
export const claimLetter = (id: string, o?: RequestOptions) =>
  api<ClaimResponse>(`/letters/${seg(id)}/claim`, { ...o, method: "POST" });

/** `POST /letters/{id}/release` → 204 */
export const releaseLetter = (id: string, o?: RequestOptions) =>
  api<void>(`/letters/${seg(id)}/release`, { ...o, method: "POST" });

/** `GET /letters/{id}/reply-context` */
export const getReplyContext = (id: string, o?: RequestOptions) =>
  api<ReplyContextResponse>(`/letters/${seg(id)}/reply-context`, o);

/** `POST /letters/{id}/expand` (`409 ALREADY_EXPANDED` ⇒ treat as success). */
export const expandResonance = (id: string, o?: RequestOptions) =>
  api<ExpandResponse>(`/letters/${seg(id)}/expand`, { ...o, method: "POST" });

/** `PATCH /letters/{id}/reply-type` */
export const updateDesiredReplyType = (id: string, body: ReplyTypeRequest, o?: RequestOptions) =>
  api<ReplyTypeResponse>(`/letters/${seg(id)}/reply-type`, { ...o, method: "PATCH", body });

/** `POST /letters/{id}/comments` → 201 */
export const createComment = (letterId: string, body: CreateCommentRequest, o?: RequestOptions) =>
  api<CommentView>(`/letters/${seg(letterId)}/comments`, { ...o, method: "POST", body });

/** `DELETE /comments/{id}` → 204 */
export const deleteComment = (id: string, o?: RequestOptions) =>
  api<void>(`/comments/${seg(id)}`, { ...o, method: "DELETE" });

// ---------------------------------------------------------------------------------------------------------------
// Replies

/** `GET /reply-pool` — `language` = UI locale (AI match reasons are written in it). */
export const getReplyPool = (query: { limit?: number; language?: string } = {}, o?: RequestOptions) =>
  api<PoolResponse>("/reply-pool", { ...o, query });

/** `POST /replies/coach` */
export const coachReply = (body: CoachRequest, o?: RequestOptions) =>
  api<CoachResponse>("/replies/coach", { ...o, method: "POST", body });

/** `POST /replies` → 201 (`409 LEASE_REQUIRED` when the lease ended). */
export const submitReply = (body: SubmitReplyRequest, o?: RequestOptions) =>
  api<SubmitReplyResponse>("/replies", { ...o, method: "POST", body });

/** `POST /replies/{id}/feedback` → 201 (`409 FEEDBACK_EXISTS` ⇒ treat as saved). */
export const submitFeedback = (replyId: string, body: FeedbackRequest, o?: RequestOptions) =>
  api<FeedbackResponse>(`/replies/${seg(replyId)}/feedback`, { ...o, method: "POST", body });

/** `POST /ai/writing-sparks` */
export const writingSparks = (body: WritingSparksRequest, o?: RequestOptions) =>
  api<WritingSparksResponse>("/ai/writing-sparks", { ...o, method: "POST", body });

// ---------------------------------------------------------------------------------------------------------------
// Staff

/**
 * `POST /admin/login/options` — the challenge of a passkey sign-in (no account named: the authenticator offers its
 * discoverable passkeys). Not rate limited; the challenge answers once within `timeout` milliseconds.
 */
export const adminLoginOptions = (o?: RequestOptions) =>
  api<PasskeyRequestOptions>("/admin/login/options", { ...o, method: "POST" });

/**
 * `POST /admin/login` `{credential}` — a passkey assertion; sets the HttpOnly `46hz_admin` cookie. One
 * `401 INVALID_CREDENTIALS` for an unknown passkey, a failed check or a disabled account.
 */
export const adminLogin = (body: AdminLoginRequest, o?: RequestOptions) =>
  api<AdminLoginResponse>("/admin/login", { ...o, method: "POST", body });

/**
 * `POST /admin/enroll/options` `{passphrase}` — the creation options of an account's first passkey, found by its
 * enrollment words (`401 INVALID_CREDENTIALS` / `ENROLLMENT_EXPIRED`; counted by the sign-in limiter).
 */
export const staffEnrollOptions = (body: EnrollOptionsRequest, o?: RequestOptions) =>
  api<PasskeyCreationOptions>("/admin/enroll/options", { ...o, method: "POST", body });

/** `POST /admin/enroll` `{passphrase, credential}` — stores the passkey, uses the words up and signs the holder in. */
export const staffEnroll = (body: EnrollRequest, o?: RequestOptions) =>
  api<AdminLoginResponse>("/admin/enroll", { ...o, method: "POST", body });

/** `POST /admin/logout` → 204 */
export const adminLogout = (o?: RequestOptions) => api<void>("/admin/logout", { ...o, method: "POST" });

/** `GET /admin/session` — never 401; `account` is the signed-in staff account (or null). */
export const getAdminSession = (o?: RequestOptions) => api<AdminSessionResponse>("/admin/session", o);

/** `GET /admin/account` — the caller's own account (any role). */
export const getStaffAccount = (o?: RequestOptions) => api<StaffOwnAccountResponse>("/admin/account", o);

/** `GET /admin/account/passkeys` — the caller's passkeys (names and dates only), oldest first, with the form rules. */
export const listOwnStaffPasskeys = (o?: RequestOptions) => api<StaffPasskeyListResponse>("/admin/account/passkeys", o);

/**
 * `POST /admin/account/passkeys/options` — one challenge for adding a passkey: `stepUp` (a fresh check with one of the
 * caller's passkeys) first, then `creation` (`409 PASSKEY_LIMIT_REACHED`).
 */
export const addStaffPasskeyOptions = (o?: RequestOptions) =>
  api<AddPasskeyOptionsResponse>("/admin/account/passkeys/options", { ...o, method: "POST" });

/** `POST /admin/account/passkeys` → 201 `{stepUp, credential, nickname?}` — no session ends. */
export const addStaffPasskey = (body: AddPasskeyRequest, o?: RequestOptions) =>
  api<StaffPasskeyDto>("/admin/account/passkeys", { ...o, method: "POST", body });

/** `PATCH /admin/account/passkeys/{id}` `{nickname}` */
export const renameOwnStaffPasskey = (id: string, body: RenamePasskeyRequest, o?: RequestOptions) =>
  api<StaffPasskeyDto>(`/admin/account/passkeys/${seg(id)}`, { ...o, method: "PATCH", body });

/**
 * `DELETE /admin/account/passkeys/{id}` — ends the account's other sessions and re-issues this one (fresh cookie);
 * the last passkey is refused (`409 LAST_PASSKEY`).
 */
export const removeOwnStaffPasskey = (id: string, o?: RequestOptions) =>
  api<AdminLoginResponse>(`/admin/account/passkeys/${seg(id)}`, { ...o, method: "DELETE" });

/** `GET /admin/staff` (ADMIN) — every account by login id, with the form rules. */
export const listStaffAccounts = (o?: RequestOptions) => api<StaffListResponse>("/admin/staff", o);

/**
 * `POST /admin/staff` → 201 (ADMIN) — creates an ACTIVE account and returns its enrollment words once (they enroll
 * the first passkey, once, before `account.enrollmentExpiresAt`).
 */
export const createStaffAccount = (body: CreateStaffRequest, o?: RequestOptions) =>
  api<StaffPassphraseResponse>("/admin/staff", { ...o, method: "POST", body });

/** `PATCH /admin/staff/{id}` (ADMIN) — rename, role or status (`409 SELF_CHANGE_REFUSED` / `LAST_ADMIN`). */
export const updateStaffAccount = (id: string, body: UpdateStaffRequest, o?: RequestOptions) =>
  api<StaffAccountSummary>(`/admin/staff/${seg(id)}`, { ...o, method: "PATCH", body });

/** `POST /admin/staff/{id}/reset` (ADMIN) — removes every passkey, ends every sign-in, shows new enrollment words once. */
export const resetStaffAccount = (id: string, o?: RequestOptions) =>
  api<StaffPassphraseResponse>(`/admin/staff/${seg(id)}/reset`, { ...o, method: "POST" });

/** `GET /admin/staff/{id}/passkeys` (ADMIN) — another account's passkeys (names and dates only). */
export const listStaffPasskeys = (id: string, o?: RequestOptions) =>
  api<StaffPasskeyListResponse>(`/admin/staff/${seg(id)}/passkeys`, o);

/**
 * `DELETE /admin/staff/{id}/passkeys/{passkeyId}` (ADMIN) — ends the account's sessions; the last passkey may go
 * (the account then needs a reset). Your own account: `409 SELF_CHANGE_REFUSED` (use My account).
 */
export const removeStaffPasskey = (id: string, passkeyId: string, o?: RequestOptions) =>
  api<StaffAccountSummary>(`/admin/staff/${seg(id)}/passkeys/${seg(passkeyId)}`, { ...o, method: "DELETE" });

/** `GET /admin/staff/{id}/events` (ADMIN) — newest first. */
export const listStaffAccountEvents = (id: string, o?: RequestOptions) =>
  api<StaffEventListResponse>(`/admin/staff/${seg(id)}/events`, o);

/** `GET /admin/dashboard` (`tz` = browser IANA zone, `month` = `YYYY-MM`). */
export const getAdminDashboard = (query: { tz?: string; month?: string } = {}, o?: RequestOptions) =>
  api<DashboardResponse>("/admin/dashboard", { ...o, query });

export interface AdminLetterQuery {
  status?: string;
  risk?: string;
  filter?: string;
  tag?: string;
  sort?: string;
  date?: string;
  month?: string;
  page?: number;
  pageSize?: number;
  tz?: string;
  /** `PEER` (the server's default) or `COUNSELOR` (letters of people aged 14 to 17); never both at once. */
  pool?: string;
}

/** `GET /admin/letters` (`pool` defaults to `PEER`: the counselor pool is listed only when asked for). */
export const listAdminLetters = (query: AdminLetterQuery = {}, o?: RequestOptions) =>
  api<AdminLetterListResponse>("/admin/letters", { ...o, query: { ...query } });

/** `GET /admin/letters/{id}` */
export const getAdminLetter = (id: string, o?: RequestOptions) =>
  api<AdminLetterDetail>(`/admin/letters/${seg(id)}`, o);

/** `POST /admin/letters/{id}/risk` — quick risk override. */
export const overrideLetterRisk = (id: string, body: RiskOverrideRequest, o?: RequestOptions) =>
  api<ModerateResponse>(`/admin/letters/${seg(id)}/risk`, { ...o, method: "POST", body });

/** `POST /admin/moderate` — letter or reply status/risk decision. */
export const moderate = (body: ModerateRequest, o?: RequestOptions) =>
  api<ModerateResponse>("/admin/moderate", { ...o, method: "POST", body });

/** `risk` filters by the automatic screen's result (replies from before screening match none). */
export type AdminReplyQuery = Omit<AdminLetterQuery, "tag" | "pool">;

/** `GET /admin/replies` */
export const listAdminReplies = (query: AdminReplyQuery = {}, o?: RequestOptions) =>
  api<AdminReplyListResponse>("/admin/replies", { ...o, query: { ...query } });

/** `GET /admin/replies/{id}` */
export const getAdminReply = (id: string, o?: RequestOptions) =>
  api<AdminReplyDetail>(`/admin/replies/${seg(id)}`, o);

// ---------------------------------------------------------------------------------------------------------------
// Counselor console (COUNSELOR | ADMIN; a MODERATOR gets 403 `FORBIDDEN`). The letters of people aged 14 to 17: the
// processed (masked) text only, never the raw text, the author or an origin. Every call is in the staff access log.

/** Which part of the counselor queue to list: no counselor answered it yet (the default), answered, or both. */
export type CounselQueueState = "unanswered" | "answered" | "all";

/** `GET /admin/counsel/letters?state=` — HIGH first, then oldest first (at most 200). */
export const listCounselLetters = (query: { state?: CounselQueueState } = {}, o?: RequestOptions) =>
  api<CounselLetterListResponse>("/admin/counsel/letters", { ...o, query });

/** `GET /admin/counsel/letters/{id}` — one queue letter and the counselor replies to it (`404` outside the queue). */
export const getCounselLetter = (id: string, o?: RequestOptions) =>
  api<CounselLetterDetailResponse>(`/admin/counsel/letters/${seg(id)}`, o);

/**
 * `POST /admin/counsel/replies` → 201 — sent as written (no coaching, screening or masking), delivered after the live
 * delivery delay. `409 ALREADY_REPLIED` (one reply per counselor per letter), `409 CONFLICT` (the account's first reply
 * raced: send again), `404` outside the queue.
 */
export const submitCounselReply = (body: CounselReplyRequest, o?: RequestOptions) =>
  api<CounselReplyResponse>("/admin/counsel/replies", { ...o, method: "POST", body });

/** `GET /admin/reports` */
export const listReports = (query: { limit?: number } = {}, o?: RequestOptions) =>
  api<ReportListResponse>("/admin/reports", { ...o, query });

/** `GET /admin/users` (ADMIN) */
export const listAdminUsers = (query: { limit?: number } = {}, o?: RequestOptions) =>
  api<AdminUserListResponse>("/admin/users", { ...o, query });

/** `POST /admin/users/{id}/suspend` (ADMIN) */
export const suspendUser = (id: string, body: SuspensionRequest, o?: RequestOptions) =>
  api<SuspensionResponse>(`/admin/users/${seg(id)}/suspend`, { ...o, method: "POST", body });

/** `POST /admin/users/{id}/unsuspend` (ADMIN) */
export const unsuspendUser = (id: string, body: SuspensionRequest, o?: RequestOptions) =>
  api<SuspensionResponse>(`/admin/users/${seg(id)}/unsuspend`, { ...o, method: "POST", body });

/** `GET /admin/support-resources` (ADMIN) */
export const listAdminSupportResources = (o?: RequestOptions) =>
  api<SupportResourceListResponse>("/admin/support-resources", o);

/** `POST /admin/support-resources` → 201 (ADMIN) */
export const createSupportResource = (body: SupportResourceRequest, o?: RequestOptions) =>
  api<SupportResourceAdmin>("/admin/support-resources", { ...o, method: "POST", body });

/** `PUT /admin/support-resources/{id}` (ADMIN) */
export const updateSupportResource = (id: string, body: SupportResourceRequest, o?: RequestOptions) =>
  api<SupportResourceAdmin>(`/admin/support-resources/${seg(id)}`, { ...o, method: "PUT", body });

/** `DELETE /admin/support-resources/{id}` → 204 (ADMIN) */
export const deleteSupportResource = (id: string, o?: RequestOptions) =>
  api<void>(`/admin/support-resources/${seg(id)}`, { ...o, method: "DELETE" });

/** `GET /admin/moderation-log` */
export const getModerationLog = (
  query: { limit?: number; targetType?: string; targetId?: string } = {},
  o?: RequestOptions
) => api<ModerationLogResponse>("/admin/moderation-log", { ...o, query });

/** `GET /admin/compliance` — rows carry an origin summary (when, client, seal state), never an address. */
export const getComplianceOverview = (query: { limit?: number } = {}, o?: RequestOptions) =>
  api<ComplianceOverviewResponse>("/admin/compliance", { ...o, query });

/** `POST /admin/compliance-packet` (disabled: the server refuses every caller, ADMIN included, with 403 `FORBIDDEN`). */
export const exportCompliancePacket = (body: CompliancePacketRequest, o?: RequestOptions) =>
  api<ComplianceIncidentPacket>("/admin/compliance-packet", { ...o, method: "POST", body });

export type AccessLogQuery = {
  staffId?: string;
  loginId?: string;
  from?: string;
  to?: string;
  page?: number;
  pageSize?: number;
};

/** `GET /admin/access-log` (ADMIN) — paged staff access log, retention and append-only reviews. */
export const listAccessLogs = (query: AccessLogQuery = {}, o?: RequestOptions) =>
  api<AccessLogListResponse>("/admin/access-log", { ...o, query });

/** `POST /admin/access-log/reviews` (ADMIN) — append-only monthly representative review mark. */
export const createAccessLogReview = (body: CreateAccessLogReviewRequest = {}, o?: RequestOptions) =>
  api<AccessLogReviewItem>("/admin/access-log/reviews", { ...o, method: "POST", body });

// ---------------------------------------------------------------------------------------------------------------
// Requests from authorities (P9): only the representative's account (the one ADMIN the server console marked) is
// answered; every other staff account gets 403 `FORBIDDEN`. Nothing here carries a sealed value in clear.

/** `GET /admin/requests` — preservation requests and provisions (newest first), the register's chain check, the live settings and the seal keys. */
export const getRequestsOverview = (o?: RequestOptions) => api<RequestsOverviewResponse>("/admin/requests", o);

/** `POST /admin/requests/holds` → 201 — records a preservation request: opens nothing, stops the scheduled deletion of what it names. */
export const createPreservationHold = (body: CreatePreservationHoldRequest, o?: RequestOptions) =>
  api<PreservationHoldDto>("/admin/requests/holds", { ...o, method: "POST", body });

/** `POST /admin/requests/holds/{id}/extend` — the one extension (`409 CONFLICT` `hold: already_extended | ended`). */
export const extendPreservationHold = (id: string, o?: RequestOptions) =>
  api<PreservationHoldDto>(`/admin/requests/holds/${seg(id)}/extend`, { ...o, method: "POST" });

/** `POST /admin/requests/holds/{id}/release` — ends the request now (`409 CONFLICT` `hold: ended`). */
export const releasePreservationHold = (id: string, o?: RequestOptions) =>
  api<PreservationHoldDto>(`/admin/requests/holds/${seg(id)}/release`, { ...o, method: "POST" });

/**
 * `POST /admin/requests/provisions` → 201 (`Cache-Control: no-store`) — makes a bundle of sealed values with a signed
 * manifest and writes its register entry in the same transaction. `bundleBase64` is the only copy the server ever
 * hands out: keep it in component state until it is saved, never in storage or the URL.
 */
export const createProvision = (body: CreateProvisionRequest, o?: RequestOptions) =>
  api<ProvisionResponse>("/admin/requests/provisions", { ...o, method: "POST", body });

/** `GET /admin/requests/provisions/{id}` — one provision and which sealed values left (never a value, never the bundle again). */
export const getProvision = (id: string, o?: RequestOptions) =>
  api<ProvisionDetailResponse>(`/admin/requests/provisions/${seg(id)}`, o);

/** `POST /admin/requests/provisions/{id}/receipt` — files the SHA-256 of the scanned receipt (`409 CONFLICT` `receipt: exists`). */
export const recordProvisionReceipt = (id: string, body: RecordReceiptRequest, o?: RequestOptions) =>
  api<DisclosureCaseDto>(`/admin/requests/provisions/${seg(id)}/receipt`, { ...o, method: "POST", body });

/** `PUT /admin/requests/provisions/{id}/notice` — the whole notice state: from when the person sees it, and the secrecy flag. */
export const updateProvisionNotice = (id: string, body: UpdateNoticeRequest, o?: RequestOptions) =>
  api<DisclosureCaseDto>(`/admin/requests/provisions/${seg(id)}/notice`, { ...o, method: "PUT", body });

/** `GET /admin/requests/register` — entries after `afterSeq`, oldest first, with the chain check of the whole register. */
export const listRegisterEntries = (query: { afterSeq?: number; limit?: number } = {}, o?: RequestOptions) =>
  api<RegisterListResponse>("/admin/requests/register", { ...o, query });

/** `GET /admin/requests/report` — counts over `[from, to)` for the half-yearly report (no id, no content). */
export const getRequestsReport = (query: { from: string; to: string }, o?: RequestOptions) =>
  api<RequestsReportResponse>("/admin/requests/report", { ...o, query });

/** `GET /admin/settings` — `aiApiKey` is always redacted. */
export const getAdminSettings = (o?: RequestOptions) => api<AdminSettingsResponse>("/admin/settings", o);

/** `PUT /admin/settings` (ADMIN) — partial merge; omit `aiApiKey` (or send `********`) to keep the stored key. */
export const updateAdminSettings = (body: Partial<EditableSystemSettings>, o?: RequestOptions) =>
  api<SettingsSavedResponse>("/admin/settings", { ...o, method: "PUT", body });

/** `POST /admin/settings/reset` (ADMIN) */
export const resetAdminSettings = (o?: RequestOptions) =>
  api<SettingsSavedResponse>("/admin/settings/reset", { ...o, method: "POST" });

/** `POST /admin/ai/test-connection` (ADMIN) */
export const testAiConnection = (body: AiTestConnectionRequest, o?: RequestOptions) =>
  api<AiConnectionTestResult>("/admin/ai/test-connection", { ...o, method: "POST", body });
