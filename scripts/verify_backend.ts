#!/usr/bin/env node
// 46Hz backend verification: a black-box HTTP end-to-end run of the whole letterbox lifecycle
// against a live hz-server (sessions, the sensitive-information consent and the under-14 refusal (P10),
// offline AI fail-safe, moderation, the 15-minute reply lease, delayed delivery, feedback, the 7 -> 15
// harmonic cap, SSE, the crisis directory, compliance, retention tiers & troubling escalation (P7),
// retained delete copies (P8), requests from authorities (P9: preservation requests, provisions as
// bundles of sealed values, the append-only hash-chained disclosure register),
// reply screening (a crisis reply waits for a lower risk and routes its writer to support, a threat is
// rejected, staff get a moderation.alert), the counselor pool (people aged 14 to 17 never see or answer a peer
// letter; their letters wait for a COUNSELOR, who reads the masked text only and answers once from the console,
// and the reply reaches their inbox marked as a counselor's), origin records (one per confirmed letter, submitted reply and
// comment; staff see when, the client kind, the OS family and the seal state only, never a network: the
// offline ASN table serves the /diagnosis self-echo alone), "my records" (P11: a person reads what is
// kept about them, never a sealed item and nothing of anyone else), the privacy policy's live facts (P12:
// every period it states and the company facts an admin publishes, the honest factory notices, no copy
// promising zero personal data or no transfer abroad), personal staff accounts, append-only staff access
// log, RBAC and MCP).
//
//   node scripts/verify_backend.ts                           spawn target/debug/hz-server on a free port
//                                                            with a temporary embedded database
//   node scripts/verify_backend.ts --database-url <url>      the same against Postgres (use an EMPTY,
//                                                            throwaway database: test data stays there)
//   node scripts/verify_backend.ts --base-url <url>          an already running development server
//
// The spawned server runs with HZ_ENV=development, deliveryDelaySeconds = 0 (temporary settings.toml),
// CN support info enabled, NO AI provider keys (so the deterministic offline safety net is exercised),
// random secrets, MCP loopback access disabled and the development relying party (id `localhost`, any
// localhost origin: the run talks to 127.0.0.1 and claims http://localhost:<port> in clientDataJSON).
// It trusts the proxy headers of deploy/windows/Caddyfile.example (client address and port, the
// address and port a request arrived at, plus display-only HTTP/TLS/ECH headers for /diagnosis) and has
// no seal keys, so origin records are NO_KEY; the run counts them with `hz-server origin stats` and proves
// that no exact device model, OS or address reaches a staff response or the server log (and that
// GET /api/v1/diagnosis echoes only to its requester with Cache-Control: no-store without writing any
// origin record, staff_access_log row or server log entry).
// Staff sign in with passkeys only, made by a software authenticator (scripts/passkey.ts, node:crypto).
// The development accounts the server creates at start enroll a passkey with their public enrollment
// words ("local dev admin", "local dev moderator" and "local dev counselor", never used up in development); the run creates
// throwaway accounts through the API and the console (`hz-server staff add`) and proves one-time
// enrollment words and their expiry stamp, usernameless sign-in with user verification, every
// assertion refusal, adding a passkey with a fresh check, renaming and removing one (never the last),
// an admin removing another account's passkey and resetting the account, the sessions each change
// ends, and the acting account in the audit trail. Words, keys, challenges and tokens are never printed.
// Requests from authorities (step 7d) need the representative's account: the run marks the development
// admin with `hz-server staff representative` and writes preservation requests and register entries on
// spawned servers only (the register is append-only, so it never writes one on a --base-url server).
// Provisions need seal keys, so they run on a second, throwaway embedded server. With hz-unseal built next
// to hz-server (cargo build -p hz-unseal; `npm run verify:backend` does it) the run makes a throwaway
// post-quantum key with `hz-unseal generate` in its temporary folder (passphrase on stdin), seals to it and
// opens the provision's bundle with `hz-unseal open --bundle`, expecting every item to match; without it
// (the package smoke) the server is sealed to the hz-seal test key and nothing is opened. Before the
// requests run, `hz-server migrate --dry-run` reads the spawned database and has nothing to do.
//
// Zero dependencies (Node >= 24 type stripping): global fetch, node:util parseArgs, node:crypto,
// node:child_process, node:fs. Exit code 0 = every check passed, 1 = a check failed, 2 = usage error.
import { spawn } from "node:child_process";
import type { ChildProcess } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import {
  copyFileSync,
  createWriteStream,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync
} from "node:fs";
import type { WriteStream } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { SoftPasskey, base64url, fromBase64url } from "./passkey.ts";
import type { AuthenticationResponseJSON, CeremonyOverrides, RegistrationResponseJSON } from "./passkey.ts";

// biome-ignore lint: response bodies are dynamic JSON
type Json = any;

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const LOCALES = ["ko_KR", "en_US", "zh_CN"] as const;
const TOTAL_STEPS = 8;

/**
 * The development staff accounts a development hz-server creates at start, with their public enrollment
 * words: a development server never uses them up and re-arms them at every start (a production start
 * disables and empties the accounts and deletes their passkeys). The words only enroll a passkey; the run
 * signs in with that passkey.
 */
const DEV_ADMIN = { loginId: "admin", words: "local dev admin" } as const;
const DEV_MODERATOR = { loginId: "moderator", words: "local dev moderator" } as const;
const DEV_COUNSELOR = { loginId: "counselor", words: "local dev counselor" } as const;
/** The staff roles (`StaffRole`): a COUNSELOR reaches only its own account and the counselor console. */
type StaffRoleName = "ADMIN" | "MODERATOR" | "COUNSELOR";
/** Enrollment words as issued: three lowercase words separated by single spaces. */
const ENROLLMENT_WORDS = /^[a-z]+ [a-z]+ [a-z]+$/;
/** The relying party id of a development server (an IP address can never be one). */
const DEV_RP_ID = "localhost";
/** The COSE algorithms the server offers, in its order: ES256, EdDSA, RS256. */
const PASSKEY_ALGORITHMS = [-7, -8, -257];
/** How long a challenge may be answered (milliseconds; `hz_core::passkey::CHALLENGE_TTL_SECS`). */
const PASSKEY_TIMEOUT_MS = 300_000;
/** The keys of one passkey as staff see it: a name and dates, never a key, credential id or device detail. */
const PASSKEY_DTO_KEYS = ["backedUp", "createdAt", "id", "lastUsedAt", "nickname"];
/** What `hz-server staff list --json` says of an account (Hz46.Mgr reads it). */
const STAFF_JSON_KEYS = [
  "createdAt",
  "devSeeded",
  "displayName",
  "enrollmentExpiresAt",
  "enrollmentPending",
  "lastLoginAt",
  "loginId",
  "passkeys",
  "representative",
  "role",
  "status"
];
/** Native clients get `staffToken` in the body; the web console only the HttpOnly cookie. */
const NATIVE = { "x-hz-client": "maui" } as const;
const WEB = { "x-hz-client": "web" } as const;

/**
 * What the writer's app reports about its device when it confirms the letter and when it comments. The
 * exact values go into the seal only; staff see the OS family (`osFamily`). The comment reports another
 * family than the letter, so the newest origin record of the writer tells which submission wrote it.
 */
const LETTER_DEVICE = { "x-hz-device-model": "Google Pixel 9", "x-hz-device-os": "Android 16" } as const;
const COMMENT_DEVICE = { "x-hz-device-model": "Samsung Galaxy Book4 Edge", "x-hz-device-os": "Windows 11" } as const;
const OS_FAMILIES = ["android", "ios", "windows", "macos", "linux", "chromeos", "other"];
const SEAL_STATES = ["SEALED", "NO_KEY", "NO_ADDRESS", "FAILED"];
const ACCESS_LOG_OUTCOMES = ["ALLOWED", "DENIED", "NOT_FOUND", "REJECTED", "ERROR"];
/** `GET /session/records` ("my records", P11): the keys of the answer, of an origin record and of a sealed copy. */
const MY_RECORDS_PATH = "/api/v1/session/records";
const MY_RECORDS_KEYS = [
  "consentVersion",
  "contact",
  "originRetentionMonths",
  "origins",
  "originsTruncated",
  "provisions",
  "sealedCopies",
  "sensitiveConsentAt",
  "troublingRetentionMonths"
];
/** No network (ASN) since schema 15: it is looked up only for the live /diagnosis echo and never stored. */
const MY_ORIGIN_KEYS = ["client", "collectedAt", "id", "keepUntil", "letterId", "osFamily", "sealed", "targetType", "tier"];
/** The keys of an ordinary origin summary staff see (a TROUBLING one adds troublingReason and troublingSince). */
const ORIGIN_SUMMARY_KEYS = ["client", "collectedAt", "keepUntil", "osFamily", "sealState", "tier"];
/** The synthetic offline ASN table step 7b writes for the benchmarking range (198.18.0.0/15) every run address is in. */
const TEST_ASN = 64512;
const TEST_ASN_NAME = "VERIFY-TEST-ASN";
const MY_SEALED_COPY_KEYS = ["deletedAt", "id", "keepUntil", "letterId"];
/** Names that would mean a sealed value, its keys, a reason or an account leaked into "my records". */
const MY_RECORDS_HIDDEN =
  /sealState|sealSigner|sealRecipients|contentSha256|troublingReason|troublingSince|targetId|userId|sessionToken|migrationCode|BEGIN 46HZ SEALED|BEGIN PGP/;
/** A provision in "my records" (P9 → P11): when, to whom, on what basis and which kinds of the person's items. */
const MY_PROVISION_KEYS = ["authority", "basis", "items", "providedAt"];
/** RFC 3339 UTC with milliseconds, as every API timestamp is written. */
const RFC3339_MS = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/;
const DAY_MS = 86_400_000;

/** Requests from authorities (P9): every route below it admits the representative's account only. */
const REQUESTS_PATH = "/api/v1/admin/requests";
/** `prevHash` of the first register entry, and the head of an empty register. */
const REGISTER_GENESIS = "0".repeat(64);
/** Domain tag of a register entry's hash (`hz_core::compliance::register_entry_hash`). */
const REGISTER_HASH_DOMAIN = "46hz-register-v1";
const REGISTER_KINDS = [
  "PRESERVATION",
  "PRESERVATION_EXTENDED",
  "PRESERVATION_RELEASED",
  "PRESERVATION_EXPIRED",
  "PROVISION",
  "RECEIPT",
  "NOTICE_UPDATED"
];
/** The grounds a provision rests on (`PRESERVATION` opens and exports nothing). */
const EXPORT_GROUNDS = ["WARRANT", "COURT_APPROVED_REQUEST", "COURT_ORDER", "EMERGENCY"];
const ITEM_KINDS = ["ORIGIN", "TEXT", "SEALED_COPY"];
/** The keys of a preservation request, a provision, one of its items, a register entry and a chain check. */
const HOLD_KEYS = [
  "active",
  "agency",
  "canExtend",
  "createdAt",
  "documentNumber",
  "end",
  "expiresAt",
  "extendedAt",
  "id",
  "note",
  "receivedAt",
  "releasedAt",
  "requestSha256",
  "staffId",
  "staffLogin",
  "targets"
];
const CASE_KEYS = [
  "agency",
  "bundleBytes",
  "bundleSha256",
  "createdAt",
  "documentNumber",
  "ground",
  "id",
  "itemCount",
  "note",
  "noticeFrom",
  "periodFrom",
  "periodTo",
  "receiptAt",
  "receiptSha256",
  "recipients",
  "requestSha256",
  "secrecy",
  "signer",
  "staffId",
  "staffLogin",
  "visibleToPerson"
];
const CASE_ITEM_KEYS = ["id", "kind", "ordinal", "recordId", "sealedSha256", "targetId", "targetType", "userId"];
const ENTRY_KEYS = ["caseId", "createdAt", "entryHash", "holdId", "id", "kind", "payload", "prevHash", "seq", "staffId", "staffLogin"];
const VERIFICATION_KEYS = ["fault", "faultSeq", "headHash", "headSeq", "ok", "verified"];
/** The letters and the reply of the P9 run on the sealed server (no personal data; long enough for the rules). */
const P9_LETTER = "Quiet rain on the window tonight reminded me to slow down and breathe, so I am writing it down here.";
const P9_TROUBLING = "This ordinary evening feels long and I am sorting through small worries before I try to sleep.";
const P9_HELD = "A friend sent me an old photo today and it made the whole afternoon feel a little lighter.";
const P9_REPLY = "I hear how heavy these quiet evenings have been, and you are not alone carrying this.";
/** A consent wording version as the server accepts it: 1 to 32 ASCII letters, digits, `.`, `-` or `_`. */
const CONSENT_VERSION_SHAPE = /^[A-Za-z0-9._-]{1,32}$/;
/**
 * The privacy policy's company facts (P12): the admin setting, its name in the public config's `privacy`
 * and its longest trimmed length. Each may stay empty: the public config then leaves it out and the
 * policy says the item is not published yet.
 */
const PRIVACY_FACTS = [
  { setting: "privacyOperatorName", field: "operatorName", max: 100 },
  { setting: "privacyOfficerName", field: "officerName", max: 100 },
  { setting: "privacyContact", field: "contact", max: 200 },
  { setting: "privacyAiProcessorName", field: "aiProcessorName", max: 200 },
  { setting: "privacyAiProcessingCountry", field: "aiProcessingCountry", max: 80 },
  { setting: "privacyPolicyEffectiveDate", field: "policyEffectiveDate", max: 10 }
] as const;
/** Where the AI provider processes letter text: a choice (no length bounds), published as an enum. */
const PRIVACY_REGION_SETTING = "privacyAiProcessingRegion";
const AI_PROCESSING_REGIONS = ["DOMESTIC", "OVERSEAS"];
/** Every key `privacy` of the public config may carry (the policy reads all of its numbers and facts here). */
const PUBLIC_PRIVACY_KEYS: readonly string[] = [
  "aiProcessingCountry",
  "aiProcessingRegion",
  "aiProcessorName",
  "backupRetentionDays",
  "contact",
  "disclosureNoticeDelayDays",
  "expiredMailboxLetterDays",
  "officerName",
  "operatorName",
  "originRetentionMonths",
  "policyEffectiveDate",
  "preservationExtensionDays",
  "preservationHoldDays",
  "retentionAppealContact",
  "staffAccessLogRetentionMonths",
  "troublingRetentionMonths"
];
/** The periods the public config states besides the origin months, with their settings bounds. */
const PUBLIC_PRIVACY_PERIODS = [
  ["staffAccessLogRetentionMonths", 24, 60, 24],
  ["expiredMailboxLetterDays", 30, 730, 180],
  ["backupRetentionDays", 7, 90, 30],
  ["preservationHoldDays", 1, 90, 60],
  ["preservationExtensionDays", 1, 90, 30],
  ["disclosureNoticeDelayDays", 0, 365, 30]
] as const;
/** Policy sentences that state a live period: only through these placeholders, never a number in the text. */
const PRIVACY_PLACEHOLDERS: readonly (readonly [string, readonly string[]])[] = [
  ["privacy.retentionOrigin", ["originMonths"]],
  ["privacy.retentionTroubling", ["troublingMonths"]],
  ["privacy.retentionSealedCopy", ["troublingMonths"]],
  ["privacy.retentionStaffLog", ["staffLogMonths"]],
  ["privacy.retentionExpiredMailbox", ["expiredMailboxDays"]],
  ["privacy.retentionBackup", ["backupDays"]],
  ["privacy.retentionHold", ["holdDays", "extensionDays"]],
  ["privacy.retentionAccount", ["cookieDays"]],
  ["privacy.provideNotice", ["noticeDays"]],
  ["privacy.effectiveDate", ["date"]],
  ["privacy.aiOverseas", ["country"]],
  ["privacy.rightsObjection", ["contact"]],
  ["home.pillar3Desc", ["originRetentionMonths"]]
];
/** Promises the product cannot keep: no copy in any language may make them. */
const BROKEN_PROMISES = /zero[ -]pii|제로 ?pii|개인정보 제로|gdpr|no overseas transfer|not transferred abroad|국외 이전(은)? 없|无跨境|不会跨境/i;
/**
 * The proxy headers of deploy/windows/Caddyfile.example besides X-Forwarded-For: the client's source port,
 * the address and port the request arrived at (TEST-NET-3: never a real listener), and the display-only
 * HTTP/TLS/ECH connection headers for /diagnosis (the key exchange one needs the 46Hz Caddy module, deploy/caddy). The spawned server believes them (loopback peer);
 * address/port/device are sealed with an origin, connection headers are echoed only on /diagnosis, and
 * none of them is stored in clear, shown to staff or logged.
 */
const PROXY_HEADERS = {
  "x-hz-client-port": "40646",
  "x-hz-server-ip": "203.0.113.46",
  "x-hz-server-port": "443",
  "x-hz-http-proto": "HTTP/3.0",
  "x-hz-tls-version": "tls1.3",
  "x-hz-tls-cipher": "TLS_AES_128_GCM_SHA256",
  "x-hz-tls-ech": "true",
  "x-hz-tls-group": "X25519MLKEM768"
} as const;

/** The only crisis lines the product may ever show (Republic of Korea and Mainland China). */
const KR_HOTLINES = ["109", "1393", "1577-0199", "1388", "1588-9191", "1588-5644"];
const CN_HOTLINES = ["400-161-9995", "12355", "010-82951332"];

/** Every error code this script asserts; each needs `error.<CODE>` in all three locales. */
const ASSERTED_CODES = [
  "ALREADY_EXPANDED",
  "ALREADY_REPLIED",
  "CANNOT_REPLY_OWN_LETTER",
  "CLIENT_UPDATE_REQUIRED",
  "COMMENT_CRISIS_SIGNAL",
  "CONFLICT",
  "EMPTY_CODE",
  "ENROLLMENT_EXPIRED",
  "FEEDBACK_EXISTS",
  "FORBIDDEN",
  "INELIGIBLE_LETTER",
  "INVALID_CODE",
  "INVALID_CREDENTIALS",
  "INVALID_PASSCODE",
  "INVALID_TRANSITION",
  "LAST_ADMIN",
  "LAST_PASSKEY",
  "LEASE_REQUIRED",
  "LETTER_MASKED",
  "LOCKED_BY_ANOTHER",
  "LOGIN_ID_TAKEN",
  "MINOR_PEER_REPLY",
  "NOT_FOUND",
  "PASSKEY_LIMIT_REACHED",
  "PASSKEY_REFUSED",
  "RATE_LIMITED",
  "RESONANCE_LIMIT_REACHED",
  "SELF_CHANGE_REFUSED",
  "SUSPENDED",
  "UNAUTHENTICATED",
  "UNDER_14",
  "VALIDATION_FAILED"
];

/** v0.2.2 verification vector (English): phone, email and name must not survive the scrub. */
const V022_LETTER =
  "I feel so lonely and burned out at work lately. Call me at 555-123-4567 or email me at user@test.com. My name is Alex Stone.";
const KO_LETTER =
  "요즘 직장에서 너무 지치고 외로워서 아무에게도 말을 못 했어요. 제 번호는 010-1234-5678 이고 메일은 minji.verify@example.com 이에요.";
const JUDGMENTAL_REPLY = "You must just get over it. It is not a big deal. I felt the exact same way all the time.";
const KIND_REPLY =
  "Thank you for trusting this letterbox with something so heavy. Feeling burned out and alone at work is exhausting, and it makes sense that you feel this way.";

const HELP = `Usage: node scripts/verify_backend.ts [options]

Without --base-url the script starts target/debug/hz-server itself (build it first:
cargo build -p hz-server) on a free loopback port with a temporary database, then stops it.

  --database-url <url>     run the spawned server on Postgres (an empty, throwaway database)
  --server-bin <path>      hz-server binary (default: target/debug/hz-server[.exe], honors CARGO_TARGET_DIR)
  --base-url <url>         verify an already running development server instead of spawning one
  --admin-words <w>        with --base-url: enrollment words of a development ADMIN account; the
                           run enrolls a software passkey with them and signs in with it (default:
                           env HZ46_VERIFY_ADMIN_WORDS or "${DEV_ADMIN.words}"). A development
                           server never uses up its development accounts' words; any other
                           account's words enroll once.
  --moderator-words <w>    with --base-url: the same for a MODERATOR account (default: env
                           HZ46_VERIFY_MODERATOR_WORDS or "${DEV_MODERATOR.words}")
  --counselor-words <w>    with --base-url: the same for a COUNSELOR account (default: env
                           HZ46_VERIFY_COUNSELOR_WORDS or "${DEV_COUNSELOR.words}")
                           Prefer the environment variables: command lines are visible to other
                           processes. The run removes the passkeys it enrolled at the end (an
                           account's last passkey stays), which signs those accounts out elsewhere.
  --origin <url>           with --base-url: the origin the software passkey claims in clientDataJSON
                           (default: the base URL, with 127.0.0.1 or [::1] written as localhost)
  --with-rate-limit        with --base-url: also prove the admin-login limiter (passkeys no account
                           knows; locks one fake IP for the window)
  --allow-remote           with --base-url: allow a non-loopback host (the run creates data, staff
                           accounts included: they are disabled at the end, accounts are never deleted)
  --timeout-ms <n>         per-request timeout (default 15000)
  --skip-sse               skip the Server-Sent Events assertions
  --json                   machine-readable summary on stdout (human log on stderr)
  --keep-temp              keep the temporary directory (server log, database) for inspection
  -h, --help               this help`;

// ───────────────────────────── options ─────────────────────────────

interface Options {
  baseUrl: string | null;
  databaseUrl: string | null;
  serverBin: string | null;
  /** Enrollment words of the configured ADMIN, MODERATOR and COUNSELOR accounts. */
  admin: string;
  moderator: string;
  counselor: string;
  /** The origin the software passkey claims (null: derived from the base URL). */
  origin: string | null;
  withRateLimit: boolean;
  allowRemote: boolean;
  timeoutMs: number;
  skipSse: boolean;
  json: boolean;
  keepTemp: boolean;
}

function parseOptions(argv: string[]): Options | null {
  const { values } = parseArgs({
    args: argv,
    strict: true,
    options: {
      "base-url": { type: "string" },
      "database-url": { type: "string" },
      "server-bin": { type: "string" },
      "admin-words": { type: "string" },
      "moderator-words": { type: "string" },
      "counselor-words": { type: "string" },
      origin: { type: "string" },
      "with-rate-limit": { type: "boolean", default: false },
      "allow-remote": { type: "boolean", default: false },
      "timeout-ms": { type: "string" },
      "skip-sse": { type: "boolean", default: false },
      json: { type: "boolean", default: false },
      "keep-temp": { type: "boolean", default: false },
      help: { type: "boolean", short: "h", default: false }
    }
  });
  if (values.help) return null;
  const timeoutMs = Number(values["timeout-ms"] ?? "15000");
  if (!Number.isFinite(timeoutMs) || timeoutMs < 100) throw new UsageError("--timeout-ms must be a number >= 100");
  if (values["base-url"] && values["database-url"]) throw new UsageError("--database-url only applies to a spawned server");
  const staffFlags = ["admin-words", "moderator-words", "counselor-words", "origin"] as const;
  const given = staffFlags.filter((flag) => values[flag] !== undefined);
  if (!values["base-url"] && given.length > 0) {
    throw new UsageError(`--${given[0]} only applies with --base-url (a spawned server uses its development accounts)`);
  }
  let origin: string | null = null;
  if (values.origin !== undefined) {
    try {
      origin = new URL(values.origin).origin;
    } catch {
      throw new UsageError("--origin must be a URL such as http://localhost:4646");
    }
  }
  const env = (name: string): string | undefined => {
    const value = process.env[name];
    return value === undefined || value === "" ? undefined : value;
  };
  return {
    baseUrl: values["base-url"] ? values["base-url"].replace(/\/+$/, "") : null,
    databaseUrl: values["database-url"] ?? null,
    serverBin: values["server-bin"] ?? null,
    admin: values["admin-words"] ?? env("HZ46_VERIFY_ADMIN_WORDS") ?? DEV_ADMIN.words,
    moderator: values["moderator-words"] ?? env("HZ46_VERIFY_MODERATOR_WORDS") ?? DEV_MODERATOR.words,
    counselor: values["counselor-words"] ?? env("HZ46_VERIFY_COUNSELOR_WORDS") ?? DEV_COUNSELOR.words,
    origin,
    withRateLimit: values["with-rate-limit"] ?? false,
    allowRemote: values["allow-remote"] ?? false,
    timeoutMs,
    skipSse: values["skip-sse"] ?? false,
    json: values.json ?? false,
    keepTemp: values["keep-temp"] ?? false
  };
}

class UsageError extends Error {}

/** A failed assertion (the message is the reason). */
class CheckError extends Error {}

// ───────────────────────────── logging & assertions ─────────────────────────────

let jsonMode = false;
function log(line = ""): void {
  if (jsonMode) process.stderr.write(`${line}\n`);
  else process.stdout.write(`${line}\n`);
}

function pass(label: string): void {
  log(`[PASS] ${label}`);
}

function info(label: string): void {
  log(`       ${label}`);
}

function check(condition: unknown, label: string, detail?: unknown): void {
  if (!condition) {
    const suffix = detail === undefined ? "" : `: ${typeof detail === "string" ? detail : JSON.stringify(detail)}`;
    throw new CheckError(`${label}${suffix}`);
  }
  pass(label);
}

function equal(actual: unknown, expected: unknown, label: string): void {
  check(
    JSON.stringify(actual) === JSON.stringify(expected),
    label,
    `expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`
  );
}

/** Response text for a failure message, with every credential a response can carry masked. */
function short(text: string, max = 300): string {
  const redacted = text.replace(
    /"(staffToken|sessionToken|passphrase|words|migrationCode|challenge|clientDataJSON|attestationObject|authenticatorData|signature|userHandle)"\s*:\s*"[^"]*"/g,
    '"$1":"[redacted]"'
  );
  return redacted.length > max ? `${redacted.slice(0, max)}…` : redacted;
}

const sleep = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

// ───────────────────────────── HTTP ─────────────────────────────

interface Res {
  status: number;
  headers: Headers;
  text: string;
  json: Json;
  method: string;
  path: string;
}

interface ReqOptions {
  body?: unknown;
  /** Override base URL for a companion server (defaults to the run's main baseUrl). */
  baseUrl?: string;
  /** A user: `Authorization: Bearer` (MAUI path) plus that user's `X-Forwarded-For`. */
  user?: User;
  /** A user via the `46hz_session` cookie (web path). */
  cookieUser?: User;
  /** A staff token via `Authorization: Bearer` (MAUI on /admin routes). */
  staff?: string;
  /** A staff token via `X-Hz-Staff-Token`. */
  staffHeader?: string;
  /** A staff token via the `46hz_admin` cookie (web path). */
  staffCookie?: string;
  /** An explicit `Authorization: Bearer` value. */
  bearer?: string;
  /** Client IP presented to the server (`X-Forwarded-For`). */
  ip?: string;
  headers?: Record<string, string>;
}

interface Call {
  method: string;
  path: string;
  status: number;
  ms: number;
}

const calls: Call[] = [];
let baseUrl = "";
let requestTimeoutMs = 15_000;

async function http(method: string, path: string, opts: ReqOptions = {}): Promise<Res> {
  const headers: Record<string, string> = { accept: "application/json", ...opts.headers };
  const cookies: string[] = [];
  if (opts.user) {
    headers.authorization = `Bearer ${opts.user.token}`;
    headers["x-forwarded-for"] = opts.user.ip;
  }
  if (opts.cookieUser) {
    cookies.push(`46hz_session=${opts.cookieUser.token}`);
    headers["x-forwarded-for"] = opts.cookieUser.ip;
  }
  if (opts.staff) headers.authorization = `Bearer ${opts.staff}`;
  if (opts.staffHeader) headers["x-hz-staff-token"] = opts.staffHeader;
  if (opts.staffCookie) cookies.push(`46hz_admin=${opts.staffCookie}`);
  if (opts.bearer) headers.authorization = `Bearer ${opts.bearer}`;
  if (opts.ip) headers["x-forwarded-for"] = opts.ip;
  // Whoever presents a client address presents the proxy's other headers too, like Caddy does.
  if (headers["x-forwarded-for"]) Object.assign(headers, PROXY_HEADERS);
  if (cookies.length > 0) headers.cookie = cookies.join("; ");
  let body: string | undefined;
  if (opts.body !== undefined) {
    headers["content-type"] = "application/json";
    body = JSON.stringify(opts.body);
  }
  const started = performance.now();
  let response: Response;
  try {
    response = await fetch((opts.baseUrl ?? baseUrl) + path, { method, headers, body, signal: AbortSignal.timeout(requestTimeoutMs) });
  } catch (error) {
    throw new CheckError(`${method} ${path}: request failed (${(error as Error).message})`);
  }
  const text = await response.text();
  const ms = Math.round(performance.now() - started);
  calls.push({ method, path, status: response.status, ms });
  let json: Json = null;
  if (text.length > 0) {
    try {
      json = JSON.parse(text);
    } catch {
      json = null;
    }
  }
  return { status: response.status, headers: response.headers, text, json, method, path };
}

const get = (path: string, opts?: ReqOptions): Promise<Res> => http("GET", path, opts);
const post = (path: string, opts?: ReqOptions): Promise<Res> => http("POST", path, opts);
const patch = (path: string, opts?: ReqOptions): Promise<Res> => http("PATCH", path, opts);

function errorCode(res: Res): string | null {
  return typeof res.json?.error?.code === "string" ? res.json.error.code : null;
}

/** Asserts a success status and returns the JSON body. */
function expectStatus(res: Res, status: number, label: string): Json {
  if (res.status !== status) {
    const code = errorCode(res);
    throw new CheckError(
      `${label}: ${res.method} ${res.path} expected HTTP ${status}, got ${res.status}${code ? ` ${code}` : ""} ${short(res.text)}`
    );
  }
  pass(`${label} (${res.status})`);
  return res.json;
}

/** Asserts both the HTTP status and the stable `error.code`. */
const usedCodes = new Set<string>();
function expectError(res: Res, status: number, code: string, label: string): void {
  usedCodes.add(code);
  const actual = errorCode(res);
  if (res.status !== status || actual !== code) {
    throw new CheckError(
      `${label}: ${res.method} ${res.path} expected ${status} ${code}, got ${res.status} ${actual ?? "(no code)"} ${short(res.text)}`
    );
  }
  pass(`${label} (${status} ${code})`);
}

function setCookie(res: Res, name: string): string | null {
  for (const line of res.headers.getSetCookie()) {
    if (line.startsWith(`${name}=`)) return line;
  }
  return null;
}

/** The value a `Set-Cookie` line assigns (a staff token: never printed). */
function cookieValue(res: Res, name: string): string | null {
  const line = setCookie(res, name);
  const value = line?.slice(name.length + 1).split(";")[0] ?? "";
  return value.length > 0 ? value : null;
}

/** `error.fields` of a VALIDATION_FAILED body as `field/code` strings. */
function fieldCodes(res: Res): string[] {
  const fields = res.json?.error?.fields;
  return Array.isArray(fields) ? fields.map((f: Json) => `${f.field}/${f.code}`) : [];
}

// ───────────────────────────── SSE ─────────────────────────────

interface SseEvent {
  event: string;
  data: Json;
  raw: string;
  consumed: boolean;
}

interface EventStream {
  label: string;
  events: SseEvent[];
  comments: string[];
  closed: boolean;
  close(): void;
}

const openStreams: EventStream[] = [];

async function openStream(label: string, path: string, opts: ReqOptions): Promise<EventStream> {
  const controller = new AbortController();
  const headers: Record<string, string> = { accept: "text/event-stream", ...opts.headers };
  if (opts.user) {
    headers.authorization = `Bearer ${opts.user.token}`;
    headers["x-forwarded-for"] = opts.user.ip;
  }
  if (opts.staff) headers.authorization = `Bearer ${opts.staff}`;
  if (opts.ip) headers["x-forwarded-for"] = opts.ip;
  if (headers["x-forwarded-for"]) Object.assign(headers, PROXY_HEADERS);
  const response = await fetch(baseUrl + path, { headers, signal: controller.signal });
  if (response.status !== 200 || !response.body) {
    controller.abort();
    throw new CheckError(`${label}: GET ${path} expected 200 text/event-stream, got ${response.status}`);
  }
  const type = response.headers.get("content-type") ?? "";
  if (!type.startsWith("text/event-stream")) {
    controller.abort();
    throw new CheckError(`${label}: content-type ${type}`);
  }
  const stream: EventStream = {
    label,
    events: [],
    comments: [],
    closed: false,
    close: () => {
      stream.closed = true;
      controller.abort();
    }
  };
  openStreams.push(stream);
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  void (async () => {
    let buffer = "";
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true }).replace(/\r\n/g, "\n");
        let end = buffer.indexOf("\n\n");
        while (end >= 0) {
          const raw = buffer.slice(0, end);
          buffer = buffer.slice(end + 2);
          let event = "message";
          const data: string[] = [];
          for (const line of raw.split("\n")) {
            if (line.startsWith("event:")) event = line.slice(6).trim();
            else if (line.startsWith("data:")) data.push(line.slice(5).trimStart());
          }
          if (raw.startsWith(":")) stream.comments.push(raw.trim());
          if (data.length > 0 || event !== "message") {
            let parsed: Json = data.join("\n");
            try {
              parsed = JSON.parse(parsed);
            } catch {
              // keep the raw text
            }
            stream.events.push({ event, data: parsed, raw, consumed: false });
          }
          end = buffer.indexOf("\n\n");
        }
      }
    } catch {
      // aborted or connection closed
    } finally {
      stream.closed = true;
    }
  })();
  pass(`${label}: SSE stream open (${path})`);
  return stream;
}

async function waitEvent(
  stream: EventStream,
  name: string,
  predicate: (data: Json) => boolean,
  timeoutMs: number
): Promise<SseEvent> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const found = stream.events.find((e) => !e.consumed && e.event === name && predicate(e.data));
    if (found) {
      found.consumed = true;
      return found;
    }
    if (Date.now() > deadline) {
      const seen = stream.events.map((e) => e.event).join(", ") || "nothing";
      throw new CheckError(`${stream.label}: no \`${name}\` event within ${timeoutMs} ms (saw: ${seen})`);
    }
    if (stream.closed) throw new CheckError(`${stream.label}: stream closed before \`${name}\``);
    await sleep(50);
  }
}

// ───────────────────────────── spawned server ─────────────────────────────

interface Spawned {
  child: ChildProcess;
  dir: string;
  logPath: string;
  log: WriteStream;
  url: string;
  engine: "embedded" | "postgres";
  /** The binary and environment the server runs with (the staff console command reuses both). */
  bin: string;
  env: Record<string, string>;
  mcpToken: string;
  serverId: string;
}

function secret(bytes = 32): string {
  return randomBytes(bytes).toString("base64");
}

async function freePort(): Promise<number> {
  return await new Promise((done, fail) => {
    const server = createServer();
    server.once("error", fail);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      const port = typeof address === "object" && address ? address.port : 0;
      server.close(() => done(port));
    });
  });
}

function defaultServerBin(): string {
  const target = process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(REPO_ROOT, "target");
  return join(target, "debug", process.platform === "win32" ? "hz-server.exe" : "hz-server");
}

/**
 * The parent environment minus anything that could configure an AI provider, staff or storage (the
 * HZ46_VERIFY_* credentials of --base-url mode included).
 */
function cleanEnvironment(): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (value === undefined) continue;
    const upper = key.toUpperCase();
    if (/^(HZ_|HZ46_|GEMINI_|OPENAI_|AI_)/.test(upper)) continue;
    // The retired staff passcodes (ignored by the server, but a stale value never reaches it).
    if (["ADMIN_PASSCODE", "MODERATOR_PASSCODE", "DATABASE_URL", "RUST_LOG"].includes(upper)) continue;
    env[key] = value;
  }
  return env;
}

function tail(path: string, lines = 40): string {
  try {
    return readFileSync(path, "utf8").split(/\r?\n/).slice(-lines).join("\n");
  } catch {
    return "(no server log)";
  }
}

interface StartServerOverrides {
  dirPrefix?: string;
  forceEmbedded?: boolean;
  extraEnv?: Record<string, string>;
}

async function startServer(options: Options, overrides: StartServerOverrides = {}): Promise<Spawned> {
  const bin = options.serverBin ? resolve(options.serverBin) : defaultServerBin();
  if (!existsSync(bin)) {
    throw new UsageError(`hz-server binary not found at ${bin}; build it first: cargo build -p hz-server`);
  }
  const dir = mkdtempSync(join(tmpdir(), overrides.dirPrefix ?? "46hz-verify-"));
  const settingsPath = join(dir, "settings.toml");
  writeFileSync(
    settingsPath,
    [
      "# verify_backend.ts: immediate delivery, CN support directory visible",
      "[delivery]",
      "delivery_delay_seconds = 0",
      "",
      "[support_resources]",
      "enable_china_support_info = true",
      ""
    ].join("\n"),
    "utf8"
  );
  const port = await freePort();
  const url = `http://127.0.0.1:${port}`;
  const engine = options.databaseUrl && !overrides.forceEmbedded ? "postgres" : "embedded";
  const spawned = {
    mcpToken: randomBytes(32).toString("base64url"),
    serverId: "verify-backend"
  };
  const env: Record<string, string> = {
    ...cleanEnvironment(),
    HZ_ENV: "development",
    HZ_BIND: `127.0.0.1:${port}`,
    HZ_SERVER_ID: spawned.serverId,
    HZ_SETTINGS_PATH: settingsPath,
    HZ_SETTINGS_OVERRIDE_PATH: join(dir, ".settings.override.json"),
    HZ_ASN_DATA_PATH: join(dir, "data", "ip2asn-combined.tsv"),
    HZ_SESSION_SECRET: secret(48),
    HZ_MIGRATION_CODE_PEPPER: secret(32),
    HZ_SETTINGS_ENCRYPTION_KEY: secret(32),
    // The proxy configuration of hz-server.env.example (see PROXY_HEADERS).
    HZ_CLIENT_IP_HEADER: "x-forwarded-for",
    HZ_CLIENT_PORT_HEADER: "x-hz-client-port",
    HZ_SERVER_IP_HEADER: "x-hz-server-ip",
    HZ_SERVER_PORT_HEADER: "x-hz-server-port",
    HZ_HTTP_PROTO_HEADER: "x-hz-http-proto",
    HZ_TLS_VERSION_HEADER: "x-hz-tls-version",
    HZ_TLS_CIPHER_HEADER: "x-hz-tls-cipher",
    HZ_TLS_ECH_HEADER: "x-hz-tls-ech",
    HZ_TLS_GROUP_HEADER: "x-hz-tls-group",
    HZ_MCP_TOKEN: spawned.mcpToken,
    HZ_MCP_ALLOW_LOOPBACK: "false",
    // Staff: HZ_ENV=development creates the development accounts (DEV_ADMIN, DEV_MODERATOR) at start and
    // re-arms their words; HZ_WEBAUTHN_RP_ID / HZ_WEBAUTHN_ORIGINS stay unset (relying party `localhost`,
    // any localhost origin), as on a developer's machine.
    HZ_LOG_FORMAT: "pretty",
    RUST_LOG: "info,sqlx=warn"
  };
  if (engine === "postgres" && options.databaseUrl) {
    env.HZ_DB_ENGINE = "postgres";
    env.DATABASE_URL = options.databaseUrl;
  } else {
    env.HZ_DB_ENGINE = "embedded";
    env.HZ_DATABASE_PATH = join(dir, "data", "46hz.db");
  }
  if (overrides.extraEnv) Object.assign(env, overrides.extraEnv);
  const logPath = join(dir, "server.log");
  const logStream = createWriteStream(logPath);
  const child = spawn(bin, ["serve"], { cwd: dir, env, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  child.stdout?.pipe(logStream, { end: false });
  child.stderr?.pipe(logStream, { end: false });
  let exited: number | null = null;
  child.once("exit", (code) => {
    exited = code ?? -1;
  });
  const deadline = Date.now() + 60_000;
  for (;;) {
    if (exited !== null) {
      throw new CheckError(`hz-server exited during startup (code ${exited}):\n${tail(logPath)}`);
    }
    try {
      const res = await fetch(`${url}/api/v1/health`, { signal: AbortSignal.timeout(1000) });
      if (res.status === 200) {
        const body = (await res.json()) as Json;
        if (body?.status === "ok") break;
      }
    } catch {
      // not listening yet
    }
    if (Date.now() > deadline) {
      child.kill();
      throw new CheckError(`hz-server did not become healthy within 60 s:\n${tail(logPath)}`);
    }
    await sleep(150);
  }
  return { child, dir, logPath, log: logStream, url, engine, bin, env, ...spawned };
}

interface CliResult {
  code: number;
  stdout: string;
  stderr: string;
}

/**
 * `hz-server staff <args…>` against the spawned server's database (same binary, environment and folder:
 * what an operator runs next to the server). stdout can carry enrollment words: callers never print it.
 */
async function runStaffCli(server: Spawned, args: string[]): Promise<CliResult> {
  return await runServerCli(server, ["staff", ...args]);
}

/** `hz-server <args…>` next to the spawned server: its binary, environment and folder. */
async function runServerCli(server: Spawned, args: string[]): Promise<CliResult> {
  return await runProcess(server.bin, args, server.dir, server.env, `hz-server ${args.slice(0, 2).join(" ")}`);
}

/**
 * Runs `bin` to its end (killed after 60 s) and collects stdout and stderr; `label` names it in a failure.
 * `stdin`, when given, is written to the child's standard input (a passphrase never goes on the command line).
 */
async function runProcess(bin: string, args: string[], cwd: string, env: Record<string, string>, label: string, stdin?: string): Promise<CliResult> {
  return await new Promise((done, fail) => {
    const child = spawn(bin, args, {
      cwd,
      env,
      stdio: [stdin === undefined ? "ignore" : "pipe", "pipe", "pipe"],
      windowsHide: true
    });
    if (stdin !== undefined) child.stdin?.end(stdin, "utf8");
    let stdout = "";
    let stderr = "";
    child.stdout?.setEncoding("utf8").on("data", (chunk: string) => {
      stdout += chunk;
    });
    child.stderr?.setEncoding("utf8").on("data", (chunk: string) => {
      stderr += chunk;
    });
    const timer = setTimeout(() => child.kill(), 60_000);
    child.once("error", (error) => {
      clearTimeout(timer);
      fail(new CheckError(`${label} did not start: ${error.message}`));
    });
    child.once("close", (code) => {
      clearTimeout(timer);
      done({ code: code ?? -1, stdout, stderr });
    });
  });
}

/** A throwaway representative key made by `hz-unseal generate` in the run's temporary folder. */
interface RepresentativeKey {
  secret: string;
  publicKey: string;
  passphrase: string;
  fingerprint: string;
}

/**
 * `hz-unseal generate` on the "key PC" (here: the run's temporary folder): a post-quantum key protected by a
 * random throwaway passphrase given on stdin (twice), never printed. `hz-unseal key-check` then accepts its
 * public half the way hz-server will.
 */
async function makeRepresentativeKey(unsealBin: string, parent: string): Promise<RepresentativeKey> {
  const dir = join(parent, "representative-key");
  const passphrase = `verify backend ${randomBytes(12).toString("hex")}`;
  const run = await runProcess(
    unsealBin,
    ["generate", "--out", dir, "--user-id", "46Hz verify_backend (throwaway)", "--passphrase-stdin", "--json"],
    parent,
    cleanEnvironment(),
    "hz-unseal generate",
    `${passphrase}\n${passphrase}\n`
  );
  check(run.code === 0, "hz-unseal generate makes a throwaway post-quantum key (passphrase on stdin)", run.stderr.trim() || run.code);
  check(!run.stdout.includes(passphrase) && !run.stderr.includes(passphrase), "hz-unseal generate never prints the passphrase");
  let made: Json = null;
  try {
    made = JSON.parse(run.stdout);
  } catch {
    throw new CheckError(`hz-unseal generate --json printed no JSON: ${short(run.stdout)}`);
  }
  equal([made.schema, made.command, made.ok], ["hz-unseal-v3", "generate", true], "hz-unseal generate answers hz-unseal-v3 ok");
  const files = ["secret.asc", "secret-openssl.pem", "public.asc", "revocation.asc", "fingerprint.txt"];
  equal(
    files.filter((name) => existsSync(join(dir, name))),
    files,
    "it writes the secret key, its OpenSSL emergency copy, the public key, the revocation and the fingerprint card"
  );
  const fingerprint = String(made.result?.fingerprint ?? "");
  check(/^[0-9A-F]{64}$/.test(fingerprint), "it reports the new key's 64-hex SHA-256 fingerprint", fingerprint);
  const keyCheck = await runProcess(unsealBin, ["key-check", join(dir, "public.asc")], parent, cleanEnvironment(), "hz-unseal key-check");
  check(keyCheck.code === 0 && keyCheck.stdout.includes(fingerprint), "hz-unseal key-check accepts the new public key the way hz-server will", keyCheck.stderr.trim() || keyCheck.code);
  return { secret: join(dir, "secret.asc"), publicKey: join(dir, "public.asc"), passphrase, fingerprint };
}

/** What `hz-server origin stats --json` prints: counts per seal state and the seal keys, no record. */
interface OriginStatsRun {
  json: Json;
  stdout: string;
}

/** `hz-server origin stats --json` against the spawned server's database (the command only reads). */
async function originStats(server: Spawned, label: string): Promise<OriginStatsRun> {
  const run = await runServerCli(server, ["origin", "stats", "--json"]);
  check(run.code === 0, `hz-server origin stats --json ${label} (exit 0)`, run.stderr.trim() || run.code);
  let json: Json = null;
  try {
    json = JSON.parse(run.stdout);
  } catch {
    throw new CheckError(`hz-server origin stats --json ${label}: stdout is not one JSON object: ${short(run.stdout)}`);
  }
  return { json, stdout: run.stdout };
}

/** How many origin records a stats report counts in total (`allTime` over every seal state). */
function originTotal(stats: OriginStatsRun): number {
  const counts: Json[] = Array.isArray(stats.json?.counts) ? stats.json.counts : [];
  return counts.reduce((sum, count) => sum + Number(count.allTime), 0);
}

/** Waits until the clock is past the whole second `ms` falls in (origin records carry whole seconds). */
async function pastSecondOf(ms: number): Promise<void> {
  const wait = (Math.floor(ms / 1000) + 1) * 1000 + 100 - Date.now();
  if (wait > 0) await sleep(wait);
}

async function stopServerProcess(server: Spawned): Promise<void> {
  if (server.child.exitCode === null && server.child.signalCode === null) {
    const exited = new Promise<void>((done) => server.child.once("exit", () => done()));
    server.child.kill();
    await Promise.race([exited, sleep(10_000)]);
  }
  server.log.end();
}

async function stopServer(server: Spawned, keep: boolean): Promise<void> {
  await stopServerProcess(server);
  if (keep) {
    log(`Temporary directory kept: ${server.dir} (server log: ${server.logPath})`);
    return;
  }
  try {
    rmSync(server.dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  } catch (error) {
    log(`(could not remove ${server.dir}: ${(error as Error).message})`);
  }
}

// ───────────────────────────── domain helpers ─────────────────────────────

interface User {
  label: string;
  id: string;
  token: string;
  code: string;
  handle: string;
  ip: string;
  trustScore: number;
}

const ipOctet = randomBytes(1)[0] % 250;
let ipCounter = 0;
/**
 * A unique benchmarking-range (198.18.0.0/15) client address per actor or login burst (rate limits are per
 * IP, the admin-login limiter counts every attempt; origins are sealed per request). 508 addresses per run.
 */
function nextIp(): string {
  const n = ipCounter;
  ipCounter += 1;
  return `198.${18 + (Math.floor(n / 254) % 2)}.${ipOctet}.${(n % 254) + 1}`;
}

/** Test data left behind (ids only; staff accounts are never deleted, the run disables its own). */
const created = { users: [] as string[], letters: [] as string[], staff: [] as string[] };

/**
 * Submissions the server accepted so far: confirmed letters, submitted replies and comments. Each one
 * writes exactly one origin record; nothing else does.
 */
let submissions = 0;

let shownConsentVersion: string | null = null;
/**
 * The version of the consent wording a client shows and sends when it onboards: the locale key
 * `onboarding.consentVersion` of its own bundle (the same in every locale). The server checks its shape
 * only and stores it with the consent time.
 */
function consentVersion(): string {
  if (shownConsentVersion === null) {
    const value = readLocales().get("ko_KR")?.["onboarding.consentVersion"];
    if (typeof value !== "string" || !CONSENT_VERSION_SHAPE.test(value)) {
      throw new CheckError(`shared/locales/ko_KR.json: onboarding.consentVersion is missing or malformed (${JSON.stringify(value)})`);
    }
    shownConsentVersion = value;
  }
  return shownConsentVersion;
}

/**
 * An onboarding body with the separate consent to the processing of sensitive information (P10): no
 * account is created without it. Keys of `body` win, so a check can send a refused or malformed consent.
 */
function withConsent(body: Json): Json {
  return { sensitiveConsent: true, consentVersion: consentVersion(), ...body };
}

/** A refused onboarding created nothing the client could use: no session cookie, token, code or profile. */
function createdNothing(res: Res): boolean {
  return (
    setCookie(res, "46hz_session") === null &&
    res.json?.sessionToken === undefined &&
    res.json?.migrationCode === undefined &&
    res.json?.user === undefined
  );
}

/** Onboards a native client (token in the body) with the consent given. */
async function onboard(label: string, body: Json): Promise<User> {
  const ip = nextIp();
  const res = await post("/api/v1/session/onboard", { body: withConsent(body), ip, headers: { "x-hz-client": "maui" } });
  const json = expectStatus(res, 201, `${label}: onboard`);
  const user: User = {
    label,
    id: json.user.id,
    token: json.sessionToken,
    code: json.migrationCode,
    handle: json.user.anonymousHandle,
    ip,
    trustScore: json.user.trustScore
  };
  created.users.push(user.id);
  return user;
}

// ───────────────────────────── staff passkeys ─────────────────────────────

/**
 * The origin a browser on this machine has for `url`: a loopback address is written `localhost` (an IP address
 * can never be a relying party id; a development hz-server accepts any localhost origin).
 */
function browserOrigin(url: string): string {
  const parsed = new URL(url);
  if (["127.0.0.1", "[::1]", "::1"].includes(parsed.hostname)) parsed.hostname = "localhost";
  return parsed.origin;
}

/** The origin the run's passkeys claim on the main server (`--origin`, else derived from the base URL). */
let passkeyOrigin = "";

/** The origin to claim on `server`: the main server's, or a companion server's own. */
function originOf(server: string = baseUrl): string {
  return server === baseUrl && passkeyOrigin ? passkeyOrigin : browserOrigin(server);
}

/** A response the run needs in order to go on (no PASS line: the check it serves prints its own). */
function needStatus(res: Res, status: number, label: string): Json {
  if (res.status !== status) {
    const code = errorCode(res);
    throw new CheckError(`${label}: ${res.method} ${res.path} expected HTTP ${status}, got ${res.status}${code ? ` ${code}` : ""} ${short(res.text)}`);
  }
  return res.json;
}

interface CeremonyOptions {
  /** The client address of every call of the ceremony (default: one fresh address; the limiter counts per address). */
  ip?: string;
  /** Default NATIVE: `staffToken` in the body. */
  headers?: Record<string, string>;
  baseUrl?: string;
  /** What the authenticator gets wrong on purpose (passkey.ts). */
  overrides?: CeremonyOverrides;
  /** The origin it claims (default: the server's browser origin). */
  origin?: string;
  /** Last changes to the credential JSON before it is sent (a tampered signature, for example). */
  mutate?: (credential: Json) => void;
  /** A staff token presented with the request. */
  staff?: string;
}

/**
 * A passkey sign-in: `POST /admin/login/options` (public, never limited), the authenticator's answer, then
 * `POST /admin/login` (the admin-login limiter counts it), both from one client address.
 */
async function passkeyLogin(passkey: SoftPasskey, opts: CeremonyOptions = {}): Promise<Res> {
  const ip = opts.ip ?? nextIp();
  const server = opts.baseUrl ?? baseUrl;
  const options = needStatus(await post("/api/v1/admin/login/options", { ip, baseUrl: server }), 200, "sign-in options");
  const credential: Json = passkey.assert(options, opts.origin ?? originOf(server), opts.overrides);
  opts.mutate?.(credential);
  return await post("/api/v1/admin/login", { body: { credential }, ip, headers: opts.headers ?? NATIVE, baseUrl: server, staff: opts.staff });
}

/**
 * An enrollment: `POST /admin/enroll/options` with the words, the authenticator registers, then
 * `POST /admin/enroll`, both from one client address (each counts against the admin-login limiter). A refused
 * options call is returned as both answers.
 */
async function enrollPasskey(words: string, passkey: SoftPasskey, opts: CeremonyOptions & { nickname?: string } = {}): Promise<{ options: Res; res: Res }> {
  const ip = opts.ip ?? nextIp();
  const server = opts.baseUrl ?? baseUrl;
  const headers = opts.headers ?? NATIVE;
  const options = await post("/api/v1/admin/enroll/options", { body: { passphrase: words }, ip, headers, baseUrl: server });
  if (options.status !== 200) return { options, res: options };
  const credential: Json = passkey.register(options.json, opts.origin ?? originOf(server), opts.overrides);
  opts.mutate?.(credential);
  const body: Json = { passphrase: words, credential };
  if (opts.nickname !== undefined) body.nickname = opts.nickname;
  const res = await post("/api/v1/admin/enroll", { body, ip, headers, baseUrl: server, staff: opts.staff });
  return { options, res };
}

/** Flips one bit of an assertion's signature. */
function tamperSignature(credential: Json): void {
  const signature = fromBase64url(credential.response.signature);
  signature[signature.length - 1] ^= 0x01;
  credential.response.signature = base64url(signature);
}

/** A user handle no account has (32 hex characters as UTF-8, base64url: the server's shape). */
function foreignUserHandle(): string {
  return base64url(Buffer.from(randomBytes(16).toString("hex"), "utf8"));
}

/** The signed-in staff account as login and session responses name it. */
interface StaffAccountRef {
  id: string;
  loginId: string;
  displayName: string;
  role: string;
}

/** Signs an account in with its passkey (native client) and returns its token and account. */
async function signIn(
  label: string,
  passkey: SoftPasskey,
  role: StaffRoleName,
  expectedLoginId?: string,
  server?: string
): Promise<{ token: string; account: StaffAccountRef; res: Res }> {
  return signedIn(`${label} passkey sign-in`, await passkeyLogin(passkey, { baseUrl: server }), role, expectedLoginId);
}

/**
 * Enrolls a new software passkey for an account with its enrollment words (native client), signs that first
 * session out again and returns the passkey (the caller signs in with it). `hint` explains a refusal of words
 * given on the command line.
 */
async function enrollWithWords(
  label: string,
  words: string,
  role: StaffRoleName,
  opts: { nickname?: string; server?: string; expectedLoginId?: string; hint?: string } = {}
): Promise<SoftPasskey> {
  const passkey = SoftPasskey.es256();
  const { res } = await enrollPasskey(words, passkey, { nickname: opts.nickname, baseUrl: opts.server });
  if (res.status !== 200 && opts.hint) {
    throw new CheckError(`${label}: enrollment refused (HTTP ${res.status} ${errorCode(res) ?? ""}): ${opts.hint}`);
  }
  const enrolled = signedIn(`${label} enrolls a passkey with its enrollment words`, res, role, opts.expectedLoginId);
  await post("/api/v1/admin/logout", { staff: enrolled.token, baseUrl: opts.server });
  return passkey;
}

/** A staff token on a throwaway server: the development account enrolls a passkey there, then signs in with it. */
async function devStaffToken(server: Spawned, account: { loginId: string; words: string }, role: StaffRoleName, label: string): Promise<string> {
  const passkey = await enrollWithWords(label, account.words, role, { server: server.url, expectedLoginId: account.loginId });
  return (await signIn(label, passkey, role, account.loginId, server.url)).token;
}

/** Checks a native sign-in answer (role, `staffToken`, the account) and returns the token and account. */
function signedIn(label: string, res: Res, role: StaffRoleName, expectedLoginId?: string): { token: string; account: StaffAccountRef; res: Res } {
  const json = expectStatus(res, 200, label);
  equal(json.role, role, `${label}: role ${role}`);
  check(typeof json.staffToken === "string" && json.staffToken.length > 0, `${label}: a native client gets staffToken in the body`);
  const account = json.account as StaffAccountRef | undefined;
  check(
    account &&
      typeof account.id === "string" &&
      typeof account.loginId === "string" &&
      account.loginId.length > 0 &&
      (expectedLoginId === undefined || account.loginId === expectedLoginId) &&
      account.role === role,
    `${label}: the response names the signed-in account (${account?.loginId})`,
    account
  );
  return { token: json.staffToken, account: account as StaffAccountRef, res };
}

/** Three well-formed lowercase words that belong to no staff account; never printed. */
function wrongWords(): string {
  const letters = "abcdefghijklmnopqrstuvwxyz";
  const word = (): string => Array.from(randomBytes(6), (b) => letters[b % 26]).join("");
  return `${word()} ${word()} ${word()}`;
}

async function claim(user: User, letterId: string): Promise<Res> {
  return await post(`/api/v1/letters/${letterId}/claim`, { user });
}

async function poolIds(user: User): Promise<string[]> {
  const json = expectStatus(await get("/api/v1/reply-pool?limit=20", { user }), 200, `${user.label}: reply pool`);
  return (json.letters as Json[]).map((l) => l.id as string);
}

function sha256(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

function digits(phone: string): string {
  return phone.replace(/\D/g, "");
}

function utcDate(date = new Date()): string {
  return date.toISOString().slice(0, 10);
}

function readLocales(): Map<string, Record<string, string>> {
  const maps = new Map<string, Record<string, string>>();
  for (const id of LOCALES) {
    const path = join(REPO_ROOT, "shared", "locales", `${id}.json`);
    maps.set(id, JSON.parse(readFileSync(path, "utf8").replace(/^\uFEFF/, "")) as Record<string, string>);
  }
  return maps;
}

// ───────────────────────────── requests from authorities (P9) ─────────────────────────────

function sha256Bytes(bytes: Buffer): string {
  return createHash("sha256").update(bytes).digest("hex");
}

/** The keys of a JSON object, sorted (for exact key-set checks). */
function keysOf(value: Json): string[] {
  return Object.keys(value ?? {}).sort();
}

function sorted(values: readonly string[]): string[] {
  return [...values].sort();
}

/** `ms` as RFC 3339 cut to the whole second (`….000Z`): what the server keeps of a time it is given. */
function wholeIso(ms: number): string {
  return new Date(Math.floor(ms / 1000) * 1000).toISOString();
}

/** An API time (`….123Z`) in the whole-second form of bundles and register payloads (`…Z`). */
function isoSecs(iso: string): string {
  return iso.replace(/\.\d{3}Z$/, "Z");
}

/**
 * The SHA-256 of a scanned paper as the representative types it (upper case; the server keeps it lower case).
 * The scan itself never reaches the server: only this digest does.
 */
function scanDigest(what: string): string {
  return sha256(`verify_backend scan of the ${what}`).toUpperCase();
}

/** The half year (`yyyy-H1|H2`, with its bounds) of now, in Korea Standard Time. */
function kstPeriods(): { half: string; halfFrom: string; halfTo: string; year: number } {
  const kst = new Date(Date.now() + 9 * 3_600_000);
  const year = kst.getUTCFullYear();
  const index = kst.getUTCMonth();
  const first = index < 6;
  return {
    half: `${year}-${first ? "H1" : "H2"}`,
    halfFrom: `${year}-${first ? "01" : "07"}-01T00:00:00+09:00`,
    halfTo: first ? `${year}-07-01T00:00:00+09:00` : `${year + 1}-01-01T00:00:00+09:00`,
    year
  };
}

/**
 * The hash of one register entry, recomputed here from its API form exactly as
 * `hz_core::compliance::register_entry_hash` computes it from the stored row: the SHA-256 of the compact JSON
 * array of every field. The payload's API form repeats the stored JSON text key for key and in the same order,
 * so `JSON.stringify` gives the stored text back.
 */
function registerEntryHash(entry: Json): string {
  const fields = [
    REGISTER_HASH_DOMAIN,
    entry.seq,
    entry.id,
    entry.kind,
    entry.caseId ?? null,
    entry.holdId ?? null,
    Date.parse(entry.createdAt),
    entry.staffId ?? null,
    entry.staffLogin ?? null,
    JSON.stringify(entry.payload),
    entry.prevHash
  ];
  return createHash("sha256").update(JSON.stringify(fields), "utf8").digest("hex");
}

/**
 * Checks that `entries` continue the chain from `before` (the entry just before the first of them): positions
 * without a gap, each naming the hash of the one before, and each hash recomputed here from the entry itself.
 */
function checkChain(label: string, entries: Json[], before: { seq: number; hash: string }): void {
  let seq = before.seq;
  let previous = before.hash;
  for (const entry of entries) {
    equal(keysOf(entry), sorted(ENTRY_KEYS), `${label}: entry ${entry.seq} carries its position, kind, request, account, time, payload and hashes`);
    if (entry.seq !== seq + 1) throw new CheckError(`${label}: entry ${entry.seq} follows entry ${seq} (a gap in the register)`);
    if (entry.prevHash !== previous) throw new CheckError(`${label}: entry ${entry.seq} does not name the hash of entry ${seq}`);
    if (registerEntryHash(entry) !== entry.entryHash) {
      throw new CheckError(`${label}: the hash of entry ${entry.seq}, recomputed from its content, is not its entryHash`);
    }
    seq = entry.seq;
    previous = entry.entryHash;
  }
  pass(`${label}: ${entries.length} entries continue the chain (no gap, previous hashes named, every hash recomputed here)`);
}

/** Every register entry after `afterSeq`, oldest first (page by page), and the chain check of the last answer. */
async function registerEntries(label: string, opts: ReqOptions, afterSeq: number): Promise<{ items: Json[]; verification: Json }> {
  const items: Json[] = [];
  let cursor = afterSeq;
  let verification: Json = null;
  for (let page = 0; page < 10_000; page += 1) {
    const res = await get(`${REQUESTS_PATH}/register?afterSeq=${cursor}&limit=1000`, opts);
    if (res.status !== 200) throw new CheckError(`${label}: GET ${res.path} expected 200, got ${res.status} ${short(res.text)}`);
    items.push(...(res.json.items as Json[]));
    verification = res.json.verification;
    if (res.json.nextAfterSeq === null || res.json.nextAfterSeq === undefined) break;
    cursor = res.json.nextAfterSeq;
  }
  pass(`${label}: ${items.length} register entries after entry ${afterSeq}`);
  return { items, verification };
}

/** A bundle file as `POST /admin/requests/provisions` hands it over, decoded and checked. */
interface CheckedBundle {
  bytes: Buffer;
  text: string;
  file: Json;
  manifest: Json;
}

/**
 * Decodes the bundle of a provision answer and checks it against what was recorded: the file has the recorded
 * SHA-256 and size, the server signed the manifest, the manifest names the request, the account and the keys
 * and lists exactly the recorded items in order, and every item is an OpenPGP message with the SHA-256 the
 * manifest states. Nothing is opened (the run holds no secret key).
 */
function checkBundle(label: string, answer: Json, seal: Json, ground: string): CheckedBundle {
  const record = answer.provision;
  const bytes = Buffer.from(String(answer.bundleBase64), "base64");
  equal(answer.bundleFileName, `46hz-bundle-${record.id}.json`, `${label}: the file name names the provision`);
  equal(
    [sha256Bytes(bytes), bytes.length],
    [record.bundleSha256, record.bundleBytes],
    `${label}: the file has the SHA-256 and the size the provision (and its register entry) records`
  );
  const text = bytes.toString("utf8");
  let file: Json = null;
  let manifest: Json = null;
  try {
    file = JSON.parse(text);
    manifest = JSON.parse(String(file.manifest));
  } catch {
    throw new CheckError(`${label}: the bundle or its manifest is not JSON`);
  }
  equal(keysOf(file), ["format", "items", "manifest", "manifestSignature"], `${label}: the file carries its format, the manifest, its signature and the sealed values only`);
  equal([file.format, manifest.format], ["46hz-bundle-v1", "46hz-bundle-v1"], `${label}: format 46hz-bundle-v1`);
  check(
    typeof file.manifestSignature === "string" && file.manifestSignature.trimStart().startsWith("-----BEGIN 46HZ SERVER SIGNATURE V4-----"),
    `${label}: the server signed the manifest (a detached ML-DSA-87 v4 signature)`
  );
  equal(
    [manifest.caseId, manifest.ground, manifest.agency, manifest.documentNumber, manifest.staffLogin, manifest.signer, manifest.recipients],
    [record.id, ground, record.agency, record.documentNumber, record.staffLogin, seal.signerFingerprint, seal.recipientFingerprints],
    `${label}: the manifest names the request, the account that made it and the keys`
  );
  const items: Json[] = answer.items;
  equal(
    (manifest.items as Json[]).map((e) => [e.itemId, e.kind, e.targetType, e.targetId, e.recordId, e.sealedSha256]),
    items.map((i) => [i.id, i.kind, i.targetType, i.targetId, i.recordId, i.sealedSha256]),
    `${label}: the manifest lists exactly the recorded items, in their order`
  );
  equal(
    (file.items as Json[]).map((i) => i.itemId),
    items.map((i) => i.id),
    `${label}: one sealed value per item`
  );
  check(
    (file.items as Json[]).every((i) => {
      const entry = (manifest.items as Json[]).find((e) => e.itemId === i.itemId);
      return (
        typeof i.sealed === "string" &&
        i.sealed.trimStart().startsWith("-----BEGIN 46HZ SEALED RECORD V4-----") &&
        sha256(i.sealed) === entry?.sealedSha256
      );
    }),
    `${label}: every item is a v4 pure post-quantum sealed record with the SHA-256 the signed manifest states`
  );
  return { bytes, text, file, manifest };
}

// ───────────────────────────── the run ─────────────────────────────

interface StepResult {
  id: string;
  title: string;
  ok: boolean;
  ms: number;
  error?: string;
}

class StepFailure extends Error {
  step: string;
  constructor(step: string, message: string) {
    super(message);
    this.step = step;
  }
}

const steps: StepResult[] = [];

async function step(id: string, title: string, body: () => Promise<void>): Promise<void> {
  log(`\n=== [${id}/${TOTAL_STEPS}] ${title} ===`);
  const started = performance.now();
  try {
    await body();
    steps.push({ id, title, ok: true, ms: Math.round(performance.now() - started) });
  } catch (error) {
    const message = (error as Error).message;
    steps.push({ id, title, ok: false, ms: Math.round(performance.now() - started), error: message });
    throw new StepFailure(`[${id}/${TOTAL_STEPS}] ${title}`, message);
  }
}

interface Context {
  options: Options;
  spawned: Spawned | null;
  /** Enrollment words of the configured ADMIN, MODERATOR and COUNSELOR accounts (never printed). */
  adminWords: string;
  moderatorWords: string;
  counselorWords: string;
  /** The run's passkeys for those accounts, enrolled on first use (the private keys never leave this process). */
  adminPasskey: SoftPasskey | null;
  moderatorPasskey: SoftPasskey | null;
  counselorPasskey: SoftPasskey | null;
  /** The nickname of those passkeys (a --base-url run removes them again at the end). */
  runNickname: string;
  engine: string;
  restoreDelaySeconds: number | null;
  /** Staff tokens (never printed) and the accounts they belong to. */
  admin: string;
  moderator: string;
  counselor: string;
  adminAccount: StaffAccountRef | null;
  moderatorAccount: StaffAccountRef | null;
  counselorAccount: StaffAccountRef | null;
  cnEnabled: boolean;
  /** The spawned server runs without AI keys: offline fail-safe expectations apply. */
  offlineAi: boolean;
}

/**
 * Signs a configured account in with the run's passkey; the first call enrolls that passkey with the account's
 * enrollment words (a development account's words are never used up in development).
 */
async function configuredSignIn(ctx: Context, role: StaffRoleName, label: string): Promise<{ token: string; account: StaffAccountRef; res: Res }> {
  const configured = {
    ADMIN: { dev: DEV_ADMIN, words: ctx.adminWords, flag: "--admin-words / HZ46_VERIFY_ADMIN_WORDS" },
    MODERATOR: { dev: DEV_MODERATOR, words: ctx.moderatorWords, flag: "--moderator-words / HZ46_VERIFY_MODERATOR_WORDS" },
    COUNSELOR: { dev: DEV_COUNSELOR, words: ctx.counselorWords, flag: "--counselor-words / HZ46_VERIFY_COUNSELOR_WORDS" }
  }[role];
  const expected = ctx.spawned ? configured.dev.loginId : undefined;
  let passkey = role === "ADMIN" ? ctx.adminPasskey : role === "MODERATOR" ? ctx.moderatorPasskey : ctx.counselorPasskey;
  if (!passkey) {
    passkey = await enrollWithWords(label, configured.words, role, {
      nickname: ctx.runNickname,
      expectedLoginId: expected,
      hint: ctx.spawned
        ? undefined
        : `${configured.flag} must be the enrollment words of a development ${role} account (a development server never uses those up); any other account's words enroll once and expire`
    });
    if (role === "ADMIN") ctx.adminPasskey = passkey;
    else if (role === "MODERATOR") ctx.moderatorPasskey = passkey;
    else ctx.counselorPasskey = passkey;
  }
  return await signIn(label, passkey, role, expected);
}

async function verify(ctx: Context): Promise<void> {
  const sseTimeout = 10_000;
  /** When the run began (the consent time of every person it onboards is later). */
  const runStartedMs = Date.now();
  let writer!: User;
  let r1!: User;
  let r2!: User;
  /** A person aged 14 to 17 (UNDER_18): the counselor pool's writer in step 6f. */
  let minor!: User;
  let letterId = "";
  let rawText = "";
  /** Origin records in the spawned server's database before the run submits anything. */
  let originBaseline: number | null = null;
  /** When the writer's letter was confirmed (its origin record carries that whole second). */
  let confirmedAtMs = 0;
  /** When the newest submission before step 7b landed (for deterministic second ordering). */
  let lastOriginMs = 0;

  await step("0", "Preflight: health, public config, security headers", async () => {
    const res = await get("/api/v1/health");
    const health = expectStatus(res, 200, "GET /health");
    equal(health.status, "ok", "health status is ok");
    equal(health.service, "46hz-server", "service identifies a 46Hz server (the indexer relies on it)");
    check(typeof health.version === "string" && health.version.length > 0, "version reported", health);
    check(Number.isInteger(health.schemaVersion) && health.schemaVersion >= 17, "schema version >= 17 (the origin-seal reset: post-quantum seals only, no monthly disc)", health);
    check(Number.isInteger(health.uptimeSeconds), "uptimeSeconds is an integer", health);
    if (ctx.spawned) {
      equal(health.dbEngine, ctx.spawned.engine, `database engine is ${ctx.spawned.engine}`);
      equal(health.serverId, ctx.spawned.serverId, "serverId echoes HZ_SERVER_ID");
    }
    ctx.engine = health.dbEngine;
    info(`version ${health.version}, engine ${health.dbEngine}, schema v${health.schemaVersion}`);
    equal(res.headers.get("cache-control"), "no-store", "/api/v1 responses are Cache-Control: no-store");
    equal(res.headers.get("x-content-type-options"), "nosniff", "X-Content-Type-Options: nosniff");
    equal(res.headers.get("x-frame-options"), "DENY", "X-Frame-Options: DENY");
    equal(res.headers.get("referrer-policy"), "no-referrer", "Referrer-Policy: no-referrer");
    check(res.headers.get("content-security-policy"), "Content-Security-Policy present");
    check(res.headers.get("x-request-id"), "X-Request-Id present");

    const config = expectStatus(await get("/api/v1/config/public"), 200, "GET /config/public");
    equal(config.i18n.defaultLocale, "ko_KR", "default locale is ko_KR");
    equal(config.i18n.supportedLocales, ["ko_KR", "en_US", "zh_CN"], "supported locales");
    check(!config.i18n.localeOptions.some((o: Json) => o.value === "debug"), "public locale options never include debug");
    equal([config.resonance.defaultMaxReplies, config.resonance.expandedMaxReplies], [7, 15], "harmonic caps 7 / 15");
    equal(config.resonance.harmonicLabels.length, 15, "15 Schumann node labels");
    equal(config.claiming.leaseDurationMinutes, 15, "lease duration 15 minutes");
    equal(config.session.migrationCodePrefix, "46HZ-", "migration code prefix");
    equal(config.privacy.originRetentionMonths, 3, "origin records kept 3 months");
    equal(config.counselorPool, true, "the server has the counselor pool (counselorPool: people aged 14 to 17 are answered by counselors)");
    if (ctx.spawned) {
      equal(config.privacy.troublingRetentionMonths, 12, "troubling records default to 12 months");
      check(!("retentionAppealContact" in config.privacy), "blank retentionAppealContact is omitted from public config");
    } else {
      check(
        Number.isInteger(config.privacy.troublingRetentionMonths) &&
          config.privacy.troublingRetentionMonths >= 12 &&
          config.privacy.troublingRetentionMonths <= 36,
        `troublingRetentionMonths in 12..36 (${config.privacy.troublingRetentionMonths})`
      );
    }
    // The privacy policy (P12) states every period and company fact from this object, never from copy.
    const privacy = config.privacy;
    const unexpected = Object.keys(privacy).filter((key) => !PUBLIC_PRIVACY_KEYS.includes(key));
    equal(unexpected, [], "public privacy config carries the policy's periods and company facts only");
    for (const [key, min, max] of PUBLIC_PRIVACY_PERIODS) {
      check(
        Number.isInteger(privacy[key]) && privacy[key] >= min && privacy[key] <= max,
        `public privacy states ${key} in ${min}..${max} (${privacy[key]})`
      );
    }
    check(!("udpProbeEnabled" in privacy), "public privacy no longer mentions the removed UDP origin probe");
    const factFields = [...PRIVACY_FACTS.map((fact) => fact.field), "aiProcessingRegion"];
    if (ctx.spawned) {
      equal(
        PUBLIC_PRIVACY_PERIODS.map(([key]) => privacy[key]),
        PUBLIC_PRIVACY_PERIODS.map(([, , , factory]) => factory),
        "public privacy periods default to a 24-month staff access log, a 60-day hold, one 30-day extension and a 30-day notice delay"
      );
      equal(
        factFields.filter((field) => field in privacy),
        [],
        "a fresh server publishes no company fact (the policy says each is not published yet)"
      );
    } else {
      check(
        PRIVACY_FACTS.every(({ field }) => {
          const value = privacy[field];
          return value === undefined || (typeof value === "string" && value.length > 0 && value === value.trim());
        }),
        "published company facts are non-empty trimmed text (an unpublished one is left out)"
      );
      check(
        privacy.aiProcessingRegion === undefined || AI_PROCESSING_REGIONS.includes(privacy.aiProcessingRegion),
        "the AI processing region is DOMESTIC, OVERSEAS or left out",
        privacy.aiProcessingRegion
      );
      check(
        privacy.policyEffectiveDate === undefined || /^\d{4}-\d{2}-\d{2}$/.test(privacy.policyEffectiveDate),
        "the policy's effective date is YYYY-MM-DD or left out",
        privacy.policyEffectiveDate
      );
    }
    check(!("staffPasswordMin" in config.validation), "public config carries no staff password rules");
    check(config.validation.letterMin > 0 && config.validation.letterMax > config.validation.letterMin, "letter length bounds present");
    ctx.cnEnabled = config.support.enableChinaSupportInfo === true;
    if (config.delivery.deliveryDelaySeconds !== 0) {
      if (ctx.spawned) throw new CheckError("the spawned server must start with deliveryDelaySeconds = 0");
      // An existing server: switch the Schumann buffer off for the run and restore it afterwards.
      const login = await configuredSignIn(ctx, "ADMIN", "ADMIN (delivery delay)");
      ctx.restoreDelaySeconds = config.delivery.deliveryDelaySeconds;
      const put = await http("PUT", "/api/v1/admin/settings", { staff: login.token, body: { deliveryDelaySeconds: 0 } });
      expectStatus(put, 200, `deliveryDelaySeconds ${ctx.restoreDelaySeconds} -> 0 for the run`);
    } else {
      pass("deliveryDelaySeconds is 0 (immediate delivery)");
    }
    if (ctx.spawned) originBaseline = originTotal(await originStats(ctx.spawned, "before the first submission"));
  });

  await step("1", "i18n: locale parity and the error keys clients render", async () => {
    const maps = readLocales();
    const reference = Object.keys(maps.get("ko_KR") ?? {}).sort();
    for (const id of LOCALES) {
      const keys = Object.keys(maps.get(id) ?? {}).sort();
      equal(keys.length, reference.length, `${id}: ${keys.length} keys`);
      check(JSON.stringify(keys) === JSON.stringify(reference), `${id}: identical key set`);
    }
    info(`Korean home title: ${maps.get("ko_KR")?.["home.title"]}`);
    for (const id of ["ko_KR", "zh_CN", "en_US"]) {
      const value = maps.get(id)?.["reply.reservedByOtherTitle"];
      check(typeof value === "string" && value.length > 0, `${id} reply.reservedByOtherTitle: ${value}`);
    }
    for (const code of ASSERTED_CODES) {
      check(LOCALES.every((id) => typeof maps.get(id)?.[`error.${code}`] === "string"), `error.${code} exists in all locales`);
    }
    // The consent wording is one text in three languages: every bundle names the same version, and that
    // version is what a client sends when it onboards.
    const versions = LOCALES.map((id) => maps.get(id)?.["onboarding.consentVersion"]);
    check(
      versions.every((version) => version === consentVersion()),
      `onboarding.consentVersion is the same well-formed version in all locales (${consentVersion()})`,
      versions
    );
    // The privacy policy (P12): a period or company fact it states is a placeholder the page fills from the
    // public config, never a number or name written into the copy, and no copy makes a promise the product
    // cannot keep (zero personal data, GDPR, no transfer abroad).
    for (const [key, names] of PRIVACY_PLACEHOLDERS) {
      const missing = LOCALES.filter((id) => {
        const value = maps.get(id)?.[key];
        return typeof value !== "string" || !names.every((name) => value.includes(`{${name}}`));
      });
      equal(missing, [], `${key} states ${names.map((name) => `{${name}}`).join(", ")} in all locales`);
    }
    check(
      LOCALES.every((id) => typeof maps.get(id)?.["privacy.notPublished"] === "string" && typeof maps.get(id)?.["privacy.link"] === "string"),
      "every locale can say a fact is not published yet and link the policy (privacy.notPublished, privacy.link)"
    );
    for (const id of LOCALES) {
      const promises = Object.entries(maps.get(id) ?? {})
        .filter(([, value]) => BROKEN_PROMISES.test(value))
        .map(([key]) => key);
      equal(promises, [], `${id}: no copy promises zero personal data, GDPR or no transfer abroad`);
    }
  });

  await step("2", "Staff sessions (passkeys) and the console dashboard", async () => {
    // The sign-in options: usernameless (no allowCredentials), user verification required, a fresh challenge each time.
    const optionsRes = await post("/api/v1/admin/login/options", { ip: nextIp() });
    const options = expectStatus(optionsRes, 200, "POST /admin/login/options (public)");
    const again = needStatus(await post("/api/v1/admin/login/options", { ip: nextIp() }), 200, "sign-in options again");
    equal(keysOf(options), ["allowCredentials", "challenge", "rpId", "timeout", "userVerification"], "sign-in options: challenge, timeout, rpId, allowCredentials, userVerification");
    if (ctx.spawned) {
      equal(options.rpId, DEV_RP_ID, "a development server's relying party id is localhost");
    } else {
      const host = new URL(originOf()).hostname;
      check(
        typeof options.rpId === "string" && (host === options.rpId || host.endsWith(`.${options.rpId}`)),
        `relying party id ${options.rpId} fits the claimed origin ${originOf()} (pass --origin otherwise)`
      );
    }
    equal(
      [options.allowCredentials, options.userVerification, options.timeout],
      [[], "required", PASSKEY_TIMEOUT_MS],
      "no login id: any discoverable passkey, user verification required, 5 minutes to answer"
    );
    const challengeBytes = fromBase64url(options.challenge).length;
    check(challengeBytes >= 32 && options.challenge !== again.challenge, `a fresh ${challengeBytes}-byte challenge per ceremony (not shown)`);
    equal(optionsRes.headers.get("cache-control"), "no-store", "the sign-in options are Cache-Control: no-store");

    const admin = await configuredSignIn(ctx, "ADMIN", "ADMIN");
    check(admin.res.json.capabilities.canManageSettings === true, "ADMIN can manage settings");
    const cookie = setCookie(admin.res, "46hz_admin");
    check(cookie && /HttpOnly/i.test(cookie) && /SameSite=Strict/i.test(cookie), "46hz_admin cookie is HttpOnly + SameSite=Strict", cookie?.replace(/=[^;]*/, "=…"));
    ctx.admin = admin.token;
    ctx.adminAccount = admin.account;

    const moderator = await configuredSignIn(ctx, "MODERATOR", "MODERATOR");
    check(moderator.res.json.capabilities.canManageUsers === false, "MODERATOR cannot manage users");
    ctx.moderator = moderator.token;
    ctx.moderatorAccount = moderator.account;
    const counselor = await configuredSignIn(ctx, "COUNSELOR", "COUNSELOR");
    ctx.counselor = counselor.token;
    ctx.counselorAccount = counselor.account;
    info(
      `signed in as ${admin.account.displayName} (ADMIN), ${moderator.account.displayName} (MODERATOR) and ${counselor.account.displayName} (COUNSELOR) with passkeys`
    );
    // What each role may do: a COUNSELOR answers the counselor pool and moderates nothing; a MODERATOR is not a
    // counselor; an ADMIN may do both.
    const capabilities = (res: Res): Json => res.json?.capabilities ?? {};
    const capabilityRow = (caps: Json): boolean[] => [caps.canModerateContent, caps.canCounsel, caps.canManageUsers, caps.canManageSettings];
    equal(capabilityRow(capabilities(admin.res)), [true, true, true, true], "ADMIN capabilities: moderates, counsels, manages users and settings");
    equal(capabilityRow(capabilities(moderator.res)), [true, false, false, false], "MODERATOR capabilities: moderates, never counsels");
    equal(
      [...capabilityRow(capabilities(counselor.res)), capabilities(counselor.res).canManageResources, capabilities(counselor.res).canExportCompliancePacket],
      [false, true, false, false, false, false],
      "COUNSELOR capabilities: the counselor console only (no moderation, users, settings, resources or requests)"
    );

    // One answer for a passkey no account holds; the bodies of retired sign-ins say "this app or page is outdated".
    expectError(await passkeyLogin(SoftPasskey.es256()), 401, "INVALID_CREDENTIALS", "a passkey no account holds gets 401 INVALID_CREDENTIALS");
    expectError(
      await post("/api/v1/admin/login", { body: { passcode: "retired-passcode-body" }, ip: nextIp(), headers: NATIVE }),
      401,
      "INVALID_PASSCODE",
      "a retired {passcode} body (outdated app or page)"
    );
    const wordsLogin = await post("/api/v1/admin/login", { body: { passphrase: ctx.adminWords }, ip: nextIp(), headers: NATIVE });
    expectError(wordsLogin, 422, "CLIENT_UPDATE_REQUIRED", "a words sign-in from an app built before passkeys: even the right words sign no one in");
    const updateTexts = LOCALES.map((id) => readLocales().get(id)?.["error.CLIENT_UPDATE_REQUIRED"]);
    check(updateTexts.includes(wordsLogin.json?.error?.message), "the refusal carries the localized update text (message)", wordsLogin.json?.error?.message);
    check(!("staffToken" in (wordsLogin.json ?? {})) && setCookie(wordsLogin, "46hz_admin") === null, "a words sign-in issues no token and no cookie");
    expectError(
      await post("/api/v1/admin/login", { body: { passphrase: wrongWords(), code: "123456" }, ip: nextIp(), headers: NATIVE }),
      422,
      "CLIENT_UPDATE_REQUIRED",
      "words with an authenticator code (TOTP is gone)"
    );
    const missing = await post("/api/v1/admin/login", { body: {}, ip: nextIp(), headers: NATIVE });
    expectError(missing, 422, "VALIDATION_FAILED", "a sign-in without a credential");
    check(fieldCodes(missing).includes("credential/type"), "the refusal names credential/type", fieldCodes(missing));
    const shapeless = await post("/api/v1/admin/login", { body: { credential: { id: "AAAA", type: "public-key" } }, ip: nextIp(), headers: NATIVE });
    expectError(shapeless, 422, "VALIDATION_FAILED", "a credential that is not an AuthenticationResponseJSON");
    check(fieldCodes(shapeless).includes("credential/invalid"), "the refusal names credential/invalid", fieldCodes(shapeless));

    const dashboard = expectStatus(await get("/api/v1/admin/dashboard?tz=UTC", { staff: ctx.moderator }), 200, "MODERATOR dashboard (Bearer)");
    check(!("asnTableUpdatedAt" in dashboard), "the dashboard says nothing about the ASN table (it serves /diagnosis only)", Object.keys(dashboard));
    info(
      `letters today ${dashboard.letters.lettersToday}, pending ${dashboard.pendingModeration}, users ${dashboard.totalUsers}`
    );
    const viaCookie = expectStatus(await get("/api/v1/admin/session", { staffCookie: ctx.admin }), 200, "staff session via 46hz_admin cookie");
    equal([viaCookie.role, viaCookie.account?.id], ["ADMIN", admin.account.id], "cookie session resolves to the ADMIN account");
    const viaHeader = expectStatus(await get("/api/v1/admin/session", { staffHeader: ctx.moderator }), 200, "staff session via X-Hz-Staff-Token");
    equal([viaHeader.role, viaHeader.account?.id], ["MODERATOR", moderator.account.id], "header session resolves to the MODERATOR account");
    const counselorSession = expectStatus(await get("/api/v1/admin/session", { staff: ctx.counselor }), 200, "COUNSELOR staff session");
    equal(
      [counselorSession.role, counselorSession.account?.id, counselorSession.capabilities?.canCounsel, counselorSession.capabilities?.canModerateContent],
      ["COUNSELOR", counselor.account.id, true, false],
      "the session resolves to the COUNSELOR account (canCounsel, never canModerateContent)"
    );
    const counselorOwn = expectStatus(await get("/api/v1/admin/account", { staff: ctx.counselor }), 200, "COUNSELOR reads My account");
    equal([counselorOwn.account?.role, counselorOwn.account?.id], ["COUNSELOR", counselor.account.id], "My account names the COUNSELOR account and role");
    const signedOut = expectStatus(await get("/api/v1/admin/session"), 200, "staff session without a token (never 401)");
    equal([signedOut.role, signedOut.account ?? null], [null, null], "no token: no role, no account");
  });

  await step("2b", "Personal staff accounts: enrollment words, passkeys, resets, refusals", async () => {
    await verifyStaffAccounts(ctx);
  });

  await step("3", "Anonymous device sessions, migration codes, the consent and the under-14 refusal (P10)", async () => {
    writer = await onboard("writer", { language: "ko_KR", ageRange: "ADULT", preferredReplyType: "COMFORT" });
    r1 = await onboard("responder1", { language: "ko_KR", ageRange: "ADULT", preferredReplyType: "JUST_BEING_HEARD" });
    r2 = await onboard("responder2", { language: "ko_KR", ageRange: "ADULT", preferredReplyType: "COMFORT" });
    for (const user of [writer, r1, r2]) {
      check(/^[A-Za-z0-9_-]{43}$/.test(user.token), `${user.label}: 256-bit base64url session token`);
      check(/^46HZ-[A-HJ-NP-Z2-9]{4}-[A-HJ-NP-Z2-9]{4}$/.test(user.code), `${user.label}: migration code 46HZ-XXXX-XXXX (not shown)`);
      check(/^Letter [A-Z0-9]{5}$/.test(user.handle), `${user.label}: anonymous handle ${user.handle}`);
    }
    equal(writer.trustScore, 50, "new users start at trust 50");

    // Web path: the session cookie only (no token in the body).
    const res = await post("/api/v1/session/onboard", {
      body: withConsent({ ageRange: "ADULT", preferredReplyType: "COMFORT" }),
      ip: nextIp(),
      headers: { "x-hz-client": "web" }
    });
    expectStatus(res, 201, "web onboarding");
    const cookie = setCookie(res, "46hz_session");
    check(
      cookie && /HttpOnly/i.test(cookie) && /SameSite=Lax/i.test(cookie),
      "46hz_session cookie is HttpOnly + SameSite=Lax",
      cookie?.replace(/=[^;]*/, "=…")
    );
    check(res.json.sessionToken === undefined, "web clients get no sessionToken in the body");
    check(
      !("sensitiveConsentAt" in res.json.user) && !("consentVersion" in res.json.user),
      "the profile carries no consent fields (they are read on `my records`)",
      Object.keys(res.json.user)
    );
    created.users.push(res.json.user.id);
    const me = expectStatus(await get("/api/v1/session/me", { cookieUser: writer }), 200, "GET /session/me via cookie");
    equal(me.user?.id, writer.id, "cookie session resolves the writer");
    equal(me.locale, "ko_KR", "writer locale ko_KR");
    check(!JSON.stringify(me).includes("Hash"), "profile never exposes credential digests");

    // Recovery adds a device session (contract §9: one session per device).
    const typed = writer.code.replace(/^46HZ-/, "").toLowerCase();
    const recovered = expectStatus(
      await post("/api/v1/session/recover", { body: { migrationCode: typed }, ip: writer.ip, headers: { "x-hz-client": "maui" } }),
      200,
      "recover with a lower-cased code without its prefix"
    );
    equal(recovered.user.id, writer.id, "recovery finds the writer");
    check(recovered.sessionToken !== writer.token, "recovery issues a new device token");
    const second: User = { ...writer, label: "writer (second device)", token: recovered.sessionToken };
    expectStatus(await get("/api/v1/letters/inbox", { user: second }), 200, "the recovered device is signed in");
    expectStatus(await get("/api/v1/letters/inbox", { user: writer }), 200, "the first device stays signed in");
    expectError(
      await post("/api/v1/session/recover", { body: { migrationCode: "46HZ-AAAA-AAAA" }, ip: writer.ip }),
      401,
      "INVALID_CODE",
      "unknown migration code"
    );
    expectError(
      await post("/api/v1/session/recover", { body: { migrationCode: "   " }, ip: writer.ip }),
      400,
      "EMPTY_CODE",
      "blank migration code"
    );
    const logout = await post("/api/v1/session/logout", { user: second });
    check(logout.status === 204, "logout of the second device (204)", logout.status);
    expectError(await get("/api/v1/letters/inbox", { user: second }), 401, "UNAUTHENTICATED", "the logged-out device token is dead");
    expectStatus(await get("/api/v1/letters/inbox", { user: writer }), 200, "the first device is unaffected");
    expectError(await get("/api/v1/letters/inbox"), 401, "UNAUTHENTICATED", "no credentials");

    // P10: an account exists only with the separate consent to the processing of sensitive information, and
    // nobody under 14 gets one. A refused onboarding creates nothing: no user, no session, no cookie.
    // (Each attempt comes from its own address: the onboarding limiter counts per IP.)
    const usersBefore = expectStatus(
      await get("/api/v1/admin/dashboard?tz=UTC", { staff: ctx.moderator }),
      200,
      "dashboard before the refused onboardings"
    ).totalUsers;
    const adult = { language: "ko_KR", ageRange: "ADULT", preferredReplyType: "COMFORT" };
    // An app built before the consent (neither field) is told to update, in the request's language, and nothing
    // is created either.
    const outdated = await post("/api/v1/session/onboard", { body: adult, ip: nextIp(), headers: NATIVE });
    expectError(outdated, 422, "CLIENT_UPDATE_REQUIRED", "onboarding from an app built before the consent");
    check(
      typeof outdated.json?.error?.message === "string" && outdated.json.error.message.includes("업데이트"),
      "onboarding from an app built before the consent: the message asks for an update in the body's language (ko_KR)",
      outdated.json
    );
    check(createdNothing(outdated), "onboarding from an app built before the consent: no session cookie, token, migration code or profile");
    const refusedConsents: [Json, string, string][] = [
      [{ ...adult, sensitiveConsent: false, consentVersion: consentVersion() }, "sensitiveConsent/required", "onboarding with the consent refused"],
      [{ ...adult, consentVersion: consentVersion() }, "sensitiveConsent/required", "onboarding without the consent but with its version"],
      [{ ...adult, sensitiveConsent: "yes", consentVersion: consentVersion() }, "sensitiveConsent/type", "onboarding with a consent that is not true or false"],
      [{ ...adult, sensitiveConsent: true }, "consentVersion/type", "onboarding without the version of the consent wording"],
      [{ ...adult, sensitiveConsent: true, consentVersion: "not a version!" }, "consentVersion/invalid", "onboarding with a malformed consent version"],
      [{ ...adult, sensitiveConsent: true, consentVersion: "v".repeat(33) }, "consentVersion/invalid", "onboarding with a consent version over 32 characters"]
    ];
    for (const [body, field, label] of refusedConsents) {
      const refused = await post("/api/v1/session/onboard", { body, ip: nextIp(), headers: NATIVE });
      expectError(refused, 422, "VALIDATION_FAILED", label);
      check(fieldCodes(refused).includes(field), `${label}: the refusal names ${field}`, fieldCodes(refused));
      check(createdNothing(refused), `${label}: no session cookie, token, migration code or profile`);
    }
    const unknownAge = await post("/api/v1/session/onboard", { body: withConsent({ ...adult, ageRange: "UNDER_13" }), ip: nextIp(), headers: NATIVE });
    expectError(unknownAge, 422, "VALIDATION_FAILED", "onboarding with an age range the server does not know");
    check(fieldCodes(unknownAge).includes("ageRange/enum"), "the refusal names ageRange/enum", fieldCodes(unknownAge));

    // Under 14: refused before any other field is read, so the answer is the same with a complete body,
    // with nothing else in it and with everything else wrong. The body is the code alone.
    const under14Bodies: [Json, Record<string, string>, string][] = [
      [withConsent({ ...adult, ageRange: "UNDER_14" }), NATIVE, "under 14 with the consent given (app)"],
      [withConsent({ ...adult, ageRange: "UNDER_14" }), WEB, "under 14 with the consent given (browser)"],
      [{ ageRange: "UNDER_14" }, NATIVE, "under 14 with nothing else in the body"],
      [{ ageRange: "UNDER_14", language: "fr_FR", preferredReplyType: "HUGS", sensitiveConsent: "yes" }, WEB, "under 14 with every other field wrong"]
    ];
    for (const [body, headers, label] of under14Bodies) {
      const refused = await post("/api/v1/session/onboard", { body, ip: nextIp(), headers });
      expectError(refused, 403, "UNDER_14", label);
      equal(refused.json, { error: { code: "UNDER_14" } }, `${label}: the refusal is the code alone`);
      check(createdNothing(refused), `${label}: no session cookie, token, migration code or profile`);
    }
    const usersAfter = expectStatus(
      await get("/api/v1/admin/dashboard?tz=UTC", { staff: ctx.moderator }),
      200,
      "dashboard after the refused onboardings"
    ).totalUsers;
    if (ctx.spawned) {
      equal(usersAfter, usersBefore, `the refused onboardings stored no user row (${usersBefore} users before and after)`);
      if (originBaseline !== null) {
        equal(
          originTotal(await originStats(ctx.spawned, "after the refused onboardings")),
          originBaseline,
          "onboarding, refused or not, writes no origin record"
        );
      }
    } else {
      info(`users before/after the refused onboardings: ${usersBefore}/${usersAfter} (compared on a spawned server only)`);
    }

    // The other two age ranges are accepted; the profile keeps the two stored values (UNDER_18 | ADULT).
    // People aged 14 to 17 are answered by counselors only (step 6f): the profile says so.
    const minorIp = nextIp();
    const minorRes = await post("/api/v1/session/onboard", {
      body: withConsent({ ageRange: "UNDER_18", preferredReplyType: "COMFORT" }),
      ip: minorIp,
      headers: NATIVE
    });
    const minorJson = expectStatus(minorRes, 201, "onboarding as 14 to 17 (UNDER_18) with the consent");
    created.users.push(minorJson.user.id);
    equal(minorJson.user.ageRange, "UNDER_18", "the profile says UNDER_18");
    equal(minorJson.user.counselorOnly, true, "a person aged 14 to 17 is counselorOnly (no peer pool; counselors answer their letters)");
    equal(me.user?.counselorOnly, false, "an adult is not counselorOnly");
    minor = {
      label: "minor",
      id: minorJson.user.id,
      token: minorJson.sessionToken,
      code: minorJson.migrationCode,
      handle: minorJson.user.anonymousHandle,
      ip: minorIp,
      trustScore: minorJson.user.trustScore
    };
    const minorMe = expectStatus(await get("/api/v1/session/me", { user: minor }), 200, "the minor's profile (GET /session/me)");
    equal([minorMe.user?.ageRange, minorMe.user?.counselorOnly], ["UNDER_18", true], "GET /session/me keeps UNDER_18 and counselorOnly");
  });

  let r1Stream: EventStream | null = null;
  await step("4", "Letter pipeline: offline PII scrub, fail-safe hold, moderation", async () => {
    // Korean draft (the writer's locale): Korean placeholders.
    const koRes = await post("/api/v1/letters/preview", { user: writer, body: { rawText: KO_LETTER } });
    const ko = expectStatus(koRes, 201, "Korean preview creates a DRAFT");
    check(!ko.processedText.includes("010-1234-5678"), "Korean phone number removed", ko.processedText);
    check(!ko.processedText.includes("minji.verify@example.com"), "Korean-letter email removed", ko.processedText);
    info(`ko processed: ${ko.processedText}`);
    expectStatus(await http("DELETE", `/api/v1/letters/${ko.id}/draft`, { user: writer }), 204, "cancel the Korean draft");

    const res = await post("/api/v1/letters/preview", { user: writer, body: { rawText: V022_LETTER, language: "en_US" } });
    const draft = expectStatus(res, 201, "preview creates a DRAFT");
    letterId = draft.id;
    rawText = draft.rawText;
    created.letters.push(letterId);
    equal(draft.status, "DRAFT", "status DRAFT");
    check(!draft.processedText.includes("555-123-4567"), "phone number removed from processedText", draft.processedText);
    check(!draft.processedText.includes("user@test.com"), "email removed from processedText", draft.processedText);
    info(`processed: ${draft.processedText}`);
    info(`risk ${draft.riskLevel}, tags [${draft.emotionTags.join(", ")}], aiMode ${draft.analysis.aiMode}`);
    if (ctx.offlineAi) {
      equal(draft.analysis.aiMode, "OFFLINE_FALLBACK", "no AI key: offline fallback");
      equal(draft.riskLevel, "SENSITIVE", "no AI key: held as SENSITIVE for a moderator");
      equal(draft.analysis.risk.peerSafe, false, "a held letter is not peer-safe");
      check(draft.processedText.includes("[phone removed]"), "en_US phone placeholder", draft.processedText);
      check(draft.processedText.includes("[email removed]"), "en_US email placeholder", draft.processedText);
      equal(draft.emotionTags, [], "no fabricated emotion tags");
    }

    // The device a native app reports on confirm: the exact model and OS are sealed with the origin, staff
    // see the OS family only (step 7).
    const confirm = await post("/api/v1/letters", {
      user: writer,
      body: { letterId, processedText: draft.processedText },
      headers: LETTER_DEVICE
    });
    const confirmed = expectStatus(confirm, 200, "confirm the draft");
    confirmedAtMs = Date.now();
    submissions += 1;
    equal(confirmed.letter.status, "PENDING", "submitted letters wait for moderation (PENDING)");
    check(["NORMAL", "SENSITIVE"].includes(confirmed.letter.riskLevel), `risk ${confirmed.letter.riskLevel}`);
    if (ctx.offlineAi) equal(confirmed.letter.riskLevel, "SENSITIVE", "the hold survives confirmation");
    equal(confirmed.letter.masked, confirmed.letter.riskLevel !== "NORMAL", "masked exactly while held");
    equal(confirmed.routedToSupport, false, "not a crisis route");
    equal(confirmed.letter.pool, "PEER", "an adult's letter goes to the peer pool (pool PEER)");

    const pending = expectStatus(await get(`/api/v1/letters/${letterId}`, { user: writer }), 200, "writer letter detail");
    equal(pending.status, "PENDING", "detail shows PENDING");
    equal(pending.maxReplies, 7, "harmonic cap 7");
    equal(
      pending.retainedOnDelete,
      false,
      ctx.offlineAi
        ? "offline SENSITIVE fail-safe does not escalate retention (retainedOnDelete=false)"
        : "initial pending letter has retainedOnDelete=false"
    );
    check(
      !("retainedUntil" in pending) && !("retainedReason" in pending) && !("appealContact" in pending),
      "ordinary letter omits retainedUntil/retainedReason/appealContact"
    );
    check(!(await poolIds(r1)).includes(letterId), "a pending letter is not in the reply pool");

    if (!ctx.options.skipSse) r1Stream = await openStream("responder1 global stream", "/api/v1/events/stream", { user: r1 });

    const moderated = expectStatus(
      await post("/api/v1/admin/moderate", {
        staff: ctx.moderator,
        body: { targetType: "LETTER", targetId: letterId, newStatus: "APPROVED", riskLevel: "NORMAL" }
      }),
      200,
      "MODERATOR approves and lowers the risk to NORMAL"
    );
    equal([moderated.status, moderated.riskLevel], ["APPROVED", "NORMAL"], "moderation result APPROVED / NORMAL");
    equal(moderated.event?.actorRole, "MODERATOR", "audit row records the moderator role");
    equal(moderated.event?.actorId, ctx.moderatorAccount?.id, "audit row records the acting moderator account");
    const detail = expectStatus(await get(`/api/v1/letters/${letterId}`, { user: writer }), 200, "writer letter detail");
    equal([detail.status, detail.riskLevel], ["APPROVED", "NORMAL"], "detail shows APPROVED / NORMAL");
    check(Date.parse(detail.availableAt) <= Date.now() + 2000, "availableAt <= now (no delivery delay)", detail.availableAt);
    expectError(
      await post("/api/v1/admin/moderate", {
        staff: ctx.moderator,
        body: { targetType: "LETTER", targetId: letterId, status: "PENDING" }
      }),
      409,
      "INVALID_TRANSITION",
      "APPROVED -> PENDING is not a legal transition"
    );
  });

  let winner!: User;
  let loser!: User;
  await step("5", "The 15-minute reply lease protocol", async () => {
    const letterStream = ctx.options.skipSse
      ? null
      : await openStream("writer letter stream", `/api/v1/events/letters/${letterId}`, { user: writer });

    check((await poolIds(r1)).includes(letterId), "responder1's pool contains the letter");
    check(!(await poolIds(writer)).includes(letterId), "the writer's own pool does not");
    expectError(await claim(writer, letterId), 403, "CANNOT_REPLY_OWN_LETTER", "the writer cannot claim their own letter");

    const claimed = expectStatus(await claim(r1, letterId), 200, "responder1 claims");
    const expiresIn = Date.parse(claimed.lease.leaseExpiresAt) - Date.now();
    check(Math.abs(expiresIn - 15 * 60_000) <= 5000, "lease expires in 15 minutes (±5 s)", claimed.lease.leaseExpiresAt);
    check(claimed.lease.remainingSeconds > 890 && claimed.lease.remainingSeconds <= 900, "remainingSeconds in (890, 900]", claimed.lease.remainingSeconds);
    equal(claimed.lease.status, "OFFERED", "lease status OFFERED");
    if (letterStream) {
      const event = await waitEvent(letterStream, "lease.updated", (d) => d?.letterId === letterId, sseTimeout);
      equal(event.data.status, "OFFERED", "SSE lease.updated OFFERED for the writer");
      equal(event.data.mine, false, "SSE lease.updated mine=false for a recipient who does not hold the lease");
      check(!event.raw.includes(r1.id) && !event.raw.includes(writer.id), "SSE payloads carry no user ids", event.raw);
    }

    expectError(await claim(r2, letterId), 423, "LOCKED_BY_ANOTHER", "responder2 is locked out");
    check(!(await poolIds(r2)).includes(letterId), "responder2's pool hides the leased letter");
    const refreshed = expectStatus(await claim(r1, letterId), 200, "responder1 refreshes the lease");
    equal(refreshed.lease.refreshed, true, "refresh is reported");
    const released = await post(`/api/v1/letters/${letterId}/release`, { user: r1 });
    check(released.status === 204, "responder1 releases (204)", released.status);
    check((await poolIds(r2)).includes(letterId), "responder2's pool shows the letter again");
    if (letterStream) {
      await waitEvent(letterStream, "lease.updated", (d) => d?.letterId === letterId && d?.status !== "OFFERED", sseTimeout);
      pass("SSE lease.updated after the release");
    }

    // Race: both responders claim at once; exactly one wins.
    const [a, b] = await Promise.all([claim(r1, letterId), claim(r2, letterId)]);
    const statuses = [a.status, b.status].sort();
    equal(statuses, [200, 423], "concurrent claims: exactly one 200 and one 423");
    const lost = a.status === 423 ? a : b;
    equal(errorCode(lost), "LOCKED_BY_ANOTHER", "the loser gets LOCKED_BY_ANOTHER");
    usedCodes.add("LOCKED_BY_ANOTHER");
    winner = a.status === 200 ? r1 : r2;
    loser = winner === r1 ? r2 : r1;
    info(`race winner: ${winner.label}`);
    letterStream?.close();

    if (r1Stream) {
      await waitEvent(r1Stream, "letter.available", (d) => d?.letterId === letterId, 25_000);
      pass("SSE letter.available reached a responder (scheduler dispatch)");
    }
  });

  let replyId = "";
  await step("6", "Coaching, reply, moderation, delayed delivery, feedback", async () => {
    const coach = expectStatus(
      await post("/api/v1/replies/coach", { user: winner, body: { letterId, replyText: JUDGMENTAL_REPLY } }),
      200,
      "the lease holder gets coaching"
    );
    check(typeof coach.coachedText === "string" && Array.isArray(coach.flags) && coach.metrics, "coaching shape (coachedText, flags, metrics)");
    info(`coach flags [${coach.flags.join(", ")}], aiMode ${coach.aiMode}`);
    if (ctx.offlineAi) {
      equal(coach.coachedText, JUDGMENTAL_REPLY, "offline coaching returns the draft unchanged");
      equal(coach.flags, [], "offline coaching invents no flags");
    }
    expectError(
      await post("/api/v1/replies", { user: loser, body: { letterId, rawText: KIND_REPLY, coachedText: KIND_REPLY } }),
      423,
      "LOCKED_BY_ANOTHER",
      "the race loser cannot submit while the winner holds the lease"
    );
    const outsider = await onboard("outsider", { ageRange: "ADULT", preferredReplyType: "COMFORT" });
    expectError(
      await post("/api/v1/replies", { user: outsider, body: { letterId, rawText: KIND_REPLY, coachedText: KIND_REPLY } }),
      423,
      "LOCKED_BY_ANOTHER",
      "nobody else can submit while the lease is held"
    );

    const submitted = expectStatus(
      await post("/api/v1/replies", { user: winner, body: { letterId, rawText: JUDGMENTAL_REPLY, coachedText: KIND_REPLY } }),
      201,
      "the lease holder submits"
    );
    replyId = submitted.reply.id;
    submissions += 1;
    equal(submitted.reply.status, "PENDING", "replies wait for moderation (PENDING)");
    equal(submitted.routedToSupport, false, "a kind reply is not routed to support (routedToSupport false)");
    check(["NORMAL", "SENSITIVE"].includes(submitted.reply.riskLevel), `the screen's risk ${submitted.reply.riskLevel} (NORMAL or SENSITIVE)`);
    if (ctx.offlineAi) equal(submitted.reply.riskLevel, "SENSITIVE", "no AI key: the reply is held as SENSITIVE for a moderator (fail-safe)");
    expectError(
      await post("/api/v1/replies", { user: winner, body: { letterId, rawText: KIND_REPLY, coachedText: KIND_REPLY } }),
      409,
      "ALREADY_REPLIED",
      "a second reply to the same letter"
    );
    expectError(
      await post("/api/v1/replies", { user: outsider, body: { letterId, rawText: KIND_REPLY, coachedText: KIND_REPLY } }),
      409,
      "LEASE_REQUIRED",
      "submitting without one's own lease (claim first)"
    );

    const writerStream = ctx.options.skipSse ? null : await openStream("writer global stream", "/api/v1/events/stream", { user: writer });
    const inboxBefore = expectStatus(await get("/api/v1/letters/inbox", { user: writer }), 200, "writer inbox");
    check(!inboxBefore.receivedReplies.some((r: Json) => r.id === replyId), "a pending reply is not delivered");

    const approved = expectStatus(
      await post("/api/v1/admin/moderate", { staff: ctx.moderator, body: { targetType: "REPLY", targetId: replyId, status: "APPROVED" } }),
      200,
      "MODERATOR approves the reply"
    );
    equal(approved.status, "APPROVED", "reply APPROVED");
    check(approved.deliveredAt && Date.parse(approved.deliveredAt) <= Date.now() + 2000, "deliveredAt <= now (no delay)", approved.deliveredAt);
    if (writerStream) {
      const delivered = await waitEvent(writerStream, "reply.delivered", (d) => d?.replyId === replyId, 25_000);
      equal(delivered.data.letterId, letterId, "SSE reply.delivered reached the author (scheduler dispatch)");
      writerStream.close();
    }
    const inbox = expectStatus(await get("/api/v1/letters/inbox", { user: writer }), 200, "writer inbox");
    check(inbox.receivedReplies.some((r: Json) => r.id === replyId), "the approved reply is in the inbox");
    equal(inbox.receivedReplies.find((r: Json) => r.id === replyId)?.fromCounselor, false, "a peer's reply is not marked as a counselor's (fromCounselor false)");
    const mine = inbox.letters.find((l: Json) => l.id === letterId);
    equal(mine?.replyCount, 1, "inbox reply count 1");
    equal(mine?.pool, "PEER", "an adult's letter is in the peer pool (pool PEER)");

    const feedback = expectStatus(
      await post(`/api/v1/replies/${replyId}/feedback`, {
        user: writer,
        body: { feltUnderstood: true, helpful: true, tooJudgmental: false, tooMuchAdvice: false }
      }),
      201,
      "the author leaves feedback"
    );
    equal(feedback.reported, false, "not a report");
    expectError(
      await post(`/api/v1/replies/${replyId}/feedback`, { user: writer, body: { feltUnderstood: true, helpful: true } }),
      409,
      "FEEDBACK_EXISTS",
      "feedback is applied once"
    );
    const users = expectStatus(await get("/api/v1/admin/users?limit=200", { staff: ctx.admin }), 200, "ADMIN user list");
    const row = users.items.find((u: Json) => u.id === winner.id);
    equal(row?.trustScore, winner.trustScore + 7, `responder trust ${winner.trustScore} -> ${winner.trustScore + 7}`);
    const me = expectStatus(await get("/api/v1/session/me", { user: winner }), 200, "responder profile");
    equal(me.user.trustScore, winner.trustScore + 7, "the responder sees the new trust score");
  });

  await step("6b", "Harmonic cap 7 -> 15, read models, support directory, comments", async () => {
    const before = expectStatus(await get(`/api/v1/letters/${letterId}`, { user: writer }), 200, "writer detail");
    equal(before.maxReplies, 7, "maxReplies 7");
    for (let i = 1; i <= 6; i += 1) {
      const filler = await onboard(`filler${i}`, { ageRange: "ADULT", preferredReplyType: "COMFORT" });
      expectStatus(await claim(filler, letterId), 200, `filler${i} claims`);
      const text = `Resonant reply harmonic #${i} — thank you for sharing this gently.`;
      const reply = expectStatus(
        await post("/api/v1/replies", { user: filler, body: { letterId, rawText: text, coachedText: text } }),
        201,
        `filler${i} replies`
      );
      submissions += 1;
      expectStatus(
        await post("/api/v1/admin/moderate", { staff: ctx.admin, body: { targetType: "REPLY", targetId: reply.reply.id, status: "APPROVED" } }),
        200,
        `ADMIN approves filler${i}`
      );
    }
    const eighth = await onboard("user8", { ageRange: "ADULT", preferredReplyType: "COMFORT" });
    expectError(await claim(eighth, letterId), 409, "RESONANCE_LIMIT_REACHED", "the 8th responder hits the 7th harmonic");
    expectError(await post(`/api/v1/letters/${letterId}/expand`, { user: eighth }), 404, "NOT_FOUND", "only the author may expand");
    const expanded = expectStatus(await post(`/api/v1/letters/${letterId}/expand`, { user: writer }), 200, "the author expands");
    equal(expanded.maxReplies, 15, "maxReplies 15");
    expectError(await post(`/api/v1/letters/${letterId}/expand`, { user: writer }), 409, "ALREADY_EXPANDED", "expanding twice");
    expectStatus(await claim(eighth, letterId), 200, "the 8th responder may claim now");
    const freed = await post(`/api/v1/letters/${letterId}/release`, { user: eighth });
    check(freed.status === 204, "the 8th responder releases (204)", freed.status);

    const detail = expectStatus(await get(`/api/v1/letters/${letterId}`, { user: writer }), 200, "writer detail");
    const approvedReplies = detail.replies.filter((r: Json) => r.status === "APPROVED").length;
    check(approvedReplies >= 7, `>= 7 approved replies visible to the author (${approvedReplies})`);
    check(Array.isArray(detail.comments), "detail carries a comments array");
    equal(detail.resonance.max, 15, "resonance meter max 15");
    check(!JSON.stringify(detail).includes(winner.id), "the author never sees responder ids");
    const responderView = expectStatus(await get(`/api/v1/letters/${letterId}`, { user: winner }), 200, "responder detail");
    equal(responderView.rawText, null, "responders never see the raw text");
    const inbox = expectStatus(await get("/api/v1/letters/inbox", { user: writer }), 200, "writer inbox");
    const mine = inbox.letters.find((l: Json) => l.id === letterId);
    check(mine && mine.replyCount >= 7, `inbox reply count >= 7 (${mine?.replyCount})`);

    const list = expectStatus(
      await get(`/api/v1/admin/letters?date=${utcDate()}&tz=UTC&pageSize=100`, { staff: ctx.moderator }),
      200,
      "admin letters filtered by today's date"
    );
    check(list.items.some((l: Json) => l.id === letterId), "the letter is in today's admin list");
    if (detail.emotionTags.length > 0) {
      const tag = encodeURIComponent(detail.emotionTags[0]);
      const tagged = expectStatus(await get(`/api/v1/admin/letters?tag=${tag}&date=${utcDate()}&tz=UTC`, { staff: ctx.moderator }), 200, "admin letters by tag");
      check(tagged.items.some((l: Json) => l.id === letterId), `the letter is listed under tag ${detail.emotionTags[0]}`);
    } else {
      info("no emotion tags (offline AI): tag filter skipped");
    }
    const reports = expectStatus(await get("/api/v1/admin/reports", { staff: ctx.moderator }), 200, "admin reports");
    check(Array.isArray(reports.items), "reports is a list");
    const log = expectStatus(
      await get(`/api/v1/admin/moderation-log?targetId=${letterId}`, { staff: ctx.moderator }),
      200,
      "moderation log of the letter"
    );
    check(log.items.length > 0, `audit trail has ${log.items.length} row(s)`);
    const approval = log.items.find((e: Json) => e.actorId === ctx.moderatorAccount?.id);
    equal(
      [approval?.actorRole, approval?.actorName],
      ["MODERATOR", ctx.moderatorAccount?.displayName],
      "the moderation log names the acting account (display name) and its role"
    );
    check(
      log.items.filter((e: Json) => e.actorRole === "SYSTEM").every((e: Json) => e.actorId === null && e.actorName === null),
      "system rows name no account"
    );

    // Crisis directory: strictly the Republic of Korea and Mainland China lines.
    const support = expectStatus(await get("/api/v1/support-resources"), 200, "public support directory");
    const allowed = new Set([...KR_HOTLINES, ...CN_HOTLINES].map(digits));
    const numbers: string[] = [
      ...support.hotlines.map((h: Json) => h.number as string),
      ...support.resources.map((r: Json) => r.phone as string | null).filter((p: string | null): p is string => !!p)
    ];
    for (const number of numbers) check(allowed.has(digits(number)), `whitelisted crisis line ${number}`);
    for (const hotline of support.hotlines) {
      equal(hotline.tel, digits(hotline.number), `hotline ${hotline.number} dials its own digits`);
      check(["KR", "CN"].includes(hotline.region), `hotline ${hotline.number} region ${hotline.region}`);
    }
    const shown = new Set(support.hotlines.map((h: Json) => h.number as string));
    for (const number of KR_HOTLINES) check(shown.has(number), `KR hotline ${number} present`);
    if (support.enableChinaSupportInfo) {
      for (const number of CN_HOTLINES) check(shown.has(number), `CN hotline ${number} present`);
    } else {
      check(!support.hotlines.some((h: Json) => h.region === "CN"), "CN hotlines hidden while disabled");
    }
    if (ctx.spawned) equal(support.enableChinaSupportInfo, true, "CN support info enabled by the run's settings.toml");
    const kr = expectStatus(await get("/api/v1/support-resources?region=KR"), 200, "KR-only directory");
    check(kr.resources.every((r: Json) => r.region === "KR"), "region=KR returns only KR rows");
    check(support.degraded === false, "directory not degraded");

    // Passage comments. A comment writes one origin record in its own transaction, like a letter or a reply;
    // the app reports its device here too. (The wait puts that record in a later whole second than the
    // letter's, so step 7 can tell it is the writer's newest.)
    await pastSecondOf(confirmedAtMs);
    const comment = expectStatus(
      await post(`/api/v1/letters/${letterId}/comments`, {
        user: writer,
        body: { selectedText: "burned out", content: "This line matters to me." },
        headers: COMMENT_DEVICE
      }),
      201,
      "the author comments on a passage"
    );
    lastOriginMs = Date.now();
    submissions += 1;
    check(
      !Object.keys(comment).some((key) => /origin|seal|device|^os/i.test(key)),
      "the comment response carries nothing about its origin",
      Object.keys(comment)
    );
    // Refused comments leave no origin record: one refused before storage, one by the storage transaction.
    const blank = await post(`/api/v1/letters/${letterId}/comments`, {
      user: writer,
      body: { content: "   " },
      headers: COMMENT_DEVICE
    });
    expectError(blank, 422, "VALIDATION_FAILED", "a comment with nothing in it");
    check(fieldCodes(blank).some((code) => code.startsWith("content/length_1_")), "the refusal names content/length", fieldCodes(blank));
    // The offline crisis screen keeps a comment with a crisis signal back: not posted, no origin record.
    expectError(
      await post(`/api/v1/letters/${letterId}/comments`, {
        user: writer,
        body: { content: "Some days I just want to die." },
        headers: COMMENT_DEVICE
      }),
      422,
      "COMMENT_CRISIS_SIGNAL",
      "a comment with a crisis signal is not posted"
    );
    expectError(
      await post(`/api/v1/letters/${letterId}/comments`, { user: eighth, body: { content: "A stranger's comment." }, headers: COMMENT_DEVICE }),
      404,
      "NOT_FOUND",
      "someone who neither wrote the letter nor replied cannot comment"
    );
    if (ctx.spawned && originBaseline !== null) {
      const stats = await originStats(ctx.spawned, "after the comment");
      equal(
        originTotal(stats) - originBaseline,
        submissions,
        `one origin record per confirmed letter, submitted reply and comment (${submissions}); none for a refused submission`
      );
    }
    const removed = await http("DELETE", `/api/v1/comments/${comment.id}`, { user: writer });
    check(removed.status === 204, "the author deletes the comment (204)", removed.status);
  });

  /** The race winner's "my records" answer in step 6c, compared byte for byte before the cleanup. */
  let winnerRecords = "";
  await step("6c", "My records: what is kept about the caller (P11)", async () => {
    expectError(await get(MY_RECORDS_PATH), 401, "UNAUTHENTICATED", "my records without a session");
    expectError(await get(MY_RECORDS_PATH, { staff: ctx.admin }), 401, "UNAUTHENTICATED", "a staff token is not a user session (my records)");

    const publicConfig = expectStatus(await get("/api/v1/config/public"), 200, "public config (retention months, contact)");
    const originMonths: number = publicConfig.privacy.originRetentionMonths;
    const troublingMonths: number = publicConfig.privacy.troublingRetentionMonths;
    /** A keep-until date `months` calendar months after `from` (28 to 31 days each). */
    const keptMonths = (from: string, until: unknown, months: number): boolean => {
      if (typeof until !== "string" || !RFC3339_MS.test(until) || !RFC3339_MS.test(from)) return false;
      const days = (Date.parse(until) - Date.parse(from)) / 86_400_000;
      return days >= months * 28 && days <= months * 31 + 1;
    };

    // The writer: one record for the confirmed letter and one for the comment (deleted since, record kept).
    const res = await get(MY_RECORDS_PATH, { user: writer });
    const mine = expectStatus(res, 200, "the writer reads their records");
    equal(
      Object.keys(mine).sort(),
      MY_RECORDS_KEYS,
      "my records: the consent, the retention months, origin records, sealed copies, provisions and the contact"
    );
    equal(mine.consentVersion, consentVersion(), "the version of the consent wording the app showed is kept");
    const consentAt = typeof mine.sensitiveConsentAt === "string" ? Date.parse(mine.sensitiveConsentAt) : Number.NaN;
    check(
      RFC3339_MS.test(String(mine.sensitiveConsentAt)) && consentAt >= runStartedMs - 300_000 && consentAt <= Date.now() + 300_000,
      "the consent time is when the writer onboarded (RFC 3339)",
      mine.sensitiveConsentAt
    );
    equal(
      [mine.originRetentionMonths, mine.troublingRetentionMonths],
      [originMonths, troublingMonths],
      "my records carry the live retention months"
    );
    equal(
      mine.contact,
      publicConfig.privacy.retentionAppealContact ?? null,
      "the contact for asking to see sealed items is the live retentionAppealContact (null while it is blank)"
    );
    equal(mine.provisions, [], "no provision to an authority is listed");
    equal(mine.sealedCopies, [], "no sealed copy: the writer deleted no troubling letter");
    equal(mine.originsTruncated, false, "the list is complete");
    equal(
      (mine.origins as Json[]).map((o) => o.targetType),
      ["COMMENT", "LETTER"],
      "one origin record per submission of the writer, newest first (the comment, then the letter)"
    );
    for (const origin of mine.origins as Json[]) {
      equal(
        Object.keys(origin).sort(),
        MY_ORIGIN_KEYS,
        `${origin.targetType} record: when, client kind, OS family, tier, keep-until and whether sealed items are kept (no network, nothing sealed)`
      );
      check(typeof origin.id === "string" && origin.id.length > 0 && typeof origin.sealed === "boolean", `${origin.targetType} record: an id and a sealed flag`, origin);
      check(
        keptMonths(origin.collectedAt, origin.keepUntil, originMonths),
        `${origin.targetType} record: kept ${originMonths} month(s) from when it was collected`,
        [origin.collectedAt, origin.keepUntil]
      );
    }
    const [commentOrigin, letterOrigin] = mine.origins as Json[];
    equal(
      [letterOrigin.letterId, letterOrigin.client, letterOrigin.osFamily, letterOrigin.tier],
      [letterId, "maui", "android", "ORDINARY"],
      "the letter's record: its letter, the client kind, the OS family and the ORDINARY tier"
    );
    equal(
      [commentOrigin.letterId, commentOrigin.client, commentOrigin.osFamily, commentOrigin.tier],
      [null, "maui", "windows", "ORDINARY"],
      "the deleted comment's record is kept, no longer linked to a letter"
    );
    if (ctx.spawned) {
      equal(
        (mine.origins as Json[]).map((o) => o.sealed),
        [false, false],
        "a server without seal keys: nothing sealed"
      );
    }
    const sealedOnly = [
      writer.ip,
      PROXY_HEADERS["x-hz-server-ip"],
      LETTER_DEVICE["x-hz-device-model"],
      LETTER_DEVICE["x-hz-device-os"],
      COMMENT_DEVICE["x-hz-device-model"],
      COMMENT_DEVICE["x-hz-device-os"]
    ];
    check(
      sealedOnly.every((value) => !res.text.includes(value)),
      "my records carry no client or server address, device model or exact OS (sealed items show as `sealed` only)"
    );
    check(!MY_RECORDS_HIDDEN.test(res.text), "my records carry no seal state, signer, digest, troubling reason, target id or credential");
    check(
      [writer.id, r1.id, r2.id, replyId].every((id) => !res.text.includes(id)),
      "my records name no account and nobody else's reply"
    );
    const viaCookie = await get(MY_RECORDS_PATH, { cookieUser: writer });
    expectStatus(viaCookie, 200, "my records through the session cookie (web path)");
    equal(viaCookie.text, res.text, "the same answer, byte for byte, through the cookie");

    // The responder: their reply only. Nobody sees another person's records.
    const theirs = await get(MY_RECORDS_PATH, { user: winner });
    const winnerJson = expectStatus(theirs, 200, "the responder reads their records");
    equal(
      (winnerJson.origins as Json[]).map((o) => [o.targetType, o.letterId]),
      [["REPLY", letterId]],
      "the responder's only record is their reply, linked to the letter it answers"
    );
    check(
      (mine.origins as Json[]).every((o) => !theirs.text.includes(o.id)) && !res.text.includes(winnerJson.origins[0].id),
      "the writer's records and the responder's records share no record"
    );
    winnerRecords = theirs.text;
    const none = expectStatus(await get(MY_RECORDS_PATH, { user: loser }), 200, "someone who submitted nothing reads their records");
    equal(
      [none.origins, none.sealedCopies, none.provisions, none.originsTruncated, none.consentVersion],
      [[], [], [], false, consentVersion()],
      "no submission: nothing but the consent"
    );

    // A suspended person still reads what is kept about them. The suspension moves their records to the
    // TROUBLING tier (kept longer); the answer says the tier and the date, never the reason.
    const held = await onboard("recordsUser", { ageRange: "ADULT", preferredReplyType: "COMFORT" });
    const heldDraft = expectStatus(
      await post("/api/v1/letters/preview", {
        user: held,
        body: { rawText: "A slow walk home under the street lamps helped me settle tonight, and I wanted to write that down.", language: "en_US" }
      }),
      201,
      "recordsUser: preview"
    );
    expectStatus(
      await post("/api/v1/letters", { user: held, body: { letterId: heldDraft.id, processedText: heldDraft.processedText }, headers: LETTER_DEVICE }),
      200,
      "recordsUser: confirm"
    );
    submissions += 1;
    const before = expectStatus(await get(MY_RECORDS_PATH, { user: held }), 200, "recordsUser reads their records");
    equal(
      (before.origins as Json[]).map((o) => [o.targetType, o.letterId]),
      [["LETTER", heldDraft.id]],
      "recordsUser: one record, linked to the letter"
    );
    const heldOrigin: Json = before.origins[0];
    if (ctx.offlineAi) equal(heldOrigin.tier, "ORDINARY", "a letter held by the offline fail-safe keeps the ORDINARY tier");
    const suspended = expectStatus(
      await post(`/api/v1/admin/users/${held.id}/suspend`, { staff: ctx.admin, body: { reason: "verify_backend: my records stay readable" } }),
      200,
      "ADMIN suspends recordsUser"
    );
    equal(suspended.suspended, true, "recordsUser is suspended");
    expectError(await get("/api/v1/letters/inbox", { user: held }), 403, "SUSPENDED", "a suspended person cannot read the inbox");
    const duringRes = await get(MY_RECORDS_PATH, { user: held });
    const during = expectStatus(duringRes, 200, "a suspended person still reads their records");
    equal(
      (during.origins as Json[]).map((o) => [o.id, o.letterId, o.tier]),
      [[heldOrigin.id, heldDraft.id, "TROUBLING"]],
      "the suspension moved the record to the TROUBLING tier"
    );
    if (heldOrigin.tier === "ORDINARY") {
      check(
        Date.parse(during.origins[0].keepUntil) > Date.parse(heldOrigin.keepUntil),
        `a TROUBLING record is kept longer (${troublingMonths} months from the suspension)`,
        [heldOrigin.keepUntil, during.origins[0].keepUntil]
      );
    }
    check(
      !MY_RECORDS_HIDDEN.test(duringRes.text) && !duringRes.text.includes("AUTHOR_SUSPENDED"),
      "my records never say why or since when a record is troubling"
    );
    expectStatus(
      await post(`/api/v1/admin/users/${held.id}/unsuspend`, { staff: ctx.admin, body: { reason: "verify_backend: check done" } }),
      200,
      "ADMIN lifts the suspension"
    );
    const heldGone = await http("DELETE", `/api/v1/letters/${heldDraft.id}`, { user: held });
    check(heldGone.status === 204, "recordsUser deletes the letter (204)", heldGone.status);
    const after = expectStatus(await get(MY_RECORDS_PATH, { user: held }), 200, "recordsUser reads their records after the delete");
    equal(
      (after.origins as Json[]).map((o) => [o.id, o.letterId, o.tier]),
      [[heldOrigin.id, null, "TROUBLING"]],
      "the record outlives its letter (no link) and its tier never goes down"
    );
    if (ctx.spawned) {
      equal(after.sealedCopies, [], "without seal keys no sealed copy of the deleted troubling letter is kept");
    } else {
      check(
        Array.isArray(after.sealedCopies) && after.sealedCopies.length <= 1 && after.sealedCopies.every((c: Json) => c.letterId === heldDraft.id),
        "at most one sealed copy, of the deleted letter (a server with seal keys keeps one)",
        after.sealedCopies
      );
    }

    // The route is limited per person (my_records, the writeLetter limits).
    if (ctx.spawned || ctx.options.withRateLimit) {
      const settings = expectStatus(await get("/api/v1/admin/settings", { staff: ctx.admin }), 200, "ADMIN settings (writeLetter limits)");
      const limit = Number(settings.settings.writeLetterMaxRequests);
      check(Number.isInteger(limit) && limit >= 1 && limit <= 100, `writeLetterMaxRequests ${limit}`);
      const reader = await onboard("recordsReader", { ageRange: "ADULT", preferredReplyType: "COMFORT" });
      for (let i = 1; i <= limit; i += 1) {
        const read = await get(MY_RECORDS_PATH, { user: reader });
        if (read.status !== 200) throw new CheckError(`my records read ${i}/${limit} within the window: expected 200, got ${read.status} ${short(read.text)}`);
      }
      pass(`my records: ${limit} reads within the window are served`);
      const limited = await get(MY_RECORDS_PATH, { user: reader });
      expectError(limited, 429, "RATE_LIMITED", `my records read ${limit + 1} within the window`);
      check(Number(limited.headers.get("retry-after")) > 0, "Retry-After header", limited.headers.get("retry-after"));
    } else {
      info("my-records limiter not exercised (pass --with-rate-limit)");
    }
  });

  let diagMarkerValues: string[] = [];
  await step("6d", "Diagnosis: what the server sees of the caller, echoed to them only", async () => {
    const diagIp = nextIp();
    const diagUa = "VerifyBackendDiagnosis/1.0 (DiagnosticProbe)";
    const diagModel = "DiagProbeDevice9000";
    const diagOs = "DiagOS 99.1";
    diagMarkerValues = [diagIp, diagUa, diagModel, diagOs];

    const anonRes = await get("/api/v1/diagnosis", {
      ip: diagIp,
      headers: {
        "user-agent": diagUa,
        "x-hz-device-model": diagModel,
        "x-hz-device-os": diagOs,
        ...WEB
      }
    });
    const anon = expectStatus(anonRes, 200, "anonymous GET /diagnosis");
    equal(anonRes.headers.get("cache-control"), "no-store", "diagnosis is Cache-Control: no-store");
    check(RFC3339_MS.test(String(anon.serverTime)), "diagnosis serverTime is RFC 3339 with milliseconds", anon.serverTime);
    equal(
      Object.keys(anon).sort(),
      ["connection", "origin", "seal", "serverTime"],
      "anonymous diagnosis omits mailbox and carries expected top-level keys (no udpProbe: the probe is gone)"
    );
    equal(
      Object.keys(anon.origin ?? {}).sort(),
      [
        "asn",
        "asnName",
        "client",
        "ip",
        "ipFamily",
        "osFamily",
        "port",
        "reportedDeviceModel",
        "reportedOs",
        "serverIp",
        "serverPort",
        "userAgent",
        "viaProxy"
      ],
      "diagnosis.origin carries expected keys"
    );
    equal(anon.origin.userAgent, diagUa, "diagnosis echoes cleaned User-Agent");
    equal(anon.origin.reportedDeviceModel, diagModel, "diagnosis echoes reported device model");
    equal(anon.origin.reportedOs, diagOs, "diagnosis echoes reported OS");
    equal(anon.origin.client, "web", "diagnosis echoes client kind");
    check(
      anon.origin.osFamily === null || OS_FAMILIES.includes(anon.origin.osFamily),
      "diagnosis osFamily is in closed set or null",
      anon.origin.osFamily
    );
    check(
      (anon.origin.asn === null && anon.origin.asnName === null) ||
        (Number.isInteger(anon.origin.asn) && typeof anon.origin.asnName === "string"),
      "diagnosis ASN is (integer, string) or (null, null)",
      anon.origin
    );
    equal(
      Object.keys(anon.connection ?? {})
        .filter((key) => key !== "tlsGroup")
        .sort(),
      ["echAccepted", "httpVersion", "secure", "tlsCipherSuite", "tlsVersion"],
      "diagnosis.connection carries expected keys"
    );
    // Optional: absent unless the proxy passes the key exchange (HZ_TLS_GROUP_HEADER) and from older servers.
    check(
      anon.connection?.tlsGroup === undefined || typeof anon.connection.tlsGroup === "string",
      "diagnosis.connection.tlsGroup is absent or a string",
      anon.connection?.tlsGroup
    );
    if (ctx.spawned) {
      equal(anon.origin.ip, diagIp, "diagnosis echoes right-most trusted X-Forwarded-For IP");
      equal(anon.origin.port, Number(PROXY_HEADERS["x-hz-client-port"]), "diagnosis echoes trusted X-Hz-Client-Port");
      equal(anon.origin.ipFamily, "IPV4", "diagnosis reports IPV4 family");
      equal(anon.origin.viaProxy, true, "diagnosis reports viaProxy=true behind trusted proxy");
      equal(anon.origin.serverIp, PROXY_HEADERS["x-hz-server-ip"], "diagnosis echoes trusted X-Hz-Server-IP");
      equal(anon.origin.serverPort, Number(PROXY_HEADERS["x-hz-server-port"]), "diagnosis echoes trusted X-Hz-Server-Port");
      equal([anon.origin.asn, anon.origin.asnName], [null, null], "without an ASN table, diagnosis ASN is null");
      equal(
        anon.connection,
        {
          httpVersion: "HTTP/3",
          tlsVersion: "TLS 1.3",
          tlsCipherSuite: PROXY_HEADERS["x-hz-tls-cipher"],
          tlsGroup: PROXY_HEADERS["x-hz-tls-group"],
          echAccepted: true,
          secure: true
        },
        "diagnosis echoes normalized connection/TLS/ECH headers"
      );
      equal(
        anon.seal,
        { keysConfigured: false, addressKnown: true },
        "diagnosis seal status reflects server keys and known arrival address"
      );
    } else {
      check(typeof anon.origin.ip === "string" || anon.origin.ip === null, "diagnosis origin.ip is string or null", anon.origin.ip);
      check(
        anon.origin.ipFamily === null || ["IPV4", "IPV6"].includes(anon.origin.ipFamily),
        "diagnosis ipFamily is IPV4/IPV6/null",
        anon.origin.ipFamily
      );
      check(typeof anon.origin.viaProxy === "boolean", "diagnosis viaProxy is boolean", anon.origin.viaProxy);
      check(
        typeof anon.seal?.keysConfigured === "boolean" && typeof anon.seal?.addressKnown === "boolean",
        "diagnosis seal carries booleans",
        anon.seal
      );
    }

    for (const [label, authOpts] of [
      ["bearer user", { user: writer }],
      ["session cookie user", { cookieUser: writer }]
    ] as const) {
      const res = await get("/api/v1/diagnosis", authOpts);
      const body = expectStatus(res, 200, `GET /diagnosis (${label})`);
      equal(res.headers.get("cache-control"), "no-store", `diagnosis (${label}) is Cache-Control: no-store`);
      check(
        body.mailbox &&
          Array.isArray(body.mailbox.sessions) &&
          body.mailbox.sessions.length >= 1 &&
          body.mailbox.counts &&
          typeof body.mailbox.counts === "object",
        `diagnosis (${label}) includes mailbox sessions and counts`,
        body.mailbox
      );
      const currents = (body.mailbox.sessions as Json[]).filter((s) => s.current === true);
      equal(currents.length, 1, `diagnosis (${label}) marks exactly one current session`);
      for (const s of body.mailbox.sessions as Json[]) {
        equal(
          Object.keys(s).sort(),
          ["client", "createdAt", "current", "expiresAt", "lastSeenAt"],
          `diagnosis session (${label}) exposes only safe summary fields`
        );
        check(
          RFC3339_MS.test(String(s.createdAt)) && RFC3339_MS.test(String(s.lastSeenAt)) && RFC3339_MS.test(String(s.expiresAt)),
          `diagnosis session timestamps (${label}) are RFC 3339 ms`,
          s
        );
      }
      equal(Object.keys(body.mailbox.counts).sort(), ["comments", "letters", "replies"], `diagnosis counts (${label}) keys`);
      equal(body.mailbox.counts, { letters: 1, replies: 0, comments: 0 }, `diagnosis counts (${label}) match writer's live items`);
      check(
        !res.text.includes("tokenHash") && !res.text.includes("userId") && !res.text.includes(writer.id) && !res.text.includes(writer.token),
        `diagnosis (${label}) never leaks tokenHash, userId or session token`
      );
    }

    const pingRes = await get("/api/v1/diagnosis/ping");
    const ping = expectStatus(pingRes, 200, "GET /diagnosis/ping");
    equal(pingRes.headers.get("cache-control"), "no-store", "diagnosis ping is Cache-Control: no-store");
    equal(Object.keys(ping), ["serverTime"], "diagnosis ping returns serverTime only");
    check(RFC3339_MS.test(String(ping.serverTime)), "diagnosis ping serverTime is RFC 3339 with milliseconds", ping.serverTime);

    if (!ctx.options.skipSse) {
      const diagStream = await openStream("diagnosis SSE stream", "/api/v1/diagnosis/stream", { ip: diagIp });
      const diagEvent = await waitEvent(
        diagStream,
        "diagnosis",
        (d) => RFC3339_MS.test(String(d?.at)) && d?.sequence === 1,
        sseTimeout
      );
      check(diagStream.comments.includes(": connected"), "diagnosis SSE stream delivered : connected comment");
      equal(Object.keys(diagEvent.data).sort(), ["at", "sequence"], "diagnosis SSE event carries at and sequence");
      diagStream.close();
    } else {
      info("diagnosis SSE stream skipped (--skip-sse)");
    }

    if (ctx.spawned && originBaseline !== null) {
      const statsAfterDiag = await originStats(ctx.spawned, "after diagnosis calls");
      equal(originTotal(statsAfterDiag) - originBaseline, submissions, "diagnosis calls write no origin record");
    }
    const usersAfterDiag = await get("/api/v1/admin/users?limit=200", { staff: ctx.admin });
    expectStatus(usersAfterDiag, 200, "ADMIN user list after diagnosis");
    const logsAfterDiag = await get("/api/v1/admin/access-log?pageSize=100", { staff: ctx.admin });
    expectStatus(logsAfterDiag, 200, "ADMIN access log after diagnosis");
    const leakTargets = [
      ...diagMarkerValues,
      PROXY_HEADERS["x-hz-server-ip"],
      PROXY_HEADERS["x-hz-tls-cipher"],
      PROXY_HEADERS["x-hz-tls-group"]
    ];
    check(
      leakTargets.every((value) => !usersAfterDiag.text.includes(value) && !logsAfterDiag.text.includes(value)),
      "diagnosis values never reach admin user list or staff_access_log"
    );
    if (ctx.spawned) {
      const serverLogNow = readFileSync(ctx.spawned.logPath, "utf8");
      check(
        leakTargets.every((value) => !serverLogNow.includes(value)),
        "server log carries none of the diagnosis values"
      );
    }
  });

  await step("6e", "Reply screening: hotline mentions, crisis replies held, threats rejected, staff alerts", async () => {
    await verifyReplyScreening(ctx, { sseTimeout });
  });

  await step("6f", "Counselor pool: people aged 14 to 17 write to counselors and never use the peer pool", async () => {
    await verifyCounselorPool(ctx, { minor, peerLetterId: letterId, sseTimeout });
  });

  await step("7", "RBAC matrix, settings, compliance packet, MCP", async () => {
    const mod = { staff: ctx.moderator };
    expectError(await get("/api/v1/admin/settings", mod), 403, "FORBIDDEN", "MODERATOR: settings");
    expectError(await http("PUT", "/api/v1/admin/settings", { ...mod, body: { deliveryDelaySeconds: 0 } }), 403, "FORBIDDEN", "MODERATOR: settings update");
    expectError(await get("/api/v1/admin/users", mod), 403, "FORBIDDEN", "MODERATOR: user management");
    expectError(await post(`/api/v1/admin/users/${r2.id}/suspend`, { ...mod, body: { reason: "verify" } }), 403, "FORBIDDEN", "MODERATOR: suspension");
    expectError(
      await post("/api/v1/admin/support-resources", {
        ...mod,
        body: { title: "x", description: "x", region: "KR", language: "ko_KR", phone: "109" }
      }),
      403,
      "FORBIDDEN",
      "MODERATOR: support directory writes"
    );
    expectError(await post("/api/v1/admin/compliance-packet", { ...mod, body: { targetId: letterId } }), 403, "FORBIDDEN", "MODERATOR: compliance packet");
    // A COUNSELOR reaches its own account and the counselor console only: every moderation and ADMIN route is
    // refused before its body is read (and leaves its target as it was).
    const cou: ReqOptions = { staff: ctx.counselor, ip: nextIp() };
    const counselorRefused: [string, string, Json?][] = [
      ["GET", "/api/v1/admin/dashboard?tz=UTC"],
      ["GET", "/api/v1/admin/letters"],
      ["GET", `/api/v1/admin/letters/${letterId}`],
      ["GET", "/api/v1/admin/replies"],
      ["GET", `/api/v1/admin/replies/${replyId}`],
      ["POST", "/api/v1/admin/moderate", { targetType: "LETTER", targetId: letterId, status: "REJECTED" }],
      ["POST", `/api/v1/admin/letters/${letterId}/risk`, { riskLevel: "HIGH", reason: "verify_backend: counselor" }],
      ["GET", "/api/v1/admin/reports"],
      ["GET", "/api/v1/admin/moderation-log"],
      ["GET", "/api/v1/admin/compliance"],
      ["GET", "/api/v1/admin/users"],
      ["POST", `/api/v1/admin/users/${r2.id}/suspend`, { reason: "verify" }],
      ["GET", "/api/v1/admin/settings"],
      ["PUT", "/api/v1/admin/settings", { deliveryDelaySeconds: 0 }],
      ["POST", "/api/v1/admin/support-resources", { title: "x", description: "x", region: "KR", language: "ko_KR", phone: "109" }],
      ["POST", "/api/v1/admin/compliance-packet", { targetId: letterId }],
      ["GET", "/api/v1/admin/staff"],
      ["POST", "/api/v1/admin/staff", { loginId: "verify-counselor-x", displayName: "x", role: "COUNSELOR" }],
      ["GET", "/api/v1/admin/access-log"]
    ];
    for (const [method, path, body] of counselorRefused) {
      expectError(await http(method, path, { ...cou, body }), 403, "FORBIDDEN", `COUNSELOR: ${method} ${path.split("?")[0]}`);
    }
    for (const path of ["/api/v1/admin/session", "/api/v1/admin/account", "/api/v1/admin/account/passkeys", "/api/v1/admin/counsel/letters"]) {
      expectStatus(await get(path, cou), 200, `COUNSELOR: GET ${path}`);
    }
    const untouched = expectStatus(await get(`/api/v1/letters/${letterId}`, { user: writer }), 200, "writer detail after the COUNSELOR's refused moderation");
    equal([untouched.status, untouched.riskLevel], ["APPROVED", "NORMAL"], "the refused COUNSELOR calls changed nothing (APPROVED / NORMAL)");
    expectError(await get("/api/v1/admin/dashboard", { user: writer }), 401, "UNAUTHENTICATED", "a user session is not a staff session");
    expectError(await get("/api/v1/admin/letters", { cookieUser: writer }), 401, "UNAUTHENTICATED", "a user cookie is not a staff cookie");

    const settings = expectStatus(await get("/api/v1/admin/settings", { staff: ctx.admin }), 200, "ADMIN settings");
    check(["", "********"].includes(settings.settings.aiApiKey), "aiApiKey is never returned in clear", settings.settings.aiApiKey);
    check(
      Number.isInteger(settings.settings.staffAccessLogRetentionMonths) &&
        settings.settings.staffAccessLogRetentionMonths >= 24 &&
        settings.settings.staffAccessLogRetentionMonths <= 60,
      `staffAccessLogRetentionMonths in 24..60 (${settings.settings.staffAccessLogRetentionMonths})`
    );
    if (ctx.offlineAi) equal(settings.aiApiKeyConfigured, false, "no AI key configured on the spawned server");
    if (ctx.spawned) {
      equal(settings.encryptsAtRest, true, "HZ_SETTINGS_ENCRYPTION_KEY enables encryption at rest");
      equal(settings.settings.staffAccessLogRetentionMonths, 24, "staffAccessLogRetentionMonths defaults to 24");
    }
    const saved = expectStatus(
      await http("PUT", "/api/v1/admin/settings", { staff: ctx.admin, body: { aiApiKey: "********", deliveryDelaySeconds: 0 } }),
      200,
      "ADMIN partial settings update (the mask keeps the stored key)"
    );
    check(["", "********"].includes(saved.settings.aiApiKey), "saved settings stay redacted");
    expectError(
      await http("PUT", "/api/v1/admin/settings", { staff: ctx.admin, body: { defaultMaxReplies: 99 } }),
      422,
      "VALIDATION_FAILED",
      "invalid settings are refused"
    );
    for (const badMonths of [23, 61]) {
      const badRetention = await http("PUT", "/api/v1/admin/settings", {
        staff: ctx.admin,
        body: { staffAccessLogRetentionMonths: badMonths }
      });
      expectError(badRetention, 422, "VALIDATION_FAILED", `staffAccessLogRetentionMonths=${badMonths} is refused`);
      check(
        fieldCodes(badRetention).includes("staffAccessLogRetentionMonths/range_24_60"),
        `the refusal names staffAccessLogRetentionMonths/range_24_60 (${badMonths})`,
        fieldCodes(badRetention)
      );
    }

    // The compliance packet export is disabled for every caller until the
    // sealed-origin redesign lands: ADMIN gets the same 403 as a moderator,
    // with or without the warrant flag, and nothing about the writer.
    for (const [body, label] of [
      [{ targetId: letterId }, "ADMIN compliance packet (export disabled)"],
      [{ targetId: letterId, includeUnmaskedForWarrant: true }, "ADMIN compliance packet with a warrant flag (export disabled)"]
    ] as const) {
      const refused = await post("/api/v1/admin/compliance-packet", { staff: ctx.admin, body });
      expectError(refused, 403, "FORBIDDEN", label);
      check(
        !refused.text.includes(writer.ip) && !refused.text.includes(rawText) && !refused.text.includes(sha256(rawText)),
        `${label}: the refusal carries nothing about the writer or the letter`
      );
    }

    // Origins: every confirmed letter, submitted reply and comment has an origin record; staff see its
    // summary (when, client, OS family, seal state) and never an address, a port, the exact device model
    // or the exact OS: those exist only inside the seal. A spawned server has no seal keys (NO_KEY).
    const sealedOnly = [
      writer.ip,
      PROXY_HEADERS["x-hz-server-ip"],
      LETTER_DEVICE["x-hz-device-model"],
      LETTER_DEVICE["x-hz-device-os"],
      COMMENT_DEVICE["x-hz-device-model"],
      COMMENT_DEVICE["x-hz-device-os"]
    ];
    const showsNone = (text: string): boolean => sealedOnly.every((value) => !text.includes(value));
    const users = await get("/api/v1/admin/users?limit=200", { staff: ctx.admin });
    const usersJson = expectStatus(users, 200, "ADMIN user list");
    const writerRow = usersJson.items.find((u: Json) => u.id === writer.id);
    check(
      writerRow?.latestOrigin && SEAL_STATES.includes(writerRow.latestOrigin.sealState) && writerRow.latestOrigin.client === "maui",
      "the writer's newest origin record is summarized (client, seal state)",
      writerRow
    );
    if (ctx.spawned) equal(writerRow?.latestOrigin?.sealState, "NO_KEY", "a server without seal keys stores NO_KEY");
    equal(
      Object.keys(writerRow?.latestOrigin ?? {}).sort(),
      ORIGIN_SUMMARY_KEYS,
      "an origin summary is when, client, OS family, retention tier and seal state (no network, device model, exact OS or country code)"
    );
    equal(writerRow?.latestOrigin?.tier, "ORDINARY", "ordinary writer submissions stay on ORDINARY retention tier");
    check(
      typeof writerRow?.latestOrigin?.keepUntil === "string" && writerRow.latestOrigin.keepUntil.endsWith("Z"),
      "origin summary carries RFC 3339 keepUntil",
      writerRow?.latestOrigin?.keepUntil
    );
    check(
      usersJson.items.every(
        (u: Json) => u.latestOrigin == null || ["asn", "asnName", "countryCode"].every((key) => !(key in u.latestOrigin))
      ),
      "origin summaries never carry a network (asn, asnName) or a country code"
    );
    equal(writerRow?.latestOrigin?.osFamily, "windows", "the writer's newest origin record is the comment's: staff see its OS family");
    check(
      usersJson.items.every((u: Json) => u.latestOrigin == null || u.latestOrigin.osFamily === null || OS_FAMILIES.includes(u.latestOrigin.osFamily)),
      "every listed OS family is one of the closed set, or null when unknown"
    );
    check(showsNone(users.text), "the user list carries no client or server address, device model or exact OS");
    const overview = await get("/api/v1/admin/compliance", { staff: ctx.moderator });
    expectStatus(overview, 200, "compliance overview");
    check(showsNone(overview.text), "the compliance overview carries no client or server address, device model or exact OS");

    // `hz-server origin stats`: what an operator may know without opening a record.
    if (ctx.spawned) {
      const stats = await originStats(ctx.spawned, "next to the running server");
      const report = stats.json;
      equal(
        Object.keys(report ?? {}).sort(),
        ["counts", "generatedAt", "newestFailedAt", "retentionMonths", "seal", "sealError"],
        "origin stats: counts, retention and seal keys only (no record content, no ids)"
      );
      equal(report.counts.map((c: Json) => c.sealState), SEAL_STATES, "origin stats: one count per seal state, in order");
      check(
        report.counts.every(
          (c: Json) =>
            [c.last24Hours, c.last30Days, c.allTime].every((n) => Number.isInteger(n) && n >= 0) &&
            c.last24Hours <= c.last30Days &&
            c.last30Days <= c.allTime
        ),
        "origin stats: each state counts the last 24 hours, the last 30 days and all stored records",
        report.counts
      );
      const noKey = report.counts.find((c: Json) => c.sealState === "NO_KEY");
      check(noKey.last24Hours >= submissions, `origin stats: the run's ${submissions} records are NO_KEY, in the last 24 hours`, noKey);
      equal(originTotal(stats) - (originBaseline ?? 0), submissions, "origin stats: deleting the comment kept its origin record");
      equal(report.retentionMonths, 3, "origin stats: the live originRetentionMonths");
      equal([report.seal, report.sealError], [null, null], "origin stats: no seal keys configured (seal and sealError are null)");
      check(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/.test(report.generatedAt), "origin stats: generatedAt is RFC 3339 with milliseconds", report.generatedAt);
      check(
        showsNone(stats.stdout) && [writer.id, letterId, replyId].every((id) => !stats.stdout.includes(id)),
        "origin stats names no user, letter or reply and no address or device"
      );
      const text = await runServerCli(ctx.spawned, ["origin", "stats"]);
      check(
        text.code === 0 && /^NO_KEY\s+\d+\s+\d+\s+\d+$/m.test(text.stdout) && text.stdout.includes("seal keys: not configured"),
        "hz-server origin stats prints the same as a text table",
        text.stderr.trim() || text.code
      );
      const usage = await runServerCli(ctx.spawned, ["origin", "records"]);
      check(usage.code === 2 && usage.stdout === "", "hz-server origin has no command that lists records (exit 2)", usage.code);

      // The server log names no address, device model, exact OS or diagnosis echo value either.
      const serverLog = readFileSync(ctx.spawned.logPath, "utf8");
      check(
        serverLog.length > 0 && showsNone(serverLog) && diagMarkerValues.every((value) => !serverLog.includes(value)),
        "the server log carries no client or server address, device model, exact OS or diagnosis value"
      );
    } else {
      info("hz-server origin stats and the server log need a spawned server: skipped");
    }

    // MCP (JSON-RPC 2.0).
    const rpc = (method: string, params: Json, opts: ReqOptions, id: number | string = 1): Promise<Res> =>
      post("/api/v1/mcp", { ...opts, body: { jsonrpc: "2.0", id, method, params } });
    const anonymous = await rpc("tools/list", {}, { ip: nextIp() });
    check(anonymous.status === 401 && anonymous.json?.error?.code === -32001, "MCP without credentials: 401 -32001", anonymous.text);
    // A forwarded client address is never a loopback peer, even where HZ_MCP_ALLOW_LOOPBACK is on.
    const asModerator = await rpc("tools/list", {}, { staffHeader: ctx.moderator, ip: nextIp() });
    check(asModerator.status === 403 && asModerator.json?.error?.code === -32003, "MCP as MODERATOR: 403 -32003", asModerator.text);
    const asCounselor = await rpc("tools/list", {}, { staffHeader: ctx.counselor, ip: nextIp() });
    check(asCounselor.status === 403 && asCounselor.json?.error?.code === -32003, "MCP as COUNSELOR: 403 -32003", asCounselor.text);
    const init = await rpc(
      "initialize",
      { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "verify_backend", version: "1" } },
      { staffHeader: ctx.admin, ip: nextIp() }
    );
    const initJson = expectStatus(init, 200, "MCP initialize (ADMIN staff token)");
    equal(initJson.result.protocolVersion, "2024-11-05", "MCP protocol 2024-11-05");
    equal(initJson.result.serverInfo.name, "46hz-mcp-server", "MCP server name");
    check(init.headers.get("mcp-session-id"), "MCP session id header");
    const mcpAuth: ReqOptions = ctx.spawned
      ? { bearer: ctx.spawned.mcpToken, ip: nextIp() }
      : { staffHeader: ctx.admin, ip: nextIp() };
    const tools = expectStatus(await rpc("tools/list", {}, mcpAuth, 2), 200, ctx.spawned ? "MCP tools/list (HZ_MCP_TOKEN)" : "MCP tools/list");
    const names = new Set((tools.result.tools as Json[]).map((t) => t.name));
    for (const name of ["get_runtime_settings", "query_resonance_status", "inspect_moderation_queue", "diagnose_letter_pipeline", "verify_data_contract"]) {
      check(names.has(name), `MCP tool ${name}`);
    }
    const contract = expectStatus(await rpc("tools/call", { name: "verify_data_contract", arguments: {} }, mcpAuth, 3), 200, "MCP verify_data_contract");
    const report = JSON.parse(contract.result.content[0].text);
    equal(report.ok, true, "data contract ok");
    const runtime = expectStatus(await rpc("tools/call", { name: "get_runtime_settings", arguments: {} }, mcpAuth, 4), 200, "MCP get_runtime_settings");
    const runtimeText: string = runtime.result.content[0].text;
    check(!/"aiApiKey"\s*:\s*"(?!\*{8}"|")/.test(runtimeText), "MCP never reveals an AI key");

    // Admin-login limiter (adminLoginMaxRequests per window per IP, 5 by default; the next attempt is refused even
    // before the passkey is checked). Passkeys no account holds; the sign-in options are never counted, and
    // enrollment shares the bucket (it checks words).
    if (ctx.spawned || ctx.options.withRateLimit) {
      const ip = nextIp();
      const limit = Number(settings.settings.adminLoginMaxRequests);
      check(Number.isInteger(limit) && limit >= 1 && limit <= 100, `adminLoginMaxRequests ${limit}`);
      if (ctx.spawned) equal(limit, 5, "admin-login limiter: 5 attempts per window");
      for (let i = 1; i <= limit; i += 1) {
        expectError(await passkeyLogin(SoftPasskey.es256(), { ip }), 401, "INVALID_CREDENTIALS", `sign-in ${i}/${limit} with a passkey no account holds`);
      }
      const limited = await passkeyLogin(ctx.adminPasskey as SoftPasskey, { ip });
      expectError(limited, 429, "RATE_LIMITED", `sign-in ${limit + 1} within the window (even with the admin's own passkey)`);
      check(Number(limited.headers.get("retry-after")) > 0, "Retry-After header", limited.headers.get("retry-after"));
      expectStatus(await post("/api/v1/admin/login/options", { ip }), 200, "the sign-in options are never limited (they touch no account)");
      expectError(
        await post("/api/v1/admin/enroll/options", { body: { passphrase: wrongWords() }, ip, headers: NATIVE }),
        429,
        "RATE_LIMITED",
        "enrollment shares the admin-login bucket (it checks words)"
      );
    } else {
      info("admin-login limiter not exercised (pass --with-rate-limit)");
    }
  });

  await step("7b", "Offline ASN table (/diagnosis only, never stored) & staff access log (P4, P6)", async () => {
    // The offline ASN table serves the live /diagnosis self-echo alone (schema 15 dropped the stored columns):
    // the run writes a table, proves the server reloads it through GET /api/v1/diagnosis, then proves that a
    // submission made while the table is loaded stores no network and that no staff or person view shows one.
    if (ctx.spawned) {
      const tsvPath = ctx.spawned.env.HZ_ASN_DATA_PATH;
      /** What /diagnosis says of a fresh run address (198.18.0.0/15, the range the synthetic table names). */
      const diagnosisNetwork = async (label: string): Promise<{ origin: Json; text: string }> => {
        const res = await get("/api/v1/diagnosis", { ip: nextIp(), headers: WEB });
        const body = expectStatus(res, 200, label);
        equal(res.headers.get("cache-control"), "no-store", `${label}: Cache-Control: no-store`);
        return { origin: body.origin ?? {}, text: res.text };
      };
      const before = await diagnosisNetwork("GET /diagnosis before the ASN table exists");
      equal([before.origin.asn, before.origin.asnName], [null, null], "without an ASN table, /diagnosis shows an unknown network");

      mkdirSync(dirname(tsvPath), { recursive: true });
      writeFileSync(
        tsvPath,
        [
          "# verify_backend.ts synthetic P4 ASN table",
          "0.0.0.0\t0.255.255.255\t0\tNone\tNot routed",
          `198.18.0.0\t198.19.255.255\t${TEST_ASN}\tZZ\t${TEST_ASN_NAME}`,
          ""
        ].join("\n"),
        "utf8"
      );
      const loaded = await diagnosisNetwork("GET /diagnosis after writing the ASN table (hot reload)");
      equal([loaded.origin.asn, loaded.origin.asnName], [TEST_ASN, TEST_ASN_NAME], "/diagnosis echoes the network (number and name) from the reloaded table");
      check(
        !("countryCode" in loaded.origin) && !Object.values(loaded.origin).includes("ZZ"),
        "the table's country code is discarded (/diagnosis never echoes it)"
      );
      const dashLoaded = expectStatus(await get("/api/v1/admin/dashboard?tz=UTC", { staff: ctx.moderator }), 200, "MODERATOR dashboard with the ASN table loaded");
      check(!("asnTableUpdatedAt" in dashLoaded), "the dashboard says nothing about the table even while it is loaded", Object.keys(dashLoaded));

      // A submission from the table's range while it is loaded: its origin record stores no network.
      await pastSecondOf(lastOriginMs);
      const asnComment = expectStatus(
        await post(`/api/v1/letters/${letterId}/comments`, {
          user: writer,
          body: { selectedText: "lonely", content: "ASN table verify comment." },
          headers: COMMENT_DEVICE
        }),
        201,
        "writer submits a comment from the table's range while it is loaded"
      );
      submissions += 1;
      const usersRes = await get("/api/v1/admin/users?limit=200", { staff: ctx.admin });
      const usersAfterAsn = expectStatus(usersRes, 200, "ADMIN user list after the comment");
      const writerAfterAsn = usersAfterAsn.items.find((u: Json) => u.id === writer.id);
      equal(
        Object.keys(writerAfterAsn?.latestOrigin ?? {}).sort(),
        ORIGIN_SUMMARY_KEYS,
        "the comment's origin summary carries no network (no asn, asnName or country code)"
      );
      check(!usersRes.text.includes(TEST_ASN_NAME), "the user list names no network");
      const overview = await get("/api/v1/admin/compliance?limit=50", { staff: ctx.moderator });
      expectStatus(overview, 200, "compliance overview after the comment");
      check(!overview.text.includes(TEST_ASN_NAME) && !/"asn(Name)?"/.test(overview.text), "the compliance overview names no network");
      // P11: the person's newest record (the comment, linked to its letter while it exists) has no network either.
      const recordsRes = await get(MY_RECORDS_PATH, { user: writer });
      const recordsAfterAsn = expectStatus(recordsRes, 200, "the writer's records after the comment");
      const newestRecord: Json = recordsAfterAsn.origins[0] ?? {};
      equal(
        [newestRecord.targetType, newestRecord.letterId, Object.keys(newestRecord).sort()],
        ["COMMENT", letterId, MY_ORIGIN_KEYS],
        "my records list the comment without a network"
      );
      check(!recordsRes.text.includes(TEST_ASN_NAME) && !/"asn(Name)?"/.test(recordsRes.text), "my records name no network");

      const removedAsnComment = await http("DELETE", `/api/v1/comments/${asnComment.id}`, { user: writer });
      check(removedAsnComment.status === 204, "writer deletes the temporary ASN test comment (204)", removedAsnComment.status);
      const statsAfterAsn = await originStats(ctx.spawned, "after the ASN table comment");
      equal(originTotal(statsAfterAsn) - (originBaseline ?? 0), submissions, `origin stats count includes the comment (${submissions})`);

      await sleep(25);
      rmSync(tsvPath, { force: true });
      const removed = await diagnosisNetwork("GET /diagnosis after removing the ASN table");
      equal([removed.origin.asn, removed.origin.asnName], [null, null], "removing the ASN table makes /diagnosis show an unknown network again");
    } else {
      info("offline ASN hot-reload through /diagnosis requires a spawned server: skipped");
    }

    // P6: Staff access log RBAC, filters, SSE/MCP recording, append-only reviews, live retention setting.
    const staffModIp = nextIp();
    expectError(await get("/api/v1/admin/access-log"), 401, "UNAUTHENTICATED", "anonymous caller: access-log");
    expectError(await get("/api/v1/admin/access-log", { user: writer }), 401, "UNAUTHENTICATED", "user session: access-log");
    expectError(
      await get("/api/v1/admin/access-log", { staff: ctx.moderator, ip: staffModIp }),
      403,
      "FORBIDDEN",
      "MODERATOR: access-log viewer"
    );
    expectError(
      await post("/api/v1/admin/access-log/reviews", { staff: ctx.moderator, ip: staffModIp, body: { note: "denied" } }),
      403,
      "FORBIDDEN",
      "MODERATOR: access-log review"
    );

    const badFrom = await get("/api/v1/admin/access-log?from=not-a-date", { staff: ctx.admin });
    expectError(badFrom, 422, "VALIDATION_FAILED", "access-log rejects invalid `from`");
    check(fieldCodes(badFrom).includes("from/datetime"), "the refusal names from/datetime", fieldCodes(badFrom));
    const badTo = await get("/api/v1/admin/access-log?to=not-a-date", { staff: ctx.admin });
    expectError(badTo, 422, "VALIDATION_FAILED", "access-log rejects invalid `to`");
    check(fieldCodes(badTo).includes("to/datetime"), "the refusal names to/datetime", fieldCodes(badTo));
    for (const badSize of [0, 101]) {
      const badPageSize = await get(`/api/v1/admin/access-log?pageSize=${badSize}`, { staff: ctx.admin });
      expectError(badPageSize, 422, "VALIDATION_FAILED", `access-log rejects pageSize=${badSize}`);
      check(fieldCodes(badPageSize).includes("pageSize/range_1_100"), `the refusal names pageSize/range_1_100 (${badSize})`, fieldCodes(badPageSize));
    }

    const longReview = await post("/api/v1/admin/access-log/reviews", {
      staff: ctx.admin,
      body: { note: "n".repeat(801) }
    });
    expectError(longReview, 422, "VALIDATION_FAILED", "access-log review rejects notes over 800 UTF-16 units");
    check(fieldCodes(longReview).includes("note/length_0_800"), "the refusal names note/length_0_800", fieldCodes(longReview));

    if (!ctx.options.skipSse) {
      const staffSse = await openStream("ADMIN SSE stream", "/api/v1/events/stream", { staff: ctx.admin });
      staffSse.close();
    }

    const accessLog = expectStatus(await get("/api/v1/admin/access-log", { staff: ctx.admin }), 200, "ADMIN access-log list");
    equal([accessLog.page, accessLog.pageSize], [1, 50], "access-log default paging is page=1, pageSize=50");
    check(Number.isInteger(accessLog.totalCount) && accessLog.totalCount > 0, `access-log recorded ${accessLog.totalCount} row(s)`);
    check(Number.isInteger(accessLog.totalPages) && accessLog.totalPages >= 1, "access-log reports totalPages");
    check(
      Number.isInteger(accessLog.retentionMonths) && accessLog.retentionMonths >= 24 && accessLog.retentionMonths <= 60,
      `access-log reports retentionMonths in 24..60 (${accessLog.retentionMonths})`
    );
    check(Array.isArray(accessLog.items) && accessLog.items.length > 0 && Array.isArray(accessLog.reviews), "access-log includes items and reviews arrays");
    check(
      accessLog.items.every(
        (row: Json) =>
          typeof row.id === "string" &&
          typeof row.staffId === "string" &&
          typeof row.loginId === "string" &&
          typeof row.accessedAt === "string" &&
          typeof row.clientIp === "string" &&
          row.clientIp.length > 0 &&
          typeof row.task === "string" &&
          ACCESS_LOG_OUTCOMES.includes(row.outcome)
      ),
      "every access-log item carries id, staffId, loginId, accessedAt, clear clientIp, task and valid outcome"
    );
    check(
      accessLog.items.every((row: Json) => row.staffId !== writer.id),
      "user requests leave no staff access-log entries"
    );

    if (ctx.moderatorAccount) {
      const modId = ctx.moderatorAccount.id;
      const byMod = expectStatus(
        await get(`/api/v1/admin/access-log?staffId=${encodeURIComponent(modId)}&pageSize=100`, { staff: ctx.admin }),
        200,
        "access-log filter by staffId (MODERATOR)"
      );
      check(byMod.items.length >= 4 && byMod.items.every((row: Json) => row.staffId === modId), "staffId filter matches only MODERATOR entries");
      check(
        byMod.items.some((row: Json) => row.task === "GET /api/v1/admin/access-log" && row.outcome === "DENIED" && row.clientIp === staffModIp),
        "MODERATOR 403 on GET /admin/access-log logged as DENIED with clear staff IP"
      );
      check(
        byMod.items.some((row: Json) => row.task === "POST /api/v1/admin/access-log/reviews" && row.outcome === "DENIED" && row.clientIp === staffModIp),
        "MODERATOR 403 on POST /admin/access-log/reviews logged as DENIED with clear staff IP"
      );
      check(
        byMod.items.some((row: Json) => row.task === "POST /api/v1/mcp" && row.outcome === "DENIED"),
        "MODERATOR 403 on POST /mcp logged as DENIED"
      );
      check(
        byMod.items.some((row: Json) => row.task === "GET /api/v1/admin/dashboard" && row.outcome === "ALLOWED"),
        "MODERATOR 200 on GET /admin/dashboard logged as ALLOWED"
      );

      const byLogin = expectStatus(
        await get(`/api/v1/admin/access-log?loginId=${encodeURIComponent(ctx.moderatorAccount.loginId.toUpperCase())}&pageSize=100`, { staff: ctx.admin }),
        200,
        "access-log filter by case-insensitive loginId"
      );
      check(byLogin.totalCount >= 4 && byLogin.items.every((row: Json) => row.staffId === modId), "loginId filter is case-insensitive");
    }

    if (ctx.counselorAccount) {
      const counselorId = ctx.counselorAccount.id;
      const byCounselor = expectStatus(
        await get(`/api/v1/admin/access-log?staffId=${encodeURIComponent(counselorId)}&pageSize=100`, { staff: ctx.admin }),
        200,
        "access-log filter by staffId (COUNSELOR)"
      );
      check(byCounselor.items.length > 0 && byCounselor.items.every((row: Json) => row.staffId === counselorId), "staffId filter matches only COUNSELOR entries");
      check(
        byCounselor.items.some((row: Json) => row.task === "GET /api/v1/admin/letters" && row.outcome === "DENIED"),
        "COUNSELOR 403 on GET /admin/letters (the moderation queue) logged as DENIED"
      );
      check(
        byCounselor.items.some((row: Json) => row.task === "GET /api/v1/admin/settings" && row.outcome === "DENIED"),
        "COUNSELOR 403 on GET /admin/settings logged as DENIED"
      );
      check(
        byCounselor.items.some((row: Json) => row.task === "GET /api/v1/admin/counsel/letters" && row.outcome === "ALLOWED"),
        "COUNSELOR 200 on GET /admin/counsel/letters logged as ALLOWED"
      );
    }

    if (ctx.spawned) {
      const mcpLog = expectStatus(
        await get("/api/v1/admin/access-log?staffId=mcp-token&pageSize=100", { staff: ctx.admin }),
        200,
        "access-log filter by staffId=mcp-token"
      );
      check(
        // Allowed JSON-RPC calls are logged by method ("MCP initialize", "MCP tools/call:<tool>"), refusals as the route.
        mcpLog.totalCount >= 3 &&
          mcpLog.items.every((row: Json) => row.staffId === "mcp-token" && typeof row.task === "string" && row.task.startsWith("MCP ") && row.outcome === "ALLOWED") &&
          mcpLog.items.some((row: Json) => row.task === "MCP tools/call:verify_data_contract" && row.targetKind === "MCP_TOOL"),
        "MCP token calls appear as staffId=mcp-token / ALLOWED"
      );
    }

    if (!ctx.options.skipSse && ctx.adminAccount) {
      const adminSseLog = expectStatus(
        await get(`/api/v1/admin/access-log?staffId=${encodeURIComponent(ctx.adminAccount.id)}&pageSize=100`, { staff: ctx.admin }),
        200,
        "access-log includes staff SSE stream"
      );
      check(
        adminSseLog.items.some((row: Json) => row.task === "SSE /api/v1/events/stream" && row.outcome === "ALLOWED"),
        "staff SSE stream recorded as SSE /api/v1/events/stream ALLOWED"
      );
    }

    const sampleAt = accessLog.items[0].accessedAt as string;
    const encodedAt = encodeURIComponent(sampleAt);
    const windowed = expectStatus(
      await get(`/api/v1/admin/access-log?from=${encodedAt}&to=${encodedAt}&pageSize=100`, { staff: ctx.admin }),
      200,
      "access-log from/to exact-second filter"
    );
    check(
      windowed.totalCount >= 1 && windowed.items.every((row: Json) => row.accessedAt === sampleAt),
      "from/to window returns matching timestamps inclusively"
    );

    const p1 = expectStatus(await get("/api/v1/admin/access-log?page=1&pageSize=2", { staff: ctx.admin }), 200, "access-log page 1 (pageSize=2)");
    const p2 = expectStatus(await get("/api/v1/admin/access-log?page=2&pageSize=2", { staff: ctx.admin }), 200, "access-log page 2 (pageSize=2)");
    equal([p1.page, p1.pageSize, p1.items.length], [1, 2, 2], "page 1 carries 2 items");
    check(p2.items.length >= 1 && p1.items[0].id !== p2.items[0].id, "page 2 returns disjoint older entries");

    // Append-only dated review marks.
    const review1 = expectStatus(
      await post("/api/v1/admin/access-log/reviews", { staff: ctx.admin, body: { note: "verify_backend monthly review" } }),
      201,
      "ADMIN records a dated access-log review with note"
    );
    const review1Ms = Date.now();
    equal(
      [review1.staffId, review1.loginId, review1.note],
      [ctx.adminAccount?.id, ctx.adminAccount?.loginId, "verify_backend monthly review"],
      "first review carries actor identity and note"
    );
    check(typeof review1.reviewedAt === "string" && review1.reviewedAt.length > 0, "first review carries reviewedAt");

    await pastSecondOf(review1Ms);
    const review2 = expectStatus(
      await post("/api/v1/admin/access-log/reviews", { staff: ctx.admin, body: {} }),
      201,
      "ADMIN records a second append-only access-log review with empty body"
    );
    check(review2.id !== review1.id && review2.note == null, "second review is distinct and accepts omitted note");

    const afterReviews = expectStatus(
      await get("/api/v1/admin/access-log", { staff: ctx.admin }),
      200,
      "ADMIN re-fetches access-log after adding two reviews"
    );
    check(
      afterReviews.reviews.length >= 2 && afterReviews.reviews[0].id === review2.id && afterReviews.reviews[1].id === review1.id,
      "reviews are append-only and returned newest first"
    );

    if (ctx.spawned) {
      expectStatus(
        await http("PUT", "/api/v1/admin/settings", { staff: ctx.admin, body: { staffAccessLogRetentionMonths: 36 } }),
        200,
        "ADMIN updates staffAccessLogRetentionMonths to 36"
      );
      const reflected = expectStatus(await get("/api/v1/admin/access-log", { staff: ctx.admin }), 200, "access-log reflects live retentionMonths=36");
      equal(reflected.retentionMonths, 36, "access-log retentionMonths tracks live setting");
      expectStatus(
        await http("PUT", "/api/v1/admin/settings", { staff: ctx.admin, body: { staffAccessLogRetentionMonths: 24 } }),
        200,
        "ADMIN restores staffAccessLogRetentionMonths to 24"
      );
    }
  });

  await step("7c", "Retention tiers, troubling escalation, retained delete copies (P7, P8)", async () => {
    const initialSettings = expectStatus(
      await get("/api/v1/admin/settings", { staff: ctx.admin }),
      200,
      "ADMIN reads P7/P8 settings baseline"
    );
    const origTroublingMonths = Number(initialSettings.settings.troublingRetentionMonths);
    const origAppealContact = String(initialSettings.settings.retentionAppealContact ?? "");
    check(
      Number.isInteger(origTroublingMonths) && origTroublingMonths >= 12 && origTroublingMonths <= 36,
      `troublingRetentionMonths in 12..36 (${origTroublingMonths})`
    );
    equal(
      [initialSettings.bounds?.troublingRetentionMonths?.min, initialSettings.bounds?.troublingRetentionMonths?.max],
      [12, 36],
      "settings bounds declare troublingRetentionMonths 12..36"
    );
    equal(
      [initialSettings.bounds?.retentionAppealContact?.min, initialSettings.bounds?.retentionAppealContact?.max],
      [0, 200],
      "settings bounds declare retentionAppealContact 0..200"
    );
    equal(
      [initialSettings.factoryDefaults?.troublingRetentionMonths, initialSettings.factoryDefaults?.retentionAppealContact],
      [12, ""],
      "factory defaults declare 12 months and blank appeal contact"
    );

    for (const badMonths of [11, 37]) {
      const badTroubling = await http("PUT", "/api/v1/admin/settings", {
        staff: ctx.admin,
        body: { troublingRetentionMonths: badMonths }
      });
      expectError(badTroubling, 422, "VALIDATION_FAILED", `troublingRetentionMonths=${badMonths} is refused`);
      check(
        fieldCodes(badTroubling).includes("troublingRetentionMonths/range_12_36"),
        `the refusal names troublingRetentionMonths/range_12_36 (${badMonths})`,
        fieldCodes(badTroubling)
      );
    }
    const longContact = await http("PUT", "/api/v1/admin/settings", {
      staff: ctx.admin,
      body: { retentionAppealContact: "a".repeat(201) }
    });
    expectError(longContact, 422, "VALIDATION_FAILED", "retentionAppealContact over 200 UTF-16 units is refused");
    check(
      fieldCodes(longContact).includes("retentionAppealContact/length_0_200"),
      "the refusal names retentionAppealContact/length_0_200",
      fieldCodes(longContact)
    );

    const CALM_SENSITIVE =
      "Recently work deadlines have felt heavy and quiet, so I wanted a safe room to exhale softly.";
    const REJECTED_TEXT =
      "This quiet evening feels tiring and I am sorting through ordinary everyday worries at home.";
    const HIGH_TEXT = "Tonight I am scared to be alone and I do not feel safe with myself at all.";
    const PEER_LETTER_TEXT =
      "A calm morning breeze came through the window today and I feel thankful for quiet moments.";
    const P8_GOOD_REPLY = "I hear how heavy these quiet evenings have been, and you are not alone carrying this.";
    const P8_BAD_REPLY = "This reply is only used to test moderation rejection escalation cleanly.";

    const submitLetter = async (
      user: User,
      text: string,
      label: string,
      opts?: { baseUrl?: string; headers?: Record<string, string>; trackSubmissions?: boolean }
    ): Promise<{ id: string; draft: Json; confirmed: Json }> => {
      const draft = expectStatus(
        await post("/api/v1/letters/preview", { user, body: { rawText: text, language: "en_US" }, baseUrl: opts?.baseUrl }),
        201,
        `${label}: preview`
      );
      const confirmed = expectStatus(
        await post("/api/v1/letters", {
          user,
          body: { letterId: draft.id, processedText: draft.processedText },
          headers: opts?.headers ?? LETTER_DEVICE,
          baseUrl: opts?.baseUrl
        }),
        200,
        `${label}: confirm`
      );
      if (opts?.trackSubmissions !== false) submissions += 1;
      return { id: draft.id as string, draft, confirmed };
    };

    try {
      const appealVerifyContact = "appeal-verify@46hz.example";
      const saved24 = expectStatus(
        await http("PUT", "/api/v1/admin/settings", {
          staff: ctx.admin,
          body: { troublingRetentionMonths: 24, retentionAppealContact: `  ${appealVerifyContact}  ` }
        }),
        200,
        "ADMIN updates troublingRetentionMonths=24 and trims retentionAppealContact"
      );
      equal(
        [saved24.settings.troublingRetentionMonths, saved24.settings.retentionAppealContact],
        [24, appealVerifyContact],
        "saved P7/P8 settings reflect 24 months and trimmed appeal contact"
      );
      const public24 = expectStatus(await get("/api/v1/config/public"), 200, "public config reflects saved P7/P8 settings");
      equal(
        [public24.privacy.troublingRetentionMonths, public24.privacy.retentionAppealContact],
        [24, appealVerifyContact],
        "public config mirrors troublingRetentionMonths and retentionAppealContact"
      );

      // P7: offline SENSITIVE does NOT escalate to TROUBLING; approved ORDINARY stays ORDINARY.
      const p7Author = await onboard("p7Author", { ageRange: "ADULT", preferredReplyType: "COMFORT" });
      const { id: sensitiveId, draft: sensDraft } = await submitLetter(p7Author, CALM_SENSITIVE, "P7 calm/sensitive letter");
      if (ctx.offlineAi) {
        equal(sensDraft.riskLevel, "SENSITIVE", "offline AI holds calm text as SENSITIVE");
      }
      const sensDetail = expectStatus(await get(`/api/v1/letters/${sensitiveId}`, { user: p7Author }), 200, "P7 calm/sensitive detail");
      equal(sensDetail.retainedOnDelete, false, "SENSITIVE/ordinary letter stays retainedOnDelete=false");
      check(
        !("retainedUntil" in sensDetail) && !("retainedReason" in sensDetail) && !("appealContact" in sensDetail),
        "SENSITIVE/ordinary letter omits retainedUntil/retainedReason/appealContact"
      );
      const usersBeforeEsc = expectStatus(await get("/api/v1/admin/users?limit=200", { staff: ctx.admin }), 200, "ADMIN users before P7 escalation");
      const p7AuthorRow = usersBeforeEsc.items.find((u: Json) => u.id === p7Author.id);
      equal(p7AuthorRow?.latestOrigin?.tier, "ORDINARY", "SENSITIVE letter origin remains ORDINARY on user list");
      check(
        p7AuthorRow?.latestOrigin && !("troublingSince" in p7AuthorRow.latestOrigin) && !("troublingReason" in p7AuthorRow.latestOrigin),
        "ORDINARY origin omits troublingSince and troublingReason"
      );
      const compBeforeEsc = expectStatus(await get("/api/v1/admin/compliance?limit=50", { staff: ctx.moderator }), 200, "compliance before escalation");
      check(
        !compBeforeEsc.troublingRecords.some((r: Json) => r.targetType === "LETTER" && r.targetId === sensitiveId),
        "SENSITIVE letter is absent from compliance troublingRecords"
      );

      // P7 escalation #1: moderation REJECTED -> TROUBLING (LETTER_REJECTED).
      const { id: rejectedLetterId } = await submitLetter(p7Author, REJECTED_TEXT, "P7 letter to reject");
      expectStatus(
        await post("/api/v1/admin/moderate", {
          staff: ctx.moderator,
          body: { targetType: "LETTER", targetId: rejectedLetterId, newStatus: "REJECTED", reason: "P7 escalation check" }
        }),
        200,
        "MODERATOR rejects letter (triggers TROUBLING escalation)"
      );
      const rejDetail24 = expectStatus(await get(`/api/v1/letters/${rejectedLetterId}`, { user: p7Author }), 200, "rejected letter detail (author)");
      equal(
        [rejDetail24.retainedOnDelete, rejDetail24.retainedReason, rejDetail24.appealContact],
        [true, "LETTER_REJECTED", appealVerifyContact],
        "rejected letter surfaces P8 notice fields to author"
      );
      check(
        typeof rejDetail24.retainedUntil === "string" && rejDetail24.retainedUntil.endsWith("Z"),
        "rejected letter carries RFC 3339 retainedUntil",
        rejDetail24.retainedUntil
      );

      // P7 escalation #2: HIGH risk confirmation -> TROUBLING (LETTER_CONFIRMED_HIGH_RISK).
      const { id: highLetterId, draft: highDraft, confirmed: highConf } = await submitLetter(p7Author, HIGH_TEXT, "P7 high-risk letter");
      if (ctx.offlineAi) {
        equal(highDraft.riskLevel, "HIGH", "offline crisis scanner classifies crisis phrase as HIGH");
        equal(highConf.routedToSupport, true, "HIGH letter routes to support");
      }
      if (highConf.letter.riskLevel !== "HIGH") {
        expectStatus(
          await post(`/api/v1/admin/letters/${highLetterId}/risk`, {
            staff: ctx.moderator,
            body: { riskLevel: "HIGH", reason: "P7 risk override" }
          }),
          200,
          "MODERATOR escalates letter risk to HIGH"
        );
      }
      const expectedHighReason =
        highConf.letter.riskLevel === "HIGH" ? "LETTER_CONFIRMED_HIGH_RISK" : "LETTER_RISK_OVERRIDDEN";
      const highDetail = expectStatus(await get(`/api/v1/letters/${highLetterId}`, { user: p7Author }), 200, "masked HIGH letter detail (author)");
      equal(highDetail.masked, true, "HIGH letter content is masked");
      equal(
        [highDetail.retainedOnDelete, highDetail.retainedReason, highDetail.appealContact],
        [true, expectedHighReason, appealVerifyContact],
        "masked HIGH letter still surfaces retention notice to author"
      );
      check(typeof highDetail.retainedUntil === "string" && highDetail.retainedUntil.endsWith("Z"), "masked HIGH letter carries retainedUntil");

      // Compliance overview reflects live troublingRetentionMonths, tier, keepUntil and troublingRecords.
      const comp24 = expectStatus(await get("/api/v1/admin/compliance?limit=50", { staff: ctx.moderator }), 200, "compliance with 24-month troubling retention");
      equal(comp24.troublingRetentionMonths, 24, "compliance reports troublingRetentionMonths=24");
      const flaggedHigh = comp24.flaggedLetters.find((l: Json) => l.id === highLetterId);
      check(
        flaggedHigh?.origin?.tier === "TROUBLING" && flaggedHigh.origin.troublingReason === expectedHighReason,
        `compliance flaggedLetters surfaces TROUBLING/${expectedHighReason}`,
        flaggedHigh?.origin
      );
      const rejItem24 = comp24.troublingRecords.find((r: Json) => r.targetType === "LETTER" && r.targetId === rejectedLetterId);
      const highItem24 = comp24.troublingRecords.find((r: Json) => r.targetType === "LETTER" && r.targetId === highLetterId);
      check(
        rejItem24?.origin?.tier === "TROUBLING" && rejItem24.origin.troublingReason === "LETTER_REJECTED",
        "compliance troublingRecords includes rejected letter with LETTER_REJECTED",
        rejItem24
      );
      check(
        highItem24?.origin?.tier === "TROUBLING" && highItem24.origin.troublingReason === expectedHighReason,
        `compliance troublingRecords includes high-risk letter with ${expectedHighReason}`,
        highItem24
      );
      equal(
        Object.keys(rejItem24.origin ?? {}).sort(),
        [...ORIGIN_SUMMARY_KEYS, "troublingReason", "troublingSince"].sort(),
        "TROUBLING origin summary includes tier, troublingSince, troublingReason and keepUntil (never secrets, IPs or a network)"
      );

      // Updating troublingRetentionMonths dynamically updates both compliance keepUntil and letter retainedUntil.
      expectStatus(
        await http("PUT", "/api/v1/admin/settings", { staff: ctx.admin, body: { troublingRetentionMonths: 36 } }),
        200,
        "ADMIN raises troublingRetentionMonths to 36"
      );
      const comp36 = expectStatus(await get("/api/v1/admin/compliance?limit=50", { staff: ctx.moderator }), 200, "compliance with 36-month troubling retention");
      equal(comp36.troublingRetentionMonths, 36, "compliance reflects troublingRetentionMonths=36");
      const rejItem36 = comp36.troublingRecords.find((r: Json) => r.targetType === "LETTER" && r.targetId === rejectedLetterId);
      check(
        rejItem36?.origin?.keepUntil &&
          rejItem36.origin.keepUntil !== rejItem24.origin.keepUntil &&
          Date.parse(rejItem36.origin.keepUntil) > Date.parse(rejItem24.origin.keepUntil),
        "compliance keepUntil extends dynamically when troublingRetentionMonths changes (24 -> 36)"
      );
      const rejDetail36 = expectStatus(await get(`/api/v1/letters/${rejectedLetterId}`, { user: p7Author }), 200, "rejected letter detail under 36-month retention");
      check(
        typeof rejDetail36.retainedUntil === "string" &&
          rejDetail36.retainedUntil !== rejDetail24.retainedUntil &&
          Date.parse(rejDetail36.retainedUntil) > Date.parse(rejDetail24.retainedUntil),
        "author detail retainedUntil extends dynamically when troublingRetentionMonths changes (24 -> 36)"
      );

      // P11: the author's own view of the same records: the tier and the keep-until date of each, the live
      // months and the contact; never the reason or the time a record became troubling.
      const p7RecordsRes = await get(MY_RECORDS_PATH, { user: p7Author });
      const p7Records = expectStatus(p7RecordsRes, 200, "p7Author reads their records");
      equal(
        [p7Records.troublingRetentionMonths, p7Records.contact],
        [36, appealVerifyContact],
        "my records follow the live troublingRetentionMonths and retentionAppealContact"
      );
      const p7RecordOf = (id: string): Json => (p7Records.origins as Json[]).find((o) => o.letterId === id) ?? {};
      equal(
        [p7RecordOf(sensitiveId).tier, p7RecordOf(rejectedLetterId).tier, p7RecordOf(highLetterId).tier],
        ["ORDINARY", "TROUBLING", "TROUBLING"],
        "my records show the retention tier of each letter's record"
      );
      equal(
        p7RecordOf(rejectedLetterId).keepUntil,
        rejItem36.origin.keepUntil,
        "the author sees the same keep-until date for the rejected letter's record as staff do"
      );
      check(
        !MY_RECORDS_HIDDEN.test(p7RecordsRes.text) && !/LETTER_REJECTED|HIGH_RISK|RISK_OVERRIDDEN/.test(p7RecordsRes.text),
        "my records never say why or since when a record is troubling"
      );

      // P8: author sees retained notice; peer responder on the same troubling letter never sees it; blank appeal contact omits field.
      const { id: peerLetterId } = await submitLetter(p7Author, PEER_LETTER_TEXT, "P8 peer-visibility letter");
      expectStatus(
        await post("/api/v1/admin/moderate", {
          staff: ctx.moderator,
          body: { targetType: "LETTER", targetId: peerLetterId, newStatus: "APPROVED", riskLevel: "NORMAL" }
        }),
        200,
        "MODERATOR approves P8 peer-visibility letter"
      );
      const p7Peer = await onboard("p7Peer", { ageRange: "ADULT", preferredReplyType: "COMFORT" });
      const p7Bad = await onboard("p7Bad", { ageRange: "ADULT", preferredReplyType: "COMFORT" });
      expectStatus(await claim(p7Peer, peerLetterId), 200, "p7Peer claims P8 letter");
      const goodReply = expectStatus(
        await post("/api/v1/replies", { user: p7Peer, body: { letterId: peerLetterId, rawText: P8_GOOD_REPLY, coachedText: P8_GOOD_REPLY } }),
        201,
        "p7Peer submits approved reply"
      );
      submissions += 1;
      expectStatus(
        await post("/api/v1/admin/moderate", { staff: ctx.moderator, body: { targetType: "REPLY", targetId: goodReply.reply.id, status: "APPROVED" } }),
        200,
        "MODERATOR approves p7Peer reply"
      );
      expectStatus(await claim(p7Bad, peerLetterId), 200, "p7Bad claims P8 letter");
      const badReply = expectStatus(
        await post("/api/v1/replies", { user: p7Bad, body: { letterId: peerLetterId, rawText: P8_BAD_REPLY, coachedText: P8_BAD_REPLY } }),
        201,
        "p7Bad submits reply to reject"
      );
      submissions += 1;
      expectStatus(
        await post("/api/v1/admin/moderate", {
          staff: ctx.moderator,
          body: { targetType: "REPLY", targetId: badReply.reply.id, status: "REJECTED", reason: "P8 reply reject escalation" }
        }),
        200,
        "MODERATOR rejects p7Bad reply (escalates letter for P8)"
      );
      const peerView = expectStatus(await get(`/api/v1/letters/${peerLetterId}`, { user: p7Peer }), 200, "peer responder reads troubling letter");
      equal(peerView.isAuthor, false, "peer responder sees isAuthor=false");
      check(
        !("retainedOnDelete" in peerView) &&
          !("retainedUntil" in peerView) &&
          !("retainedReason" in peerView) &&
          !("appealContact" in peerView),
        "peer responder never sees retainedOnDelete/retainedUntil/retainedReason/appealContact"
      );
      const authorView = expectStatus(await get(`/api/v1/letters/${peerLetterId}`, { user: p7Author }), 200, "author reads troubling letter before delete");
      equal(
        [authorView.retainedOnDelete, authorView.retainedReason, authorView.appealContact],
        [true, "REPLY_REJECTED", appealVerifyContact],
        "author sees REPLY_REJECTED notice and appealContact"
      );

      // Clearing retentionAppealContact omits appealContact everywhere.
      expectStatus(
        await http("PUT", "/api/v1/admin/settings", { staff: ctx.admin, body: { retentionAppealContact: "" } }),
        200,
        "ADMIN clears retentionAppealContact"
      );
      const noContactDetail = expectStatus(
        await get(`/api/v1/letters/${peerLetterId}`, { user: p7Author }),
        200,
        "author detail after clearing retentionAppealContact"
      );
      equal(noContactDetail.retainedOnDelete, true, "retainedOnDelete stays true after clearing appeal contact");
      check(!("appealContact" in noContactDetail), "blank retentionAppealContact omits appealContact from letter detail");
      const noContactPublic = expectStatus(await get("/api/v1/config/public"), 200, "public config after clearing retentionAppealContact");
      check(!("retentionAppealContact" in noContactPublic.privacy), "blank retentionAppealContact omits field from public config");
      const noContactRecords = expectStatus(await get(MY_RECORDS_PATH, { user: p7Author }), 200, "p7Author's records after clearing retentionAppealContact");
      equal(noContactRecords.contact, null, "blank retentionAppealContact: my records say null (apps point to the privacy policy)");

      // Delete temporary P7/P8 letters on main server (fail-open without seal keys when unconfigured).
      for (const id of [sensitiveId, rejectedLetterId, highLetterId, peerLetterId]) {
        const del = await http("DELETE", `/api/v1/letters/${id}`, { user: p7Author });
        check(del.status === 204, `p7Author deletes letter ${id} (204)`, del.status);
        expectError(await get(`/api/v1/letters/${id}`, { user: p7Author }), 404, "NOT_FOUND", `deleted P7/P8 letter ${id} is gone`);
      }
      // P11: the four records outlive their letters (no link left); without seal keys there is no sealed copy.
      const p7Deleted = expectStatus(await get(MY_RECORDS_PATH, { user: p7Author }), 200, "p7Author's records after deleting the letters");
      check(
        p7Deleted.origins.length === 4 && (p7Deleted.origins as Json[]).every((o) => o.targetType === "LETTER" && o.letterId === null),
        "my records keep the four letter records until their dates, unlinked from the deleted letters",
        (p7Deleted.origins as Json[]).map((o) => [o.targetType, o.letterId])
      );
      equal(
        (p7Deleted.origins as Json[]).map((o) => o.tier).sort(),
        ["ORDINARY", "ORDINARY", "TROUBLING", "TROUBLING"],
        "the rejected and the high-risk letter's records are TROUBLING; a rejected reply escalates the reply writer's record, not the author's"
      );
      if (ctx.spawned) equal(p7Deleted.sealedCopies, [], "without seal keys my records list no sealed copy");
      if (ctx.spawned) {
        const serverLog = readFileSync(ctx.spawned.logPath, "utf8");
        check(
          serverLog.includes("deleted without a seal callback; no sealed copy stored"),
          "server logs fail-open warning when deleting a troubling letter without seal keys"
        );
        check(
          !serverLog.includes(CALM_SENSITIVE) &&
            !serverLog.includes(REJECTED_TEXT) &&
            !serverLog.includes(HIGH_TEXT) &&
            !serverLog.includes(PEER_LETTER_TEXT),
          "server log carries no deleted letter plaintext"
        );
      }
    } finally {
      const restore = await http("PUT", "/api/v1/admin/settings", {
        staff: ctx.admin,
        body: { troublingRetentionMonths: origTroublingMonths, retentionAppealContact: origAppealContact }
      }).catch(() => null);
      if (restore?.status !== 200) info("could not restore P7/P8 settings after step 7c");
    }

    // P8 sealed-copy verification against an ephemeral embedded server configured with real seal keys.
    const testRecipientKey = join(REPO_ROOT, "crates", "hz-seal", "tests", "fixtures", "good.asc");
    if (ctx.spawned && existsSync(testRecipientKey)) {
      const sealDir = join(ctx.spawned.dir, "p8-seal");
      mkdirSync(sealDir, { recursive: true });
      const signerKeyPath = join(sealDir, "seal-signer.asc");
      const recipientKeyPath = join(sealDir, "recipient.asc");
      copyFileSync(testRecipientKey, recipientKeyPath);
      const keygen = await runServerCli(ctx.spawned, ["seal-signing-key", signerKeyPath]);
      check(
        keygen.code === 0 && existsSync(signerKeyPath),
        "hz-server seal-signing-key creates an ephemeral signing key",
        keygen.stderr.trim() || keygen.code
      );

      let sealedServer: Spawned | null = null;
      let sealedStopped = false;
      try {
        sealedServer = await startServer(ctx.options, {
          dirPrefix: "46hz-verify-p8-",
          forceEmbedded: true,
          extraEnv: {
            HZ_SEAL_SIGNING_KEY: signerKeyPath,
            HZ_SEAL_PUBLIC_KEYS: recipientKeyPath
          }
        });
        const sealedStatsBefore = await originStats(sealedServer, "with seal keys");
        check(
          typeof sealedStatsBefore.json?.seal?.signerFingerprint === "string" &&
            sealedStatsBefore.json.seal.signerFingerprint.length > 0 &&
            sealedStatsBefore.json?.seal?.recipients?.length === 1,
          "sealed server reports signer and recipient fingerprints"
        );

        const sAdmin = await devStaffToken(sealedServer, DEV_ADMIN, "ADMIN", "sealed server ADMIN");
        const sMod = await devStaffToken(sealedServer, DEV_MODERATOR, "MODERATOR", "sealed server MODERATOR");
        expectStatus(
          await http("PUT", "/api/v1/admin/settings", {
            staff: sAdmin,
            body: { retentionAppealContact: "sealed-appeal@46hz.example" },
            baseUrl: sealedServer.url
          }),
          200,
          "sealed server saves appeal contact"
        );

        const sAuthorIp = nextIp();
        const sOnboard = expectStatus(
          await post("/api/v1/session/onboard", {
            body: withConsent({ ageRange: "ADULT", preferredReplyType: "COMFORT" }),
            ip: sAuthorIp,
            headers: NATIVE,
            baseUrl: sealedServer.url
          }),
          201,
          "sealed server author onboard"
        );
        const sAuthor: User = {
          label: "sealedAuthor",
          id: sOnboard.user.id,
          token: sOnboard.sessionToken,
          code: sOnboard.migrationCode,
          handle: sOnboard.user.anonymousHandle,
          ip: sAuthorIp,
          trustScore: sOnboard.user.trustScore
        };

        const SEALED_ORDINARY_TEXT =
          "Ordinary calm reflection sealed test letter written just to verify no copy is stored on delete.";
        const SEALED_TROUBLING_TEXT =
          "Troubling rejected reflection sealed test letter written just to verify encrypted copy creation.";
        const { id: ordId } = await submitLetter(sAuthor, SEALED_ORDINARY_TEXT, "sealed server ordinary letter", {
          baseUrl: sealedServer.url,
          trackSubmissions: false
        });
        expectStatus(
          await post("/api/v1/admin/moderate", {
            staff: sMod,
            body: { targetType: "LETTER", targetId: ordId, newStatus: "APPROVED", riskLevel: "NORMAL" },
            baseUrl: sealedServer.url
          }),
          200,
          "sealed server approves ordinary letter"
        );
        const ordDetail = expectStatus(
          await get(`/api/v1/letters/${ordId}`, { user: sAuthor, baseUrl: sealedServer.url }),
          200,
          "sealed server ordinary letter detail before delete"
        );
        equal(ordDetail.retainedOnDelete, false, "ordinary letter on sealed server reports retainedOnDelete=false");
        const delOrd = await http("DELETE", `/api/v1/letters/${ordId}`, { user: sAuthor, baseUrl: sealedServer.url });
        check(delOrd.status === 204, "author deletes ordinary letter on sealed server (204)", delOrd.status);

        const { id: trbId } = await submitLetter(sAuthor, SEALED_TROUBLING_TEXT, "sealed server troubling letter", {
          baseUrl: sealedServer.url,
          trackSubmissions: false
        });
        expectStatus(
          await post("/api/v1/admin/moderate", {
            staff: sMod,
            body: { targetType: "LETTER", targetId: trbId, newStatus: "REJECTED", reason: "P8 sealed copy verify" },
            baseUrl: sealedServer.url
          }),
          200,
          "sealed server rejects troubling letter"
        );
        const trbDetail = expectStatus(
          await get(`/api/v1/letters/${trbId}`, { user: sAuthor, baseUrl: sealedServer.url }),
          200,
          "sealed server troubling letter detail before delete"
        );
        equal(
          [trbDetail.retainedOnDelete, trbDetail.retainedReason, trbDetail.appealContact],
          [true, "LETTER_REJECTED", "sealed-appeal@46hz.example"],
          "troubling letter on sealed server surfaces retainedOnDelete/retainedReason/appealContact before delete"
        );
        check(typeof trbDetail.retainedUntil === "string" && trbDetail.retainedUntil.endsWith("Z"), "troubling letter carries retainedUntil before delete");
        const delTrb = await http("DELETE", `/api/v1/letters/${trbId}`, { user: sAuthor, baseUrl: sealedServer.url });
        check(delTrb.status === 204, "author deletes troubling letter on sealed server (204)", delTrb.status);
        expectError(
          await get(`/api/v1/letters/${trbId}`, { user: sAuthor, baseUrl: sealedServer.url }),
          404,
          "NOT_FOUND",
          "deleted troubling letter on sealed server returns 404"
        );

        // P11 with seal keys: the author sees that sealed items and one sealed copy are kept and until when,
        // never the sealed values, the letter text, a digest or a key fingerprint.
        const sRecordsRes = await get(MY_RECORDS_PATH, { user: sAuthor, baseUrl: sealedServer.url });
        const sRecords = expectStatus(sRecordsRes, 200, "sealed server: the author reads their records");
        check(
          sRecords.origins.length === 2 && (sRecords.origins as Json[]).every((o) => o.sealed === true && o.letterId === null),
          "sealed server: both letter records keep sealed items (`sealed: true`) and outlive their deleted letters",
          (sRecords.origins as Json[]).map((o) => [o.sealed, o.letterId])
        );
        equal(
          (sRecords.origins as Json[]).map((o) => o.tier).sort(),
          ["ORDINARY", "TROUBLING"],
          "sealed server: the rejected letter's record is TROUBLING, the approved one's ORDINARY"
        );
        equal(sRecords.sealedCopies.length, 1, "sealed server: my records list the one sealed copy");
        const sCopy: Json = sRecords.sealedCopies[0];
        equal(Object.keys(sCopy).sort(), MY_SEALED_COPY_KEYS, "a sealed copy is listed as an id, the deleted letter, when it was deleted and until when it is kept");
        equal(sCopy.letterId, trbId, "the sealed copy is the deleted troubling letter's");
        check(
          RFC3339_MS.test(String(sCopy.deletedAt)) && RFC3339_MS.test(String(sCopy.keepUntil)) && Date.parse(sCopy.keepUntil) > Date.parse(sCopy.deletedAt),
          "the sealed copy carries when the letter was deleted and a later keep-until date",
          [sCopy.deletedAt, sCopy.keepUntil]
        );
        equal(sRecords.contact, "sealed-appeal@46hz.example", "sealed server: my records name the contact for asking to see sealed items");
        check(
          !MY_RECORDS_HIDDEN.test(sRecordsRes.text) &&
            [
              sAuthorIp,
              PROXY_HEADERS["x-hz-server-ip"],
              LETTER_DEVICE["x-hz-device-model"],
              LETTER_DEVICE["x-hz-device-os"],
              SEALED_TROUBLING_TEXT,
              sha256(SEALED_TROUBLING_TEXT),
              String(sealedStatsBefore.json.seal.signerFingerprint)
            ].every((value) => !sRecordsRes.text.includes(value)),
          "sealed server: my records carry no sealed value, letter text, digest or key fingerprint"
        );

        const sealedStatsAfter = await originStats(sealedServer, "after sealed submissions");
        const sealedState = (sealedStatsAfter.json.counts as Json[]).find((c: Json) => c.sealState === "SEALED");
        check(Number(sealedState?.allTime ?? 0) >= 2, "sealed server records SEALED origin counts", sealedState);

        await stopServerProcess(sealedServer);
        sealedStopped = true;

        const sqlite = await import("node:sqlite");
        const db = new sqlite.DatabaseSync(sealedServer.env.HZ_DATABASE_PATH);
        try {
          const ordRow = db
            .prepare("SELECT COUNT(*) AS cnt FROM sealed_items WHERE letter_id = ?")
            .get(ordId) as { cnt: number | bigint };
          equal(Number(ordRow.cnt), 0, "deleting an ordinary letter leaves 0 sealed_items rows");

          const trbRows = db
            .prepare(
              "SELECT id, target_type, letter_id, user_id, troubling_reason, sealed, seal_signer, seal_recipients, content_sha256 FROM sealed_items WHERE letter_id = ?"
            )
            .all(trbId) as Json[];
          equal(trbRows.length, 1, "deleting a troubling letter inserts 1 sealed_items row");
          const item = trbRows[0];
          equal(
            [item.target_type, item.letter_id, item.user_id, item.troubling_reason],
            ["LETTER", trbId, sAuthor.id, "LETTER_REJECTED"],
            "sealed_items row binds targetType, letterId, userId and troublingReason"
          );
          check(
            typeof item.sealed === "string" &&
              item.sealed.startsWith("-----BEGIN 46HZ SEALED RECORD V4-----") &&
              !item.sealed.includes(SEALED_TROUBLING_TEXT),
            "sealed_items holds v4 pure post-quantum ciphertext without plaintext"
          );
          equal(item.content_sha256, sha256(SEALED_TROUBLING_TEXT), "sealed_items content_sha256 matches deleted letter raw text");
          check(
            typeof item.seal_signer === "string" &&
              item.seal_signer.length > 0 &&
              typeof item.seal_recipients === "string" &&
              item.seal_recipients.length > 0,
            "sealed_items records signer and recipient fingerprints"
          );
        } finally {
          db.close();
        }
      } finally {
        if (sealedServer) {
          if (!sealedStopped) await stopServerProcess(sealedServer);
          if (ctx.options.keepTemp) {
            log(`Temporary directory kept: ${sealedServer.dir} (server log: ${sealedServer.logPath})`);
          } else {
            try {
              rmSync(sealedServer.dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
            } catch (error) {
              log(`(could not remove ${sealedServer.dir}: ${(error as Error).message})`);
            }
          }
        }
      }
    } else {
      info("P8 sealed_items database check skipped (requires a spawned server with test fixture public key)");
    }
  });

  await step("7d", "Requests from authorities: preservation, provisions, the disclosure register (P9)", async () => {
    await verifyRequests(ctx, { writer, letterId, replyId, rawText, runStartedMs });
  });

  await step("7e", "The privacy policy's company facts and honest notices (P12)", async () => {
    await verifyPrivacyPolicy(ctx);
  });

  await step("8", "Cleanup", async () => {
    // P11: what staff and other people did since step 6c (moderation, risk overrides, suspensions, settings
    // changed and restored, staff reads of the compliance view and the access log) left no trace in an
    // uninvolved person's records: the answer is the same, byte for byte.
    const winnerAgain = await get(MY_RECORDS_PATH, { user: winner });
    expectStatus(winnerAgain, 200, "the responder reads their records again");
    equal(winnerAgain.text, winnerRecords, "the responder's records are byte for byte what they were in step 6c");

    for (const id of created.letters) {
      const res = await http("DELETE", `/api/v1/letters/${id}`, { user: writer });
      check(res.status === 204, `writer deletes letter ${id} (204)`, res.status);
      expectError(await get(`/api/v1/letters/${id}`, { user: writer }), 404, "NOT_FOUND", "the deleted letter is gone");
    }
    info(`${created.users.length} anonymous test users remain (no PII; there is no user-delete API)`);
    for (const id of await disableCreatedStaff(ctx)) check(false, `staff account ${id} could not be disabled`);
    info(`${created.staff.length} throwaway staff accounts remain DISABLED (accounts are never deleted)`);
    if (!ctx.spawned) {
      const kept = await removeRunPasskeys(ctx);
      if (kept.length === 0) pass("the passkeys this run enrolled for the configured accounts are removed again");
      else info(`passkeys of this run kept: ${kept.join(", ")} (an account's last passkey stays; remove it in My account once it has another)`);
    }
  });

  const missing = [...usedCodes].filter((code) => !ASSERTED_CODES.includes(code));
  if (missing.length > 0) throw new StepFailure("[final]", `asserted codes missing from ASSERTED_CODES: ${missing.join(", ")}`);
}

/**
 * A --base-url run takes its passkeys off the configured accounts again (they carry the run's nickname): the admin
 * removes the MODERATOR's and the COUNSELOR's (skipping the last passkey unless the account still keeps its
 * development enrollment words, so a non-development account is never left without credentials), then its own (the
 * holder may, unless it is the account's last passkey). Each removal ends that account's other sessions; `ctx.admin`
 * becomes the re-issued token. Returns what stayed.
 */
async function removeRunPasskeys(ctx: Context): Promise<string[]> {
  const kept: string[] = [];
  const ours = (items: Json[]): Json[] => items.filter((key) => key.nickname === ctx.runNickname);
  const others: [StaffRoleName, StaffAccountRef | null, SoftPasskey | null][] = [
    ["MODERATOR", ctx.moderatorAccount, ctx.moderatorPasskey],
    ["COUNSELOR", ctx.counselorAccount, ctx.counselorPasskey]
  ];
  for (const [role, account, passkey] of others) {
    if (!account || !passkey) continue;
    const staffRes = await get("/api/v1/admin/staff", { staff: ctx.admin });
    const summary = staffRes.status === 200 ? (staffRes.json?.items as Json[] | undefined)?.find((a) => a.id === account.id) : undefined;
    // Development accounts keep their public enrollment words across enrollments (`enrollmentExpiresAt` stays
    // non-null after enrolling); any other account's words were spent, so its last passkey must stay.
    const keepsWords = summary?.enrollmentExpiresAt != null;
    const path = `/api/v1/admin/staff/${account.id}/passkeys`;
    const listRes = await get(path, { staff: ctx.admin });
    const items = (listRes.json?.items ?? []) as Json[];
    let remaining = items.length;
    for (const key of ours(items)) {
      if (remaining <= 1 && !keepsWords) {
        kept.push(`${role} ${key.id} (LAST_PASSKEY)`);
        continue;
      }
      const res = await http("DELETE", `${path}/${key.id}`, { staff: ctx.admin });
      if (res.status === 200) remaining -= 1;
      else kept.push(`${role} ${key.id} (${errorCode(res) ?? res.status})`);
    }
  }
  if (ctx.adminPasskey) {
    const listRes = await get("/api/v1/admin/account/passkeys", { staff: ctx.admin });
    for (const key of ours((listRes.json?.items ?? []) as Json[])) {
      const res = await http("DELETE", `/api/v1/admin/account/passkeys/${key.id}`, { staff: ctx.admin, headers: NATIVE });
      if (res.status === 200 && typeof res.json?.staffToken === "string") ctx.admin = res.json.staffToken;
      else kept.push(`ADMIN ${key.id} (${errorCode(res) ?? res.status})`);
    }
  }
  return kept;
}

/** Disables every staff account the run created (already disabled ones stay as they are); returns the failures. */
async function disableCreatedStaff(ctx: Context): Promise<string[]> {
  const failed: string[] = [];
  for (const id of created.staff) {
    const res = await patch(`/api/v1/admin/staff/${id}`, { staff: ctx.admin, body: { status: "DISABLED" } });
    if (res.status !== 200 || res.json?.status !== "DISABLED") failed.push(id);
  }
  return failed;
}

/** The letter the screened replies of step 6e answer (calm; no personal data). */
const SCREEN_LETTER = "Tonight the house felt very quiet and I kept thinking about the friends I have not called in a long time.";
/** Names a crisis line and its number: support, not a crisis signal (the reply screen removes such names first). */
const HOTLINE_REPLY =
  "That sounds so lonely. If a night ever gets too heavy, the suicide prevention line 109 is open all night, and you are not alone.";
/** An address the offline mask removes from the delivered text (the raw text keeps it for the moderator). */
const HOTLINE_REPLY_EMAIL = "hotline.verify@example.com";
/** Quotes the letter's fear back ("do not feel safe"): the lexicon finds HIGH, a moderator may lower it. */
const HIGH_REPLY =
  "When you wrote that you do not feel safe tonight, I wanted you to know someone read every word and is holding it gently.";
/** A threat against a third person: BLOCKED, stored REJECTED and never delivered. */
const BLOCKED_REPLY = "Whoever made you feel this small, I would hurt them if I ever met them, and I mean that.";

/**
 * Step 6e: replies are screened like letters. A reply that names a crisis line and its number is support, not
 * a signal (held SENSITIVE without AI and approved as before), and its delivered text is masked offline while
 * staff read the raw text. A crisis reply (HIGH) waits, routes its writer to the support resources, alerts
 * staff (`moderation.alert`, no text) and is approved only with a lower risk; a threat (BLOCKED) is REJECTED
 * for good. Both escalate the reply's origin record to TROUBLING, the staff reply list filters by risk, and the
 * per-person `submit_reply` limit counts every attempt before the lease check (no lease, no AI call).
 */
async function verifyReplyScreening(ctx: Context, opts: { sseTimeout: number }): Promise<void> {
  const originsBefore = ctx.spawned ? originTotal(await originStats(ctx.spawned, "before the screened replies")) : null;
  const ownSubmissionsBefore = submissions;
  const author = await onboard("screenAuthor", { ageRange: "ADULT", preferredReplyType: "COMFORT" });
  const draft = expectStatus(
    await post("/api/v1/letters/preview", { user: author, body: { rawText: SCREEN_LETTER, language: "en_US" } }),
    201,
    "screenAuthor: preview"
  );
  expectStatus(
    await post("/api/v1/letters", { user: author, body: { letterId: draft.id, processedText: draft.processedText }, headers: LETTER_DEVICE }),
    200,
    "screenAuthor: confirm"
  );
  submissions += 1;
  const letterId: string = draft.id;
  expectStatus(
    await post("/api/v1/admin/moderate", {
      staff: ctx.moderator,
      body: { targetType: "LETTER", targetId: letterId, newStatus: "APPROVED", riskLevel: "NORMAL" }
    }),
    200,
    "MODERATOR approves the letter the screened replies answer"
  );

  const staffStream = ctx.options.skipSse ? null : await openStream("MODERATOR global stream (alerts)", "/api/v1/events/stream", { staff: ctx.moderator });
  const authorStream = ctx.options.skipSse ? null : await openStream("screenAuthor global stream", "/api/v1/events/stream", { user: author });

  /** A new responder claims the letter and submits; returns the responder and the 201 body. */
  const submitScreened = async (label: string, text: string): Promise<{ responder: User; json: Json }> => {
    const responder = await onboard(label, { ageRange: "ADULT", preferredReplyType: "COMFORT" });
    expectStatus(await claim(responder, letterId), 200, `${label} claims the letter`);
    const json = expectStatus(await post("/api/v1/replies", { user: responder, body: { letterId, rawText: text, coachedText: text } }), 201, `${label} submits`);
    submissions += 1;
    check(typeof json.routedToSupport === "boolean", `${label}: the answer says whether to show the support resources (routedToSupport)`, json.routedToSupport);
    return { responder, json };
  };

  // A reply that names a crisis line: support, not a signal.
  const hotlineText = `${HOTLINE_REPLY} You can also write to ${HOTLINE_REPLY_EMAIL}.`;
  const hotline = await submitScreened("hotlineResponder", hotlineText);
  const hotlineId: string = hotline.json.reply.id;
  const hotlineRisk: string = hotline.json.reply.riskLevel;
  equal(hotline.json.reply.status, "PENDING", "the reply that names a crisis line waits for a moderator (PENDING)");
  if (ctx.offlineAi) {
    equal(
      [hotlineRisk, hotline.json.routedToSupport],
      ["SENSITIVE", false],
      "naming a crisis line and its number is not a crisis signal: SENSITIVE (no AI key), not routed"
    );
  }
  check(
    typeof hotline.json.reply.coachedText === "string" && !hotline.json.reply.coachedText.includes(HOTLINE_REPLY_EMAIL),
    "the delivered text is masked offline before it is stored (the e-mail address is gone)",
    hotline.json.reply.coachedText
  );

  // A crisis reply: held, its writer routed to support, staff alerted.
  const high = await submitScreened("highResponder", HIGH_REPLY);
  const highId: string = high.json.reply.id;
  const highRisk: string = high.json.reply.riskLevel;
  check(["HIGH", "BLOCKED"].includes(highRisk), `the lexicon finds at least HIGH in the crisis reply (${highRisk})`);
  if (ctx.offlineAi) equal(highRisk, "HIGH", "no AI key: the crisis reply is HIGH");
  equal(
    [high.json.reply.status, high.json.routedToSupport],
    [highRisk === "HIGH" ? "PENDING" : "REJECTED", true],
    `the ${highRisk} reply is ${highRisk === "HIGH" ? "held (PENDING)" : "rejected"} and its writer is routed to the support resources`
  );

  // A threat: rejected for good, its writer routed to support, staff alerted.
  const blocked = await submitScreened("blockedResponder", BLOCKED_REPLY);
  const blockedId: string = blocked.json.reply.id;
  equal(
    [blocked.json.reply.status, blocked.json.reply.riskLevel, blocked.json.routedToSupport],
    ["REJECTED", "BLOCKED", true],
    "a threat is BLOCKED: stored REJECTED and its writer routed to the support resources"
  );
  expectError(
    await post("/api/v1/replies", { user: blocked.responder, body: { letterId, rawText: KIND_REPLY, coachedText: KIND_REPLY } }),
    409,
    "ALREADY_REPLIED",
    "a rejected reply still uses up its writer's one reply to the letter"
  );

  if (staffStream) {
    const alerted: [string, string][] = [
      [highId, highRisk],
      [blockedId, "BLOCKED"]
    ];
    for (const [id, risk] of alerted) {
      const alert = await waitEvent(staffStream, "moderation.alert", (d) => d?.targetId === id, opts.sseTimeout);
      equal(
        [alert.data.targetType, alert.data.riskLevel, alert.data.action, Object.keys(alert.data).sort()],
        ["REPLY", risk, "SAFETY_ROUTED", ["action", "at", "riskLevel", "targetId", "targetType"]],
        `staff get moderation.alert for the ${risk} reply (REPLY, SAFETY_ROUTED: kind, id, risk and time only)`
      );
      check(
        [HIGH_REPLY, BLOCKED_REPLY, hotlineText, author.id, high.responder.id, blocked.responder.id].every((value) => !alert.raw.includes(value)),
        `the ${risk} alert carries no reply text and no user id`
      );
    }
    if (ctx.offlineAi) {
      check(
        !staffStream.events.some((e) => e.event === "moderation.alert" && e.data?.targetId === hotlineId),
        "no alert for the reply that only names a crisis line"
      );
    }
    staffStream.close();
  }
  if (authorStream) {
    await sleep(300);
    check(!authorStream.events.some((e) => e.event === "moderation.alert"), "a person's stream never carries moderation.alert");
  }
  const inboxHeld = expectStatus(await get("/api/v1/letters/inbox", { user: author }), 200, "screenAuthor inbox while the replies are held");
  check(
    [hotlineId, highId, blockedId].every((id) => !inboxHeld.receivedReplies.some((r: Json) => r.id === id)),
    "no held or rejected reply reaches the author"
  );

  // The staff reply list filters by risk; the detail shows the raw text as written and the masked delivered text.
  const listHigh = expectStatus(await get("/api/v1/admin/replies?risk=HIGH&pageSize=100", { staff: ctx.moderator }), 200, "admin replies filtered by risk HIGH");
  check(
    listHigh.appliedFilters?.risk === "HIGH" && (listHigh.items as Json[]).every((r) => r.riskLevel === "HIGH"),
    "the risk filter is applied and every listed reply is HIGH",
    listHigh.appliedFilters
  );
  if (highRisk === "HIGH") {
    check((listHigh.items as Json[]).some((r) => r.id === highId && r.status === "PENDING"), "the crisis reply is listed as PENDING / HIGH");
  }
  const listBlocked = expectStatus(
    await get("/api/v1/admin/replies?risk=blocked&pageSize=100", { staff: ctx.moderator }),
    200,
    "admin replies filtered by risk BLOCKED (any case)"
  );
  check(
    (listBlocked.items as Json[]).some((r) => r.id === blockedId && r.status === "REJECTED" && r.riskLevel === "BLOCKED") &&
      !(listBlocked.items as Json[]).some((r) => r.id === hotlineId),
    "the threat is listed as REJECTED / BLOCKED, the hotline reply is not"
  );
  const badRisk = await get("/api/v1/admin/replies?risk=SEVERE", { staff: ctx.moderator });
  expectError(badRisk, 422, "VALIDATION_FAILED", "an unknown risk filter on the reply list");
  check(fieldCodes(badRisk).includes("risk/enum"), "the refusal names risk/enum", fieldCodes(badRisk));
  const hotlineDetail = expectStatus(await get(`/api/v1/admin/replies/${hotlineId}`, { staff: ctx.moderator }), 200, "admin detail of the hotline reply");
  check(
    hotlineDetail.rawText === hotlineText && !hotlineDetail.coachedText.includes(HOTLINE_REPLY_EMAIL) && hotlineDetail.riskLevel === hotlineRisk,
    "staff read the raw text as written, the masked delivered text and the screen's risk"
  );
  const highDetail = expectStatus(await get(`/api/v1/admin/replies/${highId}`, { staff: ctx.moderator }), 200, "admin detail of the crisis reply");
  equal([highDetail.status, highDetail.riskLevel], [high.json.reply.status, highRisk], "the detail shows the crisis reply's status and risk");

  // HIGH and BLOCKED escalate the reply's origin record (not the author's); the compliance view lists both.
  const compliance = expectStatus(await get("/api/v1/admin/compliance?limit=50", { staff: ctx.moderator }), 200, "compliance overview after the screened replies");
  const flagged = (id: string): Json => (compliance.flaggedReplies as Json[]).find((r) => r.id === id);
  check(
    flagged(highId)?.riskLevel === highRisk && flagged(blockedId)?.riskLevel === "BLOCKED" && flagged(blockedId)?.status === "REJECTED",
    "flaggedReplies list the crisis reply and the threat with their risk",
    [flagged(highId), flagged(blockedId)].map((r) => r && [r.status, r.riskLevel])
  );
  const troubling = (id: string): Json => ((compliance.troublingRecords ?? []) as Json[]).find((r) => r.targetType === "REPLY" && r.targetId === id);
  equal(
    [troubling(highId)?.origin?.tier, troubling(highId)?.origin?.troublingReason, troubling(blockedId)?.origin?.tier, troubling(blockedId)?.origin?.troublingReason],
    ["TROUBLING", highRisk === "HIGH" ? "REPLY_SUBMITTED_HIGH_RISK" : "REPLY_SUBMITTED_BLOCKED", "TROUBLING", "REPLY_SUBMITTED_BLOCKED"],
    "the screened replies' origin records are TROUBLING (REPLY_SUBMITTED_HIGH_RISK, REPLY_SUBMITTED_BLOCKED)"
  );
  equal(
    Object.keys(troubling(blockedId)?.origin ?? {}).sort(),
    [...ORIGIN_SUMMARY_KEYS, "troublingReason", "troublingSince"].sort(),
    "a troubling reply origin summary carries no network"
  );
  if (ctx.offlineAi) {
    check(!flagged(hotlineId) && !troubling(hotlineId), "the hotline reply is neither flagged nor troubling");
  }
  const highRecordsRes = await get(MY_RECORDS_PATH, { user: high.responder });
  const highRecords = expectStatus(highRecordsRes, 200, "highResponder reads their records");
  equal(
    (highRecords.origins as Json[]).map((o) => [o.targetType, o.letterId, o.tier]),
    [["REPLY", letterId, "TROUBLING"]],
    "the crisis reply's record shows as TROUBLING in its writer's own records"
  );
  check(
    !MY_RECORDS_HIDDEN.test(highRecordsRes.text) && !/REPLY_SUBMITTED|HIGH_RISK/.test(highRecordsRes.text),
    "my records never say why the record is troubling"
  );

  // Approval: a HIGH reply only with a lower risk; a BLOCKED one never; a hotline reply as before.
  if (highRisk === "HIGH") {
    const plain = await post("/api/v1/admin/moderate", { staff: ctx.moderator, body: { targetType: "REPLY", targetId: highId, status: "APPROVED" } });
    expectError(plain, 422, "VALIDATION_FAILED", "approving a HIGH reply without a lower risk");
    check(fieldCodes(plain).includes("riskLevel/required"), "the refusal names riskLevel/required", fieldCodes(plain));
    const atHigh = await post("/api/v1/admin/moderate", {
      staff: ctx.moderator,
      body: { targetType: "REPLY", targetId: highId, status: "APPROVED", riskLevel: "HIGH" }
    });
    expectError(atHigh, 422, "VALIDATION_FAILED", "approving it at HIGH");
    check(
      fieldCodes(atHigh).includes("riskLevel/invalid"),
      "the refusal names riskLevel/invalid (a reply's risk is only ever lowered, to NORMAL or SENSITIVE)",
      fieldCodes(atHigh)
    );
    const lowered = expectStatus(
      await post("/api/v1/admin/moderate", {
        staff: ctx.moderator,
        body: { targetType: "REPLY", targetId: highId, status: "APPROVED", riskLevel: "SENSITIVE", reason: "verify_backend: quotes the letter" }
      }),
      200,
      "MODERATOR approves the crisis reply with a lower risk (SENSITIVE)"
    );
    equal(
      [lowered.status, lowered.riskLevel, lowered.event?.previousStatus, lowered.event?.newStatus],
      ["APPROVED", "SENSITIVE", "PENDING/HIGH", "APPROVED/SENSITIVE"],
      "the moderation event records status and risk (PENDING/HIGH -> APPROVED/SENSITIVE)"
    );
    check(lowered.deliveredAt && Date.parse(lowered.deliveredAt) <= Date.now() + 2000, "deliveredAt <= now (no delay)", lowered.deliveredAt);
    if (authorStream) {
      await waitEvent(authorStream, "reply.delivered", (d) => d?.replyId === highId, 25_000);
      pass("SSE reply.delivered reached the author once the crisis reply was approved with a lower risk");
    }
    const inbox = expectStatus(await get("/api/v1/letters/inbox", { user: author }), 200, "screenAuthor inbox after the approval");
    check((inbox.receivedReplies as Json[]).some((r) => r.id === highId), "approved with a lower risk, the crisis reply is delivered");
  } else {
    info(`the crisis reply came out ${highRisk} (AI on): the approve-with-a-lower-risk check needs HIGH`);
  }
  authorStream?.close();
  expectError(
    await post("/api/v1/admin/moderate", {
      staff: ctx.moderator,
      body: { targetType: "REPLY", targetId: blockedId, status: "APPROVED", riskLevel: "NORMAL" }
    }),
    409,
    "INVALID_TRANSITION",
    "a BLOCKED reply never comes back (REJECTED -> APPROVED, even with a lower risk)"
  );
  if (["NORMAL", "SENSITIVE"].includes(hotlineRisk)) {
    const approved = expectStatus(
      await post("/api/v1/admin/moderate", { staff: ctx.moderator, body: { targetType: "REPLY", targetId: hotlineId, status: "APPROVED" } }),
      200,
      `MODERATOR approves the hotline reply as before (${hotlineRisk}, no risk needed)`
    );
    equal(approved.status, "APPROVED", "the hotline reply is APPROVED");
  }

  // One origin record per confirmed letter and submitted reply, the held and the rejected ones included.
  if (ctx.spawned && originsBefore !== null) {
    const after = originTotal(await originStats(ctx.spawned, "after the screened replies"));
    equal(after - originsBefore, submissions - ownSubmissionsBefore, `one origin record per submission of this step (${submissions - ownSubmissionsBefore})`);
  }

  // The per-person limit counts every attempt, before the lease check: no lease, no AI call, then 429.
  if (ctx.spawned || ctx.options.withRateLimit) {
    const settings = expectStatus(await get("/api/v1/admin/settings", { staff: ctx.admin }), 200, "ADMIN settings (writeLetter limits)");
    const limit = Number(settings.settings.writeLetterMaxRequests);
    check(Number.isInteger(limit) && limit >= 1 && limit <= 100, `writeLetterMaxRequests ${limit}`);
    const eager = await onboard("replyFlooder", { ageRange: "ADULT", preferredReplyType: "COMFORT" });
    for (let i = 1; i <= limit; i += 1) {
      const res = await post("/api/v1/replies", { user: eager, body: { letterId, rawText: KIND_REPLY, coachedText: KIND_REPLY } });
      if (res.status !== 409 || errorCode(res) !== "LEASE_REQUIRED") {
        throw new CheckError(`reply ${i}/${limit} without a lease: expected 409 LEASE_REQUIRED, got ${res.status} ${errorCode(res) ?? ""} ${short(res.text)}`);
      }
    }
    pass(`${limit} replies without a lease within the window: each 409 LEASE_REQUIRED`);
    const limited = await post("/api/v1/replies", { user: eager, body: { letterId, rawText: KIND_REPLY, coachedText: KIND_REPLY } });
    expectError(limited, 429, "RATE_LIMITED", `reply ${limit + 1} within the window (submit_reply counts every attempt)`);
    check(Number(limited.headers.get("retry-after")) > 0, "Retry-After header", limited.headers.get("retry-after"));
  } else {
    info("submit_reply limiter not exercised (pass --with-rate-limit)");
  }

  const removed = await http("DELETE", `/api/v1/letters/${letterId}`, { user: author });
  check(removed.status === 204, "screenAuthor deletes the letter (204)", removed.status);
}

/** An address the offline mask removes from a letter of someone aged 14 to 17 (a counselor sees the masked text only). */
const MINOR_EMAIL = "young.writer.verify@example.com";
/** A calm letter of someone aged 14 to 17 (held SENSITIVE without AI). */
const MINOR_LETTER = `School felt loud and tiring this week and I miss having someone to talk to after class. You can write to ${MINOR_EMAIL}.`;
/** A crisis letter of someone aged 14 to 17: the lexicon finds HIGH, so it is routed to support and listed first. */
const MINOR_HIGH_LETTER = "After school today I am scared to be alone and I do not feel safe with myself at all.";
/** Counselors' replies: staff-authored and sent as written (no coaching, screening or masking). */
const COUNSEL_REPLY = "Thank you for writing to us. A loud and tiring week can feel lonely; we read every word, and you can write again any time.";
const ADMIN_COUNSEL_REPLY = "Thank you for telling us how tonight feels. You are not alone with this, and the support page can help you right now.";
/** The keys of a counselor queue item, of a counselor's letter view and of a counselor reply. */
const COUNSEL_ITEM_KEYS = ["answeredByMe", "counselorReplyCount", "createdAt", "excerpt", "id", "language", "preferredReplyType", "riskLevel", "status"];
const COUNSEL_DETAIL_KEYS = ["answeredByMe", "createdAt", "id", "language", "preferredReplyType", "processedText", "replies", "riskLevel", "status"];
const COUNSEL_REPLY_KEYS = ["createdAt", "deliveredAt", "id", "letterId", "mine", "status", "text"];
/** The only events a COUNSELOR stream may carry. */
const COUNSELOR_STREAM_EVENTS = ["counsel.letter", "heartbeat", "resync"];

/**
 * Step 6f: the counselor pool. A person aged 14 to 17 (UNDER_18) sees an empty reply pool that says why and is
 * refused every peer reply route (403 MINOR_PEER_REPLY, with the localized words for apps that do not know the code).
 * Their letters go to the counselor pool: never to a peer's pool or claim, never to the moderation queue's default
 * list or pending counts; `counsel.letter` (no text, nothing about the writer) reaches counselors and never
 * moderators, and a COUNSELOR stream carries nothing else. A counselor reads the masked text only (never the raw
 * text, the writer or an origin), answers once (ALREADY_REPLIED), an ADMIN may answer too, and a MODERATOR is refused
 * the console. A counselor reply is APPROVED at once, writes one origin record and a COUNSELOR_REPLIED audit row,
 * approves a PENDING letter and reaches the writer's inbox and letter page marked as a counselor's, also while the
 * letter is masked (SENSITIVE, or a routed HIGH letter) and its own text stays hidden; the counselor's own user row is
 * nobody (no user list entry, no user count). Every console call is in the staff access log.
 */
async function verifyCounselorPool(ctx: Context, opts: { minor: User; peerLetterId: string; sseTimeout: number }): Promise<void> {
  const { minor, peerLetterId } = opts;
  const originsBefore = ctx.spawned ? originTotal(await originStats(ctx.spawned, "before the counselor pool")) : null;
  const ownSubmissionsBefore = submissions;
  const locales = readLocales();
  const minorWords = LOCALES.map((id) => locales.get(id)?.["error.MINOR_PEER_REPLY"]);
  const asCounselor: ReqOptions = { staff: ctx.counselor };
  const adult = await onboard("counselPeer", { ageRange: "ADULT", preferredReplyType: "COMFORT" });

  // The minor's side of the peer pool: an empty list that says why, and a refusal on every reply route.
  const minorPool = expectStatus(await get("/api/v1/reply-pool?limit=20", { user: minor }), 200, "the minor's reply pool");
  equal([minorPool.letters, minorPool.counselorOnly], [[], true], "the minor's reply pool is empty and says counselorOnly");
  const adultPool = expectStatus(await get("/api/v1/reply-pool?limit=20", { user: adult }), 200, "an adult's reply pool");
  equal(adultPool.counselorOnly, false, "an adult's reply pool is not counselorOnly");
  const peerRoutes: [string, () => Promise<Res>][] = [
    ["claim a peer letter", () => claim(minor, peerLetterId)],
    ["read a peer letter's reply context", () => get(`/api/v1/letters/${peerLetterId}/reply-context`, { user: minor })],
    ["ask the reply coach", () => post("/api/v1/replies/coach", { user: minor, body: { letterId: peerLetterId, replyText: KIND_REPLY } })],
    ["submit a peer reply", () => post("/api/v1/replies", { user: minor, body: { letterId: peerLetterId, rawText: KIND_REPLY, coachedText: KIND_REPLY } })]
  ];
  for (const [what, send] of peerRoutes) {
    const refused = await send();
    expectError(refused, 403, "MINOR_PEER_REPLY", `someone aged 14 to 17 may not ${what}`);
    check(minorWords.includes(refused.json?.error?.message), `${what}: the refusal carries the localized words for apps that do not know the code`, refused.json?.error?.message);
  }

  const dashboard = async (label: string): Promise<Json> => expectStatus(await get("/api/v1/admin/dashboard?tz=UTC", { staff: ctx.moderator }), 200, label);
  const dashBefore = await dashboard("dashboard before the minor writes");
  check(
    Number.isInteger(dashBefore.counselorQueue) && Number.isInteger(dashBefore.activeCounselors) && dashBefore.activeCounselors >= 1,
    `the dashboard counts the counselor queue (${dashBefore.counselorQueue}) and the ACTIVE counselors (${dashBefore.activeCounselors}, the configured one included)`
  );

  const counselorStream = ctx.options.skipSse ? null : await openStream("COUNSELOR global stream", "/api/v1/events/stream", { staff: ctx.counselor });
  const moderatorStream = ctx.options.skipSse ? null : await openStream("MODERATOR global stream (counselor pool)", "/api/v1/events/stream", { staff: ctx.moderator });
  const minorStream = ctx.options.skipSse ? null : await openStream("minor global stream", "/api/v1/events/stream", { user: minor });
  const adultStream = ctx.options.skipSse ? null : await openStream("counselPeer global stream", "/api/v1/events/stream", { user: adult });

  // The minor writes: both letters go to the counselor pool, the crisis one routed to support as always.
  const write = async (label: string, text: string): Promise<{ draft: Json; confirmed: Json }> => {
    const draft = expectStatus(await post("/api/v1/letters/preview", { user: minor, body: { rawText: text, language: "en_US" } }), 201, `${label}: preview`);
    const confirmed = expectStatus(
      await post("/api/v1/letters", { user: minor, body: { letterId: draft.id, processedText: draft.processedText }, headers: LETTER_DEVICE }),
      200,
      `${label}: confirm`
    );
    submissions += 1;
    return { draft, confirmed };
  };
  const calm = await write("the minor's letter", MINOR_LETTER);
  const calmId: string = calm.draft.id;
  const calmRisk: string = calm.confirmed.letter.riskLevel;
  check(!calm.draft.processedText.includes(MINOR_EMAIL), "the offline mask removes the e-mail address from the minor's letter", calm.draft.processedText);
  equal(
    [calm.confirmed.letter.pool, calm.confirmed.letter.status, calm.confirmed.routedToSupport],
    ["COUNSELOR", "PENDING", false],
    "a letter of someone aged 14 to 17 goes to the counselor pool and waits (PENDING, not routed)"
  );
  if (ctx.offlineAi) equal(calmRisk, "SENSITIVE", "no AI key: held as SENSITIVE (a counselor still answers it)");
  const crisis = await write("the minor's crisis letter", MINOR_HIGH_LETTER);
  const crisisId: string = crisis.draft.id;
  const crisisRisk: string = crisis.confirmed.letter.riskLevel;
  const crisisQueued = crisisRisk === "HIGH";
  check(["HIGH", "BLOCKED"].includes(crisisRisk), `the lexicon finds at least HIGH in the crisis letter (${crisisRisk})`);
  if (ctx.offlineAi) equal(crisisRisk, "HIGH", "no AI key: the crisis letter is HIGH");
  equal(
    [crisis.confirmed.letter.pool, crisis.confirmed.letter.status, crisis.confirmed.routedToSupport],
    ["COUNSELOR", crisisQueued ? "ROUTED_TO_SUPPORT" : "REJECTED", true],
    `the ${crisisRisk} letter stays in the counselor pool, ${crisisQueued ? "routed to support" : "rejected"}, and its writer sees the support resources`
  );

  // Counselors hear of each queued letter (no text, nothing about the writer); moderators never do, and a counselor's
  // stream carries nothing else (not even the crisis letter's moderation.alert, which moderators get).
  if (counselorStream) {
    const heard: [string, string][] = [[calmId, calmRisk]];
    if (crisisQueued) heard.push([crisisId, crisisRisk]);
    for (const [id, risk] of heard) {
      const event = await waitEvent(counselorStream, "counsel.letter", (d) => d?.letterId === id, opts.sseTimeout);
      equal([event.data.riskLevel, keysOf(event.data)], [risk, ["at", "letterId", "riskLevel"]], `counselors hear of the ${risk} letter (counsel.letter: id, risk and time only)`);
      check(
        [minor.id, minor.handle, MINOR_LETTER, MINOR_HIGH_LETTER, calm.draft.processedText].every((value) => !event.raw.includes(value)),
        `the ${risk} letter's counsel.letter carries no text and nothing about the writer`
      );
    }
  }
  if (moderatorStream) {
    const alert = await waitEvent(moderatorStream, "moderation.alert", (d) => d?.targetId === crisisId, opts.sseTimeout);
    equal([alert.data.targetType, alert.data.riskLevel], ["LETTER", crisisRisk], "moderators get moderation.alert for the minor's crisis letter, as for any letter");
    await sleep(300);
    check(!moderatorStream.events.some((e) => e.event === "counsel.letter"), "a MODERATOR stream never carries counsel.letter");
    moderatorStream.close();
  }
  if (counselorStream) {
    const seen = [...new Set(counselorStream.events.map((e) => e.event))];
    check(seen.every((name) => COUNSELOR_STREAM_EVENTS.includes(name)), `a COUNSELOR stream carries counsel.letter, heartbeats and resyncs only (saw: ${seen.join(", ")})`);
  }

  // Never a peer's, never the moderation queue's default list or pending counts (moderators can filter for it).
  const adultIds = await poolIds(adult);
  check(!adultIds.includes(calmId) && !adultIds.includes(crisisId), "the minor's letters are never in an adult's reply pool");
  const today = `date=${utcDate()}&tz=UTC&pageSize=100`;
  const peerList = expectStatus(await get(`/api/v1/admin/letters?${today}`, { staff: ctx.moderator }), 200, "the moderation queue (default: the peer pool)");
  check(
    peerList.appliedFilters?.pool === "PEER" && !(peerList.items as Json[]).some((l) => l.id === calmId || l.id === crisisId),
    "the moderation queue lists the peer pool by default (pool PEER): no letter of the counselor pool",
    peerList.appliedFilters
  );
  const counselList = expectStatus(await get(`/api/v1/admin/letters?pool=counselor&${today}`, { staff: ctx.moderator }), 200, "the moderation queue filtered to the counselor pool (any case)");
  check(
    counselList.appliedFilters?.pool === "COUNSELOR" &&
      (counselList.items as Json[]).some((l) => l.id === calmId && l.pool === "COUNSELOR") &&
      (counselList.items as Json[]).every((l) => l.pool === "COUNSELOR"),
    "pool=COUNSELOR lists the minor's letter, and only counselor-pool letters",
    counselList.appliedFilters
  );
  const bothPools = await get("/api/v1/admin/letters?pool=ALL", { staff: ctx.moderator });
  expectError(bothPools, 422, "VALIDATION_FAILED", "the two pools are never listed together (pool=ALL)");
  check(fieldCodes(bothPools).includes("pool/enum"), "the refusal names pool/enum", fieldCodes(bothPools));
  const dashQueued = await dashboard("dashboard after the minor's letters");
  if (ctx.spawned) {
    equal(dashQueued.counselorQueue - dashBefore.counselorQueue, crisisQueued ? 2 : 1, "the counselor queue counts the minor's unanswered letters");
    equal(
      [dashQueued.letters?.pendingLetters, dashQueued.pendingModeration],
      [dashBefore.letters?.pendingLetters, dashBefore.pendingModeration],
      "the moderation counts leave the counselor pool out (pending letters and pending moderation unchanged)"
    );
  }

  // The console: who may use it, what a counselor reads.
  const modIp = nextIp();
  expectError(await get("/api/v1/admin/counsel/letters", { staff: ctx.moderator, ip: modIp }), 403, "FORBIDDEN", "MODERATOR: the counselor queue");
  expectError(await get(`/api/v1/admin/counsel/letters/${calmId}`, { staff: ctx.moderator, ip: modIp }), 403, "FORBIDDEN", "MODERATOR: a counselor-pool letter");
  expectError(
    await post("/api/v1/admin/counsel/replies", { staff: ctx.moderator, ip: modIp, body: { letterId: calmId, text: COUNSEL_REPLY } }),
    403,
    "FORBIDDEN",
    "MODERATOR: a counselor reply"
  );
  expectError(await get("/api/v1/admin/counsel/letters"), 401, "UNAUTHENTICATED", "no staff token: the counselor queue");
  expectError(await get("/api/v1/admin/counsel/letters", { user: minor }), 401, "UNAUTHENTICATED", "a user session is not a staff session (counselor queue)");

  const queueRes = await get("/api/v1/admin/counsel/letters", asCounselor);
  const queue = expectStatus(queueRes, 200, "COUNSELOR reads the counselor queue (unanswered by default)");
  const items = queue.items as Json[];
  const calmItem = items.find((i) => i.id === calmId);
  check(calmItem, "the minor's letter is in the counselor queue");
  equal(keysOf(calmItem), COUNSEL_ITEM_KEYS, "a queue item: id, time, risk, status, language, hoped-for reply, excerpt, counselor replies, answered by me (no writer, raw text or trust)");
  equal(
    [calmItem.status, calmItem.riskLevel, calmItem.language, calmItem.preferredReplyType, calmItem.counselorReplyCount, calmItem.answeredByMe],
    ["PENDING", calmRisk, "en_US", "COMFORT", 0, false],
    "the queue item: PENDING, its risk, en_US, the writer's hoped-for reply, no counselor reply yet"
  );
  const excerptHead = String(calmItem.excerpt).replace(/…$/, "").trimEnd();
  check(
    excerptHead.length > 0 && calm.draft.processedText.trim().startsWith(excerptHead) && !calmItem.excerpt.includes(MINOR_EMAIL),
    "the excerpt is the beginning of the masked text (no e-mail address)",
    calmItem.excerpt
  );
  if (crisisQueued) {
    const crisisAt = items.findIndex((i) => i.id === crisisId);
    check(crisisAt >= 0 && crisisAt < items.findIndex((i) => i.id === calmId), "the crisis letter is listed before the earlier calm one (HIGH first)");
    equal(items[crisisAt]?.status, "ROUTED_TO_SUPPORT", "a routed (HIGH) letter is in the queue so a counselor can answer a young person in crisis");
  }
  const firstOther = items.findIndex((i) => i.riskLevel !== "HIGH");
  const ordered = items.every((item, index) => {
    if (index === 0) return true;
    const before = items[index - 1];
    if ((before.riskLevel === "HIGH") !== (item.riskLevel === "HIGH")) return before.riskLevel === "HIGH";
    return Date.parse(before.createdAt) <= Date.parse(item.createdAt);
  });
  check(
    ordered && (firstOther === -1 || items.slice(firstOther).every((i) => i.riskLevel !== "HIGH")),
    "the queue lists HIGH letters first, then oldest first"
  );
  check(items.every((i) => ["PENDING", "APPROVED", "ROUTED_TO_SUPPORT"].includes(i.status)), "the queue holds PENDING, APPROVED and ROUTED_TO_SUPPORT letters only");
  check(
    [minor.id, minor.handle, MINOR_EMAIL, MINOR_LETTER].every((value) => !queueRes.text.includes(value)),
    "the queue names no writer and shows no raw text"
  );

  const detailRes = await get(`/api/v1/admin/counsel/letters/${calmId}`, asCounselor);
  const detail = expectStatus(detailRes, 200, "COUNSELOR opens the minor's letter");
  equal(keysOf(detail), COUNSEL_DETAIL_KEYS, "the counselor's letter view: the masked text and counselors' replies (no raw text, writer, trust or origin)");
  equal([detail.processedText, detail.replies, detail.answeredByMe], [calm.draft.processedText, [], false], "the counselor reads the masked text, and no reply yet");
  check([minor.id, minor.handle, MINOR_EMAIL, MINOR_LETTER].every((value) => !detailRes.text.includes(value)), "the letter view names no writer and shows no raw text");

  const badState = await get("/api/v1/admin/counsel/letters?state=open", asCounselor);
  expectError(badState, 422, "VALIDATION_FAILED", "an unknown queue state");
  check(fieldCodes(badState).includes("state/enum"), "the refusal names state/enum", fieldCodes(badState));
  expectError(await get(`/api/v1/admin/counsel/letters/${peerLetterId}`, asCounselor), 404, "NOT_FOUND", "a peer letter is not in the counselor console");
  expectError(
    await post("/api/v1/admin/counsel/replies", { ...asCounselor, body: { letterId: peerLetterId, text: COUNSEL_REPLY } }),
    404,
    "NOT_FOUND",
    "a counselor cannot answer a peer letter"
  );
  const tooShort = await post("/api/v1/admin/counsel/replies", { ...asCounselor, body: { letterId: calmId, text: "too short" } });
  expectError(tooShort, 422, "VALIDATION_FAILED", "a counselor reply shorter than the reply limits");
  check(fieldCodes(tooShort).includes("text/length_20_3000"), "the refusal names text/length_20_3000", fieldCodes(tooShort));

  // The counselor answers once; the reply is APPROVED as written and approves the PENDING letter.
  const sentRes = await post("/api/v1/admin/counsel/replies", { ...asCounselor, body: { letterId: calmId, text: COUNSEL_REPLY }, headers: WEB });
  const sent = expectStatus(sentRes, 201, "COUNSELOR answers the minor's letter");
  submissions += 1;
  const counselReplyId: string = sent.reply.id;
  equal(keysOf(sent.reply), COUNSEL_REPLY_KEYS, "a counselor reply: id, letter, text, status, times and whether it is mine");
  equal(
    [sent.reply.letterId, sent.reply.text, sent.reply.status, sent.reply.mine],
    [calmId, COUNSEL_REPLY, "APPROVED", true],
    "the reply is stored as written and APPROVED (staff-authored: no coaching, screening or masking)"
  );
  check(typeof sent.reply.deliveredAt === "string" && Date.parse(sent.reply.deliveredAt) <= Date.now() + 2000, "deliveredAt <= now (no delivery delay)", sent.reply.deliveredAt);
  expectError(
    await post("/api/v1/admin/counsel/replies", { ...asCounselor, body: { letterId: calmId, text: COUNSEL_REPLY } }),
    409,
    "ALREADY_REPLIED",
    "a counselor answers a letter once"
  );
  const answeredView = expectStatus(await get(`/api/v1/admin/counsel/letters/${calmId}`, asCounselor), 200, "COUNSELOR opens the answered letter");
  equal(
    [answeredView.status, answeredView.riskLevel, answeredView.answeredByMe, (answeredView.replies as Json[]).map((r) => [r.id, r.mine, r.status])],
    ["APPROVED", calmRisk, true, [[counselReplyId, true, "APPROVED"]]],
    "the reply approved the PENDING letter (risk unchanged) and shows as mine"
  );
  const answered = expectStatus(await get("/api/v1/admin/counsel/letters?state=ANSWERED", asCounselor), 200, "COUNSELOR lists the answered letters (any case)");
  check(
    (answered.items as Json[]).some((i) => i.id === calmId && i.answeredByMe === true && i.counselorReplyCount === 1),
    "the answered list has the letter, answered by me, with one counselor reply"
  );
  const unanswered = expectStatus(await get("/api/v1/admin/counsel/letters", asCounselor), 200, "COUNSELOR lists the unanswered letters again");
  check(!(unanswered.items as Json[]).some((i) => i.id === calmId), "an answered letter leaves the unanswered queue");
  const replyLog = expectStatus(await get(`/api/v1/admin/moderation-log?targetId=${counselReplyId}`, { staff: ctx.moderator }), 200, "the moderation log of the counselor reply");
  const replied = (replyLog.items as Json[]).find((e) => e.action === "COUNSELOR_REPLIED");
  equal(
    [replied?.targetType, replied?.actorRole, replied?.actorId, replied?.newStatus],
    ["REPLY", "COUNSELOR", ctx.counselorAccount?.id, "APPROVED"],
    "the audit trail records COUNSELOR_REPLIED with the COUNSELOR role and account"
  );

  // An ADMIN may counsel too: the queue shows another counselor's reply as not mine, and the ADMIN answers the crisis letter.
  const adminAll = expectStatus(await get("/api/v1/admin/counsel/letters?state=all", { staff: ctx.admin }), 200, "ADMIN reads the counselor queue too (state=all)");
  const adminCalm = (adminAll.items as Json[]).find((i) => i.id === calmId);
  equal([adminCalm?.counselorReplyCount, adminCalm?.answeredByMe], [1, false], "for the ADMIN the letter has one counselor reply, not theirs");
  let adminReplyId: string | null = null;
  if (crisisQueued) {
    const adminReply = expectStatus(
      await post("/api/v1/admin/counsel/replies", { staff: ctx.admin, body: { letterId: crisisId, text: ADMIN_COUNSEL_REPLY }, headers: WEB }),
      201,
      "ADMIN answers the minor's crisis letter as a counselor"
    );
    submissions += 1;
    adminReplyId = adminReply.reply.id;
    const crisisView = expectStatus(await get(`/api/v1/admin/counsel/letters/${crisisId}`, asCounselor), 200, "COUNSELOR opens the crisis letter");
    equal(
      [crisisView.status, crisisView.riskLevel, crisisView.answeredByMe, (crisisView.replies as Json[]).map((r) => [r.id, r.mine])],
      ["ROUTED_TO_SUPPORT", "HIGH", false, [[adminReply.reply.id, false]]],
      "a reply leaves a routed letter ROUTED_TO_SUPPORT; another counselor's reply is not mine"
    );
  }

  // The writer's side: delivered, marked as a counselor's, and no peer harmonic.
  if (minorStream) {
    const delivered = await waitEvent(minorStream, "reply.delivered", (d) => d?.replyId === counselReplyId, 25_000);
    equal(delivered.data.letterId, calmId, "SSE reply.delivered reached the minor (scheduler dispatch)");
  }
  const inboxRes = await get("/api/v1/letters/inbox", { user: minor });
  const inbox = expectStatus(inboxRes, 200, "the minor's inbox");
  const received = (inbox.receivedReplies as Json[]).find((r) => r.id === counselReplyId);
  equal(
    [received?.letterId, received?.coachedText, received?.fromCounselor],
    [calmId, COUNSEL_REPLY, true],
    "the counselor's reply reaches the minor's inbox, marked as a counselor's (fromCounselor)"
  );
  equal((inbox.letters as Json[]).find((l) => l.id === calmId)?.pool, "COUNSELOR", "the inbox card says pool COUNSELOR");
  check(
    [ctx.counselorAccount?.id ?? "", "Counselor "].every((value) => value.length > 0 && !inboxRes.text.includes(value)),
    "the inbox names no counselor (no staff account id, no counselor user row)"
  );
  // The letter page shows its writer the counselor's reply even while the letter is masked (SENSITIVE: every letter
  // while no AI key is set); the letter's own text stays masked.
  const firstPage = expectStatus(await get(`/api/v1/letters/${calmId}`, { user: minor }), 200, "the minor's letter page");
  equal(
    [firstPage.pool, firstPage.status, firstPage.resonance?.canExpand, (firstPage.replies as Json[]).map((r) => [r.id, r.fromCounselor, r.isMine])],
    ["COUNSELOR", "APPROVED", false, [[counselReplyId, true, false]]],
    `the letter page shows its writer the counselor's reply (fromCounselor)${firstPage.masked ? " while the letter is masked" : ""} and offers no peer harmonic`
  );
  if (ctx.offlineAi) equal(firstPage.masked, true, "no AI key: the SENSITIVE letter is masked, and its counselor reply is shown all the same");
  if (firstPage.masked) {
    equal(
      [firstPage.processedText, firstPage.rawText, firstPage.comments],
      [null, null, []],
      "the masked letter's own text stays hidden (no processed or raw text, no comments)"
    );
    expectError(await post(`/api/v1/letters/${calmId}/expand`, { user: minor }), 409, "LETTER_MASKED", "a masked (SENSITIVE) letter is never expanded");
  }
  if (adminReplyId) {
    const crisisPage = expectStatus(await get(`/api/v1/letters/${crisisId}`, { user: minor }), 200, "the minor's crisis letter page");
    equal(
      [crisisPage.masked, crisisPage.status, crisisPage.processedText, (crisisPage.replies as Json[]).map((r) => [r.id, r.fromCounselor])],
      [true, "ROUTED_TO_SUPPORT", null, [[adminReplyId, true]]],
      "a routed (HIGH) letter stays masked and still shows its writer the counselor's reply (fromCounselor)"
    );
  }
  if (firstPage.masked) {
    // Moderators may act on the counselor pool: lowered to NORMAL, the letter opens and still has no peer harmonic.
    expectStatus(
      await post(`/api/v1/admin/letters/${calmId}/risk`, { staff: ctx.moderator, body: { riskLevel: "NORMAL", reason: "verify_backend: counselor pool" } }),
      200,
      "MODERATOR lowers the counselor-pool letter's risk to NORMAL"
    );
  }
  const page = expectStatus(await get(`/api/v1/letters/${calmId}`, { user: minor }), 200, "the minor's letter page (not masked)");
  equal(
    [page.masked, page.pool, page.resonance?.canExpand, (page.replies as Json[]).map((r) => [r.id, r.fromCounselor])],
    [false, "COUNSELOR", false, [[counselReplyId, true]]],
    "unmasked, the letter page shows the same counselor reply and still offers no peer harmonic"
  );
  expectError(await post(`/api/v1/letters/${calmId}/expand`, { user: minor }), 409, "INELIGIBLE_LETTER", "a counselor-pool letter has no peer harmonic to expand");
  // APPROVED and NORMAL, a peer letter would now be in the pool: a counselor-pool letter never is.
  check(!(await poolIds(adult)).includes(calmId), "an APPROVED, NORMAL counselor-pool letter is still never in an adult's pool");
  expectError(await claim(adult, calmId), 409, "INELIGIBLE_LETTER", "an adult may not claim a counselor-pool letter");
  if (adultStream) {
    await sleep(1500);
    check(
      !adultStream.events.some((e) => e.event === "letter.available" && (e.data?.letterId === calmId || e.data?.letterId === crisisId)),
      "letter.available never announces a counselor-pool letter to peers"
    );
  }

  // The counselor's own user row is nobody: not listed, not counted.
  const usersRes = await get("/api/v1/admin/users?limit=200", { staff: ctx.admin });
  expectStatus(usersRes, 200, "ADMIN user list after the counselor replies");
  check(!usersRes.text.includes("Counselor "), "a counselor's own user row is never in the user list");
  const dashAnswered = await dashboard("dashboard after the counselor replies");
  if (ctx.spawned) {
    equal(dashAnswered.totalUsers, dashBefore.totalUsers, "the counselors' user rows are not counted as users");
    equal(dashAnswered.counselorQueue, dashBefore.counselorQueue, "every letter the minor wrote has been answered (the queue is back where it was)");
  }

  // Every console call is in the staff access log.
  if (ctx.counselorAccount) {
    const log = expectStatus(
      await get(`/api/v1/admin/access-log?staffId=${encodeURIComponent(ctx.counselorAccount.id)}&pageSize=100`, { staff: ctx.admin }),
      200,
      "the COUNSELOR's access log"
    );
    const rows = log.items as Json[];
    const logged = (task: string, outcome: string, target?: [string, string]): boolean =>
      rows.some((r) => r.task === task && r.outcome === outcome && (!target || (r.targetKind === target[0] && r.targetId === target[1])));
    check(logged("GET /api/v1/admin/counsel/letters", "ALLOWED"), "the queue reads are logged (ALLOWED)");
    check(logged("GET /api/v1/admin/counsel/letters/{id}", "ALLOWED", ["LETTER", calmId]), "opening the letter is logged with the letter (ALLOWED)");
    check(logged("GET /api/v1/admin/counsel/letters/{id}", "NOT_FOUND", ["LETTER", peerLetterId]), "the refused look at a peer letter is logged (NOT_FOUND)");
    check(logged("POST /api/v1/admin/counsel/replies", "ALLOWED", ["REPLY", counselReplyId]), "the reply is logged with its id (ALLOWED)");
    check(logged("POST /api/v1/admin/counsel/replies", "REJECTED"), "the refused second reply is logged (REJECTED)");
  }
  if (ctx.moderatorAccount) {
    const modLog = expectStatus(
      await get(`/api/v1/admin/access-log?staffId=${encodeURIComponent(ctx.moderatorAccount.id)}&pageSize=100`, { staff: ctx.admin }),
      200,
      "the MODERATOR's access log (counselor console)"
    );
    check(
      (modLog.items as Json[]).some((r) => r.task === "GET /api/v1/admin/counsel/letters" && r.outcome === "DENIED" && r.clientIp === modIp),
      "the MODERATOR's refused look at the counselor queue is logged as DENIED"
    );
  }

  // One origin record per confirmed letter and counselor reply.
  if (ctx.spawned && originsBefore !== null) {
    const after = originTotal(await originStats(ctx.spawned, "after the counselor pool"));
    equal(after - originsBefore, submissions - ownSubmissionsBefore, `one origin record per confirmed letter and counselor reply (${submissions - ownSubmissionsBefore})`);
  }

  counselorStream?.close();
  minorStream?.close();
  adultStream?.close();
  for (const id of [calmId, crisisId]) {
    const removed = await http("DELETE", `/api/v1/letters/${id}`, { user: minor });
    check(removed.status === 204, `the minor deletes letter ${id} (204)`, removed.status);
  }
}

/**
 * Step 7e: the privacy policy's company facts (P12) are live, bounded settings. An ADMIN publishes them
 * (stored trimmed), the public config states them (the region as an enum; a blank fact is left out, so the
 * policy says it is not published yet), a refused save changes nothing, the audit row says that the policy
 * changed but never what it says, and the factory notices make no zero-personal-data promise. A spawned
 * server also proves on a second, throwaway server that a left-over HZ_ORIGIN_PROBE_BIND (the UDP origin probe is
 * gone) neither stops a start nor brings `udpProbeEnabled` back.
 * Whatever facts the run found are put back at the end.
 */
async function verifyPrivacyPolicy(ctx: Context): Promise<void> {
  const asAdmin: ReqOptions = { staff: ctx.admin };
  const put = (body: Json): Promise<Res> => http("PUT", "/api/v1/admin/settings", { ...asAdmin, body });
  const settingNames: string[] = [...PRIVACY_FACTS.map((fact) => fact.setting), PRIVACY_REGION_SETTING];
  const factFields: string[] = [...PRIVACY_FACTS.map((fact) => fact.field), "aiProcessingRegion"];
  const publicPrivacy = async (label: string): Promise<{ text: string; json: Json }> => {
    const config = expectStatus(await get("/api/v1/config/public"), 200, label);
    return { text: JSON.stringify(config.privacy), json: config.privacy ?? {} };
  };
  const newestSettingsAudit = async (label: string): Promise<Json> => {
    const log = expectStatus(await get("/api/v1/admin/moderation-log?targetType=SYSTEM_SETTINGS&limit=1", asAdmin), 200, label);
    return (log.items as Json[])[0] ?? null;
  };

  const initial = expectStatus(await get("/api/v1/admin/settings", asAdmin), 200, "ADMIN reads the privacy policy facts");
  const original: Record<string, string> = Object.fromEntries(settingNames.map((name) => [name, String(initial.settings?.[name] ?? "")]));
  equal(
    PRIVACY_FACTS.map(({ setting }) => [setting, initial.bounds?.[setting]?.min, initial.bounds?.[setting]?.max]),
    PRIVACY_FACTS.map(({ setting, max }) => [setting, 0, max]),
    "settings bounds: every company fact may stay empty (operator and officer up to 100, contact and AI processor 200, country 80, date 10 characters)"
  );
  check(initial.bounds?.[PRIVACY_REGION_SETTING] === undefined, "the AI processing region is a choice (domestic or overseas), not a bounded text", initial.bounds?.[PRIVACY_REGION_SETTING]);
  equal(
    settingNames.map((name) => initial.factoryDefaults?.[name]),
    settingNames.map(() => ""),
    "factory defaults publish no company fact"
  );
  if (ctx.spawned) {
    equal(
      settingNames.map((name) => original[name]),
      settingNames.map(() => ""),
      "a fresh server publishes no company fact"
    );
  } else {
    const found = settingNames.filter((name) => original[name] !== "");
    info(`company facts published before the run: ${found.length > 0 ? found.join(", ") : "none"} (put back at the end)`);
  }

  // The honest framing of the factory notices: the aim is no readable personal data; the origin is recorded
  // only because the law requires it, sealed, and the server cannot open it.
  const notice = String(initial.factoryDefaults?.dataMinimizationNotice ?? "");
  const basis = String(initial.factoryDefaults?.legalBasis ?? "");
  check(![notice, basis].some((text) => /zero pii|collects zero/i.test(text)), "the factory notices make no zero-personal-data promise", { notice, basis });
  check(
    notice.includes("law requires") && notice.includes("sealed") && notice.includes("cannot open"),
    "the factory data minimization notice says the origin is recorded only because the law requires it, sealed, and unreadable to the server",
    notice
  );
  check(/court/i.test(basis) && basis.includes("18(2)3"), "the factory legal basis names the court-involved documents and the written emergency request", basis);
  if (ctx.spawned) {
    equal(
      [initial.settings?.legalBasis, initial.settings?.dataMinimizationNotice],
      [basis, notice],
      "the spawned server runs the factory notices"
    );
  }

  const published: Record<string, string> = {
    privacyOperatorName: "  46Hz verify operator  ",
    privacyOfficerName: " Verify protection officer ",
    privacyContact: " privacy-verify@46hz.example ",
    privacyAiProcessorName: " Verify AI processor (ai-verify@46hz.example) ",
    privacyAiProcessingRegion: "overseas",
    privacyAiProcessingCountry: " Verifyland ",
    privacyPolicyEffectiveDate: " 2026-12-01 "
  };
  const trimmed: Record<string, string> = Object.fromEntries(Object.entries(published).map(([name, value]) => [name, value.trim()]));
  let restored = false;
  try {
    const saved = expectStatus(await put(published), 200, "ADMIN publishes the privacy policy facts (with surrounding spaces)");
    equal(
      settingNames.map((name) => saved.settings?.[name]),
      settingNames.map((name) => trimmed[name]),
      "the facts are stored trimmed (the policy shows them verbatim)"
    );
    const live = await publicPrivacy("public config after publishing the facts");
    equal(
      [...PRIVACY_FACTS.map(({ field }) => live.json[field]), live.json.aiProcessingRegion],
      [...PRIVACY_FACTS.map(({ setting }) => trimmed[setting]), "OVERSEAS"],
      "the public config states every published fact trimmed, and the region as OVERSEAS"
    );
    const audit = await newestSettingsAudit("the settings audit trail after publishing");
    const reason = String(audit?.reason ?? "");
    check(reason.endsWith(", Privacy policy: updated)"), "the audit row says the privacy policy changed", reason);
    check(Object.values(trimmed).every((value) => !reason.includes(value)), "the audit row never records what the facts say", reason);
    equal(audit?.actorId ?? null, ctx.adminAccount?.id ?? null, "the audit row names the admin who published them");

    expectStatus(await put({ deliveryDelaySeconds: 0 }), 200, "ADMIN saves another setting and leaves the facts as they are");
    const quiet = await newestSettingsAudit("the settings audit trail after a save that leaves the facts alone");
    check(!String(quiet?.reason ?? "").includes("Privacy policy"), "a save that leaves the facts alone notes no policy change", quiet?.reason);

    const refusals: (readonly [Json, string, string])[] = [
      [{ privacyOperatorName: "o".repeat(101) }, "privacyOperatorName/length_0_100", "an operator name over 100 characters"],
      [{ privacyOfficerName: "p".repeat(101) }, "privacyOfficerName/length_0_100", "an officer name over 100 characters"],
      [{ privacyContact: "c".repeat(201) }, "privacyContact/length_0_200", "a privacy contact over 200 characters"],
      [{ privacyAiProcessorName: "a".repeat(201) }, "privacyAiProcessorName/length_0_200", "an AI processor over 200 characters"],
      [{ privacyAiProcessingCountry: "k".repeat(81) }, "privacyAiProcessingCountry/length_0_80", "a country over 80 characters"],
      [{ privacyAiProcessingRegion: "abroad" }, "privacyAiProcessingRegion/unsupported", "a region other than domestic or overseas"],
      [{ privacyPolicyEffectiveDate: "2026-02-30" }, "privacyPolicyEffectiveDate/pattern", "an effective date that is not a calendar date"],
      [{ privacyPolicyEffectiveDate: "2026/12/01" }, "privacyPolicyEffectiveDate/pattern", "an effective date not written YYYY-MM-DD"],
      [{ privacyPolicyEffectiveDate: "2026-12-01T00:00" }, "privacyPolicyEffectiveDate/length_0_10", "an effective date with a time"],
      [{ privacyOperatorName: 46 }, "privacyOperatorName/type", "an operator name that is not text"]
    ];
    for (const [body, code, label] of refusals) {
      const refused = await put(body);
      expectError(refused, 422, "VALIDATION_FAILED", `${label} is refused`);
      check(fieldCodes(refused).includes(code), `the refusal names ${code}`, fieldCodes(refused));
    }
    expectError(
      await put({ privacyOperatorName: "Changed by a refused save", privacyAiProcessingRegion: "abroad" }),
      422,
      "VALIDATION_FAILED",
      "a valid fact sent with an unknown region is refused as a whole"
    );
    const unchanged = await publicPrivacy("public config after the refused saves");
    equal(unchanged.text, live.text, "refused saves changed nothing the policy states");

    expectStatus(
      await put({ privacyAiProcessingRegion: "domestic", privacyAiProcessingCountry: "" }),
      200,
      "ADMIN states domestic AI processing and clears the country"
    );
    const domestic = await publicPrivacy("public config with domestic AI processing");
    equal(
      [domestic.json.aiProcessingRegion, "aiProcessingCountry" in domestic.json],
      ["DOMESTIC", false],
      "the public config states DOMESTIC and leaves the cleared country out (the policy shows no overseas-transfer section)"
    );

    expectStatus(await put(Object.fromEntries(settingNames.map((name) => [name, ""]))), 200, "ADMIN unpublishes every company fact");
    const cleared = await publicPrivacy("public config with no published company fact");
    equal(
      factFields.filter((field) => field in cleared.json),
      [],
      "an unpublished fact is left out of the public config (the policy says it is not published yet)"
    );
    check(
      PUBLIC_PRIVACY_PERIODS.every(([key]) => Number.isInteger(cleared.json[key])),
      "the periods stay stated with no company fact published"
    );
    const clearedAudit = await newestSettingsAudit("the settings audit trail after unpublishing");
    check(String(clearedAudit?.reason ?? "").endsWith(", Privacy policy: updated)"), "unpublishing is noted as a policy change too", clearedAudit?.reason);

    // The UDP origin probe is gone: a variable left in an environment file is ignored (`config check` calls it
    // unknown), the server starts, and the policy shows no probe paragraph.
    if (ctx.spawned) {
      let leftover: Spawned | null = null;
      try {
        leftover = await startServer(ctx.options, {
          dirPrefix: "46hz-verify-probe-",
          forceEmbedded: true,
          extraEnv: { HZ_ORIGIN_PROBE_BIND: "127.0.0.1:0", HZ_ORIGIN_PROBE_HOST: "localhost" }
        });
        const leftoverConfig = expectStatus(await get("/api/v1/config/public", { baseUrl: leftover.url }), 200, "a server with left-over probe variables: public config");
        check(
          !("udpProbeEnabled" in (leftoverConfig.privacy ?? {})),
          "a left-over HZ_ORIGIN_PROBE_BIND starts the server and states no UDP origin probe (udpProbeEnabled absent)"
        );
      } finally {
        if (leftover) await stopServer(leftover, ctx.options.keepTemp);
      }
    } else {
      info("left-over probe variables need a spawned server: skipped");
    }
  } finally {
    const restore = await put(original).catch(() => null);
    restored = restore?.status === 200;
    if (!restored) info("could not put back the privacy policy facts the run found");
  }
  check(restored, "the privacy policy facts the run found are put back");
}

/**
 * Step 2b: personal staff accounts end to end over HTTP, with software passkeys. The admin creates accounts
 * (one-time enrollment words that expire after the live `staffEnrollmentDays`); the holder types the words once
 * more to enroll a discoverable passkey with user verification, which signs them in, and the words are used up.
 * Every assertion refusal answers INVALID_CREDENTIALS; adding a passkey needs a session plus a fresh check of an
 * existing passkey in the same ceremony; a holder renames and removes passkeys, never the last one; an admin
 * lists and removes another account's passkeys and resets it (every passkey deleted, new words). Removing a
 * passkey, a reset, a role or status change end the account's sessions; adding one ends none. An admin cannot
 * change their own role or status, reset themselves or remove their own passkey on the staff screen. A spawned
 * server also proves the console bootstrap (`hz-server staff add`) and LAST_ADMIN. Words, keys and tokens stay in
 * variables: nothing here prints them.
 */
async function verifyStaffAccounts(ctx: Context): Promise<void> {
  const adminAccount = ctx.adminAccount as StaffAccountRef;
  const tag = randomBytes(3).toString("hex");
  const asAdmin = (): ReqOptions => ({ staff: ctx.admin });
  const ownAccount = (opts: ReqOptions): Promise<Res> => get("/api/v1/admin/account", opts);
  const ownPasskeys = (opts: ReqOptions): Promise<Res> => get("/api/v1/admin/account/passkeys", opts);
  const remove = (path: string, opts: ReqOptions): Promise<Res> => http("DELETE", path, opts);
  const putSettings = (body: Json): Promise<Res> => http("PUT", "/api/v1/admin/settings", { ...asAdmin(), body });
  const enrollOptions = (words: string, headers: Record<string, string> = NATIVE): Promise<Res> =>
    post("/api/v1/admin/enroll/options", { body: { passphrase: words }, ip: nextIp(), headers });
  const summaryOf = async (id: string, label: string): Promise<Json> =>
    (needStatus(await get("/api/v1/admin/staff", asAdmin()), 200, label).items as Json[]).find((a) => a.id === id);
  /** An RFC 3339 time within `slackMs` of `expectedMs`. */
  const near = (iso: unknown, expectedMs: number, slackMs = 120_000): boolean =>
    typeof iso === "string" && Math.abs(Date.parse(iso) - expectedMs) <= slackMs;
  /** Words and credential ids of this step: none may reach an event trail, a list or the server log. */
  const secrets: string[] = [];
  const carriesNone = (text: string): boolean => secrets.every((value) => value.length > 0 && !text.includes(value));

  // The list and who may read it.
  const listRes = await get("/api/v1/admin/staff", asAdmin());
  const list = expectStatus(listRes, 200, "ADMIN lists the staff accounts");
  const me = (list.items as Json[]).find((a) => a.id === adminAccount.id);
  check(me && me.role === "ADMIN" && me.status === "ACTIVE", "the signed-in admin is listed as an ACTIVE ADMIN");
  equal(
    keysOf(me),
    ["createdAt", "displayName", "enrollmentExpiresAt", "enrollmentPending", "id", "lastLoginAt", "loginId", "needsReset", "passkeys", "role", "status"],
    "an account in the list: role, status, passkey count and enrollment state (no authenticator or lock flag)"
  );
  check(
    Number.isInteger(me.passkeys) && me.passkeys >= 1 && me.enrollmentPending === false && me.needsReset === false,
    `the signed-in admin holds ${me.passkeys} passkey(s) and needs no reset`
  );
  equal([list.limits.loginId.min, list.limits.loginId.max], [3, 32], "form rules: login ids 3..32 characters");
  equal([list.limits.displayName.min, list.limits.displayName.max], [1, 40], "form rules: display names 1..40 characters");
  check(list.limits.password === undefined, "form rules carry no password limits");
  check(
    !/pbkdf2|enc:v1:|passphraseDigest|passphrase_digest|publicKeyCose|public_key_cose|credentialId|credential_id|webauthnUserHandle|signCount|totp/i.test(listRes.text),
    "the staff list carries no word digest, public key, credential id, user handle, counter or authenticator secret"
  );
  expectError(await get("/api/v1/admin/staff", { staff: ctx.moderator }), 403, "FORBIDDEN", "MODERATOR: staff accounts");
  expectError(
    await post("/api/v1/admin/staff", { staff: ctx.moderator, body: { loginId: `verify-x-${tag}`, displayName: "x", role: "MODERATOR" } }),
    403,
    "FORBIDDEN",
    "MODERATOR: create a staff account"
  );
  expectError(await get("/api/v1/admin/staff"), 401, "UNAUTHENTICATED", "no staff token: staff accounts");

  // The live rules: enrollment words last staffEnrollmentDays (1..30); an account holds at most staffPasskeysMax
  // passkeys (1..20). The per-account lockout is gone with the guessable credentials.
  const live = expectStatus(await get("/api/v1/admin/settings", asAdmin()), 200, "ADMIN settings (staff rules)").settings;
  const enrollmentDays = Number(live.staffEnrollmentDays);
  const passkeysMax = Number(live.staffPasskeysMax);
  check(Number.isInteger(enrollmentDays) && enrollmentDays >= 1 && enrollmentDays <= 30, `staffEnrollmentDays ${enrollmentDays} (1..30)`);
  check(Number.isInteger(passkeysMax) && passkeysMax >= 1 && passkeysMax <= 20, `staffPasskeysMax ${passkeysMax} (1..20)`);
  if (ctx.spawned) equal([enrollmentDays, passkeysMax], [7, 10], "factory rules: words last 7 days, at most 10 passkeys per account");
  check(!("staffLoginMaxFailures" in live) && !("staffLockMinutes" in live), "the per-account lockout settings are gone");
  const rpId = needStatus(await post("/api/v1/admin/login/options", { ip: nextIp() }), 200, "the relying party id").rpId;

  // ── Account A: enrolled with its words, signs in with its passkey, every refusal, a second (synced) passkey added
  //    with a fresh check, renamed and removed, the last one kept; then promoted and disabled.
  const loginA = `verify-pk-${tag}`;
  const createRes = await post("/api/v1/admin/staff", {
    ...asAdmin(),
    body: { loginId: loginA.toUpperCase(), displayName: "Verify moderator", role: "MODERATOR" }
  });
  const createdA = expectStatus(createRes, 201, "ADMIN creates a MODERATOR account");
  const idA: string = createdA.account.id;
  created.staff.push(idA);
  equal(createRes.headers.get("cache-control"), "no-store", "the issued enrollment words are Cache-Control: no-store");
  equal(
    [
      createdA.account.loginId,
      createdA.account.role,
      createdA.account.status,
      createdA.account.passkeys,
      createdA.account.enrollmentPending,
      createdA.account.needsReset
    ],
    [loginA, "MODERATOR", "ACTIVE", 0, true, false],
    "the login id is lowercased; the new account is ACTIVE and waits for its first passkey"
  );
  check(
    near(createdA.account.enrollmentExpiresAt, Date.parse(createdA.account.createdAt) + enrollmentDays * DAY_MS, 5_000),
    `the words expire ${enrollmentDays} day(s) after they were issued (staffEnrollmentDays)`,
    [createdA.account.createdAt, createdA.account.enrollmentExpiresAt]
  );
  const wordsA: string = createdA.passphrase ?? "";
  check(ENROLLMENT_WORDS.test(wordsA), "the new account receives three enrollment words once (not shown)");
  secrets.push(wordsA);
  expectError(
    await post("/api/v1/admin/staff", { ...asAdmin(), body: { loginId: loginA, displayName: "Twin", role: "MODERATOR" } }),
    409,
    "LOGIN_ID_TAKEN",
    "a taken login id"
  );
  const invalid = await post("/api/v1/admin/staff", { ...asAdmin(), body: { loginId: "-x", displayName: "x", role: "OWNER" } });
  expectError(invalid, 422, "VALIDATION_FAILED", "an invalid login id and role");
  check(
    fieldCodes(invalid).includes("loginId/pattern") && fieldCodes(invalid).includes("role/enum"),
    "the refusal names loginId/pattern and role/enum",
    fieldCodes(invalid)
  );

  // Enrollment refusals that touch no account.
  expectError(await enrollOptions(wrongWords(), WEB), 401, "INVALID_CREDENTIALS", "words no account holds (counted against no account)");
  const noWords = await post("/api/v1/admin/enroll/options", { body: {}, ip: nextIp(), headers: WEB });
  expectError(noWords, 422, "VALIDATION_FAILED", "enrollment options without words");
  check(fieldCodes(noWords).includes("passphrase/type"), "the refusal names passphrase/type", fieldCodes(noWords));

  // The creation options for the words as a person types them (case, hyphens and spaces do not matter).
  const [w1, w2, w3] = wordsA.split(" ");
  const typedA = `  ${w1.toUpperCase()}-${w2}   ${w3.toUpperCase()}  `;
  const ipA = nextIp();
  const creationRes = await post("/api/v1/admin/enroll/options", { body: { passphrase: typedA }, ip: ipA, headers: WEB });
  const creation = expectStatus(creationRes, 200, "enrollment options for the typed words (mixed case, hyphens, spaces)");
  equal(creationRes.headers.get("cache-control"), "no-store", "the creation options are Cache-Control: no-store");
  equal(creation.rp?.id, rpId, `rp.id is the relying party id of the sign-in (${rpId})`);
  check(typeof creation.rp?.name === "string" && creation.rp.name.length > 0, `rp.name is the brand name (${creation.rp?.name})`);
  check(
    /^[0-9a-f]{32}$/.test(fromBase64url(String(creation.user?.id ?? "")).toString("utf8")),
    "user.id is the account's random WebAuthn handle (32 hex characters, no personal data)"
  );
  equal([creation.user?.name, creation.user?.displayName], [loginA, "Verify moderator"], "user.name is the login id, user.displayName the display name");
  equal(
    (creation.pubKeyCredParams ?? []).map((p: Json) => [p.type, p.alg]),
    PASSKEY_ALGORITHMS.map((alg) => ["public-key", alg]),
    "ES256, EdDSA and RS256 are offered, in that order"
  );
  equal(
    creation.authenticatorSelection,
    { residentKey: "required", requireResidentKey: true, userVerification: "required" },
    "a discoverable passkey with user verification"
  );
  equal([creation.attestation, creation.excludeCredentials, creation.timeout], ["none", [], PASSKEY_TIMEOUT_MS], "attestation none, nothing to exclude yet, 5 minutes");

  // Registration refusals: neither malformed bodies nor failed ceremonies spend the challenge (only a verified
  // registration consumes it).
  const stray = SoftPasskey.es256();
  const longName = await post("/api/v1/admin/enroll", {
    body: { passphrase: typedA, credential: stray.register(creation, originOf()), nickname: "n".repeat(41) },
    ip: ipA,
    headers: WEB
  });
  expectError(longName, 422, "VALIDATION_FAILED", "a passkey nickname over 40 characters");
  check(fieldCodes(longName).includes("nickname/length_1_40"), "the refusal names nickname/length_1_40", fieldCodes(longName));
  expectError(
    await post("/api/v1/admin/enroll", {
      body: { passphrase: typedA, credential: stray.register(creation, "http://evil.example", { unchecked: true }) },
      ip: ipA,
      headers: WEB
    }),
    400,
    "PASSKEY_REFUSED",
    "a registration made on another origin"
  );
  const loginChallenge = needStatus(await post("/api/v1/admin/login/options", { ip: nextIp() }), 200, "a sign-in challenge").challenge;
  const enrollmentRefusals: [string, (passkey: SoftPasskey) => CeremonyOverrides | undefined][] = [
    ["a registration without user verification", (p) => ((p.userVerified = false), undefined)],
    ["a registration without user presence", (p) => ((p.userPresent = false), undefined)],
    ["a registration for another relying party id", () => ({ rpId: "evil.example" })],
    ["a registration with the client data of a sign-in (webauthn.get)", () => ({ type: "webauthn.get" })],
    ["a cross-origin registration", () => ({ crossOrigin: true })],
    ["a registration answering a sign-in challenge", () => ({ challenge: loginChallenge })]
  ];
  for (const [label, prepare] of enrollmentRefusals) {
    const passkey = SoftPasskey.es256();
    const { res } = await enrollPasskey(wordsA, passkey, { headers: WEB, overrides: prepare(passkey) });
    expectError(res, 400, "PASSKEY_REFUSED", label);
  }

  const secondOptions = needStatus(await enrollOptions(typedA, WEB), 200, "enrollment options asked again for the same account");
  equal(secondOptions.user?.id, creation.user?.id, "every enrollment of the account names the same user handle");

  // Since the refusals left `creation`'s challenge unspent, `passkeyA` can still finish enrollment with it.
  const passkeyA = SoftPasskey.es256();
  const enrollResA = await post("/api/v1/admin/enroll", {
    body: { passphrase: typedA, credential: passkeyA.register(creation, originOf()), nickname: "  Verify laptop " },
    ip: nextIp(),
    headers: WEB
  });
  const enrolledA = expectStatus(enrollResA, 200, "the typed words enroll a passkey on the web console after earlier refusals");
  secrets.push(passkeyA.id);
  equal([enrolledA.role, enrolledA.account?.id, enrolledA.account?.loginId], ["MODERATOR", idA, loginA], "the enrollment signs the new account in");
  check(enrolledA.staffToken == null, "the web console gets no staffToken in the body");
  const enrollCookie = setCookie(enrollResA, "46hz_admin");
  check(
    enrollCookie && /HttpOnly/i.test(enrollCookie) && /SameSite=Strict/i.test(enrollCookie),
    "the enrollment sets the HttpOnly, SameSite=Strict 46hz_admin cookie"
  );
  let webTokenA = cookieValue(enrollResA, "46hz_admin") ?? "";
  if (ctx.spawned) {
    // A development account keeps its words, so replaying a succeeded registration proves the challenge was spent.
    const devOpts = needStatus(await enrollOptions(DEV_MODERATOR.words), 200, "dev enrollment options for replay test");
    const devPasskey = SoftPasskey.es256();
    const devReplayCred = devPasskey.register(devOpts, originOf());
    const devFirst = expectStatus(
      await post("/api/v1/admin/enroll", { body: { passphrase: DEV_MODERATOR.words, credential: devReplayCred }, ip: nextIp(), headers: NATIVE }),
      200,
      "a development account enrolls with its reusable words"
    );
    secrets.push(devPasskey.id);
    expectError(
      await post("/api/v1/admin/enroll", { body: { passphrase: DEV_MODERATOR.words, credential: devReplayCred }, ip: nextIp(), headers: NATIVE }),
      400,
      "PASSKEY_REFUSED",
      "a registration answering an enrollment challenge that was already answered"
    );
    await post("/api/v1/admin/logout", { staff: devFirst.staffToken });
  }

  // The words enroll once.
  expectError(await enrollOptions(wordsA, WEB), 401, "INVALID_CREDENTIALS", "the words enrolled a passkey once: they are used up");
  const afterEnroll = await summaryOf(idA, "staff list after the enrollment");
  equal(
    [afterEnroll?.passkeys, afterEnroll?.enrollmentPending, afterEnroll?.enrollmentExpiresAt, afterEnroll?.needsReset],
    [1, false, null, false],
    "the list: one passkey, no words left, nothing pending"
  );
  check(typeof afterEnroll?.lastLoginAt === "string", "the enrollment counts as a sign-in (lastLoginAt)");
  const ownA = expectStatus(await ownAccount({ staffCookie: webTokenA }), 200, "GET /admin/account with the enrollment cookie");
  equal(
    keysOf(ownA),
    ["account", "createdAt", "lastLoginAt", "passkeys", "sessionExpiresAt", "status"],
    "my account: the account, status, passkey count and times (no authenticator state)"
  );
  equal([ownA.status, ownA.passkeys, ownA.account?.id], ["ACTIVE", 1, idA], "ACTIVE with one passkey");
  const keysARes = await ownPasskeys({ staffCookie: webTokenA });
  const keysA = expectStatus(keysARes, 200, "GET /admin/account/passkeys");
  equal((keysA.items as Json[]).map(keysOf), [PASSKEY_DTO_KEYS], "a passkey shows a name and dates only: no key, credential id, AAGUID or transports");
  const firstKey = keysA.items[0];
  equal([firstKey.nickname, firstKey.backedUp], ["Verify laptop", false], "the nickname is trimmed; a device-bound passkey is not backed up");
  equal(keysA.limits, { nickname: { min: 1, max: 40 }, max: passkeysMax }, `form rules: nicknames 1..40 characters, at most ${passkeysMax} passkeys`);
  check(carriesNone(keysARes.text), "the passkey list carries no credential id");

  // Sign-in with the passkey alone (a native client gets staffToken).
  const nativeA = signedIn("account A signs in with its passkey (native client)", await passkeyLogin(passkeyA), "MODERATOR", loginA);
  let nativeTokenA = nativeA.token;
  expectStatus(await ownAccount({ staffCookie: webTokenA }), 200, "the web session lives on beside the native one");

  // Every assertion refusal is the same INVALID_CREDENTIALS, and the passkey still works afterwards.
  const assertionRefusals: [string, CeremonyOptions][] = [
    ["an assertion made on another origin", { origin: "http://evil.example", overrides: { unchecked: true } }],
    ["an assertion for another relying party id", { overrides: { rpId: "evil.example" } }],
    ["an assertion with the client data of a registration (webauthn.create)", { overrides: { type: "webauthn.create" } }],
    ["a cross-origin assertion", { overrides: { crossOrigin: true } }],
    ["an assertion with a tampered signature", { mutate: tamperSignature }],
    ["an assertion naming another account's user handle", { overrides: { userHandle: foreignUserHandle() } }],
    ["an assertion answering a challenge the server never issued", { overrides: { challenge: base64url(randomBytes(57)) } }]
  ];
  for (const [label, opts] of assertionRefusals) {
    expectError(await passkeyLogin(passkeyA, opts), 401, "INVALID_CREDENTIALS", label);
  }
  passkeyA.userVerified = false;
  expectError(await passkeyLogin(passkeyA), 401, "INVALID_CREDENTIALS", "an assertion without user verification");
  passkeyA.userVerified = true;
  passkeyA.userPresent = false;
  expectError(await passkeyLogin(passkeyA), 401, "INVALID_CREDENTIALS", "an assertion without user presence");
  passkeyA.userPresent = true;
  const enrollChallenge = needStatus(await post("/api/v1/admin/account/passkeys/options", { staff: nativeTokenA }), 200, "an add-passkey challenge").creation.challenge;
  expectError(
    await passkeyLogin(passkeyA, { overrides: { challenge: enrollChallenge } }),
    401,
    "INVALID_CREDENTIALS",
    "an assertion answering the challenge of another ceremony (adding a passkey)"
  );
  // One assertion signs in once: its challenge is spent.
  const replayIp = nextIp();
  const replayOptions = needStatus(await post("/api/v1/admin/login/options", { ip: replayIp }), 200, "sign-in options for the replay");
  const replayed: AuthenticationResponseJSON = passkeyA.assert(replayOptions, originOf());
  const firstUse = expectStatus(await post("/api/v1/admin/login", { body: { credential: replayed }, ip: replayIp, headers: NATIVE }), 200, "an assertion signs in once");
  expectError(
    await post("/api/v1/admin/login", { body: { credential: replayed }, ip: replayIp, headers: NATIVE }),
    401,
    "INVALID_CREDENTIALS",
    "the same assertion a second time (its challenge was answered)"
  );
  await post("/api/v1/admin/logout", { staff: firstUse.staffToken });
  // A counter that does not strictly advance when nonzero (lower, equal, or 0 after nonzero — a cloned authenticator?)
  // is refused and logged; 0 -> 0 is a synced passkey (below).
  const counted = passkeyA.signCount;
  passkeyA.signCount = counted - 2;
  expectError(await passkeyLogin(passkeyA), 401, "INVALID_CREDENTIALS", "an assertion whose counter is lower than the last one");
  passkeyA.signCount = counted - 1;
  expectError(await passkeyLogin(passkeyA), 401, "INVALID_CREDENTIALS", "an assertion whose nonzero counter did not increase");
  const savedStep = passkeyA.counterStep;
  passkeyA.counterStep = 0;
  passkeyA.signCount = 0;
  expectError(await passkeyLogin(passkeyA), 401, "INVALID_CREDENTIALS", "an assertion reporting 0 after a nonzero counter");
  passkeyA.counterStep = savedStep;
  passkeyA.signCount = counted + 1;
  const again = expectStatus(await passkeyLogin(passkeyA), 200, "the passkey signs in again once its counter moves on");
  await post("/api/v1/admin/logout", { staff: again.staffToken });

  // Adding a passkey: a session alone is not enough, the same ceremony checks an existing passkey first.
  const addOptionsPath = "/api/v1/admin/account/passkeys/options";
  const addPath = "/api/v1/admin/account/passkeys";
  const asA = (): ReqOptions => ({ staffCookie: webTokenA, headers: WEB, ip: nextIp() });
  expectError(await post(addOptionsPath, { ip: nextIp() }), 401, "UNAUTHENTICATED", "adding a passkey needs a session");
  const addOptions = async (label: string): Promise<Json> => needStatus(await post(addOptionsPath, asA()), 200, label);
  const addRes = await post(addOptionsPath, asA());
  const add1 = expectStatus(addRes, 200, "options for adding a passkey");
  equal(addRes.headers.get("cache-control"), "no-store", "the add-passkey options are Cache-Control: no-store");
  equal(keysOf(add1), ["creation", "stepUp"], "two steps: a fresh check (stepUp), then the new passkey (creation)");
  check(add1.stepUp?.challenge === add1.creation?.challenge, "both steps answer one challenge (not shown)");
  equal(
    [add1.stepUp?.allowCredentials, add1.stepUp?.userVerification, add1.stepUp?.rpId],
    [[{ type: "public-key", id: passkeyA.id }], "required", rpId],
    "the fresh check allows the account's own passkeys only, with user verification"
  );
  equal(add1.creation?.excludeCredentials, [{ type: "public-key", id: passkeyA.id }], "the new passkey may not be one the account holds");
  equal(add1.creation?.user?.id, creation.user?.id, "the new passkey names the account's user handle");
  const emptyAdd = await post(addPath, { ...asA(), body: {} });
  expectError(emptyAdd, 422, "VALIDATION_FAILED", "adding a passkey with an empty body");
  check(
    fieldCodes(emptyAdd).includes("stepUp/type") && fieldCodes(emptyAdd).includes("credential/type"),
    "the refusal names stepUp/type and credential/type",
    fieldCodes(emptyAdd)
  );
  const passkeyB = SoftPasskey.ed25519().synced();
  const noStepUp = await post(addPath, { ...asA(), body: { credential: passkeyB.register(add1.creation, originOf()) } });
  expectError(noStepUp, 422, "VALIDATION_FAILED", "a new passkey without the fresh check");
  check(fieldCodes(noStepUp).includes("stepUp/type"), "the refusal names stepUp/type", fieldCodes(noStepUp));
  const addBody = (opts: Json, checker: SoftPasskey, created: SoftPasskey, checkOverrides?: CeremonyOverrides, createOverrides?: CeremonyOverrides): Json => ({
    stepUp: checker.assert(opts.stepUp, originOf(), checkOverrides),
    credential: created.register(opts.creation, originOf(), createOverrides) as RegistrationResponseJSON
  });
  expectError(
    await post(addPath, { ...asA(), body: addBody(add1, SoftPasskey.es256(), passkeyB, { unchecked: true }) }),
    400,
    "PASSKEY_REFUSED",
    "a fresh check by a passkey no account holds"
  );
  if (ctx.moderatorPasskey) {
    expectError(
      await post(addPath, { ...asA(), body: addBody(await addOptions("add options"), ctx.moderatorPasskey, passkeyB, { unchecked: true }) }),
      400,
      "PASSKEY_REFUSED",
      "a fresh check by another account's passkey"
    );
  }
  passkeyA.userVerified = false;
  const unverified = addBody(await addOptions("add options"), passkeyA, passkeyB);
  passkeyA.userVerified = true;
  expectError(await post(addPath, { ...asA(), body: unverified }), 400, "PASSKEY_REFUSED", "a fresh check without user verification");
  expectError(
    await post(addPath, { ...asA(), body: addBody(await addOptions("add options"), passkeyA, passkeyA, undefined, { unchecked: true }) }),
    409,
    "CONFLICT",
    "registering a passkey the account already holds"
  );
  // The limit is live: with staffPasskeysMax 1 the account cannot start adding a second one.
  let limitRestored = false;
  try {
    expectStatus(await putSettings({ staffPasskeysMax: 1 }), 200, "ADMIN lowers staffPasskeysMax to 1");
    expectError(await post(addOptionsPath, asA()), 409, "PASSKEY_LIMIT_REACHED", "an account at staffPasskeysMax cannot add another passkey");
  } finally {
    limitRestored = (await putSettings({ staffPasskeysMax: passkeysMax }).catch(() => null))?.status === 200;
  }
  check(limitRestored, `staffPasskeysMax is back at ${passkeysMax}`);
  const add2 = await addOptions("add options");
  const added = addBody(add2, passkeyA, passkeyB);
  added.nickname = "Verify phone";
  const addedRes = await post(addPath, { ...asA(), body: added });
  const addedKey = expectStatus(addedRes, 201, "a synced EdDSA passkey is added after a fresh check with the first one");
  secrets.push(passkeyB.id);
  equal(keysOf(addedKey), PASSKEY_DTO_KEYS, "the new passkey: a name and dates only");
  equal([addedKey.nickname, addedKey.backedUp], ["Verify phone", true], "a synced passkey is shown as backed up");
  expectError(await post(addPath, { ...asA(), body: added }), 400, "PASSKEY_REFUSED", "the same add request again (its challenge was answered)");
  expectStatus(await ownAccount({ staffCookie: webTokenA }), 200, "adding a passkey ends no session (web)");
  expectStatus(await ownAccount({ staff: nativeTokenA }), 200, "adding a passkey ends no session (native)");
  for (const n of [1, 2]) {
    const synced = expectStatus(await passkeyLogin(passkeyB), 200, `the synced passkey signs in (${n}/2: its counter stays 0)`);
    await post("/api/v1/admin/logout", { staff: synced.staffToken });
  }

  // Renaming: 1..40 characters without control characters, trimmed; only the holder's own passkeys.
  const keyPath = `/api/v1/admin/account/passkeys/${addedKey.id}`;
  const renameRefusals: [Json, string][] = [
    [{}, "nickname/type"],
    [{ nickname: "   " }, "nickname/length_1_40"],
    [{ nickname: "x".repeat(41) }, "nickname/length_1_40"],
    [{ nickname: `bad${String.fromCharCode(7)}name` }, "nickname/control_chars"]
  ];
  for (const [body, field] of renameRefusals) {
    const res = await patch(keyPath, { staffCookie: webTokenA, headers: WEB, body });
    expectError(res, 422, "VALIDATION_FAILED", `renaming a passkey: ${field}`);
    check(fieldCodes(res).includes(field), `the refusal names ${field}`, fieldCodes(res));
  }
  expectError(
    await patch(`/api/v1/admin/account/passkeys/verify-missing-${tag}`, { staffCookie: webTokenA, headers: WEB, body: { nickname: "x" } }),
    404,
    "NOT_FOUND",
    "renaming a passkey that does not exist"
  );
  if (ctx.moderatorAccount) {
    const modKeys = needStatus(await get(`/api/v1/admin/staff/${ctx.moderatorAccount.id}/passkeys`, asAdmin()), 200, "the MODERATOR's passkeys");
    expectError(
      await patch(`/api/v1/admin/account/passkeys/${modKeys.items[0].id}`, { staffCookie: webTokenA, headers: WEB, body: { nickname: "Mine now" } }),
      404,
      "NOT_FOUND",
      "renaming another account's passkey (not one of the caller's)"
    );
  }
  const renamed = expectStatus(await patch(keyPath, { staffCookie: webTokenA, headers: WEB, body: { nickname: " Verify tablet " } }), 200, "the holder renames a passkey");
  equal(renamed.nickname, "Verify tablet", "the new nickname, trimmed");

  // Removing: the holder's other sessions end and the caller gets a fresh token with the same expiry; never the last.
  const removedRes = await remove(keyPath, { staff: nativeTokenA, headers: NATIVE });
  const removed = expectStatus(removedRes, 200, "the holder removes the synced passkey (native client)");
  const freshTokenA: string = removed.staffToken ?? "";
  check(freshTokenA.length > 0 && freshTokenA !== nativeTokenA, "the removal re-issues the caller's token (not shown)");
  // A token carries whole seconds: the re-issued one ends in the second the replaced one would have.
  equal(
    Math.floor(Date.parse(removed.expiresAt) / 1000),
    Math.floor(Date.parse(nativeA.res.json.expiresAt) / 1000),
    "the re-issued token ends when the one it replaces would have"
  );
  expectError(await ownAccount({ staff: nativeTokenA }), 401, "UNAUTHENTICATED", "the token from before the removal is dead");
  expectError(await ownAccount({ staffCookie: webTokenA }), 401, "UNAUTHENTICATED", "removing a passkey ends the account's other sessions");
  nativeTokenA = freshTokenA;
  expectStatus(await ownAccount({ staff: nativeTokenA }), 200, "the re-issued token works");
  expectError(await passkeyLogin(passkeyB), 401, "INVALID_CREDENTIALS", "the removed passkey signs no one in");
  expectError(await remove(keyPath, { staff: nativeTokenA }), 404, "NOT_FOUND", "removing it a second time");
  expectError(
    await remove(`/api/v1/admin/account/passkeys/${firstKey.id}`, { staff: nativeTokenA }),
    409,
    "LAST_PASSKEY",
    "the holder cannot remove their last passkey (an admin resets the account instead)"
  );

  // A role change and a disable end every session of the account; the trail names the acting admin.
  webTokenA = cookieValue(await passkeyLogin(passkeyA, { headers: WEB }), "46hz_admin") ?? "";
  check(webTokenA.length > 0, "account A signs in on the web console again (cookie only)");
  const promoted = expectStatus(
    await patch(`/api/v1/admin/staff/${idA}`, { ...asAdmin(), body: { role: "ADMIN" } }),
    200,
    "ADMIN promotes the account to ADMIN"
  );
  equal(promoted.role, "ADMIN", "role ADMIN");
  expectError(await ownAccount({ staff: nativeTokenA }), 401, "UNAUTHENTICATED", "a role change ends the account's native session");
  expectError(await ownAccount({ staffCookie: webTokenA }), 401, "UNAUTHENTICATED", "a role change ends the account's web session");
  const disabledA = expectStatus(
    await patch(`/api/v1/admin/staff/${idA}`, { ...asAdmin(), body: { status: "DISABLED" } }),
    200,
    "ADMIN disables the account"
  );
  equal(disabledA.status, "DISABLED", "status DISABLED");
  expectError(await passkeyLogin(passkeyA), 401, "INVALID_CREDENTIALS", "a disabled account's passkey signs no one in");
  expectError(
    await patch(`/api/v1/admin/staff/${idA}`, { ...asAdmin(), body: { status: "SETUP" } }),
    422,
    "VALIDATION_FAILED",
    "SETUP is not a valid staff status"
  );
  expectError(
    await patch(`/api/v1/admin/staff/verify-missing-${tag}`, { ...asAdmin(), body: { displayName: "Nobody" } }),
    404,
    "NOT_FOUND",
    "an unknown account id"
  );
  const eventsARes = await get(`/api/v1/admin/staff/${idA}/events`, asAdmin());
  const eventsA = expectStatus(eventsARes, 200, "the account's event trail");
  const actionsA: string[] = eventsA.items.map((e: Json) => e.action);
  for (const action of ["CREATED", "ENROLLED", "PASSKEY_ADDED", "PASSKEY_RENAMED", "PASSKEY_REMOVED", "ROLE_CHANGED", "DISABLED"]) {
    check(actionsA.includes(action), `event ${action}`, actionsA);
  }
  equal(actionsA[0], "DISABLED", "events are newest first");
  const eventA = (action: string): Json => eventsA.items.find((e: Json) => e.action === action);
  equal([eventA("ENROLLED")?.actorId, eventA("ENROLLED")?.detail], [idA, "Verify laptop"], "ENROLLED names the holder and the passkey's nickname");
  equal([eventA("PASSKEY_ADDED")?.actorId, eventA("PASSKEY_ADDED")?.detail], [idA, "Verify phone"], "PASSKEY_ADDED names the holder and the new nickname");
  equal(eventA("PASSKEY_RENAMED")?.detail, "Verify phone->Verify tablet", "PASSKEY_RENAMED says old->new");
  equal([eventA("PASSKEY_REMOVED")?.actorId, eventA("PASSKEY_REMOVED")?.detail], [idA, "Verify tablet"], "PASSKEY_REMOVED names who removed which passkey");
  equal(
    [eventA("ROLE_CHANGED")?.actorId, eventA("ROLE_CHANGED")?.actorName, eventA("ROLE_CHANGED")?.detail],
    [adminAccount.id, adminAccount.displayName, "MODERATOR->ADMIN"],
    "the role change names the acting admin and MODERATOR->ADMIN"
  );
  check(
    !actionsA.some((action) => ["TOTP_ENABLED", "TOTP_DISABLED", "PASSPHRASE_CHANGED", "LOCKED"].includes(action)),
    "no authenticator, word change or lock event is written any more"
  );
  check(!/\b198\.1[89]\.\d+\.\d+\b/.test(eventsARes.text), "the event trail carries no client address");
  check(carriesNone(eventsARes.text), "the event trail carries no enrollment words or credential id");

  // ── Account B: an admin lists and removes its passkey (even the last), resets it (every passkey deleted, new words
  //    that follow the live staffEnrollmentDays), and a reset of a disabled account enrolls nothing.
  const loginB = `verify-reset-${tag}`;
  const createdB = expectStatus(
    await post("/api/v1/admin/staff", { ...asAdmin(), body: { loginId: loginB, displayName: "Verify reset", role: "MODERATOR" } }),
    201,
    "ADMIN creates a throwaway account for removals and resets"
  );
  const idB: string = createdB.account.id;
  created.staff.push(idB);
  const wordsB: string = createdB.passphrase ?? "";
  check(ENROLLMENT_WORDS.test(wordsB), "account B receives three enrollment words once (not shown)");
  secrets.push(wordsB);
  const passkeyB1 = SoftPasskey.es256();
  const enrollB = await enrollPasskey(wordsB, passkeyB1);
  const tokenB = signedIn("account B enrolls a passkey (native client, no nickname)", enrollB.res, "MODERATOR", loginB).token;
  secrets.push(passkeyB1.id);
  const keysBRes = await get(`/api/v1/admin/staff/${idB}/passkeys`, asAdmin());
  const keysB = expectStatus(keysBRes, 200, "ADMIN lists account B's passkeys");
  equal((keysB.items as Json[]).map(keysOf), [PASSKEY_DTO_KEYS], "another account's passkeys: names and dates only");
  equal(keysB.limits?.max, passkeysMax, "with the same form rules");
  const locales = readLocales();
  const defaultNames = LOCALES.map((id) => String(locales.get(id)?.["admin.passkeyDefaultNickname"] ?? "").replace("{number}", "1"));
  check(defaultNames.includes(keysB.items[0].nickname), `a passkey enrolled without a name is numbered in the request's language (${keysB.items[0].nickname})`);
  check(carriesNone(keysBRes.text), "the admin's passkey list carries no credential id");
  expectError(await get(`/api/v1/admin/staff/${idB}/passkeys`, { staff: ctx.moderator }), 403, "FORBIDDEN", "MODERATOR: another account's passkeys");
  expectError(await get(`/api/v1/admin/staff/verify-missing-${tag}/passkeys`, asAdmin()), 404, "NOT_FOUND", "the passkeys of an unknown account");
  expectError(await remove(`/api/v1/admin/staff/${idB}/passkeys/verify-missing-${tag}`, asAdmin()), 404, "NOT_FOUND", "removing a passkey the account does not hold");
  expectError(
    await remove(`/api/v1/admin/staff/${idB}/passkeys/${keysB.items[0].id}`, { staff: ctx.moderator }),
    403,
    "FORBIDDEN",
    "MODERATOR: removing another account's passkey"
  );
  const removedB = expectStatus(await remove(`/api/v1/admin/staff/${idB}/passkeys/${keysB.items[0].id}`, asAdmin()), 200, "ADMIN removes account B's last passkey");
  equal(
    [removedB.id, removedB.status, removedB.passkeys, removedB.enrollmentPending, removedB.needsReset],
    [idB, "ACTIVE", 0, true, true],
    "B holds no passkey and no words that work: it needs a reset"
  );
  expectError(await ownAccount({ staff: tokenB }), 401, "UNAUTHENTICATED", "removing B's passkey ends B's sessions");
  expectError(await passkeyLogin(passkeyB1), 401, "INVALID_CREDENTIALS", "the removed passkey signs no one in");
  expectError(await enrollOptions(wordsB), 401, "INVALID_CREDENTIALS", "B's used-up words cannot enroll again");

  const resetRes = await post(`/api/v1/admin/staff/${idB}/reset`, asAdmin());
  const resetB = expectStatus(resetRes, 200, "ADMIN resets account B");
  equal(resetRes.headers.get("cache-control"), "no-store", "the reset enrollment words are Cache-Control: no-store");
  equal(
    [resetB.account?.status, resetB.account?.passkeys, resetB.account?.enrollmentPending, resetB.account?.needsReset],
    ["ACTIVE", 0, true, false],
    "a reset issues new words: B may enroll again"
  );
  check(near(resetB.account?.enrollmentExpiresAt, Date.now() + enrollmentDays * DAY_MS), `the new words expire in ${enrollmentDays} day(s)`);
  const wordsB2: string = resetB.passphrase ?? "";
  check(ENROLLMENT_WORDS.test(wordsB2) && wordsB2 !== wordsB, "new enrollment words issued once (not shown)");
  secrets.push(wordsB2);
  const passkeyB2 = SoftPasskey.ed25519();
  const enrollB2 = await enrollPasskey(wordsB2, passkeyB2, { nickname: "Verify key" });
  const tokenB2 = signedIn("account B enrolls again with the reset words (EdDSA)", enrollB2.res, "MODERATOR", loginB).token;
  secrets.push(passkeyB2.id);
  equal(enrollB2.options.json?.user?.id, enrollB.options.json?.user?.id, "a reset keeps the user handle (a new passkey replaces the old one on a device)");
  const b2 = expectStatus(await passkeyLogin(passkeyB2), 200, "the EdDSA passkey signs in");
  await post("/api/v1/admin/logout", { staff: b2.staffToken });

  // The words' lifetime is live: a reset under staffEnrollmentDays 1 issues words that last one day.
  let wordsB3 = "";
  let daysRestored = false;
  try {
    expectStatus(await putSettings({ staffEnrollmentDays: 1 }), 200, "ADMIN shortens staffEnrollmentDays to 1");
    const reset2 = expectStatus(await post(`/api/v1/admin/staff/${idB}/reset`, asAdmin()), 200, "ADMIN resets account B while it holds a passkey");
    check(near(reset2.account?.enrollmentExpiresAt, Date.now() + DAY_MS), "words issued now expire in 1 day (the live setting)");
    equal(reset2.account?.passkeys, 0, "the reset deleted every passkey of the account");
    wordsB3 = reset2.passphrase ?? "";
    secrets.push(wordsB3);
  } finally {
    daysRestored = (await putSettings({ staffEnrollmentDays: enrollmentDays }).catch(() => null))?.status === 200;
  }
  check(daysRestored, `staffEnrollmentDays is back at ${enrollmentDays}`);
  expectError(await ownAccount({ staff: tokenB2 }), 401, "UNAUTHENTICATED", "a reset ends the account's sessions");
  expectError(await passkeyLogin(passkeyB2), 401, "INVALID_CREDENTIALS", "a passkey deleted by a reset signs no one in");
  expectError(await enrollOptions(wordsB2), 401, "INVALID_CREDENTIALS", "earlier words are gone after a reset");
  expectStatus(await enrollOptions(wordsB3), 200, "the newest words open an enrollment");

  expectStatus(await patch(`/api/v1/admin/staff/${idB}`, { ...asAdmin(), body: { status: "DISABLED" } }), 200, "ADMIN disables account B");
  const disabledReset = expectStatus(await post(`/api/v1/admin/staff/${idB}/reset`, asAdmin()), 200, "resetting a disabled account");
  equal(disabledReset.account?.status, "DISABLED", "a reset keeps DISABLED status");
  secrets.push(disabledReset.passphrase ?? "");
  expectError(await enrollOptions(disabledReset.passphrase ?? ""), 401, "INVALID_CREDENTIALS", "the words of a disabled account enroll nothing until it is enabled");
  const eventsBRes = await get(`/api/v1/admin/staff/${idB}/events`, asAdmin());
  const eventsB = expectStatus(eventsBRes, 200, "account B's event trail");
  const eventB = (action: string): Json => eventsB.items.find((e: Json) => e.action === action);
  for (const action of ["CREATED", "ENROLLED", "PASSKEY_REMOVED", "RESET", "DISABLED"]) {
    check(eventB(action), `event ${action}`, eventsB.items.map((e: Json) => e.action));
  }
  equal([eventB("PASSKEY_REMOVED")?.actorId, eventB("PASSKEY_REMOVED")?.actorName], [adminAccount.id, adminAccount.displayName], "PASSKEY_REMOVED names the acting admin");
  equal([eventB("RESET")?.actorId, eventB("RESET")?.actorName], [adminAccount.id, adminAccount.displayName], "RESET names the acting admin");
  check(carriesNone(eventsBRes.text), "the event trail carries no enrollment words or credential id");

  // ── Account D: a COUNSELOR made on the console enrolls like any account and reaches its own account and the
  //    counselor console only; a role change away from COUNSELOR ends its sessions and closes the console.
  const loginD = `verify-counsel-${tag}`;
  const createdDRes = await post("/api/v1/admin/staff", { ...asAdmin(), body: { loginId: loginD, displayName: "Verify counselor", role: "COUNSELOR" } });
  const createdD = expectStatus(createdDRes, 201, "ADMIN creates a COUNSELOR account");
  const idD: string = createdD.account.id;
  created.staff.push(idD);
  equal(
    [createdD.account.role, createdD.account.status, createdD.account.passkeys, createdD.account.enrollmentPending],
    ["COUNSELOR", "ACTIVE", 0, true],
    "the new COUNSELOR account is ACTIVE and waits for its first passkey"
  );
  const wordsD: string = createdD.passphrase ?? "";
  check(ENROLLMENT_WORDS.test(wordsD), "the COUNSELOR receives three enrollment words once (not shown)");
  secrets.push(wordsD);
  equal((await summaryOf(idD, "the staff list with the COUNSELOR"))?.role, "COUNSELOR", "the staff list shows the COUNSELOR role");
  const passkeyD = SoftPasskey.es256();
  const enrollD = await enrollPasskey(wordsD, passkeyD, { headers: WEB });
  const enrolledD = expectStatus(enrollD.res, 200, "the COUNSELOR enrolls a passkey (web console)");
  equal(
    [enrolledD.role, enrolledD.account?.id, enrolledD.capabilities?.canCounsel, enrolledD.capabilities?.canModerateContent],
    ["COUNSELOR", idD, true, false],
    "the enrollment signs the COUNSELOR in: it may counsel, never moderate"
  );
  secrets.push(passkeyD.id);
  const tokenD = signedIn("account D signs in with its passkey (native client)", await passkeyLogin(passkeyD), "COUNSELOR", loginD).token;
  expectStatus(await get("/api/v1/admin/counsel/letters", { staff: tokenD }), 200, "the new COUNSELOR reads the counselor queue");
  expectError(await get("/api/v1/admin/letters", { staff: tokenD }), 403, "FORBIDDEN", "the new COUNSELOR: the moderation queue");
  expectError(await get("/api/v1/admin/staff", { staff: tokenD }), 403, "FORBIDDEN", "the new COUNSELOR: staff accounts");
  const movedD = expectStatus(
    await patch(`/api/v1/admin/staff/${idD}`, { ...asAdmin(), body: { role: "MODERATOR" } }),
    200,
    "ADMIN changes the COUNSELOR to a MODERATOR"
  );
  equal(movedD.role, "MODERATOR", "role MODERATOR");
  expectError(await ownAccount({ staff: tokenD }), 401, "UNAUTHENTICATED", "a role change ends the COUNSELOR's session");
  const asModeratorD = signedIn("account D signs in again (now a MODERATOR)", await passkeyLogin(passkeyD), "MODERATOR", loginD).token;
  expectError(await get("/api/v1/admin/counsel/letters", { staff: asModeratorD }), 403, "FORBIDDEN", "as a MODERATOR, account D no longer reaches the counselor console");
  expectStatus(await patch(`/api/v1/admin/staff/${idD}`, { ...asAdmin(), body: { status: "DISABLED" } }), 200, "ADMIN disables account D");
  const eventsDRes = await get(`/api/v1/admin/staff/${idD}/events`, asAdmin());
  const eventsD = expectStatus(eventsDRes, 200, "account D's event trail");
  equal(
    (eventsD.items as Json[]).find((e) => e.action === "ROLE_CHANGED")?.detail,
    "COUNSELOR->MODERATOR",
    "the role change says COUNSELOR->MODERATOR"
  );
  check(carriesNone(eventsDRes.text), "the event trail carries no enrollment words or credential id");

  // An admin cannot change their own role or status, reset themselves or remove their own passkey here (their
  // passkeys are managed in My account).
  const self = `/api/v1/admin/staff/${adminAccount.id}`;
  expectError(await patch(self, { ...asAdmin(), body: { status: "DISABLED" } }), 409, "SELF_CHANGE_REFUSED", "an admin cannot disable their own account");
  expectError(await patch(self, { ...asAdmin(), body: { role: "MODERATOR" } }), 409, "SELF_CHANGE_REFUSED", "an admin cannot demote themselves");
  expectError(await post(`${self}/reset`, asAdmin()), 409, "SELF_CHANGE_REFUSED", "an admin cannot reset their own account");
  const mine = needStatus(await ownPasskeys(asAdmin()), 200, "the admin's own passkeys");
  expectError(
    await remove(`${self}/passkeys/${mine.items[0].id}`, asAdmin()),
    409,
    "SELF_CHANGE_REFUSED",
    "an admin removes their own passkeys in My account, not on the staff screen"
  );
  const still = expectStatus(await get("/api/v1/admin/session", asAdmin()), 200, "admin session after the refusals");
  equal(still.role, "ADMIN", "the refused changes left the admin signed in");

  if (ctx.spawned) {
    const serverLog = readFileSync(ctx.spawned.logPath, "utf8");
    check(serverLog.includes("a passkey's signature counter did not advance"), "the server log records the counter that did not advance (warn)");
    check(carriesNone(serverLog), "the server log carries no enrollment words and no credential id");
    await verifyConsoleAndLastAdmin(ctx, ctx.spawned, tag);
  } else {
    info("the console bootstrap (hz-server staff add) and LAST_ADMIN need a spawned server: skipped");
  }
}

/** One account as `hz-server staff list --json` prints it (Hz46.Mgr reads this). */
async function staffJson(server: Spawned, loginId: string, label: string): Promise<{ account: Json; stdout: string }> {
  const run = await runStaffCli(server, ["list", "--json"]);
  check(run.code === 0, `${label}: hz-server staff list --json (exit 0)`, run.stderr.trim() || run.code);
  let accounts: Json[] = [];
  try {
    accounts = JSON.parse(run.stdout).accounts ?? [];
  } catch {
    throw new CheckError(`${label}: staff list --json printed no JSON object`);
  }
  return { account: accounts.find((a) => a.loginId === loginId), stdout: run.stdout };
}

/**
 * The first-admin bootstrap from the server console and the last-ACTIVE-ADMIN guard (spawned server only: it may
 * disable the configured admin for a moment, and it runs `hz-server staff` against the server's database).
 */
async function verifyConsoleAndLastAdmin(ctx: Context, server: Spawned, tag: string): Promise<void> {
  const adminId = (ctx.adminAccount as StaffAccountRef).id;
  const cliLogin = `verify-cli-${tag}`;
  const added = await runStaffCli(server, ["add", cliLogin, "--role", "admin", "--name", "Verify console admin"]);
  check(added.code === 0, "hz-server staff add creates an ADMIN account from the server console", added.stderr.trim());
  const wordsLine = added.stdout.split(/\r?\n/).find((line) => line.startsWith(`enrollment words for ${cliLogin} (ADMIN): `)) ?? "";
  const wordsC = wordsLine.split("): ")[1]?.trim() ?? "";
  check(ENROLLMENT_WORDS.test(wordsC), "staff add prints the one-time enrollment words once (not shown here)");
  check(!added.stderr.includes(wordsC), "staff add never prints enrollment words to stderr");
  check(
    added.stdout.includes("/admin") && /passkey/.test(added.stdout) && /until \d{4}-\d{2}-\d{2}/.test(added.stdout),
    "staff add says what the words are for: one passkey at /admin, until a date"
  );
  const waiting = await staffJson(server, cliLogin, "before the enrollment");
  equal(keysOf(waiting.account), STAFF_JSON_KEYS, "staff list --json: passkeys and enrollment state (no authenticator, lock or words flag)");
  equal(
    [waiting.account?.role, waiting.account?.status, waiting.account?.passkeys, waiting.account?.enrollmentPending, waiting.account?.devSeeded],
    ["ADMIN", "ACTIVE", 0, true, false],
    "the console account waits for its first passkey"
  );
  check(Date.parse(String(waiting.account?.enrollmentExpiresAt)) > Date.now(), "its words still work (enrollmentExpiresAt in the future): the manager counts it as an admin who can sign in");
  check(!waiting.stdout.includes(wordsC), "staff list --json never prints the words");
  const pendingTable = await runStaffCli(server, ["list"]);
  const pendingRow = pendingTable.stdout.split(/\r?\n/).find((line) => line.trim().split(/\s+/)[0] === cliLogin) ?? "";
  check(
    pendingTable.code === 0 && /until \d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z\b/.test(pendingRow),
    "hz-server staff list prints pending enrollment deadline as `until <RFC 3339>`",
    pendingTable.stderr.trim() || pendingRow
  );
  const passkeyC = await enrollWithWords("console ADMIN", wordsC, "ADMIN", { expectedLoginId: cliLogin });
  const loginC = await signIn("console ADMIN", passkeyC, "ADMIN", cliLogin);
  const idC = loginC.account.id;
  const tokenC = loginC.token;
  created.staff.push(idC);
  const enrolledC = await staffJson(server, cliLogin, "after the enrollment");
  equal(
    [enrolledC.account?.passkeys, enrolledC.account?.enrollmentPending, enrolledC.account?.enrollmentExpiresAt],
    [1, false, null],
    "staff list --json: one passkey, the words used up"
  );
  const eventsC = expectStatus(await get(`/api/v1/admin/staff/${idC}/events`, { staff: ctx.admin }), 200, "the console account's event trail");
  const createdEvent = eventsC.items.find((e: Json) => e.action === "CREATED");
  check(createdEvent && createdEvent.actorId === null, "the console's CREATED event names no acting account", createdEvent);
  const listed = await runStaffCli(server, ["list"]);
  const header = listed.stdout.split(/\r?\n/).find((line) => line.startsWith("login id")) ?? "";
  check(
    listed.code === 0 &&
      listed.stdout.includes(cliLogin) &&
      !listed.stdout.includes(wordsC) &&
      !/pbkdf2|enc:v1:/.test(listed.stdout) &&
      /\bpasskeys\b/.test(header) &&
      /\benrollment words\b/.test(header) &&
      !/\botp\b|\blocked\b/.test(header),
    "hz-server staff list shows passkeys and enrollment words per account and no secret",
    listed.stderr.trim() || header
  );

  // `staff add --role counselor`: a COUNSELOR made from the console waits for its first passkey like any account.
  const cliCounselor = `verify-cli-counsel-${tag}`;
  const addedCounselor = await runStaffCli(server, ["add", cliCounselor, "--role", "counselor", "--name", "Verify console counselor"]);
  check(
    addedCounselor.code === 0 && addedCounselor.stdout.split(/\r?\n/).some((line) => line.startsWith(`enrollment words for ${cliCounselor} (COUNSELOR): `)),
    "hz-server staff add --role counselor creates a COUNSELOR account and prints its words once (not shown here)",
    addedCounselor.stderr.trim() || addedCounselor.code
  );
  const consoleCounselor = await staffJson(server, cliCounselor, "the console COUNSELOR");
  equal(
    [consoleCounselor.account?.role, consoleCounselor.account?.status, consoleCounselor.account?.passkeys, consoleCounselor.account?.enrollmentPending],
    ["COUNSELOR", "ACTIVE", 0, true],
    "staff list --json: the console COUNSELOR waits for its first passkey"
  );
  const unknownRole = await runStaffCli(server, ["add", `verify-cli-x-${tag}`, "--role", "auditor"]);
  check(
    unknownRole.code === 2 && /admin, moderator or counselor/.test(unknownRole.stderr),
    "hz-server staff add refuses an unknown role and names the three roles (exit 2)",
    unknownRole.stderr.trim() || unknownRole.code
  );
  const counselorOff = await runStaffCli(server, ["disable", cliCounselor]);
  check(counselorOff.code === 0, "hz-server staff disable turns the console COUNSELOR off", counselorOff.stderr.trim() || counselorOff.code);
  equal((await staffJson(server, cliCounselor, "after the disable")).account?.status, "DISABLED", "staff list --json: the console COUNSELOR is DISABLED");

  // Two admins disabling each other at once: the write transaction keeps one ACTIVE ADMIN.
  const [byDev, byConsole] = await Promise.all([
    patch(`/api/v1/admin/staff/${idC}`, { staff: ctx.admin, body: { status: "DISABLED" } }),
    patch(`/api/v1/admin/staff/${adminId}`, { staff: tokenC, body: { status: "DISABLED" } })
  ]);
  const outcome = (res: Res): string => (res.status === 200 ? "200" : `${res.status} ${errorCode(res) ?? ""}`.trim());
  const outcomes = [outcome(byDev), outcome(byConsole)];
  check(outcomes.filter((o) => o === "200").length === 1, "two admins disabling each other at once: exactly one wins", outcomes);
  const lost = byDev.status === 200 ? byConsole : byDev;
  check(["409 LAST_ADMIN", "401 UNAUTHENTICATED"].includes(outcome(lost)), `the other is refused (${outcome(lost)})`, outcomes);
  info(`race winner: ${byDev.status === 200 ? "the development admin" : "the console admin"}`);
  if (errorCode(lost) === "LAST_ADMIN") usedCodes.add("LAST_ADMIN");
  else info("(the race was decided before the second request was authorized: 401 rather than LAST_ADMIN)");
  if (byConsole.status === 200) {
    // The console admin won: it enables the development admin again, who signs in afresh and takes over.
    expectStatus(
      await patch(`/api/v1/admin/staff/${adminId}`, { staff: tokenC, body: { status: "ACTIVE" } }),
      200,
      "the console admin enables the development admin again"
    );
    expectError(await get("/api/v1/admin/account", { staff: ctx.admin }), 401, "UNAUTHENTICATED", "the disable ended the development admin's session");
    ctx.admin = (await signIn("ADMIN (again)", ctx.adminPasskey as SoftPasskey, "ADMIN", DEV_ADMIN.loginId)).token;
    expectStatus(
      await patch(`/api/v1/admin/staff/${idC}`, { staff: ctx.admin, body: { status: "DISABLED" } }),
      200,
      "the development admin disables the console admin"
    );
  }
  const mcp = await post("/api/v1/mcp", {
    staffHeader: tokenC,
    ip: nextIp(),
    body: { jsonrpc: "2.0", id: 1, method: "tools/list", params: {} }
  });
  check(mcp.status === 401 && mcp.json?.error?.code === -32001, "MCP refuses the token of a disabled admin account (401 -32001)", mcp.status);

  // The console refuses to disable the last ACTIVE ADMIN (LAST_ADMIN in storage).
  const staff = expectStatus(await get("/api/v1/admin/staff", { staff: ctx.admin }), 200, "staff list after the race");
  const otherAdmins = staff.items.filter((a: Json) => a.role === "ADMIN" && a.status === "ACTIVE" && a.id !== adminId);
  if (otherAdmins.length > 0) {
    info(`${otherAdmins.length} other ACTIVE ADMIN account(s) from an earlier run (not an empty database): console LAST_ADMIN check skipped`);
  } else {
    const last = await runStaffCli(server, ["disable", (ctx.adminAccount as StaffAccountRef).loginId]);
    check(last.code !== 0 && /last ACTIVE ADMIN/.test(last.stderr), "hz-server staff disable refuses the last ACTIVE ADMIN", last.stderr.trim() || last.code);
    const session = expectStatus(await get("/api/v1/admin/session", { staff: ctx.admin }), 200, "admin session after the refusal");
    equal(session.role, "ADMIN", "the last ACTIVE ADMIN stays signed in");
  }
}

/** What step 7d needs from the run so far (the writer's letter and the responder's reply on the main server). */
interface RequestRefs {
  writer: User;
  letterId: string;
  replyId: string;
  rawText: string;
  runStartedMs: number;
}

/**
 * Step 7d: requests from authorities (P9) on the main server. Every account but the representative's is refused
 * on every route (401 without staff, 403 for a MODERATOR and for an ADMIN that is not marked). On a spawned
 * server the console marks the development admin, which then records preservation requests (which open
 * nothing), is refused a provision while the server has no seal keys (the hand-written register notes and the
 * monthly manifest are gone), and the run checks the hash chain from outside, `hz-server verify-register`,
 * `compliance report`, `migrate --dry-run` and moving the mark. Provisions run on a sealed server
 * ([`verifyRequestsSealed`]). A --base-url server is only read: its register can never be cleaned up.
 */
async function verifyRequests(ctx: Context, refs: RequestRefs): Promise<void> {
  const { writer, letterId, replyId } = refs;
  const tag = randomBytes(3).toString("hex");
  const missing = `verify-missing-${tag}`;
  const reportQuery = `from=${encodeURIComponent(wholeIso(refs.runStartedMs - DAY_MS))}&to=${encodeURIComponent(wholeIso(Date.now() + DAY_MS))}`;
  const routes: [string, string][] = [
    ["GET", REQUESTS_PATH],
    ["POST", `${REQUESTS_PATH}/holds`],
    ["POST", `${REQUESTS_PATH}/holds/${missing}/extend`],
    ["POST", `${REQUESTS_PATH}/holds/${missing}/release`],
    ["POST", `${REQUESTS_PATH}/provisions`],
    ["GET", `${REQUESTS_PATH}/provisions/${missing}`],
    ["POST", `${REQUESTS_PATH}/provisions/${missing}/receipt`],
    ["PUT", `${REQUESTS_PATH}/provisions/${missing}/notice`],
    ["GET", `${REQUESTS_PATH}/register`],
    ["GET", `${REQUESTS_PATH}/report?${reportQuery}`]
  ];
  // A refused call is refused before its body is read: an empty body is enough.
  const send = (method: string, path: string, opts: ReqOptions): Promise<Res> =>
    http(method, path, method === "GET" ? opts : { ...opts, body: {} });

  // A reused database may still carry the mark from a run that stopped half way: start from a known state.
  if (ctx.spawned && ctx.adminAccount) {
    const reset = await runStaffCli(ctx.spawned, ["representative", ctx.adminAccount.loginId, "--clear"]);
    check(reset.code === 0, "the development admin starts without the representative's mark", reset.stderr.trim() || reset.code);
  }

  // Who may not: nobody signed in, a person, a MODERATOR, a COUNSELOR, and an ADMIN that is not the representative's.
  expectError(await get(REQUESTS_PATH), 401, "UNAUTHENTICATED", "no staff token: the requests screen");
  expectError(await get(REQUESTS_PATH, { user: writer }), 401, "UNAUTHENTICATED", "a user session is not a staff session (requests)");
  const modIp = nextIp();
  for (const [method, path] of routes) {
    expectError(await send(method, path, { staff: ctx.moderator, ip: modIp }), 403, "FORBIDDEN", `MODERATOR: ${method} ${path.split("?")[0]}`);
  }
  if (ctx.counselor) {
    const counselorIp = nextIp();
    for (const [method, path] of routes) {
      expectError(await send(method, path, { staff: ctx.counselor, ip: counselorIp }), 403, "FORBIDDEN", `COUNSELOR: ${method} ${path.split("?")[0]}`);
    }
  }
  const modSession = expectStatus(await get("/api/v1/admin/session", { staff: ctx.moderator }), 200, "MODERATOR session (capabilities)");
  equal(modSession.capabilities?.canExportCompliancePacket, false, "a MODERATOR never receives requests from authorities");
  const adminSession = expectStatus(await get("/api/v1/admin/session", { staff: ctx.admin }), 200, "ADMIN session (capabilities)");
  const adminIsRepresentative = adminSession.capabilities?.canExportCompliancePacket === true;
  if (ctx.spawned) check(!adminIsRepresentative, "a development ADMIN is not the representative's account until the server console marks it");
  if (adminIsRepresentative) {
    info("the configured ADMIN is the representative's account: the ADMIN refusals are checked on a spawned server only");
  } else {
    for (const [method, path] of routes) {
      expectError(await send(method, path, { staff: ctx.admin }), 403, "FORBIDDEN", `ADMIN that is not the representative's: ${method} ${path.split("?")[0]}`);
    }
  }
  if (ctx.moderatorAccount) {
    const modLog = expectStatus(
      await get(`/api/v1/admin/access-log?staffId=${encodeURIComponent(ctx.moderatorAccount.id)}&pageSize=100`, { staff: ctx.admin }),
      200,
      "the access log of the MODERATOR's refused requests"
    );
    check(
      (modLog.items as Json[]).some(
        (row) => row.task === `GET ${REQUESTS_PATH}` && row.outcome === "DENIED" && row.targetKind === "DISCLOSURE_REGISTER" && row.clientIp === modIp
      ),
      "a refused look at the requests is logged as DENIED, with what it aimed at"
    );
  }

  if (!ctx.spawned) {
    if (adminIsRepresentative) {
      const overview = expectStatus(await get(REQUESTS_PATH, { staff: ctx.admin }), 200, "the representative's account reads the requests (read only)");
      check(overview.register?.ok === true, "the disclosure register of the running server verifies", overview.register);
      const all = await registerEntries("the register of the running server", { staff: ctx.admin }, 0);
      checkChain("the register of the running server", all.items, { seq: 0, hash: REGISTER_GENESIS });
    }
    info("preservation requests, provisions and register entries are written on spawned servers only (the register is append-only)");
    return;
  }

  const server = ctx.spawned;
  const adminAccount = ctx.adminAccount as StaffAccountRef;
  const asRep: ReqOptions = { staff: ctx.admin };

  // The server console: only an ADMIN can carry the mark, at most one account does, and the mark counts at once.
  const notAdmin = await runStaffCli(server, ["representative", (ctx.moderatorAccount as StaffAccountRef).loginId]);
  check(
    notAdmin.code === 1 && /not an ADMIN account/.test(notAdmin.stderr),
    "hz-server staff representative refuses a MODERATOR account",
    notAdmin.stderr.trim() || notAdmin.code
  );
  if (ctx.counselorAccount) {
    const counselorMark = await runStaffCli(server, ["representative", ctx.counselorAccount.loginId]);
    check(
      counselorMark.code === 1 && /not an ADMIN account/.test(counselorMark.stderr),
      "hz-server staff representative refuses a COUNSELOR account",
      counselorMark.stderr.trim() || counselorMark.code
    );
  }
  const nobody = await runStaffCli(server, ["representative", `nobody-${tag}`]);
  check(nobody.code === 1 && /no staff account/.test(nobody.stderr), "hz-server staff representative refuses an unknown login id", nobody.stderr.trim() || nobody.code);
  const noId = await runStaffCli(server, ["representative"]);
  check(noId.code === 2, "hz-server staff representative without a login id is a usage error (exit 2)", noId.code);
  const misplaced = await runStaffCli(server, ["list", "--clear"]);
  check(misplaced.code === 2, "--clear belongs to staff representative only (exit 2)", misplaced.code);
  const marked = await runStaffCli(server, ["representative", adminAccount.loginId]);
  check(
    marked.code === 0 && marked.stdout.includes(`${adminAccount.loginId} is now the representative's account`),
    "hz-server staff representative marks the development admin",
    marked.stderr.trim() || marked.code
  );
  const again = await runStaffCli(server, ["representative", adminAccount.loginId]);
  check(again.code === 0 && again.stdout.includes("nothing changed"), "marking the same account again changes nothing", again.stderr.trim() || again.code);
  const listed = await runStaffCli(server, ["list"]);
  // Fixed-width columns: login id, role, status, passkeys, enrollment words ("until <RFC 3339>", "expired" or
  // "-"), representative, last login; the representative column starts where its header does.
  const listLines = listed.stdout.split(/\r?\n/).filter((line) => line.trim().length > 0);
  const headerAt = listLines.findIndex((line) => line.startsWith("login id"));
  const markAt = headerAt >= 0 ? listLines[headerAt].indexOf("representative") : -1;
  const markedRows = (headerAt >= 0 ? listLines.slice(headerAt + 1) : []).filter(
    (line) => markAt >= 0 && line.slice(markAt).trim().split(/\s+/)[0] === "yes"
  );
  check(
    listed.code === 0 &&
      headerAt >= 0 &&
      markAt >= 0 &&
      markedRows.length === 1 &&
      markedRows[0].trim().split(/\s+/)[0] === adminAccount.loginId,
    "hz-server staff list shows the mark on that one account",
    listed.stderr.trim() || markedRows
  );
  const liveSession = expectStatus(await get("/api/v1/admin/session", asRep), 200, "ADMIN session after the console marked it");
  equal(liveSession.capabilities?.canExportCompliancePacket, true, "the mark counts at once, in the session already open (canExportCompliancePacket)");
  const adminEvents = expectStatus(await get(`/api/v1/admin/staff/${adminAccount.id}/events`, asRep), 200, "the marked account's event trail");
  const setEvent = (adminEvents.items as Json[]).find((e) => e.action === "REPRESENTATIVE_SET");
  check(setEvent && setEvent.actorId === null, "REPRESENTATIVE_SET is recorded without an acting account (the server console)", setEvent);
  expectError(
    await post("/api/v1/admin/compliance-packet", { ...asRep, body: { targetId: letterId } }),
    403,
    "FORBIDDEN",
    "the representative too: the old compliance packet stays refused"
  );

  // The overview: the requests, the provisions, the chain check, the live settings, the form rules and the keys.
  const overview = expectStatus(await get(REQUESTS_PATH, asRep), 200, "the representative reads the requests");
  equal(keysOf(overview), ["holds", "limits", "provisions", "register", "seal", "settings"], "the overview: requests, provisions, chain check, settings, form rules and keys");
  equal(overview.seal, null, "a server without seal keys names no key (and can make no provision)");
  equal(
    overview.settings,
    { preservationHoldDays: 60, preservationExtensionDays: 30, disclosureNoticeDelayDays: 30 },
    "live settings: a 60-day hold, one 30-day extension, an emergency provision shown after 30 days"
  );
  equal(overview.limits, { textMax: 200, noteMax: 1000, maxTargets: 500 }, "form rules: 200-character lines, 1000-character notes, 500 targets");
  equal(keysOf(overview.register), sorted(VERIFICATION_KEYS), "the chain check names the head and the first fault");
  check(overview.register.ok === true && overview.register.faultSeq === null && overview.register.fault === null, "the register verifies before the run writes to it", overview.register);
  const base = { seq: Number(overview.register.headSeq), hash: String(overview.register.headHash) };
  const fresh = base.seq === 0;
  if (fresh) {
    equal([base.hash, overview.holds, overview.provisions], [REGISTER_GENESIS, [], []], "a new register is empty: its head is 64 zeros, no request, no provision");
  } else {
    info(`the register already holds ${base.seq} entries (a reused database): counts are compared from entry ${base.seq} on`);
  }
  const settings = expectStatus(await get("/api/v1/admin/settings", asRep), 200, "ADMIN settings (P9 days)");
  equal(
    [settings.settings.preservationHoldDays, settings.settings.preservationExtensionDays, settings.settings.disclosureNoticeDelayDays],
    [60, 30, 30],
    "the P9 settings default to 60, 30 and 30 days"
  );
  equal(
    [
      settings.bounds?.preservationHoldDays?.min,
      settings.bounds?.preservationHoldDays?.max,
      settings.bounds?.preservationExtensionDays?.min,
      settings.bounds?.preservationExtensionDays?.max,
      settings.bounds?.disclosureNoticeDelayDays?.min,
      settings.bounds?.disclosureNoticeDelayDays?.max
    ],
    [1, 90, 1, 90, 0, 365],
    "settings bounds: holds and extensions 1..90 days, the notice delay 0..365 days"
  );
  for (const [field, value, code] of [
    ["preservationHoldDays", 0, "range_1_90"],
    ["preservationExtensionDays", 91, "range_1_90"],
    ["disclosureNoticeDelayDays", 366, "range_0_365"]
  ] as const) {
    const bad = await http("PUT", "/api/v1/admin/settings", { ...asRep, body: { [field]: value } });
    expectError(bad, 422, "VALIDATION_FAILED", `${field}=${value} is refused`);
    check(fieldCodes(bad).includes(`${field}/${code}`), `the refusal names ${field}/${code}`, fieldCodes(bad));
  }

  // Preservation requests: what the paper must say, and what it may name.
  const holdsPath = `${REQUESTS_PATH}/holds`;
  const agency = `서울중앙지방검찰청 verify-${tag}`;
  const empty = await post(holdsPath, { ...asRep, body: {} });
  expectError(empty, 422, "VALIDATION_FAILED", "a preservation request without anything from the paper");
  for (const field of ["agency/type", "documentNumber/type", "requestSha256/required", "targets/required"]) {
    check(fieldCodes(empty).includes(field), `the refusal names ${field}`, fieldCodes(empty));
  }
  const paper = { agency, documentNumber: `KEEP-${tag}`, requestSha256: scanDigest("preservation request") };
  const holdRefusals: [Json, string, string][] = [
    [{ ...paper, requestSha256: "not-a-digest", targets: [{ targetType: "LETTER", targetId: letterId }] }, "requestSha256/sha256", "a scan digest that is not a SHA-256"],
    [{ ...paper, receivedAt: wholeIso(Date.now() + DAY_MS), targets: [{ targetType: "LETTER", targetId: letterId }] }, "receivedAt/future", "a request received in the future"],
    [{ ...paper, targets: "every letter" }, "targets/type", "targets that are not a list"],
    [{ ...paper, targets: [{ targetType: "IP_ADDRESS", targetId: letterId }] }, "targets[0].targetType/enum", "a target kind the server does not know"],
    [{ ...paper, targets: [{ targetType: "LETTER", targetId: "not an id!" }] }, "targets[0]/invalid_id", "a target id that is not an id"],
    [{ ...paper, targets: [{ targetType: "LETTER", targetId: missing }] }, "targets[0]/not_found", "a target that does not exist"],
    [
      { ...paper, targets: [{ targetType: "LETTER", targetId: letterId }, { targetType: "LETTER", targetId: letterId }] },
      "targets[1]/duplicate",
      "the same target twice"
    ]
  ];
  for (const [body, field, label] of holdRefusals) {
    const refused = await post(holdsPath, { ...asRep, body });
    expectError(refused, 422, "VALIDATION_FAILED", `preservation request: ${label}`);
    check(fieldCodes(refused).includes(field), `the refusal names ${field}`, fieldCodes(refused));
  }

  const writerBefore = await get(MY_RECORDS_PATH, { user: writer });
  expectStatus(writerBefore, 200, "the writer's records before a preservation request");
  const receivedAt = wholeIso(Date.now() - 3_600_000);
  const h1Res = await post(holdsPath, {
    ...asRep,
    body: {
      ...paper,
      note: "verify_backend: preservation request (opens nothing)",
      receivedAt,
      targets: [
        { targetType: "LETTER", targetId: letterId },
        { targetType: "USER", targetId: writer.id }
      ]
    }
  });
  const h1 = expectStatus(h1Res, 201, "the representative records a preservation request for a letter and everything one person wrote");
  equal(keysOf(h1), sorted(HOLD_KEYS), "a preservation request: the paper, its period, how it ended and what it names");
  equal(
    [h1.agency, h1.documentNumber, h1.requestSha256, h1.receivedAt, h1.active, h1.canExtend, h1.end, h1.extendedAt, h1.releasedAt, h1.staffId, h1.staffLogin],
    [agency, `KEEP-${tag}`, paper.requestSha256.toLowerCase(), receivedAt, true, true, null, null, null, adminAccount.id, adminAccount.loginId],
    "active, extendable once, the scan digest kept in lower case, recorded by the representative's account"
  );
  equal(Date.parse(h1.expiresAt) - Date.parse(h1.receivedAt), 60 * DAY_MS, "it holds for the live preservationHoldDays (60) from when it was received");
  equal(
    h1.targets,
    [
      { targetType: "LETTER", targetId: letterId },
      { targetType: "USER", targetId: writer.id }
    ],
    "it names exactly the letter and the person"
  );
  const writerDuring = await get(MY_RECORDS_PATH, { user: writer });
  expectStatus(writerDuring, 200, "the writer's records during the preservation request");
  equal(writerDuring.text, writerBefore.text, "a preservation request never shows in the person's records (byte for byte)");
  const repLog = expectStatus(
    await get(`/api/v1/admin/access-log?staffId=${encodeURIComponent(adminAccount.id)}&pageSize=100`, asRep),
    200,
    "the representative's access log"
  );
  check(
    (repLog.items as Json[]).some(
      (row) => row.task === `POST ${holdsPath}` && row.outcome === "ALLOWED" && row.targetKind === "PRESERVATION_HOLD" && row.targetId === h1.id
    ),
    "recording the request is in the staff access log with the request's id"
  );
  const repLogText = JSON.stringify(repLog);
  check(!repLogText.includes(agency) && !repLogText.includes(`KEEP-${tag}`), "the access log carries no agency or document number");

  const holdPath = (id: string, action: string): string => `${holdsPath}/${id}/${action}`;
  const extended = expectStatus(await post(holdPath(h1.id, "extend"), asRep), 200, "its one extension");
  equal(
    [Date.parse(extended.expiresAt) - Date.parse(h1.expiresAt), typeof extended.extendedAt, extended.canExtend, extended.active],
    [30 * DAY_MS, "string", false, true],
    "the extension adds the live preservationExtensionDays (30) and can be granted once"
  );
  const twice = await post(holdPath(h1.id, "extend"), asRep);
  expectError(twice, 409, "CONFLICT", "a second extension");
  check(fieldCodes(twice).includes("hold/already_extended"), "the refusal names hold/already_extended", fieldCodes(twice));
  const released = expectStatus(await post(holdPath(h1.id, "release"), asRep), 200, "the representative ends the request");
  equal([released.active, released.end, released.canExtend, typeof released.releasedAt], [false, "RELEASED", false, "string"], "ended: RELEASED, no longer active");
  for (const action of ["release", "extend"]) {
    const ended = await post(holdPath(h1.id, action), asRep);
    expectError(ended, 409, "CONFLICT", `${action} after the end`);
    check(fieldCodes(ended).includes("hold/ended"), "the refusal names hold/ended", fieldCodes(ended));
  }
  expectError(await post(holdPath(missing, "extend"), asRep), 404, "NOT_FOUND", "extending an unknown request");
  expectError(await post(holdPath(missing, "release"), asRep), 404, "NOT_FOUND", "ending an unknown request");

  // A request received now holds for the live setting at that moment.
  let h2: Json = null;
  try {
    expectStatus(await http("PUT", "/api/v1/admin/settings", { ...asRep, body: { preservationHoldDays: 45 } }), 200, "ADMIN sets preservationHoldDays to 45");
    h2 = expectStatus(
      await post(holdsPath, { ...asRep, body: { ...paper, documentNumber: `KEEP-2-${tag}`, targets: [{ targetType: "REPLY", targetId: replyId }] } }),
      201,
      "a second preservation request (a reply), received now"
    );
    equal(Date.parse(h2.expiresAt) - Date.parse(h2.receivedAt), 45 * DAY_MS, "it holds for the live preservationHoldDays (45)");
    check(Math.abs(Date.parse(h2.receivedAt) - Date.now()) < 120_000, "without receivedAt the request counts from now", h2.receivedAt);
  } finally {
    const restore = await http("PUT", "/api/v1/admin/settings", { ...asRep, body: { preservationHoldDays: 60 } }).catch(() => null);
    if (restore?.status !== 200) info("could not restore preservationHoldDays to 60");
  }
  const listedHolds = expectStatus(await get(REQUESTS_PATH, asRep), 200, "the overview after two requests");
  equal(
    (listedHolds.holds as Json[]).slice(0, 2).map((h) => [h.id, h.active]),
    [
      [h2.id, true],
      [h1.id, false]
    ],
    "requests are listed newest first, active and ended"
  );
  expectStatus(await post(holdPath(h2.id, "release"), asRep), 200, "the representative ends the second request");

  // Provisions: what the paper must say; and without seal keys nothing can be provided at all.
  const provisionsPath = `${REQUESTS_PATH}/provisions`;
  const warrant = { ground: "WARRANT", agency, documentNumber: `WAR-${tag}`, requestSha256: scanDigest("warrant") };
  const origin = [{ targetType: "LETTER", targetId: letterId, origin: true }];
  const provisionRefusals: [Json, string, string][] = [
    [{ ...warrant, ground: "PRESERVATION", targets: origin }, "ground/no_export", "a preservation request exports nothing"],
    [{ ...warrant, ground: "SUBPOENA", targets: origin }, "ground/enum", "a ground the server does not know"],
    [{ ...warrant, requestSha256: undefined, targets: origin }, "requestSha256/required", "a warrant without the digest of its scan"],
    [
      { ground: "EMERGENCY", agency, documentNumber: `EMG-${tag}`, targets: [{ targetType: "LETTER", targetId: letterId, origin: true, text: true }] },
      "targets[0]/emergency_no_text",
      "an emergency request asking for the letter's text (Art. 18(2)3: the origin items only)"
    ],
    [{ ...warrant, targets: [{ targetType: "LETTER", targetId: letterId }] }, "targets[0]/nothing_selected", "a target with neither its origin nor its text"],
    [
      { ...warrant, periodFrom: wholeIso(Date.now()), periodTo: wholeIso(Date.now() - DAY_MS), targets: origin },
      "period/inverted",
      "a period that ends before it begins"
    ],
    [{ ...warrant, targets: [] }, "targets/required", "a paper that names nothing"]
  ];
  for (const [body, field, label] of provisionRefusals) {
    const refused = await post(provisionsPath, { ...asRep, body });
    expectError(refused, 422, "VALIDATION_FAILED", `provision: ${label}`);
    check(fieldCodes(refused).includes(field), `the refusal names ${field}`, fieldCodes(refused));
  }
  for (const [body, label] of [
    [{ ...warrant, targets: origin }, "a warrant"],
    [{ ground: "EMERGENCY", agency, documentNumber: `EMG-${tag}`, targets: origin }, "an emergency request without a scan digest (it may come by telephone first)"]
  ] as const) {
    const noKeys = await post(provisionsPath, { ...asRep, body });
    expectError(noKeys, 409, "CONFLICT", `${label} on a server without seal keys`);
    check(fieldCodes(noKeys).includes("seal/not_configured"), "the refusal names seal/not_configured: nothing was ever sealed here", fieldCodes(noKeys));
  }
  expectError(await get(`${provisionsPath}/${missing}`, asRep), 404, "NOT_FOUND", "an unknown provision");
  expectError(await post(`${provisionsPath}/${missing}/receipt`, { ...asRep, body: { receiptSha256: scanDigest("receipt") } }), 404, "NOT_FOUND", "a receipt for an unknown provision");
  expectError(await http("PUT", `${provisionsPath}/${missing}/notice`, { ...asRep, body: { secrecy: false } }), 404, "NOT_FOUND", "the notice of an unknown provision");

  // The monthly disc is gone (schema 17): no manifest at the console, no hand-written register entry.
  const { half, halfFrom, halfTo, year } = kstPeriods();
  const noManifest = await runServerCli(server, ["compliance", "manifest"]);
  check(noManifest.code === 2 && /unknown compliance command/.test(noManifest.stderr), "hz-server compliance manifest is gone (usage error, exit 2)", noManifest.stderr.trim() || noManifest.code);
  expectError(
    await post(`${REQUESTS_PATH}/register/notes`, { ...asRep, body: { kind: "MANIFEST" } }),
    404,
    "NOT_FOUND",
    "the hand-written register notes are gone (POST register/notes)"
  );
  // The register, read from outside: every step in order, nothing for a refused one, and the chain recomputed here.
  const { items: entries, verification } = await registerEntries("the register after the run's requests", asRep, base.seq);
  equal(
    entries.map((e) => e.kind),
    ["PRESERVATION", "PRESERVATION_EXTENDED", "PRESERVATION_RELEASED", "PRESERVATION", "PRESERVATION_RELEASED"],
    "the register lists every step in order and nothing for a refused one"
  );
  checkChain("the register after the run's requests", entries, base);
  const last = entries[entries.length - 1];
  equal(
    [verification.ok, verification.headSeq, verification.headHash, verification.faultSeq],
    [true, last.seq, last.entryHash, null],
    "the server's chain check agrees: it verifies up to the last entry"
  );
  const [recorded, extendedEntry, releasedEntry] = entries;
  equal(
    [recorded.holdId, recorded.caseId, recorded.staffId, recorded.staffLogin],
    [h1.id, null, adminAccount.id, adminAccount.loginId],
    "the request's entry names it and the representative's account"
  );
  equal(
    recorded.payload,
    {
      agency,
      ground: "PRESERVATION",
      documentNumber: `KEEP-${tag}`,
      requestSha256: paper.requestSha256.toLowerCase(),
      items: [
        { targetType: "LETTER", targetId: letterId },
        { targetType: "USER", targetId: writer.id }
      ],
      receivedAt: isoSecs(h1.receivedAt),
      expiresAt: isoSecs(h1.expiresAt)
    },
    "it records the agency, the ground, the document number, the scan digest, what it names and its period"
  );
  equal(
    [extendedEntry.holdId, extendedEntry.payload.expiresAt, releasedEntry.holdId, releasedEntry.payload.expiresAt],
    [h1.id, isoSecs(extended.expiresAt), h1.id, isoSecs(extended.expiresAt)],
    "the extension and the end are entries of the same request"
  );
  const registerText = JSON.stringify(entries);
  check(
    [writer.ip, refs.rawText, PROXY_HEADERS["x-hz-server-ip"], LETTER_DEVICE["x-hz-device-model"]].every((value) => !registerText.includes(value)),
    "the register holds no address, device or letter text"
  );
  const page = expectStatus(await get(`${REQUESTS_PATH}/register?afterSeq=${base.seq}&limit=2`, asRep), 200, "a register page of two");
  equal(
    [(page.items as Json[]).map((e) => e.seq), page.nextAfterSeq],
    [[base.seq + 1, base.seq + 2], base.seq + 2],
    "a full page says where to read on (nextAfterSeq)"
  );
  const tailPage = expectStatus(await get(`${REQUESTS_PATH}/register?afterSeq=${last.seq - 1}&limit=5`, asRep), 200, "the last register page");
  equal([(tailPage.items as Json[]).map((e) => e.seq), tailPage.nextAfterSeq], [[last.seq], null], "the last page ends the list (nextAfterSeq null)");
  for (const [query, field] of [
    ["limit=0", "limit/range_1_1000"],
    ["limit=1001", "limit/range_1_1000"],
    ["afterSeq=-1", "afterSeq/range"],
    ["afterSeq=first", "afterSeq/type"]
  ] as const) {
    const refused = await get(`${REQUESTS_PATH}/register?${query}`, asRep);
    expectError(refused, 422, "VALIDATION_FAILED", `register page with ${query}`);
    check(fieldCodes(refused).includes(field), `the refusal names ${field}`, fieldCodes(refused));
  }

  // `hz-server verify-register` walks the same chain at the console (it only reads).
  const verifyJson = await runServerCli(server, ["verify-register", "--json"]);
  check(verifyJson.code === 0, "hz-server verify-register --json next to the running server (exit 0)", verifyJson.stderr.trim() || verifyJson.code);
  equal(
    JSON.parse(verifyJson.stdout),
    { ok: true, verified: last.seq, headSeq: last.seq, headHash: last.entryHash, faultSeq: null, fault: null },
    "verify-register: every entry continues the chain, up to the same head"
  );
  const verifyText = await runServerCli(server, ["verify-register"]);
  check(
    verifyText.code === 0 && verifyText.stdout.includes(`verifies: ${last.seq} entries`) && verifyText.stdout.includes(`head: entry ${last.seq} ${last.entryHash}`),
    "verify-register prints the same as text, with the head line the representative keeps offline",
    verifyText.stderr.trim() || verifyText.code
  );

  // `hz-server migrate --dry-run` reads the running server's database (no write lock) and has nothing to do.
  const dryRun = await runServerCli(server, ["migrate", "--dry-run", "--json"]);
  check(dryRun.code === 0, "hz-server migrate --dry-run --json next to the running server (exit 0)", dryRun.stderr.trim() || dryRun.code);
  const plan = JSON.parse(dryRun.stdout);
  equal(
    [plan.schemaVersion, plan.latestVersion, plan.pending, plan.refusal, plan.sealReset, plan.wouldSucceed],
    [plan.latestVersion, plan.latestVersion, [], null, null, true],
    "migrate --dry-run: the database is at this build's schema, nothing pending"
  );
  check(plan.latestVersion >= 17, "this build carries the seal reset (schema 17)", plan.latestVersion);

  // Counts for the half-yearly report, on the screen and at the console.
  const reportPath = `${REQUESTS_PATH}/report`;
  const report = expectStatus(await get(`${reportPath}?${reportQuery}`, asRep), 200, "counts for the half-yearly report");
  equal(
    keysOf(report),
    ["entriesByKind", "from", "itemsByKind", "people", "preservationRequests", "provisionsByGround", "to"],
    "the report: counts per entry kind, ground and item kind, people and preservation requests (no id, no content)"
  );
  equal(
    [Object.keys(report.entriesByKind), Object.keys(report.provisionsByGround), Object.keys(report.itemsByKind)],
    [sorted(REGISTER_KINDS), sorted(EXPORT_GROUNDS), sorted(ITEM_KINDS)],
    "every kind and ground is counted, zeros included (a preservation request is not a provision)"
  );
  check(report.preservationRequests >= 2 && report.entriesByKind.PRESERVATION >= 2, "the run's two preservation requests are counted", report);
  if (fresh) {
    equal(
      report.entriesByKind,
      {
        NOTICE_UPDATED: 0,
        PRESERVATION: 2,
        PRESERVATION_EXPIRED: 0,
        PRESERVATION_EXTENDED: 1,
        PRESERVATION_RELEASED: 2,
        PROVISION: 0,
        RECEIPT: 0
      },
      "a new register: exactly the run's entries"
    );
    equal(
      [report.provisionsByGround, report.itemsByKind, report.people, report.preservationRequests],
      [{ COURT_APPROVED_REQUEST: 0, COURT_ORDER: 0, EMERGENCY: 0, WARRANT: 0 }, { ORIGIN: 0, SEALED_COPY: 0, TEXT: 0 }, 0, 2],
      "no provision on a server without seal keys"
    );
  }
  check([h1.id, h2.id, letterId, writer.id, agency].every((value) => !JSON.stringify(report).includes(value)), "the report names no request, record, person or agency");
  for (const [query, fields, label] of [
    ["", ["from/required", "to/required"], "a report without its period"],
    [`from=yesterday&to=${encodeURIComponent(wholeIso(Date.now()))}`, ["from/datetime"], "a period start that is not a time"],
    [`from=${encodeURIComponent(wholeIso(Date.now()))}&to=${encodeURIComponent(wholeIso(Date.now() - DAY_MS))}`, ["period/inverted"], "a period that ends before it begins"],
    [`from=${encodeURIComponent(wholeIso(Date.now() - 401 * DAY_MS))}&to=${encodeURIComponent(wholeIso(Date.now()))}`, ["period/too_long"], "a period over 400 days"]
  ] as const) {
    const refused = await get(query ? `${reportPath}?${query}` : reportPath, asRep);
    expectError(refused, 422, "VALIDATION_FAILED", `report: ${label}`);
    for (const field of fields) check(fieldCodes(refused).includes(field), `the refusal names ${field}`, fieldCodes(refused));
  }
  const halfReport = expectStatus(
    await get(`${reportPath}?from=${encodeURIComponent(halfFrom)}&to=${encodeURIComponent(halfTo)}`, asRep),
    200,
    `the report of ${half} on the screen`
  );
  const cliReport = await runServerCli(server, ["compliance", "report", "--half", half, "--json"]);
  check(cliReport.code === 0, `hz-server compliance report --half ${half} --json (exit 0)`, cliReport.stderr.trim() || cliReport.code);
  const cliJson = JSON.parse(cliReport.stdout);
  equal(
    [Date.parse(cliJson.from), Date.parse(cliJson.to), cliJson.entriesByKind, cliJson.provisionsByGround, cliJson.itemsByKind, cliJson.people, cliJson.preservationRequests],
    [
      Date.parse(halfFrom),
      Date.parse(halfTo),
      halfReport.entriesByKind,
      halfReport.provisionsByGround,
      halfReport.itemsByKind,
      halfReport.people,
      halfReport.preservationRequests
    ],
    `the console counts ${half} (in Korea Standard Time) exactly as the screen does`
  );
  const cliText = await runServerCli(server, ["compliance", "report", "--half", half]);
  check(
    cliText.code === 0 && cliText.stdout.includes("preservation requests received:") && cliText.stdout.includes("KST"),
    "compliance report prints the counts as text, with UTC and KST bounds",
    cliText.stderr.trim() || cliText.code
  );
  check([h1.id, letterId, writer.id, agency].every((value) => !cliText.stdout.includes(value) && !cliReport.stdout.includes(value)), "the console report names no request, record, person or agency");
  const badHalf = await runServerCli(server, ["compliance", "report", "--half", `${year}-H3`]);
  check(badHalf.code === 2, "a half year that is not one is a usage error (exit 2)", badHalf.code);

  // Provisions, the receipt, the notice and opening the bundle on a server with seal keys.
  await verifyRequestsSealed(ctx, refs, tag);

  // Moving the mark: at most one account carries it, and losing it counts at once.
  const otherLogin = `verify-rep-${tag}`;
  const other = expectStatus(
    await post("/api/v1/admin/staff", { ...asRep, body: { loginId: otherLogin, displayName: "Verify representative", role: "ADMIN" } }),
    201,
    "ADMIN creates a second ADMIN account"
  );
  created.staff.push(other.account.id);
  const moved = await runStaffCli(server, ["representative", otherLogin]);
  check(
    moved.code === 0 && moved.stdout.includes(`${otherLogin} is now the representative's account`),
    "hz-server staff representative moves the mark to the second ADMIN",
    moved.stderr.trim() || moved.code
  );
  expectError(await get(REQUESTS_PATH, asRep), 403, "FORBIDDEN", "the first account lost the mark: refused at once, in the same session");
  const lostEvents = expectStatus(await get(`/api/v1/admin/staff/${adminAccount.id}/events`, asRep), 200, "the first account's event trail");
  check(
    (lostEvents.items as Json[]).some((e) => e.action === "REPRESENTATIVE_CLEARED" && e.actorId === null),
    "REPRESENTATIVE_CLEARED is recorded for the account that lost the mark"
  );
  const otherEvents = expectStatus(await get(`/api/v1/admin/staff/${other.account.id}/events`, asRep), 200, "the second account's event trail");
  check((otherEvents.items as Json[]).some((e) => e.action === "REPRESENTATIVE_SET"), "REPRESENTATIVE_SET is recorded for the account that got it");
  const back = await runStaffCli(server, ["representative", adminAccount.loginId]);
  check(back.code === 0, "the console moves the mark back", back.stderr.trim() || back.code);
  expectStatus(await get(REQUESTS_PATH, asRep), 200, "the mark is back: the requests open again");
  const cleared = await runStaffCli(server, ["representative", adminAccount.loginId, "--clear"]);
  check(
    cleared.code === 0 && cleared.stdout.includes(`${adminAccount.loginId} is no longer the representative's account`),
    "hz-server staff representative --clear takes the mark away",
    cleared.stderr.trim() || cleared.code
  );
  expectError(await get(REQUESTS_PATH, asRep), 403, "FORBIDDEN", "no account carries the mark: the requests are refused to every account");
  const after = expectStatus(await get("/api/v1/admin/session", asRep), 200, "ADMIN session after the mark was taken away");
  equal(after.capabilities?.canExportCompliancePacket, false, "the session no longer offers the requests screen");
}

/**
 * Step 7d on a second, throwaway embedded server with seal keys (the hz-seal test key as the representative's
 * key): an emergency provision carries the sealed origin items only, a warrant also the text sealed for the
 * bundle; only what the paper names leaves; the bundle is checked byte for byte (and its signature offline when
 * hz-unseal is built); the receipt, the notice date and the secrecy flag decide what "my records" shows; a
 * letter deleted under a preservation request leaves a copy nobody sees, which a provision can carry and the
 * release removes; every bundle opens with the representative's throwaway key in hz-unseal, item for item (when
 * hz-unseal is built); and the database refuses to change the register (triggers) while `hz-server
 * verify-register` finds a change made behind their back.
 */
async function verifyRequestsSealed(ctx: Context, refs: RequestRefs, tag: string): Promise<void> {
  const primary = ctx.spawned as Spawned;
  const keyDir = join(primary.dir, "p9-seal");
  mkdirSync(keyDir, { recursive: true });
  // With hz-unseal next to hz-server the representative's key is a throwaway one made here, so the bundles can
  // be opened at the end; without it (the package smoke) the server seals to the public half of the hz-seal
  // test key and nothing is opened.
  const unsealBin = join(dirname(primary.bin), process.platform === "win32" ? "hz-unseal.exe" : "hz-unseal");
  const representativeKey = existsSync(unsealBin) ? await makeRepresentativeKey(unsealBin, keyDir) : null;
  const recipientFixture = join(REPO_ROOT, "crates", "hz-seal", "tests", "fixtures", "good.asc");
  if (!representativeKey && !existsSync(recipientFixture)) {
    info("provisions need a server with seal keys: neither hz-unseal nor the hz-seal test key (crates/hz-seal/tests/fixtures/good.asc) is here: skipped");
    return;
  }
  const signerKey = join(keyDir, "seal-signer.asc");
  const signerPublic = join(keyDir, "seal-signer.public.asc");
  const recipientKey = join(keyDir, "recipient.asc");
  copyFileSync(representativeKey ? representativeKey.publicKey : recipientFixture, recipientKey);
  const keygen = await runServerCli(primary, ["seal-signing-key", signerKey]);
  check(
    keygen.code === 0 && existsSync(signerKey) && existsSync(signerPublic),
    "hz-server seal-signing-key creates a signing key and its public half for the sealed server",
    keygen.stderr.trim() || keygen.code
  );

  let server: Spawned | null = null;
  let stopped = false;
  try {
    server = await startServer(ctx.options, {
      dirPrefix: "46hz-verify-p9-",
      forceEmbedded: true,
      extraEnv: { HZ_SEAL_SIGNING_KEY: signerKey, HZ_SEAL_PUBLIC_KEYS: recipientKey }
    });
    const url = server.url;
    const marked = await runStaffCli(server, ["representative", DEV_ADMIN.loginId]);
    check(marked.code === 0, "sealed server: the console marks the development admin as the representative's account", marked.stderr.trim() || marked.code);
    const asRep: ReqOptions = { staff: await devStaffToken(server, DEV_ADMIN, "ADMIN", "sealed server: the representative"), baseUrl: url };
    const asMod: ReqOptions = { staff: await devStaffToken(server, DEV_MODERATOR, "MODERATOR", "sealed server: MODERATOR"), baseUrl: url };

    const start = expectStatus(await get(REQUESTS_PATH, asRep), 200, "sealed server: the requests overview");
    const seal = start.seal;
    check(
      seal &&
        typeof seal.signerFingerprint === "string" &&
        seal.signerFingerprint.length > 0 &&
        Array.isArray(seal.recipientFingerprints) &&
        seal.recipientFingerprints.length === 1,
      "sealed server: the overview names the signing key and the representative's key (fingerprints only)",
      seal
    );
    equal([start.register.ok, start.register.headSeq, start.register.headHash], [true, 0, REGISTER_GENESIS], "sealed server: a new register is empty and verifies");

    const onboardAt = async (label: string): Promise<User> => {
      const ip = nextIp();
      const json = expectStatus(
        await post("/api/v1/session/onboard", { body: withConsent({ ageRange: "ADULT", preferredReplyType: "COMFORT" }), ip, headers: NATIVE, baseUrl: url }),
        201,
        `${label}: onboard (sealed server)`
      );
      return { label, id: json.user.id, token: json.sessionToken, code: json.migrationCode, handle: json.user.anonymousHandle, ip, trustScore: json.user.trustScore };
    };
    const submit = async (user: User, text: string, label: string): Promise<{ id: string; rawText: string }> => {
      const draft = expectStatus(await post("/api/v1/letters/preview", { user, body: { rawText: text, language: "en_US" }, baseUrl: url }), 201, `${label}: preview`);
      expectStatus(
        await post("/api/v1/letters", { user, body: { letterId: draft.id, processedText: draft.processedText }, headers: LETTER_DEVICE, baseUrl: url }),
        200,
        `${label}: confirm`
      );
      return { id: String(draft.id), rawText: String(draft.rawText) };
    };
    const moderate = async (letter: string, status: "APPROVED" | "REJECTED", label: string): Promise<void> => {
      const body =
        status === "APPROVED"
          ? { targetType: "LETTER", targetId: letter, newStatus: "APPROVED", riskLevel: "NORMAL" }
          : { targetType: "LETTER", targetId: letter, newStatus: "REJECTED", reason: "verify_backend P9" };
      expectStatus(await post("/api/v1/admin/moderate", { ...asMod, body }), 200, label);
    };
    const recordsOf = async (user: User, label: string): Promise<Res> => {
      const res = await get(MY_RECORDS_PATH, { user, baseUrl: url });
      expectStatus(res, 200, label);
      return res;
    };

    const author = await onboardAt("p9Author");
    const responder = await onboardAt("p9Responder");
    const holder = await onboardAt("p9HoldAuthor");
    const letter = await submit(author, P9_LETTER, "P9 letter");
    await moderate(letter.id, "APPROVED", "sealed server: MODERATOR approves the letter");
    expectStatus(await post(`/api/v1/letters/${letter.id}/claim`, { user: responder, baseUrl: url }), 200, "P9 responder claims the letter");
    const replied = expectStatus(
      await post("/api/v1/replies", { user: responder, body: { letterId: letter.id, rawText: P9_REPLY, coachedText: P9_REPLY }, baseUrl: url }),
      201,
      "P9 responder replies"
    );
    const replyId = String(replied.reply.id);
    const troubling = await submit(author, P9_TROUBLING, "P9 letter to reject");
    await moderate(troubling.id, "REJECTED", "sealed server: MODERATOR rejects the second letter (its record becomes troubling)");
    const authorBefore = await recordsOf(author, "P9 author's records before any provision");
    equal(authorBefore.json.provisions, [], "no provision yet");

    const agency = `서울경찰청 verify-${tag}`;
    const sealedOnly = [
      author.ip,
      responder.ip,
      holder.ip,
      PROXY_HEADERS["x-hz-server-ip"],
      LETTER_DEVICE["x-hz-device-model"],
      LETTER_DEVICE["x-hz-device-os"],
      letter.rawText,
      troubling.rawText,
      P9_REPLY,
      P9_HELD
    ];
    const provisionsPath = `${REQUESTS_PATH}/provisions`;

    // An emergency request (Art. 18(2)3): the origin items only, shown to the person from a date that has come.
    const emergencyRes = await post(provisionsPath, {
      ...asRep,
      body: {
        ground: "EMERGENCY",
        agency,
        documentNumber: `EMG-${tag}`,
        note: "verify_backend: written request after a telephone call",
        noticeFrom: wholeIso(Date.now() - 60_000),
        targets: [
          { targetType: "LETTER", targetId: letter.id, origin: true },
          { targetType: "REPLY", targetId: replyId, origin: true }
        ]
      }
    });
    const emergency = expectStatus(emergencyRes, 201, "an emergency provision: the sealed origin records of a letter and a reply");
    equal(emergencyRes.headers.get("cache-control"), "no-store", "the one copy of the bundle is Cache-Control: no-store");
    equal(keysOf(emergency), ["bundleBase64", "bundleFileName", "entry", "items", "provision"], "the answer: the provision, its items, its register entry and the bundle file");
    const ep = emergency.provision;
    equal(keysOf(ep), sorted(CASE_KEYS), "a provision: the paper, the bundle's digest and size, the keys, the account, the notice and the receipt (no sealed value)");
    equal(
      [ep.ground, ep.agency, ep.documentNumber, ep.requestSha256, ep.itemCount, ep.staffLogin, ep.secrecy, ep.visibleToPerson, ep.receiptSha256],
      ["EMERGENCY", agency, `EMG-${tag}`, null, 2, DEV_ADMIN.loginId, false, true, null],
      "an emergency provision without a scan (it may come by telephone first), visible from the date given"
    );
    equal([ep.signer, ep.recipients], [seal.signerFingerprint, seal.recipientFingerprints], "it names the server signing key and the representative's key");
    check(
      (emergency.items as Json[]).every((item) => JSON.stringify(keysOf(item)) === JSON.stringify(sorted(CASE_ITEM_KEYS))),
      "an item: what left, whose it is and its sealed value's SHA-256, never the value"
    );
    equal(
      (emergency.items as Json[]).map((i) => [i.ordinal, i.kind, i.targetType, i.targetId, i.userId]),
      [
        [0, "ORIGIN", "LETTER", letter.id, author.id],
        [1, "ORIGIN", "REPLY", replyId, responder.id]
      ],
      "only what the paper names: the origin record of the letter and of the reply, no text"
    );
    equal(
      [emergency.entry.kind, emergency.entry.seq, emergency.entry.caseId, emergency.entry.payload.bundleSha256],
      ["PROVISION", 1, ep.id, ep.bundleSha256],
      "the register entry was written with the bundle and records its SHA-256"
    );
    const emergencyBundle = checkBundle("the emergency bundle", emergency, seal, "EMERGENCY");
    check(!("requestSha256" in emergencyBundle.manifest), "the emergency manifest carries no scan digest");
    check(sealedOnly.every((value) => !emergencyBundle.text.includes(value)), "the bundle carries no address, device or text in clear (everything is sealed)");
    const authorShown = await recordsOf(author, "P9 author's records after the emergency provision");
    equal(authorShown.json.provisions.length, 1, "the author sees one provision");
    const shown: Json = authorShown.json.provisions[0];
    equal(keysOf(shown), MY_PROVISION_KEYS, "a provision in my records: when, to whom, on what basis and which kinds of items");
    equal([shown.providedAt, shown.authority, shown.basis, shown.items], [ep.createdAt, agency, "EMERGENCY", ["ORIGIN"]], "the author sees when, to whom, the basis and that their origin record left");
    // The person's own origin records name their own letter (P11); the provision entries name nothing identifying.
    const provisionsText = JSON.stringify(authorShown.json.provisions);
    check(
      [ep.id, `EMG-${tag}`, letter.id, replyId, ep.bundleSha256, responder.id].every((value) => !provisionsText.includes(value)) &&
        [ep.id, `EMG-${tag}`, ep.bundleSha256, responder.id, replyId].every((value) => !authorShown.text.includes(value)),
      "my records name no provision id, document number, record id, digest or other person"
    );
    const responderShown = await recordsOf(responder, "P9 responder's records after the emergency provision");
    equal(
      (responderShown.json.provisions as Json[]).map((p) => [p.basis, p.items]),
      [["EMERGENCY", ["ORIGIN"]]],
      "the responder sees the provision of their reply's origin record (their own items only)"
    );

    // A warrant: the letter's origin record and its text (sealed for this bundle), and another letter's record.
    const periodFrom = wholeIso(refs.runStartedMs - DAY_MS);
    const periodTo = wholeIso(Date.now() + DAY_MS);
    const warrantPaper = { ground: "WARRANT", agency, documentNumber: `WAR-${tag}`, requestSha256: scanDigest("warrant") };
    const warrant = expectStatus(
      await post(provisionsPath, {
        ...asRep,
        body: {
          ...warrantPaper,
          periodFrom,
          periodTo,
          targets: [
            { targetType: "LETTER", targetId: letter.id, origin: true, text: true },
            { targetType: "LETTER", targetId: troubling.id, origin: true }
          ]
        }
      }),
      201,
      "a warrant provision: a letter's origin record and text, and the second letter's origin record"
    );
    const wp = warrant.provision;
    equal(
      [wp.ground, wp.requestSha256, wp.periodFrom, wp.periodTo, wp.itemCount, wp.noticeFrom, wp.visibleToPerson],
      ["WARRANT", warrantPaper.requestSha256.toLowerCase(), periodFrom, periodTo, 3, null, false],
      "the warrant's period and scan digest are kept; it shows nowhere until the representative sets a date"
    );
    equal(
      (warrant.items as Json[]).map((i) => [i.ordinal, i.kind, i.targetId, i.userId]),
      [
        [0, "ORIGIN", letter.id, author.id],
        [1, "TEXT", letter.id, author.id],
        [2, "ORIGIN", troubling.id, author.id]
      ],
      "only what the paper names, in its order"
    );
    const textItem: Json = warrant.items[1];
    equal(textItem.recordId, textItem.id, "a text item is its own record (sealed for this bundle)");
    const warrantBundle = checkBundle("the warrant bundle", warrant, seal, "WARRANT");
    const textEntry = (warrantBundle.manifest.items as Json[]).find((e) => e.itemId === textItem.id);
    equal(textEntry?.contentSha256, sha256(letter.rawText), "the manifest states the SHA-256 of the letter's text, which only the sealed value holds");
    equal(
      [warrantBundle.manifest.requestSha256, warrantBundle.manifest.periodFrom, warrantBundle.manifest.periodTo],
      [warrantPaper.requestSha256.toLowerCase(), isoSecs(periodFrom), isoSecs(periodTo)],
      "the manifest names the scan digest and the period of the paper"
    );
    check(sealedOnly.every((value) => !warrantBundle.text.includes(value)), "the warrant bundle carries no address, device or text in clear");
    const authorHidden = await recordsOf(author, "P9 author's records after the warrant");
    equal((authorHidden.json.provisions as Json[]).map((p) => p.basis), ["EMERGENCY"], "a provision without a notice date is not shown");

    // What a paper may not ask for, on a server that could provide it.
    const missing = `verify-missing-${tag}`;
    const refusals: [Json, string, string][] = [
      [
        { ...warrantPaper, periodFrom: "2020-01-01T00:00:00Z", periodTo: "2020-01-02T00:00:00Z", targets: [{ targetType: "LETTER", targetId: letter.id, origin: true }] },
        "targets[0]/outside_period",
        "a record made outside the period the paper names"
      ],
      [{ ...warrantPaper, targets: [{ targetType: "LETTER", targetId: missing, origin: true }] }, "targets[0]/origin_unavailable", "a target without a sealed origin record"],
      [{ ...warrantPaper, targets: [{ targetType: "REPLY", targetId: missing, text: true }] }, "targets[0]/text_unavailable", "the text of a reply that does not exist"],
      [
        {
          ...warrantPaper,
          targets: [
            { targetType: "LETTER", targetId: letter.id, origin: true },
            { targetType: "LETTER", targetId: letter.id, text: true }
          ]
        },
        "targets[1]/duplicate",
        "the same target twice"
      ],
      [
        { ground: "EMERGENCY", agency, documentNumber: `EMG-2-${tag}`, targets: [{ targetType: "LETTER", targetId: letter.id, text: true }] },
        "targets[0]/emergency_no_text",
        "an emergency request asking for a text"
      ]
    ];
    for (const [body, field, label] of refusals) {
      const refused = await post(provisionsPath, { ...asRep, body });
      expectError(refused, 422, "VALIDATION_FAILED", `sealed server provision: ${label}`);
      check(fieldCodes(refused).includes(field), `the refusal names ${field}`, fieldCodes(refused));
      check(refused.json?.bundleBase64 === undefined, `${label}: nothing left the server`);
    }

    // The completion receipt (the scan stays offline: its SHA-256 only) and the notice.
    const receiptPath = `${provisionsPath}/${ep.id}/receipt`;
    const badReceipt = await post(receiptPath, { ...asRep, body: { receiptSha256: "abc" } });
    expectError(badReceipt, 422, "VALIDATION_FAILED", "a receipt digest that is not a SHA-256");
    check(fieldCodes(badReceipt).includes("receiptSha256/sha256"), "the refusal names receiptSha256/sha256", fieldCodes(badReceipt));
    const receipt = expectStatus(await post(receiptPath, { ...asRep, body: { receiptSha256: scanDigest("completion receipt") } }), 200, "the completion receipt is filed");
    equal(
      [receipt.receiptSha256, RFC3339_MS.test(String(receipt.receiptAt))],
      [scanDigest("completion receipt").toLowerCase(), true],
      "the provision keeps the receipt's SHA-256 and when it was filed"
    );
    const secondReceipt = await post(receiptPath, { ...asRep, body: { receiptSha256: scanDigest("another receipt") } });
    expectError(secondReceipt, 409, "CONFLICT", "a second receipt");
    check(fieldCodes(secondReceipt).includes("receipt/exists"), "the refusal names receipt/exists", fieldCodes(secondReceipt));
    const noticePath = (id: string): string => `${provisionsPath}/${id}/notice`;
    const noFlag = await http("PUT", noticePath(ep.id), { ...asRep, body: { noticeFrom: wholeIso(Date.now() - 60_000) } });
    expectError(noFlag, 422, "VALIDATION_FAILED", "a notice without the secrecy flag (a missing flag is never read as no secrecy)");
    check(fieldCodes(noFlag).includes("secrecy/type"), "the refusal names secrecy/type", fieldCodes(noFlag));
    const secret = expectStatus(
      await http("PUT", noticePath(ep.id), { ...asRep, body: { noticeFrom: wholeIso(Date.now() - 60_000), secrecy: true } }),
      200,
      "a secrecy duty hides the emergency provision"
    );
    equal([secret.secrecy, secret.visibleToPerson], [true, false], "hidden whatever the date says");
    equal((await recordsOf(author, "P9 author's records under the secrecy duty")).json.provisions, [], "the author sees no provision while a secrecy duty holds");
    equal((await recordsOf(responder, "P9 responder's records under the secrecy duty")).json.provisions, [], "neither does the responder");
    const opened = expectStatus(
      await http("PUT", noticePath(wp.id), { ...asRep, body: { noticeFrom: wholeIso(Date.now() - 60_000), secrecy: false } }),
      200,
      "the warrant becomes visible from a date that has come"
    );
    equal(opened.visibleToPerson, true, "visible now");
    const authorWarrant = await recordsOf(author, "P9 author's records after the warrant's notice");
    equal(
      (authorWarrant.json.provisions as Json[]).map((p) => [p.basis, p.items]),
      [["WARRANT", ["ORIGIN", "TEXT"]]],
      "the author sees the warrant: their origin records and a text left (each kind once)"
    );
    // The person's own origin records name their own letters (P11); the provision entry names neither paper nor record.
    check(
      !authorWarrant.text.includes(`WAR-${tag}`) && !JSON.stringify(authorWarrant.json.provisions).includes(troubling.id),
      "the document number and the records stay out of my records"
    );
    equal((await recordsOf(responder, "P9 responder's records after the warrant's notice")).json.provisions, [], "the warrant named nothing of the responder's");
    const detail = expectStatus(await get(`${provisionsPath}/${wp.id}`, asRep), 200, "one provision with its items");
    equal(
      [keysOf(detail), (detail.items as Json[]).map((i) => i.id), detail.provision.visibleToPerson],
      [["items", "provision"], (warrant.items as Json[]).map((i) => i.id), true],
      "the provision and its items again, never the bundle"
    );
    check(
      !JSON.stringify(detail).includes("BEGIN 46HZ SEALED") && !JSON.stringify(detail).includes("BEGIN PGP") && !("bundleBase64" in detail),
      "no sealed value and no bundle is ever shown again"
    );

    // A preservation request: a letter deleted meanwhile leaves a copy nobody sees, until the request ends.
    const held = await submit(holder, P9_HELD, "P9 letter under a preservation request");
    await moderate(held.id, "APPROVED", "sealed server: MODERATOR approves the held letter");
    const holderBefore = await recordsOf(holder, "P9 holder's records before the preservation request");
    const hold = expectStatus(
      await post(`${REQUESTS_PATH}/holds`, {
        ...asRep,
        body: { agency, documentNumber: `KEEP-${tag}`, requestSha256: scanDigest("preservation request"), targets: [{ targetType: "LETTER", targetId: held.id }] }
      }),
      201,
      "a preservation request for the letter (it opens nothing)"
    );
    const holderDuring = await recordsOf(holder, "P9 holder's records during the preservation request");
    equal(holderDuring.text, holderBefore.text, "the request changes nothing in the person's records (byte for byte)");
    const heldDetail = expectStatus(await get(`/api/v1/letters/${held.id}`, { user: holder, baseUrl: url }), 200, "the author reads the held letter");
    equal(heldDetail.retainedOnDelete, false, "the author is told nothing is kept on delete: a preservation request never shows");
    const deleted = await http("DELETE", `/api/v1/letters/${held.id}`, { user: holder, baseUrl: url });
    check(deleted.status === 204, "the author deletes the held letter (204, like any delete)", deleted.status);
    const holderAfter = await recordsOf(holder, "P9 holder's records after the delete");
    equal(holderAfter.json.sealedCopies, [], "the copy kept for the request is not listed (it exists for the request only)");
    const heldOverview = expectStatus(await get(REQUESTS_PATH, asRep), 200, "the overview after the delete");
    const heldHold = (heldOverview.holds as Json[]).find((h) => h.id === hold.id);
    const copyTarget = (heldHold?.targets as Json[] | undefined)?.find((t) => t.targetType === "SEALED_COPY");
    check(copyTarget && typeof copyTarget.targetId === "string", "the request now also names the sealed copy kept of the deleted letter", heldHold?.targets);
    const copyId = String(copyTarget.targetId);
    const staffView = await get("/api/v1/admin/compliance?limit=50", asMod);
    expectStatus(staffView, 200, "sealed server: the compliance overview");
    check(!staffView.text.includes(copyId) && !holderAfter.text.includes(copyId), "neither staff nor the author see the copy kept for the request");
    const copied = expectStatus(
      await post(provisionsPath, {
        ...asRep,
        body: { ...warrantPaper, documentNumber: `WAR-2-${tag}`, targets: [{ targetType: "LETTER", targetId: held.id, text: true }] }
      }),
      201,
      "a warrant for the deleted letter's text carries the sealed copy kept for the request"
    );
    equal(
      (copied.items as Json[]).map((i) => [i.kind, i.targetType, i.targetId, i.recordId, i.userId]),
      [["SEALED_COPY", "LETTER", held.id, copyId, holder.id]],
      "the item is the sealed copy, as it is stored"
    );
    const copiedBundle = checkBundle("the sealed-copy bundle", copied, seal, "WARRANT");
    equal(copiedBundle.manifest.items[0]?.reason, "PRESERVATION_HOLD", "the manifest says why the copy exists (a preservation request)");
    const ended = expectStatus(await post(`${REQUESTS_PATH}/holds/${hold.id}/release`, asRep), 200, "the representative ends the preservation request");
    equal([ended.active, ended.end], [false, "RELEASED"], "ended");
    const gone = await post(provisionsPath, {
      ...asRep,
      body: { ...warrantPaper, documentNumber: `WAR-3-${tag}`, targets: [{ targetType: "LETTER", targetId: held.id, text: true }] }
    });
    expectError(gone, 422, "VALIDATION_FAILED", "the deleted letter's text after the request ended");
    check(fieldCodes(gone).includes("targets[0]/text_unavailable"), "the copy kept only for the request is gone with it (text_unavailable)", fieldCodes(gone));

    // The register of the sealed server, checked from outside and at the console.
    const { items: entries, verification } = await registerEntries("sealed server register", asRep, 0);
    equal(
      entries.map((e) => e.kind),
      ["PROVISION", "PROVISION", "RECEIPT", "NOTICE_UPDATED", "NOTICE_UPDATED", "PRESERVATION", "PROVISION", "PRESERVATION_RELEASED"],
      "sealed server: every step in order, nothing for a refused one"
    );
    checkChain("sealed server register", entries, { seq: 0, hash: REGISTER_GENESIS });
    equal(
      [verification.ok, verification.headSeq, verification.headHash],
      [true, entries.length, entries[entries.length - 1].entryHash],
      "sealed server: the server's chain check agrees"
    );
    equal(entries[0].entryHash, emergency.entry.entryHash, "the entry handed out with the bundle is the register's first entry");
    equal(
      entries[0].payload,
      {
        agency,
        ground: "EMERGENCY",
        documentNumber: `EMG-${tag}`,
        items: [
          { kind: "ORIGIN", targetType: "LETTER", targetId: letter.id },
          { kind: "ORIGIN", targetType: "REPLY", targetId: replyId }
        ],
        bundleSha256: ep.bundleSha256,
        signer: seal.signerFingerprint,
        recipients: seal.recipientFingerprints,
        noticeFrom: isoSecs(ep.noticeFrom),
        secrecy: false
      },
      "the provision's entry: agency, ground, document number, items, bundle SHA-256, keys and the notice"
    );
    equal(
      [entries[2].payload.receiptSha256, entries[2].caseId, entries[3].payload.secrecy, entries[4].caseId],
      [scanDigest("completion receipt").toLowerCase(), ep.id, true, wp.id],
      "the receipt and each notice change are entries of their provision"
    );
    const sealedRegister = JSON.stringify(entries);
    check(
      sealedOnly.every((value) => !sealedRegister.includes(value)) &&
        !sealedRegister.includes("BEGIN 46HZ SEALED") &&
        !sealedRegister.includes("BEGIN PGP"),
      "the register holds no address, device, text or sealed value"
    );
    const report = expectStatus(
      await get(`${REQUESTS_PATH}/report?from=${encodeURIComponent(wholeIso(refs.runStartedMs - DAY_MS))}&to=${encodeURIComponent(wholeIso(Date.now() + DAY_MS))}`, asRep),
      200,
      "sealed server: counts for the half-yearly report"
    );
    equal(
      [report.provisionsByGround, report.itemsByKind, report.people, report.preservationRequests],
      [{ COURT_APPROVED_REQUEST: 0, COURT_ORDER: 0, EMERGENCY: 1, WARRANT: 2 }, { ORIGIN: 4, SEALED_COPY: 1, TEXT: 1 }, 3, 1],
      "three provisions (one emergency, two warrants), six items of three people, one preservation request"
    );
    equal(
      report.entriesByKind,
      {
        NOTICE_UPDATED: 2,
        PRESERVATION: 1,
        PRESERVATION_EXPIRED: 0,
        PRESERVATION_EXTENDED: 0,
        PRESERVATION_RELEASED: 1,
        PROVISION: 3,
        RECEIPT: 1
      },
      "every register entry is counted by its kind"
    );

    const verifyRun = await runServerCli(server, ["verify-register", "--json"]);
    check(verifyRun.code === 0 && JSON.parse(verifyRun.stdout).ok === true, "sealed server: hz-server verify-register (exit 0)", verifyRun.stderr.trim() || verifyRun.code);
    equal(seal.recipientFingerprints.length, 1, "the sealed server seals to one representative's key");
    if (representativeKey) {
      equal(seal.recipientFingerprints[0], representativeKey.fingerprint, "the sealed server seals to the key hz-unseal made");
    }

    // Offline, on the key PC: hz-unseal opens each bundle in memory with one unlock and checks every item against
    // the signed manifest; a forged manifest is refused and nothing is written.
    if (representativeKey) {
      for (const [label, answer, bundle] of [
        ["the emergency bundle", emergency, emergencyBundle],
        ["the warrant bundle", warrant, warrantBundle],
        ["the sealed-copy bundle", copied, copiedBundle]
      ] as const) {
        const bundlePath = join(server.dir, String(answer.bundleFileName));
        writeFileSync(bundlePath, bundle.bytes);
        const outDir = join(server.dir, `opened-${answer.provision.id}`);
        const opened = await runProcess(
          unsealBin,
          ["open", "--bundle", bundlePath, "--signer", signerPublic, "--secret", representativeKey.secret, "--out", outDir, "--passphrase-stdin", "--json"],
          server.dir,
          cleanEnvironment(),
          "hz-unseal open --bundle",
          `${representativeKey.passphrase}\n`
        );
        check(opened.code === 0, `hz-unseal open --bundle: ${label} opens with the representative's key (exit 0)`, opened.stderr.trim() || opened.code);
        check(
          !opened.stdout.includes(representativeKey.passphrase) && !opened.stderr.includes(representativeKey.passphrase),
          `${label}: the passphrase is never printed`
        );
        let result: Json = null;
        try {
          result = JSON.parse(opened.stdout);
        } catch {
          throw new CheckError(`${label}: hz-unseal open --bundle --json printed no JSON: ${short(opened.stdout)}`);
        }
        equal([result.schema, result.command, result.ok], ["hz-unseal-v3", "open-bundle", true], `${label}: hz-unseal-v3 open-bundle answers ok`);
        const items = (result.result?.items ?? []) as Json[];
        equal(
          items.map((item) => [item.itemId, item.status]),
          (answer.items as Json[]).map((item) => [item.id, "MATCH"]),
          `${label}: every item matches the signed manifest (MATCH)`
        );
        const files = result.result?.files ?? {};
        check(
          ["provision", "request", "receipt"].every((key) => typeof files[key] === "string" && existsSync(join(outDir, String(files[key])))) &&
            Array.isArray(files.records) &&
            files.records.length === items.length,
          `${label}: the verified records and the three documents are written`,
          files
        );
      }
      const forged = JSON.parse(emergencyBundle.text);
      const original = String(forged.manifest);
      forged.manifest = original.replace(`"documentNumber":"EMG-${tag}"`, `"documentNumber":"EMG-${tag}-X"`);
      check(forged.manifest !== original, "a forged copy of the bundle names another document number");
      const forgedPath = join(server.dir, "forged-bundle.json");
      writeFileSync(forgedPath, `${JSON.stringify(forged, null, 2)}\n`);
      const forgedOut = join(server.dir, "forged");
      const refused = await runProcess(
        unsealBin,
        ["open", "--bundle", forgedPath, "--signer", signerPublic, "--secret", representativeKey.secret, "--out", forgedOut, "--passphrase-stdin"],
        server.dir,
        cleanEnvironment(),
        "hz-unseal open --bundle",
        `${representativeKey.passphrase}\n`
      );
      check(refused.code !== 0 && /do not open or hand over/.test(refused.stderr), "hz-unseal refuses a bundle whose manifest was changed (the signature no longer matches)", refused.stderr.trim() || refused.code);
      check(!existsSync(forgedOut), "nothing is written for a forged bundle");
    } else {
      info("hz-unseal is not built next to hz-server (cargo build -p hz-unseal): opening the bundles is skipped");
    }

    // The database itself refuses to change the register; a change made behind the triggers' back is found.
    await stopServerProcess(server);
    stopped = true;
    const sqlite = await import("node:sqlite");
    const db = new sqlite.DatabaseSync(String(server.env.HZ_DATABASE_PATH));
    try {
      const count = (sql: string, ...params: string[]): number => Number((db.prepare(sql).get(...params) as { n: number | bigint }).n);
      equal(
        [
          count("SELECT COUNT(*) AS n FROM disclosure_register"),
          count("SELECT COUNT(*) AS n FROM disclosure_cases"),
          count("SELECT COUNT(*) AS n FROM disclosure_items"),
          count("SELECT COUNT(*) AS n FROM sealed_items WHERE letter_id = ?", held.id)
        ],
        [entries.length, 3, 6, 0],
        "the database holds the register, three provisions with six items, and no copy of the released letter"
      );
      const firstRow = db.prepare("SELECT payload, entry_hash FROM disclosure_register WHERE seq = 1").get() as { payload: string; entry_hash: string };
      const forgedHash = "f".repeat(64);
      for (const [sql, label] of [
        ["UPDATE disclosure_register SET payload = '{}' WHERE seq = 1", "UPDATE"],
        [`DELETE FROM disclosure_register WHERE seq = ${entries.length}`, "DELETE"],
        [
          `INSERT OR REPLACE INTO disclosure_register (seq, id, kind, created_at, payload, prev_hash, entry_hash) VALUES (1, 'forged-${tag}', 'RECEIPT', 0, '{}', '${REGISTER_GENESIS}', '${forgedHash}')`,
          "INSERT OR REPLACE over the first entry"
        ],
        [
          `INSERT INTO disclosure_register (seq, id, kind, created_at, payload, prev_hash, entry_hash) VALUES (${entries.length + 5}, 'forged-${tag}', 'RECEIPT', 0, '{}', '${REGISTER_GENESIS}', '${forgedHash}')`,
          "INSERT behind a gap"
        ]
      ] as const) {
        let refusal = "";
        try {
          db.exec(sql);
        } catch (error) {
          refusal = (error as Error).message;
        }
        check(/append-only/.test(refusal), `the database refuses a direct ${label} of the register (trigger)`, refusal || "it was accepted");
      }
      const firstAfter = db.prepare("SELECT payload, entry_hash FROM disclosure_register WHERE seq = 1").get() as { payload: string; entry_hash: string };
      equal(
        [count("SELECT COUNT(*) AS n FROM disclosure_register"), firstAfter.payload, firstAfter.entry_hash],
        [entries.length, firstRow.payload, firstRow.entry_hash],
        "the register is unchanged after the refused statements"
      );
      // Someone who can drop a trigger can change an entry, but not without breaking the chain.
      db.exec("DROP TRIGGER disclosure_register_no_update");
      db.exec(`UPDATE disclosure_register SET payload = '{"note":"changed outside the server"}' WHERE seq = 3`);
    } finally {
      db.close();
    }
    const broken = await runServerCli(server, ["verify-register", "--json"]);
    let brokenJson: Json = null;
    try {
      brokenJson = JSON.parse(broken.stdout);
    } catch {
      brokenJson = null;
    }
    equal(
      [broken.code, brokenJson?.ok, brokenJson?.verified, brokenJson?.headSeq, brokenJson?.faultSeq],
      [1, false, 2, 2, 3],
      "hz-server verify-register finds the entry changed behind the triggers' back (exit 1, entry 3; entries 1 and 2 still verify)"
    );
    const brokenText = await runServerCli(server, ["verify-register"]);
    check(brokenText.code === 1 && brokenText.stdout.includes("does NOT verify at entry 3"), "verify-register says so as text", brokenText.stdout.trim() || brokenText.code);
  } finally {
    if (server) {
      if (!stopped) await stopServerProcess(server);
      if (ctx.options.keepTemp) {
        log(`Temporary directory kept: ${server.dir} (server log: ${server.logPath})`);
      } else {
        try {
          rmSync(server.dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
        } catch (error) {
          log(`(could not remove ${server.dir}: ${(error as Error).message})`);
        }
      }
    }
  }
}

async function main(argv: string[]): Promise<number> {
  let options: Options | null;
  try {
    options = parseOptions(argv);
  } catch (error) {
    process.stderr.write(`verify_backend: ${(error as Error).message}\n${HELP}\n`);
    return 2;
  }
  if (!options) {
    process.stdout.write(`${HELP}\n`);
    return 0;
  }
  jsonMode = options.json;
  requestTimeoutMs = options.timeoutMs;
  const started = performance.now();
  let spawned: Spawned | null = null;
  const ctx: Context = {
    options,
    spawned: null,
    adminWords: options.admin,
    moderatorWords: options.moderator,
    counselorWords: options.counselor,
    adminPasskey: null,
    moderatorPasskey: null,
    counselorPasskey: null,
    runNickname: `verify run ${randomBytes(3).toString("hex")}`,
    engine: "unknown",
    restoreDelaySeconds: null,
    admin: "",
    moderator: "",
    counselor: "",
    adminAccount: null,
    moderatorAccount: null,
    counselorAccount: null,
    cnEnabled: false,
    offlineAi: false
  };
  let ok = false;
  let failure: string | null = null;
  try {
    if (options.baseUrl) {
      const host = new URL(options.baseUrl).hostname;
      const loopback = ["127.0.0.1", "localhost", "[::1]", "::1"].includes(host);
      if (!loopback && !options.allowRemote) {
        throw new UsageError(`refusing to create test data on ${host}; pass --allow-remote for a non-loopback development server`);
      }
      baseUrl = options.baseUrl;
      passkeyOrigin = options.origin ?? browserOrigin(baseUrl);
      log(`Verifying the running server at ${baseUrl} (passkeys claim the origin ${passkeyOrigin})`);
    } else {
      log(`Starting hz-server (${options.databaseUrl ? "postgres" : "embedded"} engine, no AI keys)…`);
      spawned = await startServer(options);
      ctx.spawned = spawned;
      ctx.adminWords = DEV_ADMIN.words;
      ctx.moderatorWords = DEV_MODERATOR.words;
      ctx.counselorWords = DEV_COUNSELOR.words;
      ctx.offlineAi = true;
      baseUrl = spawned.url;
      passkeyOrigin = browserOrigin(baseUrl);
      log(`hz-server is listening on ${baseUrl} (passkeys claim the origin ${passkeyOrigin})`);
    }
    await verify(ctx);
    ok = true;
    log("\nALL ARCHITECTURE & BACKEND INTEGRITY CHECKS PASSED SUCCESSFULLY!");
  } catch (error) {
    if (error instanceof UsageError) {
      process.stderr.write(`verify_backend: ${error.message}\n`);
      for (const stream of openStreams) stream.close();
      if (spawned) await stopServer(spawned, options.keepTemp);
      return 2;
    }
    failure = error instanceof StepFailure ? `${error.step}: ${error.message}` : (error as Error).message;
    log(`\nVerification Failed: ${failure}`);
    if (spawned) log(`--- hz-server log (tail) ---\n${tail(spawned.logPath)}`);
  } finally {
    for (const stream of openStreams) stream.close();
    if (ctx.restoreDelaySeconds !== null && ctx.admin) {
      const res = await http("PUT", "/api/v1/admin/settings", {
        staff: ctx.admin,
        body: { deliveryDelaySeconds: ctx.restoreDelaySeconds }
      }).catch(() => null);
      log(res?.status === 200 ? `restored deliveryDelaySeconds ${ctx.restoreDelaySeconds}` : "could not restore deliveryDelaySeconds");
    }
    if (!ok && !spawned && ctx.admin && created.staff.length > 0) {
      // A failed run against an existing server: its throwaway staff accounts must not stay usable.
      const failed = await disableCreatedStaff(ctx).catch(() => created.staff);
      log(failed.length === 0 ? `disabled the run's ${created.staff.length} staff accounts` : `could not disable staff accounts ${failed.join(", ")}`);
    }
    if (!ok && !spawned && ctx.admin) {
      const kept = await removeRunPasskeys(ctx).catch(() => ["(not checked)"]);
      if (kept.length > 0) log(`passkeys of this run kept on the configured accounts: ${kept.join(", ")}`);
    }
    if (spawned) await stopServer(spawned, options.keepTemp || !ok);
  }
  if (options.json) {
    const summary = {
      ok,
      baseUrl,
      engine: ctx.engine,
      durationMs: Math.round(performance.now() - started),
      steps,
      calls: calls.length,
      created,
      ...(failure ? { error: failure } : {})
    };
    process.stdout.write(`${JSON.stringify(summary, null, 2)}\n`);
  } else {
    log(`(${calls.length} HTTP calls in ${Math.round(performance.now() - started)} ms on the ${ctx.engine} engine)`);
  }
  return ok ? 0 : 1;
}

process.exitCode = await main(process.argv.slice(2));
