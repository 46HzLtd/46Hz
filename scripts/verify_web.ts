#!/usr/bin/env node
// verify_web.ts — end-to-end check of the web client against a real hz-server (zero dependencies, Node >= 24).
//
// 1. Builds the standalone Next server (apps/web/.next/standalone) with HZ_SERVER_URL pointing at a fresh hz-server
//    (rewrites are frozen at build time), unless --skip-build.
// 2. Starts hz-server (debug build, temporary embedded DB, deliveryDelaySeconds = 0, CN support on, no AI keys, the
//    relying party `localhost` with the page origin as its only origin) and the standalone server, both listening on
//    127.0.0.1 only. The pages' origin is `http://localhost:<port>` (passkeys never take an IP address).
// 3. Drives the browser-visible HTTP flow through the Next origin with per-actor cookie jars, `Origin` and
//    `X-Hz-Client: web` like a browser, and a software passkey (scripts/passkey.ts) where a browser would ask for one:
//    every page route, onboarding (cookie, no token in the body), preview → confirm → the seeded development admin
//    enrolls a passkey with its public words and signs in with it (cookie; the words alone sign nobody in, an
//    assertion made on another origin is refused) → moderation (the log
//    names the acting account) → second user's pool → claim → coach → submit → reply approval → the author's inbox
//    shows the reply and the author's SSE stream (through the Next proxy) receives it. The author's passage comment
//    carries a Chromium page's client hints: staff see its OS family and never the model. Onboarding needs the
//    separate consent to the processing of sensitive information, and an "under 14" answer is refused with nothing
//    stored (P10); "My records" (`/session/records`, P11) shows each person only their own records, nothing that is
//    sealed, and is answered for a suspended user too. Requests from authorities (P9, `/admin/requests`) answer
//    only the account `hz-server staff representative` marked: a preservation request extends once, releases and
//    never shows in the writer's "My records"; refused provisions record nothing; the register chains every entry
//    and the half-year counts match. The privacy policy (P12): `/privacy` prerenders its static text, and the facts
//    it prints come from `/config/public` (retention numbers always; company facts only once the admin saved them,
//    trimmed; a region or date the policy cannot state is refused). Personal staff accounts and their passkeys end
//    to end in browser sessions: the admin creates a moderator (`/admin/staff`), its three enrollment words enroll
//    one passkey once, the holder adds a synced passkey after a fresh check, renames it, removes the first (other
//    sessions end) but never the last, the admin lists and removes passkeys and resets the account (new words enroll
//    again); the retired passcode and words sign-in bodies are refused. The counselor pool: the development counselor
//    (`counselor` / `local dev counselor`) enrolls, moderates nothing, and answers the letter of someone aged 14 to 17
//    (an empty pool and a refused claim for them, `counsel.letter` on the counselor's stream, the masked text only,
//    one reply per counselor, delivered to the writer's inbox); `/admin/counsel` is a page. Connection diagnosis (`/diagnosis`,
//    `/api/v1/diagnosis`, `/api/v1/diagnosis/ping`, `/api/v1/diagnosis/stream`) is checked for both visitors and
//    signed-in sessions (no-store, loopback IP checked without printing it, unique UA & Client Hints echoed and
//    absent from Next and hz-server logs).
// 4. --embedded additionally builds `hz-server --features embed-web` (embeds apps/web/out; run
//    `npm run build:export -w apps/web` first), checks the static-export serving rules (spec-web §9.14), connection
//    diagnosis (`/diagnosis` & `/api/v1/diagnosis*`), and a passkey enrollment and sign-in on the server's own origin.
//
// Exit code 0 = every check passed. Letter text, codes, words, credentials, tokens and IPs are never printed.
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { createWriteStream, cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync, type WriteStream } from "node:fs";
import { randomBytes, randomUUID } from "node:crypto";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { SoftPasskey, type CeremonyOverrides } from "./passkey.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const WEB_ROOT = join(REPO_ROOT, "apps", "web");
const STANDALONE_DIR = join(WEB_ROOT, ".next", "standalone", "apps", "web");
const EXE = process.platform === "win32" ? ".exe" : "";

interface Options {
  skipBuild: boolean;
  embedded: boolean;
  keep: boolean;
  serverBin: string | null;
}

class CheckError extends Error {}

function parseOptions(argv: string[]): Options | null {
  const options: Options = { skipBuild: false, embedded: false, keep: false, serverBin: null };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--help" || arg === "-h") return null;
    else if (arg === "--skip-build") options.skipBuild = true;
    else if (arg === "--embedded") options.embedded = true;
    else if (arg === "--keep") options.keep = true;
    else if (arg === "--server-bin") options.serverBin = argv[++i] ?? null;
    else throw new CheckError(`unknown option ${arg} (see --help)`);
  }
  return options;
}

const HELP = `Usage: node scripts/verify_web.ts [--skip-build] [--embedded] [--keep] [--server-bin <path>]
  --skip-build   reuse apps/web/.next/standalone (its rewrite target must be free: read from routes-manifest.json)
  --embedded     also build and check hz-server --features embed-web (serves apps/web/out)
  --keep         keep the temporary directories and logs
  --server-bin   hz-server binary (default target/debug/hz-server${EXE}, honors CARGO_TARGET_DIR, built with cargo when missing)`;

let failures = 0;
const log = (line = "") => console.log(line);
const pass = (label: string) => log(`  ok   ${label}`);
function check(condition: unknown, label: string, detail?: string): void {
  if (condition) {
    pass(label);
    return;
  }
  failures += 1;
  log(`  FAIL ${label}${detail ? ` — ${detail}` : ""}`);
}
function must(condition: unknown, label: string, detail?: string): void {
  if (!condition) throw new CheckError(`${label}${detail ? ` — ${detail}` : ""}`);
  pass(label);
}

const secret = (bytes = 32) => randomBytes(bytes).toString("base64");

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

/**
 * Parent environment without anything that could configure AI providers, staff or storage (the retired
 * ADMIN_PASSCODE / MODERATOR_PASSCODE are still filtered: a stale value in a developer's shell must not matter).
 */
function cleanEnvironment(): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (value === undefined) continue;
    const upper = key.toUpperCase();
    if (/^(HZ_|GEMINI_|OPENAI_|AI_|NEXT_PUBLIC_)/.test(upper)) continue;
    if (["ADMIN_PASSCODE", "MODERATOR_PASSCODE", "DATABASE_URL", "RUST_LOG", "PORT", "HOSTNAME"].includes(upper)) continue;
    env[key] = value;
  }
  return env;
}

function tail(path: string, lines = 30): string {
  try {
    return readFileSync(path, "utf8").split(/\r?\n/).slice(-lines).join("\n");
  } catch {
    return "(no log)";
  }
}

interface Proc {
  name: string;
  child: ChildProcess;
  logPath: string;
  log: WriteStream;
}

const procs: Proc[] = [];
const tempDirs: string[] = [];

function startProcess(name: string, command: string, args: string[], cwd: string, env: Record<string, string>, dir: string): Proc {
  const logPath = join(dir, `${name}.log`);
  const stream = createWriteStream(logPath);
  const child = spawn(command, args, { cwd, env, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  child.stdout?.pipe(stream, { end: false });
  child.stderr?.pipe(stream, { end: false });
  const proc = { name, child, logPath, log: stream };
  procs.push(proc);
  return proc;
}

async function waitHttp(proc: Proc, url: string, ok: (status: number) => boolean, timeoutMs = 90_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    if (proc.child.exitCode !== null) throw new CheckError(`${proc.name} exited during startup:\n${tail(proc.logPath)}`);
    try {
      const res = await fetch(url, { signal: AbortSignal.timeout(2000) });
      await res.arrayBuffer();
      if (ok(res.status)) return;
    } catch {
      // not listening yet
    }
    if (Date.now() > deadline) throw new CheckError(`${proc.name} not ready within ${timeoutMs / 1000} s:\n${tail(proc.logPath)}`);
    await sleep(200);
  }
}

async function stopAll(keep: boolean): Promise<void> {
  for (const proc of procs.reverse()) {
    if (proc.child.exitCode === null && proc.child.signalCode === null) {
      const exited = new Promise<void>((done) => proc.child.once("exit", () => done()));
      proc.child.kill();
      await Promise.race([exited, sleep(10_000)]);
    }
    proc.log.end();
  }
  for (const dir of tempDirs) {
    if (keep) {
      log(`(kept ${dir})`);
      continue;
    }
    try {
      rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    } catch {
      log(`(could not remove ${dir})`);
    }
  }
}

// ───────────────────────────── hz-server ─────────────────────────────

interface StaffLogin {
  loginId: string;
  /** The account's enrollment words (a development account's are public and never used up in development). */
  passphrase: string;
  /** The software passkey the run enrolled for it, once it did. */
  passkey: SoftPasskey | null;
}

interface Hz {
  url: string;
  /** The development accounts a development start seeds (`admin` / `moderator` / `counselor`). */
  admin: StaffLogin;
  moderator: StaffLogin;
  counselor: StaffLogin;
  proc: Proc;
  /** The binary, environment and folder of the running server: console commands (`hz-server staff …`) use them. */
  bin: string;
  env: Record<string, string>;
  dir: string;
}

/** Seeded by every development start of hz-server (disabled at a production start); their words only enroll a passkey. */
const devAdmin = (): StaffLogin => ({ loginId: "admin", passphrase: "local dev admin", passkey: null });
const devModerator = (): StaffLogin => ({ loginId: "moderator", passphrase: "local dev moderator", passkey: null });
const devCounselor = (): StaffLogin => ({ loginId: "counselor", passphrase: "local dev counselor", passkey: null });

function ensureServerBin(options: Options, features: string[] = []): string {
  if (options.serverBin && features.length === 0) return resolve(options.serverBin);
  const baseTarget = process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(REPO_ROOT, "target");
  const targetDir = features.length ? join(baseTarget, "embed-web") : baseTarget;
  const bin = join(targetDir, "debug", `hz-server${EXE}`);
  if (features.length === 0 && existsSync(bin)) return bin;
  log(`building hz-server${features.length ? ` --features ${features.join(",")}` : ""} (cargo)…`);
  const args = ["build", "-q", "-p", "hz-server", ...(features.length ? ["--features", features.join(","), "--target-dir", targetDir] : [])];
  const result = spawnSync("cargo", args, { cwd: REPO_ROOT, stdio: ["ignore", "ignore", "pipe"], encoding: "utf8", shell: false });
  if (result.status !== 0 || !existsSync(bin)) {
    throw new CheckError(`cargo ${args.join(" ")} failed:\n${(result.stderr ?? "").split(/\r?\n/).slice(-20).join("\n")}`);
  }
  return bin;
}

/**
 * Starts hz-server in development with the relying party the pages use: id `localhost`, the one page origin
 * (`HZ_WEBAUTHN_ORIGINS`, so an assertion made on any other origin is refused).
 */
async function startHz(bin: string, port: number, pageOrigin: string, corsOrigins: string[], label: string): Promise<Hz> {
  const dir = mkdtempSync(join(tmpdir(), `46hz-verify-web-${label}-`));
  tempDirs.push(dir);
  const settingsPath = join(dir, "settings.toml");
  // Every staff sign-in, enrollment and passkey change of the run comes from the one loopback address behind the
  // Next proxy, and the admin-login limiter counts each enrollment (its options too), sign-in and added passkey,
  // successes included: give the run room for its few dozen.
  writeFileSync(
    settingsPath,
    "# verify_web.ts: immediate delivery, CN support directory visible, room for the run's staff sign-ins\n[delivery]\ndelivery_delay_seconds = 0\n\n[support_resources]\nenable_china_support_info = true\n\n[security.admin_login]\nmax_requests = 80\nwindow_seconds = 300\n",
    "utf8"
  );
  const env: Record<string, string> = {
    ...cleanEnvironment(),
    HZ_ENV: "development",
    HZ_BIND: `127.0.0.1:${port}`,
    HZ_SERVER_ID: `verify-web-${label}`,
    HZ_SETTINGS_PATH: settingsPath,
    HZ_SETTINGS_OVERRIDE_PATH: join(dir, ".settings.override.json"),
    HZ_SESSION_SECRET: secret(48),
    HZ_MIGRATION_CODE_PEPPER: secret(32),
    HZ_SETTINGS_ENCRYPTION_KEY: secret(32),
    HZ_CORS_ORIGINS: corsOrigins.join(","),
    HZ_WEBAUTHN_RP_ID: "localhost",
    HZ_WEBAUTHN_ORIGINS: pageOrigin,
    HZ_DB_ENGINE: "embedded",
    HZ_DATABASE_PATH: join(dir, "data", "46hz.db"),
    HZ_LOG_FORMAT: "pretty",
    RUST_LOG: "warn"
  };
  const proc = startProcess(`hz-server-${label}`, bin, ["serve"], dir, env, dir);
  const url = `http://127.0.0.1:${port}`;
  await waitHttp(proc, `${url}/api/v1/health`, (status) => status === 200, 60_000);
  return { url, admin: devAdmin(), moderator: devModerator(), counselor: devCounselor(), proc, bin, env, dir };
}

interface CliResult {
  code: number;
  stdout: string;
  stderr: string;
}

/**
 * `hz-server <args…>` next to the running server (its binary, environment and folder: the same database). The output
 * is kept for checks and never printed.
 */
async function runServerCli(hz: Hz, args: string[]): Promise<CliResult> {
  return await new Promise((done, fail) => {
    const child = spawn(hz.bin, args, { cwd: hz.dir, env: hz.env, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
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
      fail(new CheckError(`hz-server ${args.slice(0, 2).join(" ")} did not start: ${error.message}`));
    });
    child.once("close", (code) => {
      clearTimeout(timer);
      done({ code: code ?? -1, stdout, stderr });
    });
  });
}

// ───────────────────────────── browser-like HTTP ─────────────────────────────

/**
 * One browser profile: its own cookie jar; same-origin requests carry `Origin` like fetch() does. The page origin is
 * `http://localhost:<port>` (WebAuthn never takes an IP address as the relying party id, and browsers allow passkeys
 * on plain http only for localhost); requests connect to 127.0.0.1, where the servers listen, as a browser resolving
 * localhost to IPv4 would.
 */
class Browser {
  readonly jar = new Map<string, string>();
  readonly origin: string;
  readonly base: string;
  constructor(origin: string) {
    this.origin = origin;
    this.base = origin.replace("//localhost:", "//127.0.0.1:");
  }

  async request(
    method: string,
    path: string,
    init: { body?: unknown; accept?: string; signal?: AbortSignal; headers?: Record<string, string> } = {}
  ) {
    const headers: Record<string, string> = { ...init.headers, accept: init.accept ?? "application/json" };
    if (path.startsWith("/api/")) headers["x-hz-client"] = "web";
    if (method !== "GET" && method !== "HEAD") headers.origin = this.origin;
    if (this.jar.size > 0) headers.cookie = [...this.jar].map(([k, v]) => `${k}=${v}`).join("; ");
    let body: string | undefined;
    if (init.body !== undefined) {
      headers["content-type"] = "application/json";
      body = JSON.stringify(init.body);
    }
    const res = await fetch(this.base + path, {
      method,
      headers,
      body,
      redirect: "manual",
      signal: init.signal ?? AbortSignal.timeout(30_000)
    });
    for (const line of res.headers.getSetCookie()) {
      const [pair] = line.split(";");
      const eq = pair.indexOf("=");
      const name = pair.slice(0, eq).trim();
      const value = pair.slice(eq + 1).trim();
      if (!value || /max-age=0/i.test(line)) this.jar.delete(name);
      else this.jar.set(name, value);
    }
    return res;
  }

  async json(method: string, path: string, expected: number, label: string, body?: unknown) {
    const res = await this.request(method, path, { body });
    const text = await res.text();
    let json: any = null;
    try {
      json = text ? JSON.parse(text) : null;
    } catch {
      json = null;
    }
    const code = json?.error?.code ? ` ${json.error.code}` : "";
    must(res.status === expected, `${label} (${res.status}${code})`, `expected ${expected}`);
    return { res, json };
  }
}

// ───────────────────────────── passkeys ─────────────────────────────

/**
 * A passkey sign-in the way the sign-in page makes it: `POST /admin/login/options` (no account named), the browser's
 * assertion on the page origin (or `presented`, for a negative check), then `POST /admin/login`.
 */
async function passkeyLogin(
  browser: Browser,
  passkey: SoftPasskey,
  label: string,
  expected = 200,
  overrides: CeremonyOverrides & { presented?: string } = {}
) {
  const options = await browser.request("POST", "/api/v1/admin/login/options");
  const optionsJson = await options.json().catch(() => null);
  must(options.status === 200 && typeof optionsJson?.challenge === "string", `${label}: sign-in options (${options.status})`);
  const credential = passkey.assert(optionsJson, overrides.presented ?? browser.origin, overrides);
  return await browser.json("POST", "/api/v1/admin/login", expected, label, { credential });
}

/**
 * Enrolls the first passkey of the account whose enrollment words are `words`, the way the sign-in page does:
 * `POST /admin/enroll/options` with the words, the browser's registration, then `POST /admin/enroll`.
 */
async function enrollPasskey(browser: Browser, words: string, label: string, passkey: SoftPasskey = SoftPasskey.es256(), expected = 200) {
  const optionsRes = await browser.request("POST", "/api/v1/admin/enroll/options", { body: { passphrase: words } });
  const options = await optionsRes.json().catch(() => null);
  must(optionsRes.status === 200 && typeof options?.challenge === "string", `${label}: enrollment options (${optionsRes.status})`);
  const credential = passkey.register(options, browser.origin);
  const result = await browser.json("POST", "/api/v1/admin/enroll", expected, label, { passphrase: words, credential });
  return { ...result, passkey, options, optionsRes };
}

/** Field names that would carry key material, counters or device detail of a passkey (never in an answer). */
const PASSKEY_SECRET_FIELD = /"(publicKey|publicKeyCose|public_key_cose|credentialId|credential_id|signCount|sign_count|aaguid|transports|userHandle|webauthnUserHandle)"\s*:/;

interface SseEvent {
  event: string;
  data: any;
}

async function openStream(browser: Browser, label: string, path = "/api/v1/events/stream") {
  const controller = new AbortController();
  const res = await browser.request("GET", path, { accept: "text/event-stream", signal: controller.signal });
  must(res.status === 200 && (res.headers.get("content-type") ?? "").startsWith("text/event-stream"), `${label}: SSE stream opens through the proxy`);
  const cacheControl = res.headers.get("cache-control") ?? "";
  const events: SseEvent[] = [];
  const reader = res.body!.getReader();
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
          let parsed: any = data.join("\n");
          try {
            parsed = JSON.parse(parsed);
          } catch {
            // keep raw text
          }
          if (data.length > 0 || event !== "message") events.push({ event, data: parsed });
          end = buffer.indexOf("\n\n");
        }
      }
    } catch {
      // aborted
    }
  })();
  return {
    events,
    cacheControl,
    close: () => controller.abort(),
    async wait(name: string, predicate: (data: any) => boolean, timeoutMs: number): Promise<SseEvent | null> {
      const deadline = Date.now() + timeoutMs;
      while (Date.now() < deadline) {
        const found = events.find((e) => e.event === name && predicate(e.data));
        if (found) return found;
        await sleep(100);
      }
      return null;
    }
  };
}

// ───────────────────────────── page checks ─────────────────────────────

function readLocale(locale: string): Record<string, string> {
  return JSON.parse(readFileSync(join(REPO_ROOT, "shared", "locales", `${locale}.json`), "utf8"));
}

const decode = (html: string) =>
  html
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;|&#39;/g, "'");

/** Static routes and a marker each one prerenders (guarded views prerender their loading skeleton). */
function pageRoutes(ko: Record<string, string>, trailingSlash = false): Array<[string, string[]]> {
  const loading = [ko["common.loadingAria"]];
  const id = randomBytes(6).toString("hex");
  return [
    ["/", [ko["home.title"], ko["home.crisisButton"], trailingSlash ? 'href="/diagnosis/"' : 'href="/diagnosis"']],
    ["/onboarding", loading],
    ["/write", loading],
    ["/write/review", loading],
    ["/reply", loading],
    [`/reply/${id}`, loading],
    ["/inbox", loading],
    [`/letters/${id}`, loading],
    ["/settings", loading],
    ["/settings/records", loading],
    ["/support-resources",[ko["resources.title"], 'href="tel:109"', 'href="tel:15889191"']],
    ["/licenses", [ko["license.title"], "GNU AFFERO GENERAL PUBLIC LICENSE"]],
    // The policy prerenders its static text; the live facts load in the browser (until then it says so).
    // The policy speaks under the build's brand name until the live one arrives.
    ["/privacy", [ko["privacy.title"], ko["privacy.aim"].replace("{brand}", readBrandName()), ko["privacy.loading"]]],
    ["/diagnosis", [ko["diagnosis.title"], ko["diagnosis.onlyYouNote"]]],
    ["/admin", loading],
    ["/admin/letters", loading],
    [`/admin/letters/${id}`, loading],
    ["/admin/replies", loading],
    [`/admin/replies/${id}`, loading],
    ["/admin/reports", loading],
    ["/admin/users", loading],
    ["/admin/resources", loading],
    ["/admin/moderation-log", loading],
    ["/admin/access-log", loading],
    ["/admin/compliance", loading],
    ["/admin/requests", loading],
    ["/admin/settings", loading],
    ["/admin/staff", loading],
    ["/admin/account", loading],
    // The counselor console: one static page, a letter opens by `?letter=<id>` (no placeholder route).
    ["/admin/counsel", loading],
    [`/admin/counsel?letter=${id}`, loading]
  ];
}

async function checkPages(browser: Browser, title: string, ko: Record<string, string>, trailingSlash: boolean): Promise<void> {
  for (const [route, markers] of pageRoutes(ko, trailingSlash)) {
    // A query stays after the (export's) trailing slash: `/admin/counsel/?letter=<id>`.
    const [pathname, query] = route.split("?");
    const path = `${trailingSlash && pathname !== "/" ? `${pathname}/` : pathname}${query ? `?${query}` : ""}`;
    const res = await browser.request("GET", path, { accept: "text/html" });
    const html = decode(await res.text());
    const missing = markers.filter((marker) => !html.includes(marker));
    check(
      res.status === 200 && html.includes(`<title>${title}</title>`) && missing.length === 0,
      `GET ${route} → 200 page`,
      res.status !== 200 ? `status ${res.status}` : missing.length ? `missing marker(s): ${missing.length}` : "no title"
    );
  }
  const notFound = await browser.request("GET", `/no-such-page-${randomBytes(3).toString("hex")}`, { accept: "text/html" });
  const notFoundHtml = decode(await notFound.text());
  check(notFound.status === 404 && notFoundHtml.includes(ko["notfound.title"]), "unknown route → 404 not-found page", `status ${notFound.status}`);
}

async function checkSecurityHeaders(browser: Browser, label: string): Promise<void> {
  const res = await browser.request("GET", "/", { accept: "text/html" });
  await res.arrayBuffer();
  const csp = res.headers.get("content-security-policy") ?? "";
  check(csp.includes("default-src 'self'") && csp.includes("frame-ancestors 'none'"), `${label}: CSP on UI responses`);
  const connectSrc = /(?:^|;)\s*connect-src([^;]*)/.exec(csp)?.[1] ?? "";
  check(
    connectSrc.includes("'self'") && !/(?:^|\s)wss?:(?=\s|$)/.test(connectSrc),
    `${label}: CSP connect-src allows no bare ws:/wss: (any host)`,
    `connect-src${connectSrc}`
  );
  // Staff sign in with passkeys on these pages: nothing may switch the WebAuthn features off.
  const permissions = res.headers.get("permissions-policy") ?? "";
  check(
    !/publickey-credentials-(get|create)=\(\s*\)/.test(permissions),
    `${label}: Permissions-Policy leaves passkeys (publickey-credentials-get/create) to the page`,
    permissions
  );
  check(res.headers.get("x-frame-options")?.toUpperCase() === "DENY", `${label}: X-Frame-Options DENY`);
  check(res.headers.get("x-content-type-options") === "nosniff", `${label}: X-Content-Type-Options nosniff`);
  // Pages ask for the device model and OS version that origin records seal (compliance P3, origin records v2).
  check(
    res.headers.get("accept-ch") === "Sec-CH-UA-Model, Sec-CH-UA-Platform-Version",
    `${label}: Accept-CH asks for the device model and OS version`,
    `got ${JSON.stringify(res.headers.get("accept-ch"))}`
  );
}

// ───────────────────────────── the flow ─────────────────────────────

/** The company facts `/config/public` carries for `/privacy` (each absent while its setting is blank). */
const PRIVACY_PUBLIC_FACTS = [
  "operatorName",
  "officerName",
  "contact",
  "aiProcessorName",
  "aiProcessingRegion",
  "aiProcessingCountry",
  "policyEffectiveDate"
] as const;
/** The text settings behind them and their length bounds (`privacyAiProcessingRegion` is a choice, not a length). */
const PRIVACY_FACT_MAX: Record<string, number> = {
  privacyOperatorName: 100,
  privacyOfficerName: 100,
  privacyContact: 200,
  privacyAiProcessorName: 200,
  privacyAiProcessingCountry: 80,
  privacyPolicyEffectiveDate: 10
};

const LETTER =
  "요즘 회사 일이 너무 많아서 밤마다 잠을 설치고 있어요. 누군가에게 털어놓고 싶은데 마땅한 사람이 없어서 이렇게 편지를 써 봐요. 그냥 들어 주기만 해도 고마울 것 같아요.";
const REPLY = "편지 잘 읽었어요. 많이 지치셨겠어요. 오늘 밤은 조금이라도 편히 쉬실 수 있기를 바랄게요.";
const COMMENT = "이 구절을 다시 읽으니 마음이 조금 놓여요.";
/**
 * The User-Agent Client Hints a Chromium page sends with its API calls once `Accept-CH` asked for the model and
 * the platform version. hz-server seals the exact values; staff see the OS family only.
 */
const HINTED_MODEL = "VerifyWeb Phone 46";
const HINTED_OS_VERSION = "14.0.0";
const CLIENT_HINTS = {
  "sec-ch-ua-platform": '"Android"',
  "sec-ch-ua-platform-version": `"${HINTED_OS_VERSION}"`,
  "sec-ch-ua-model": `"${HINTED_MODEL}"`
} as const;

/** One origin record as "My records" shows it (`MyOriginRecord`). */
interface MyOrigin {
  id: string;
  targetType: string;
  letterId: string | null;
  collectedAt: string;
  client: string;
  osFamily: string | null;
  tier: string;
  sealed: boolean;
  keepUntil: string | null;
}

/** Every key of a "My records" origin record, sorted: nothing else may ever appear in one (no network operator: schema 15). */
const MY_ORIGIN_KEYS = "client,collectedAt,id,keepUntil,letterId,osFamily,sealed,targetType,tier";
/** Field names that would carry something sealed, something only staff see, or the network operator nothing records any more. */
const SEALED_FIELD =
  /"(sealedValue|sealedOrigin|sealed_value|ciphertext|signer|recipients|contentDigest|userAgent|deviceModel|address|arrivalAddress|ip|port|os|sealState|troublingReason|troublingSince|targetId|userId|asn|asnName)"\s*:/;

/** `GET /session/records` the way `/settings/records` calls it; the body text is kept to search it for leaks. */
async function myRecords(browser: Browser, who: string, expected = 200): Promise<{ json: any; text: string }> {
  const res = await browser.request("GET", "/api/v1/session/records");
  const text = await res.text();
  let json: any = null;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {
    json = null;
  }
  must(res.status === expected, `My records of the ${who} (${res.status})`, `expected ${expected}`);
  return { json, text };
}

/**
 * Onboarding refusals (P10), each from a fresh browser: an "under 14" answer creates nothing (the web page never
 * sends it, the server refuses it all the same), and no account is made without the consent or with a malformed
 * wording version. None of them leaves a session behind.
 */
async function refusedOnboarding(origin: string, onboardBody: Record<string, unknown>): Promise<void> {
  const child = new Browser(origin);
  const under14 = await child.json("POST", "/api/v1/session/onboard", 403, "an under-14 answer is refused", {
    ...onboardBody,
    ageRange: "UNDER_14"
  });
  check(under14.json?.error?.code === "UNDER_14", "the refusal is UNDER_14");
  check(!child.jar.has("46hz_session"), "an under-14 answer sets no session cookie");
  const childMe = await child.json("GET", "/api/v1/session/me", 200, "/session/me after the under-14 refusal");
  check(childMe.json?.user === null, "no account exists after an under-14 answer");
  await myRecords(child, "refused visitor", 401);

  const fieldCodes = (json: any): string[] =>
    (json?.error?.fields ?? []).map((field: { field?: string; code?: string }) => `${field.field}:${field.code}`);
  const visitor = new Browser(origin);
  const { sensitiveConsent: _consent, ...withoutConsent } = onboardBody;
  void _consent;
  const missing = await visitor.json("POST", "/api/v1/session/onboard", 422, "onboarding without the consent is refused", withoutConsent);
  check(fieldCodes(missing.json).includes("sensitiveConsent:required"), "the missing consent is named (sensitiveConsent: required)");
  const declined = await visitor.json("POST", "/api/v1/session/onboard", 422, "onboarding with a declined consent is refused", {
    ...onboardBody,
    sensitiveConsent: false
  });
  check(fieldCodes(declined.json).includes("sensitiveConsent:required"), "a declined consent is the same refusal");
  const malformed = await visitor.json("POST", "/api/v1/session/onboard", 422, "a malformed consent version is refused", {
    ...onboardBody,
    consentVersion: "no spaces allowed"
  });
  check(fieldCodes(malformed.json).includes("consentVersion:invalid"), "the malformed version is named (consentVersion: invalid)");
  check(!visitor.jar.has("46hz_session"), "a refused onboarding sets no session cookie");
}

async function checkDiagnosis(
  origin: string,
  hz: Hz,
  nextProc: Proc | null,
  signedIn: Browser | null,
  label: string
): Promise<void> {
  const visitor = new Browser(origin);
  const uniqueUa = `VerifyWebDiagUA/${randomBytes(4).toString("hex")}`;
  const uniqueModel = `VerifyDiagModel-${randomBytes(4).toString("hex")}`;

  const visitorRes = await visitor.request("GET", "/api/v1/diagnosis", {
    headers: {
      "user-agent": uniqueUa,
      "sec-ch-ua-model": `"${uniqueModel}"`
    }
  });
  const visitorJson = await visitorRes.json().catch(() => null);
  must(visitorRes.status === 200, `${label}: visitor GET /api/v1/diagnosis (${visitorRes.status})`, "expected 200");
  check((visitorRes.headers.get("cache-control") ?? "").includes("no-store"), `${label}: /diagnosis carries Cache-Control: no-store`);
  check(
    visitorJson?.origin?.ip === "127.0.0.1" && visitorJson?.origin?.ipFamily === "IPV4",
    `${label}: /diagnosis echoes loopback IPV4 origin without printing it`
  );
  check(
    typeof visitorJson?.origin?.port === "number" &&
      visitorJson.origin.port > 0 &&
      visitorJson?.origin?.userAgent === uniqueUa &&
      visitorJson?.origin?.reportedDeviceModel === uniqueModel &&
      visitorJson?.origin?.client === "web",
    `${label}: /diagnosis echoes source port, User-Agent, reported device model and web client`
  );
  check(
    visitorJson?.mailbox == null &&
      typeof visitorJson?.serverTime === "string" &&
      typeof visitorJson?.seal?.keysConfigured === "boolean" &&
      typeof visitorJson?.seal?.addressKnown === "boolean" &&
      !(visitorJson && "udpProbe" in visitorJson),
    `${label}: visitor /diagnosis omits mailbox, reports the seal state and has no UDP probe`
  );
  // The UDP origin probe is gone with its route: an old web client's request gets a JSON 404 and submits without it.
  const probeRes = await visitor.request("POST", "/api/v1/origin-probes");
  const probeJson = await probeRes.json().catch(() => null);
  check(
    probeRes.status === 404 && probeJson?.error?.code === "NOT_FOUND",
    `${label}: the retired POST /api/v1/origin-probes answers 404 NOT_FOUND`,
    `${probeRes.status} ${String(probeJson?.error?.code ?? "")}`
  );

  if (signedIn) {
    const userRes = await signedIn.request("GET", "/api/v1/diagnosis");
    const userJson = await userRes.json().catch(() => null);
    must(userRes.status === 200, `${label}: signed-in GET /api/v1/diagnosis (${userRes.status})`, "expected 200");
    check((userRes.headers.get("cache-control") ?? "").includes("no-store"), `${label}: signed-in /diagnosis carries no-store`);
    check(
      Array.isArray(userJson?.mailbox?.sessions) &&
        userJson.mailbox.sessions.some((item: { current?: boolean }) => item.current === true) &&
        typeof userJson?.mailbox?.counts?.letters === "number" &&
        typeof userJson?.mailbox?.counts?.replies === "number" &&
        typeof userJson?.mailbox?.counts?.comments === "number",
      `${label}: signed-in /diagnosis includes active current session and activity counts`
    );
  }

  const pingRes = await visitor.request("GET", "/api/v1/diagnosis/ping");
  const pingJson = await pingRes.json().catch(() => null);
  check(
    pingRes.status === 200 &&
      (pingRes.headers.get("cache-control") ?? "").includes("no-store") &&
      typeof pingJson?.serverTime === "string" &&
      Number.isFinite(Date.parse(pingJson.serverTime)),
    `${label}: GET /api/v1/diagnosis/ping returns uncached serverTime`
  );

  const diagStream = await openStream(visitor, `${label}: /api/v1/diagnosis/stream`, "/api/v1/diagnosis/stream");
  check(diagStream.cacheControl.includes("no-store"), `${label}: /diagnosis/stream carries Cache-Control: no-store`);
  const frame = await diagStream.wait(
    "diagnosis",
    (data) => typeof data?.at === "string" && typeof data?.sequence === "number",
    10_000
  );
  diagStream.close();
  check(frame !== null, `${label}: /diagnosis/stream emits event: diagnosis`);

  await sleep(50);
  const hzLog = readFileSync(hz.proc.logPath, "utf8");
  check(!hzLog.includes(uniqueUa) && !hzLog.includes(uniqueModel), `${label}: hz-server log contains no echoed UA or device model`);
  if (nextProc) {
    const nextLog = readFileSync(nextProc.logPath, "utf8");
    check(!nextLog.includes(uniqueUa) && !nextLog.includes(uniqueModel), `${label}: Next server log contains no echoed UA or device model`);
  }
}

async function flow(origin: string, hz: Hz, nextProc: Proc | null): Promise<void> {
  const writer = new Browser(origin);
  const responder = new Browser(origin);
  const staff = new Browser(origin);

  log("\n[api] browser flow through the web origin");
  const health = await writer.json("GET", "/api/v1/health", 200, "GET /api/v1/health through the proxy");
  check(health.json?.service === "46hz-server", "health answered by hz-server");
  const config = await writer.json("GET", "/api/v1/config/public", 200, "GET /api/v1/config/public");
  check(config.json?.delivery?.deliveryDelaySeconds === 0, "spawned server delivers immediately");
  check(
    config.json?.privacy?.originRetentionMonths === 3 &&
      config.json?.privacy?.troublingRetentionMonths === 12 &&
      config.json?.privacy?.retentionAppealContact === undefined,
    "public config exposes P7 retention months and omits blank appeal contact"
  );
  // What /privacy prints from the server (P12): every retention number and the session lifetime, no company fact
  // while its setting is blank (the page then says "not published yet"), and no UDP origin probe (removed).
  const publicPrivacy = config.json?.privacy ?? {};
  check(
    publicPrivacy.staffAccessLogRetentionMonths === 24 &&
      publicPrivacy.preservationHoldDays === 60 &&
      publicPrivacy.preservationExtensionDays === 30 &&
      publicPrivacy.disclosureNoticeDelayDays === 30 &&
      config.json?.session?.cookieMaxAgeDays === 180,
    "public config states the retention numbers the privacy policy prints"
  );
  check(
    PRIVACY_PUBLIC_FACTS.every((key) => !(key in publicPrivacy)),
    "public config leaves out the blank privacy policy facts",
    `present: ${PRIVACY_PUBLIC_FACTS.filter((key) => key in publicPrivacy).join(", ")}`
  );
  check(!("udpProbeEnabled" in publicPrivacy), "public config says nothing of a UDP origin probe (removed)");

  // What the onboarding form sends (P10): the age range, the separate consent to the processing of sensitive
  // information and the version of the wording the page showed (its own locale key).
  const consentVersion = readLocale("ko_KR")["onboarding.consentVersion"];
  must(typeof consentVersion === "string" && /^[A-Za-z0-9._-]{1,32}$/.test(consentVersion), "the locale bundle names a consent version");
  const onboardBody = {
    language: "ko_KR",
    ageRange: "ADULT",
    preferredReplyType: "COMFORT",
    sensitiveConsent: true,
    consentVersion
  };
  await refusedOnboarding(origin, onboardBody);
  const onboard = await writer.json("POST", "/api/v1/session/onboard", 201, "writer onboarding", onboardBody);
  const sessionCookie = onboard.res.headers.getSetCookie().find((line) => line.startsWith("46hz_session="));
  check(sessionCookie && /HttpOnly/i.test(sessionCookie), "46hz_session cookie is HttpOnly");
  check(!onboard.json?.sessionToken, "web onboarding returns no sessionToken in the body");
  check(typeof onboard.json?.migrationCode === "string" && onboard.json.migrationCode.length >= 9, "migration code returned once");
  const me = await writer.json("GET", "/api/v1/session/me", 200, "writer /session/me via cookie");
  must(me.json?.user?.anonymousHandle === onboard.json?.user?.anonymousHandle, "cookie session resolves the writer");

  const stream = await openStream(writer, "writer");

  const draft = await writer.json("POST", "/api/v1/letters/preview", 201, "preview", { rawText: LETTER, language: "ko_KR" });
  const letterId: string = draft.json.id;
  await writer.json("GET", `/api/v1/letters/${encodeURIComponent(letterId)}/draft`, 200, "review draft");
  const confirm = await writer.request("POST", "/api/v1/letters", { body: { letterId, processedText: draft.json.processedText } });
  const confirmed = await confirm.json();
  must(confirm.status === 200 || confirm.status === 201, `confirm (${confirm.status})`);
  check(confirmed?.routedToSupport === false, "ordinary letter is not routed to support");

  // The retired sign-in bodies of outdated pages are told so, and sign nobody in: the passcode body, and the words
  // body (the words only ever enroll a passkey now).
  const legacy = await staff.json("POST", "/api/v1/admin/login", 401, "retired passcode login body refused", { passcode: hz.admin.passphrase });
  check(legacy.json?.error?.code === "INVALID_PASSCODE", "the retired passcode body answers INVALID_PASSCODE");
  const wordsLogin = await staff.json("POST", "/api/v1/admin/login", 422, "a words-only sign-in body is refused", { passphrase: hz.admin.passphrase });
  check(
    wordsLogin.json?.error?.code === "CLIENT_UPDATE_REQUIRED" && typeof wordsLogin.json?.error?.message === "string",
    "the words body answers CLIENT_UPDATE_REQUIRED with a message"
  );
  check(!staff.jar.has("46hz_admin"), "a refused login sets no staff cookie");

  // The development admin enrolls a passkey with its public words (development only), then signs in with it.
  const enrolled = await enrollPasskey(staff, hz.admin.passphrase, "the development admin enrolls a passkey with its words");
  const creation = enrolled.options;
  check((enrolled.optionsRes.headers.get("cache-control") ?? "").includes("no-store"), "enrollment options are not cached");
  check(
    creation?.rp?.id === "localhost" &&
      creation?.user?.name === hz.admin.loginId &&
      creation?.authenticatorSelection?.residentKey === "required" &&
      creation?.authenticatorSelection?.userVerification === "required" &&
      creation?.attestation === "none" &&
      JSON.stringify((creation?.pubKeyCredParams ?? []).map((param: { alg: number }) => param.alg)) === "[-7,-8,-257]",
    "enrollment asks for a discoverable passkey with user verification, attestation none, ES256/EdDSA/RS256"
  );
  check(enrolled.json?.account?.loginId === hz.admin.loginId && !enrolled.json?.staffToken, "enrollment signs the browser in with the cookie only");
  hz.admin.passkey = enrolled.passkey;
  const login = await passkeyLogin(staff, enrolled.passkey, "staff login with the development admin's passkey");
  const adminCookie = login.res.headers.getSetCookie().find((line) => line.startsWith("46hz_admin="));
  check(adminCookie && /HttpOnly/i.test(adminCookie), "46hz_admin cookie is HttpOnly");
  check(!login.json?.staffToken, "web staff login returns no staffToken");
  check(login.json?.account?.loginId === hz.admin.loginId && login.json?.account?.role === "ADMIN", "login answers with the signed-in account");
  // The same passkey answered on another origin (an IP address, which can never be the relying party) is refused.
  const elsewhere = new Browser(staff.origin);
  const foreign = await passkeyLogin(elsewhere, enrolled.passkey, "an assertion made on another origin is refused", 401, {
    unchecked: true,
    presented: staff.base
  });
  check(foreign.json?.error?.code === "INVALID_CREDENTIALS" && !elsewhere.jar.has("46hz_admin"), "the foreign-origin assertion answers INVALID_CREDENTIALS");
  const staffMe = await staff.json("GET", "/api/v1/session/me", 200, "staff /session/me");
  check(staffMe.json?.staffRole === "ADMIN", "staff role ADMIN via cookie");
  const adminSession = await staff.json("GET", "/api/v1/admin/session", 200, "staff /admin/session");
  const adminAccount = adminSession.json?.account;
  check(adminAccount?.loginId === hz.admin.loginId && typeof adminAccount?.id === "string", "/admin/session names the account (the web console's identity)");
  const ownAccount = await staff.json("GET", "/api/v1/admin/account", 200, "My account");
  check(ownAccount.json?.status === "ACTIVE" && ownAccount.json?.account?.id === adminAccount?.id, "My account is the signed-in account");
  // The calls the staff views make (dashboard, filtered list, settings studio read + JSON save).
  const dashboard = await staff.json("GET", "/api/v1/admin/dashboard?tz=Asia%2FSeoul", 200, "admin dashboard (tz)");
  check(
    dashboard.json !== null && typeof dashboard.json === "object" && !("asnTableUpdatedAt" in dashboard.json),
    "the dashboard no longer carries an ASN table date (the table serves /diagnosis only)"
  );
  const queue = await staff.json(
    "GET",
    "/api/v1/admin/letters?status=PENDING&sort=desc&page=1&pageSize=50&tz=Asia%2FSeoul",
    200,
    "admin letters (status filter, tz)"
  );
  check((queue.json?.items ?? []).some((item: { id: string }) => item.id === letterId), "the confirmed letter waits in the PENDING queue");
  const studio = await staff.json("GET", "/api/v1/admin/settings", 200, "admin settings");
  check(
    typeof studio.json?.settings?.claimMaxRequests === "number" &&
      studio.json?.settings?.troublingRetentionMonths === 12 &&
      studio.json?.settings?.retentionAppealContact === "" &&
      studio.json?.bounds?.troublingRetentionMonths?.min === 12 &&
      studio.json?.bounds?.troublingRetentionMonths?.max === 36 &&
      studio.json?.bounds?.retentionAppealContact?.min === 0 &&
      studio.json?.bounds?.retentionAppealContact?.max === 200,
    "settings expose claim limits plus P7/P8 retention bounds and defaults"
  );
  check(
    Object.entries(PRIVACY_FACT_MAX).every(
      ([key, max]) => studio.json?.settings?.[key] === "" && studio.json?.bounds?.[key]?.min === 0 && studio.json?.bounds?.[key]?.max === max
    ) &&
      studio.json?.settings?.privacyAiProcessingRegion === "" &&
      studio.json?.bounds?.privacyAiProcessingRegion === undefined,
    "settings carry the privacy policy facts, blank by default, with their length bounds (the region is a choice)"
  );
  const { aiApiKey: _redacted, ...draftSettings } = studio.json.settings;
  void _redacted;
  await staff.json("PUT", "/api/v1/admin/settings", 200, "settings studio save (full draft, no AI key)", draftSettings);

  // The privacy policy facts (P12), as the settings studio saves them: trimmed, printed through /config/public for
  // /privacy (the region in the public enum), a region or a date the policy cannot state refused, cleared again.
  const facts = {
    privacyOperatorName: "  46Hz Verify LLC  ",
    privacyOfficerName: "The representative",
    privacyContact: "privacy@46hz.example",
    privacyAiProcessorName: "Example AI Co. (ai@example.com)",
    privacyAiProcessingRegion: "overseas",
    privacyAiProcessingCountry: "United States",
    privacyPolicyEffectiveDate: "2026-12-01"
  };
  const savedFacts = await staff.json("PUT", "/api/v1/admin/settings", 200, "save the privacy policy facts", { ...draftSettings, ...facts });
  check(
    savedFacts.json?.settings?.privacyOperatorName === "46Hz Verify LLC" && savedFacts.json?.settings?.privacyAiProcessingRegion === "overseas",
    "the privacy policy facts are saved trimmed"
  );
  const printed = (await writer.json("GET", "/api/v1/config/public", 200, "public config with the privacy policy facts")).json?.privacy ?? {};
  check(
    printed.operatorName === "46Hz Verify LLC" &&
      printed.officerName === facts.privacyOfficerName &&
      printed.contact === facts.privacyContact &&
      printed.aiProcessorName === facts.privacyAiProcessorName &&
      printed.aiProcessingRegion === "OVERSEAS" &&
      printed.aiProcessingCountry === facts.privacyAiProcessingCountry &&
      printed.policyEffectiveDate === facts.privacyPolicyEffectiveDate,
    "public config prints the facts /privacy shows (the region abroad: the overseas-transfer section appears)"
  );
  const refusedFacts = await staff.json("PUT", "/api/v1/admin/settings", 422, "a region and a date the policy cannot state are refused", {
    ...draftSettings,
    privacyAiProcessingRegion: "abroad",
    privacyPolicyEffectiveDate: "2026-02-30"
  });
  const refusedCodes = fieldCodesOf(refusedFacts.json);
  check(
    refusedCodes.includes("privacyAiProcessingRegion:unsupported") && refusedCodes.includes("privacyPolicyEffectiveDate:pattern"),
    "the refusal names the region (unsupported) and the date (pattern)",
    refusedCodes.join(", ")
  );
  await staff.json("PUT", "/api/v1/admin/settings", 200, "clear the privacy policy facts", draftSettings);
  const clearedPolicy = (await writer.json("GET", "/api/v1/config/public", 200, "public config after clearing the facts")).json?.privacy ?? {};
  check(
    PRIVACY_PUBLIC_FACTS.every((key) => !(key in clearedPolicy)),
    "cleared privacy policy facts leave /config/public again (the page says not published yet)"
  );
  await staff.json("POST", "/api/v1/admin/moderate", 200, "approve the letter", {
    targetType: "LETTER",
    targetId: letterId,
    status: "APPROVED",
    riskLevel: "NORMAL"
  });
  const moderationLog = await staff.json("GET", `/api/v1/admin/moderation-log?limit=20&targetId=${encodeURIComponent(letterId)}`, 200, "moderation log");
  const logItems: Array<Record<string, unknown>> = moderationLog.json?.items ?? [];
  // Letter rows record `<status>/<risk>` (`APPROVED/NORMAL`).
  const approval = logItems.find((event) => event.targetId === letterId && String(event.newStatus ?? "").startsWith("APPROVED"));
  check(
    approval?.actorId === adminAccount?.id && approval?.actorName === adminAccount?.displayName && approval?.actorRole === "ADMIN",
    "the moderation log names the acting account (the log view shows it)",
    // Audit metadata only (no letter text): what the rows carried instead.
    JSON.stringify(
      logItems.map((event) => ({
        action: event.action,
        newStatus: event.newStatus,
        actorRole: event.actorRole,
        actorIsAdmin: event.actorId === adminAccount?.id,
        actorName: event.actorName ?? null
      }))
    )
  );

  const responderOnboard = await responder.json("POST", "/api/v1/session/onboard", 201, "responder onboarding", onboardBody);
  const responderId: string = responderOnboard.json?.user?.id ?? "";
  let pooled = false;
  for (let attempt = 0; attempt < 30 && !pooled; attempt++) {
    const pool = await responder.json("GET", "/api/v1/reply-pool?limit=8&language=ko_KR", 200, attempt === 0 ? "responder pool" : "pool (retry)");
    pooled = (pool.json?.letters ?? []).some((letter: { id: string }) => letter.id === letterId);
    if (!pooled) await sleep(500);
  }
  must(pooled, "approved letter reaches the responder's pool");
  const claim = await responder.json("POST", `/api/v1/letters/${encodeURIComponent(letterId)}/claim`, 200, "claim");
  check(claim.json?.lease?.remainingSeconds > 0, "claim returns a running lease");
  const coach = await responder.json("POST", "/api/v1/replies/coach", 200, "coach", { letterId, replyText: REPLY, language: "ko_KR" });
  const submit = await responder.json("POST", "/api/v1/replies", 201, "submit reply", {
    letterId,
    rawText: coach.json.rawText,
    coachedText: coach.json.coachedText
  });
  const replyId: string = submit.json.reply.id;
  // Replies are screened like letters; this kind reply is not held back (with no AI configured the fail-safe makes it
  // SENSITIVE, which a moderator still approves as before), so the composer goes to the inbox.
  check(
    submit.json?.routedToSupport === false &&
      submit.json?.reply?.status === "PENDING" &&
      (submit.json?.reply?.riskLevel === "NORMAL" || submit.json?.reply?.riskLevel === "SENSITIVE"),
    "a kind reply is screened, not routed to support, and waits for moderation",
    `routedToSupport ${String(submit.json?.routedToSupport)}, status ${String(submit.json?.reply?.status)}, risk ${String(submit.json?.reply?.riskLevel)}`
  );
  const replyReview = await staff.json("GET", `/api/v1/admin/replies/${encodeURIComponent(replyId)}`, 200, "admin reply detail");
  check(replyReview.json?.riskLevel === submit.json?.reply?.riskLevel, "the reply review page shows the screening result");
  const highReplies = await staff.json("GET", "/api/v1/admin/replies?risk=HIGH&page=1&pageSize=50&tz=Asia%2FSeoul", 200, "admin replies (risk filter)");
  check(
    highReplies.json?.appliedFilters?.risk === "HIGH" &&
      !(highReplies.json?.items ?? []).some((item: { id: string }) => item.id === replyId),
    "the reply list filters by risk (the kind reply is not HIGH)"
  );
  await staff.json("POST", "/api/v1/admin/moderate", 200, "approve the reply", {
    targetType: "REPLY",
    targetId: replyId,
    status: "APPROVED"
  });

  const delivered = await stream.wait("reply.delivered", (data) => data?.replyId === replyId, 30_000);
  check(delivered !== null, "writer's SSE stream (via the web origin) receives reply.delivered", `saw: ${stream.events.map((e) => e.event).join(", ") || "nothing"}`);
  stream.close();

  let inboxHasReply = false;
  for (let attempt = 0; attempt < 30 && !inboxHasReply; attempt++) {
    const inbox = await writer.json("GET", "/api/v1/letters/inbox", 200, attempt === 0 ? "writer inbox" : "inbox (retry)");
    inboxHasReply = (inbox.json?.receivedReplies ?? []).some((reply: { id: string }) => reply.id === replyId);
    if (!inboxHasReply) await sleep(500);
  }
  check(inboxHasReply, "writer's inbox shows the delivered reply");
  const detail = await writer.json("GET", `/api/v1/letters/${encodeURIComponent(letterId)}`, 200, "letter detail");
  check((detail.json?.replies ?? []).some((reply: { id: string; isMine: boolean }) => reply.id === replyId && !reply.isMine), "letter detail lists the reply (not mine)");
  check(
    detail.json?.retainedOnDelete === false &&
      detail.json?.retainedUntil === undefined &&
      detail.json?.retainedReason === undefined &&
      detail.json?.appealContact === undefined,
    "ordinary letter tells the author no sealed copy is kept on delete"
  );
  const peerDetail = await responder.json("GET", `/api/v1/letters/${encodeURIComponent(letterId)}`, 200, "peer letter detail");
  check(
    peerDetail.json?.isAuthor === false &&
      peerDetail.json?.retainedOnDelete === undefined &&
      peerDetail.json?.retainedUntil === undefined,
    "peer responder never sees delete retention metadata"
  );

  // A passage comment the way the comment form sends it, with the client hints of a Chromium page. It writes an
  // origin record like a letter or a reply (origin records v2): the exact model and OS are sealed, staff see the
  // OS family, and nothing about the origin comes back to the page.
  const commentRes = await writer.request("POST", `/api/v1/letters/${encodeURIComponent(letterId)}/comments`, {
    body: { content: COMMENT, selectedText: null },
    headers: CLIENT_HINTS
  });
  const comment = await commentRes.json().catch(() => null);
  must(commentRes.status === 201, `passage comment through the proxy (${commentRes.status})`);
  check(
    comment?.isMine === true && !Object.keys(comment).some((key) => /origin|seal|device|^os/i.test(key)),
    "the comment response carries nothing about its origin"
  );
  // The call of the staff user list (`/admin/users`), whose rows show the newest origin summary.
  const usersRes = await staff.request("GET", "/api/v1/admin/users?limit=80");
  const usersText = await usersRes.text();
  must(usersRes.status === 200, `admin user list (${usersRes.status})`);
  const userRows: Array<{ id: string; latestOrigin?: Record<string, unknown> | null }> = JSON.parse(usersText)?.items ?? [];
  const writerOrigin = userRows.find((row) => row.id === onboard.json?.user?.id)?.latestOrigin ?? null;
  check(
    Object.keys(writerOrigin ?? {}).sort().join(",") === "client,collectedAt,keepUntil,osFamily,sealState,tier",
    "an origin summary is when, client, OS family, seal state, retention tier and keepUntil, with no network operator (what the staff views read)",
    `keys: ${Object.keys(writerOrigin ?? {}).sort().join(",") || "none"}`
  );
  check(
    writerOrigin?.tier === "ORDINARY" && typeof writerOrigin?.keepUntil === "string",
    "ordinary user origin summary reports tier ORDINARY and computed keepUntil"
  );
  check(
    writerOrigin?.client === "web" && writerOrigin?.osFamily === "android",
    "the web origin passes the browser's client hints on: staff see the comment's OS family",
    `client ${String(writerOrigin?.client)}, osFamily ${String(writerOrigin?.osFamily)}`
  );
  check(
    !usersText.includes(HINTED_MODEL) && !usersText.includes(HINTED_OS_VERSION) && !/"(deviceModel|os)"\s*:/.test(usersText),
    "the user list carries no device model and no exact OS"
  );

  // "My records" (P11), the call of `/settings/records`: the writer sees the consent and one record per letter and
  // comment they sent, with the clear columns only; the responder sees their reply's record and nothing of the writer's.
  const writerRecords = await myRecords(writer, "writer");
  check(
    typeof writerRecords.json?.sensitiveConsentAt === "string" && writerRecords.json?.consentVersion === consentVersion,
    "My records shows when the writer consented and to which wording"
  );
  check(
    writerRecords.json?.originRetentionMonths === 3 &&
      writerRecords.json?.troublingRetentionMonths === 12 &&
      writerRecords.json?.originsTruncated === false &&
      Array.isArray(writerRecords.json?.provisions) &&
      writerRecords.json.provisions.length === 0 &&
      writerRecords.json?.contact === null,
    "My records states the live retention months, no provision and no contact (none is set)"
  );
  const writerOrigins: MyOrigin[] = writerRecords.json?.origins ?? [];
  const letterRecord = writerOrigins.find((record) => record.targetType === "LETTER" && record.letterId === letterId);
  const commentRecord = writerOrigins.find((record) => record.targetType === "COMMENT" && record.letterId === letterId);
  check(writerOrigins.length === 2 && letterRecord && commentRecord, "the writer has one record for the letter and one for the comment", `records: ${writerOrigins.length}`);
  check(
    writerOrigins.every((record) => Object.keys(record).sort().join(",") === MY_ORIGIN_KEYS),
    "a record is its id, what it was made for, when, client, OS family, tier, keep-until and whether something is sealed (no network)",
    `keys: ${Object.keys(writerOrigins[0] ?? {}).sort().join(",") || "none"}`
  );
  check(
    commentRecord?.client === "web" &&
      commentRecord?.osFamily === "android" &&
      commentRecord?.tier === "ORDINARY" &&
      typeof commentRecord?.keepUntil === "string" &&
      typeof commentRecord?.sealed === "boolean",
    "the comment's record shows the client kind, the OS family, the tier and the keep-until date"
  );
  check(
    !writerRecords.text.includes(HINTED_MODEL) &&
      !writerRecords.text.includes(HINTED_OS_VERSION) &&
      !writerRecords.text.includes("127.0.0.1") &&
      !SEALED_FIELD.test(writerRecords.text),
    "My records carries no address, User-Agent, device model, exact OS or sealed value"
  );
  const responderRecords = await myRecords(responder, "responder");
  const responderOrigins: MyOrigin[] = responderRecords.json?.origins ?? [];
  const writerRecordIds = new Set(writerOrigins.map((record) => record.id));
  check(
    responderOrigins.length === 1 &&
      responderOrigins[0].targetType === "REPLY" &&
      responderOrigins[0].letterId === letterId &&
      !writerRecordIds.has(responderOrigins[0].id),
    "the responder sees the record of their reply and none of the writer's",
    `records: ${responderOrigins.length}`
  );

  // Staff access log (P6): ADMIN reads paged entries with clear clientIp (never printed to output) and records an append-only review mark.
  const accessLog = await staff.json("GET", "/api/v1/admin/access-log?page=1&pageSize=20", 200, "admin access log list");
  const accessItems: Array<{ task?: string; clientIp?: string; outcome?: string }> = accessLog.json?.items ?? [];
  check(
    accessItems.length > 0 && typeof accessLog.json?.retentionMonths === "number" && accessItems.every((item) => typeof item.clientIp === "string" && item.clientIp.length > 0),
    "staff access log records staff actions with retentionMonths and clear clientIp"
  );
  const reviewCreated = await staff.json("POST", "/api/v1/admin/access-log/reviews", 201, "create access log review mark", {
    note: "verify_web monthly check"
  });
  check(
    typeof reviewCreated.json?.id === "string" && reviewCreated.json?.note === "verify_web monthly check",
    "access log review mark returns 201 with id and note"
  );
  const accessLogAfter = await staff.json("GET", "/api/v1/admin/access-log?page=1&pageSize=20", 200, "access log after review mark");
  check(
    (accessLogAfter.json?.reviews ?? []).some((r: { id?: string }) => r.id === reviewCreated.json?.id),
    "created review mark appears in access log reviews"
  );

  // Retention tiers, troubling escalation & P8 retained-copy delete notice (P7/P8):
  await staff.json("PUT", "/api/v1/admin/settings", 200, "update troubling retention & appeal contact", {
    ...draftSettings,
    troublingRetentionMonths: 24,
    retentionAppealContact: "appeal@46hz.example"
  });
  const liveConfig = await writer.json("GET", "/api/v1/config/public", 200, "public config reflects updated P7/P8 settings");
  check(
    liveConfig.json?.privacy?.troublingRetentionMonths === 24 &&
      liveConfig.json?.privacy?.retentionAppealContact === "appeal@46hz.example",
    "public config mirrors updated troublingRetentionMonths and retentionAppealContact"
  );

  const troublingDraft = await writer.json("POST", "/api/v1/letters/preview", 201, "troubling letter preview", {
    rawText: LETTER,
    language: "ko_KR"
  });
  const troublingLetterId: string = troublingDraft.json.id;
  const troublingConfirm = await writer.request("POST", "/api/v1/letters", {
    body: { letterId: troublingLetterId, processedText: troublingDraft.json.processedText }
  });
  must(troublingConfirm.status === 200 || troublingConfirm.status === 201, `confirm troubling letter (${troublingConfirm.status})`);
  await staff.json("POST", "/api/v1/admin/moderate", 200, "reject letter to escalate origin tier to TROUBLING", {
    targetType: "LETTER",
    targetId: troublingLetterId,
    status: "REJECTED",
    riskLevel: "NORMAL",
    reason: "verify_web P7 escalation"
  });

  const compliance = await staff.json("GET", "/api/v1/admin/compliance?limit=20", 200, "admin compliance overview");
  const troublingItem = (compliance.json?.troublingRecords ?? []).find(
    (item: { targetId?: string }) => item.targetId === troublingLetterId
  );
  check(
    compliance.json?.troublingRetentionMonths === 24 &&
      troublingItem?.targetType === "LETTER" &&
      troublingItem?.origin?.tier === "TROUBLING" &&
      troublingItem?.origin?.troublingReason === "LETTER_REJECTED" &&
      typeof troublingItem?.origin?.keepUntil === "string" &&
      typeof troublingItem?.origin?.troublingSince === "string",
    "admin compliance exposes troublingRetentionMonths and escalated origin record metadata"
  );

  const troublingAuthorDetail = await writer.json(
    "GET",
    `/api/v1/letters/${encodeURIComponent(troublingLetterId)}`,
    200,
    "author detail of troubling letter"
  );
  check(
    troublingAuthorDetail.json?.retainedOnDelete === true &&
      troublingAuthorDetail.json?.retainedReason === "LETTER_REJECTED" &&
      troublingAuthorDetail.json?.appealContact === "appeal@46hz.example" &&
      typeof troublingAuthorDetail.json?.retainedUntil === "string",
    "author sees troubling delete retention reason, keep-until date, and appeal contact"
  );

  // Clearing retentionAppealContact restores omitted appealContact and default retention months.
  await staff.json("PUT", "/api/v1/admin/settings", 200, "restore default retention settings", draftSettings);
  const withoutContact = await writer.json(
    "GET",
    `/api/v1/letters/${encodeURIComponent(troublingLetterId)}`,
    200,
    "author detail after clearing appeal contact"
  );
  check(
    withoutContact.json?.retainedOnDelete === true && withoutContact.json?.appealContact === undefined,
    "clearing retentionAppealContact omits appealContact on letter detail"
  );

  const delTroubling = await writer.request("DELETE", `/api/v1/letters/${encodeURIComponent(troublingLetterId)}`);
  await delTroubling.arrayBuffer();
  check(delTroubling.status === 204, `author deletes troubling letter (${delTroubling.status})`);
  await writer.json("GET", `/api/v1/letters/${encodeURIComponent(troublingLetterId)}`, 404, "deleted troubling letter returns 404");

  // "My records" after the delete: the record of the deleted troubling letter outlives it (no letter to open, kept
  // as troubling until its date), and a sealed copy, when the server could make one, shows only that it exists.
  const afterDelete = await myRecords(writer, "writer after deleting the troubling letter");
  const remaining: MyOrigin[] = afterDelete.json?.origins ?? [];
  const orphaned = remaining.filter((record) => record.targetType === "LETTER" && record.letterId === null);
  check(
    remaining.length === 3 && orphaned.length === 1 && orphaned[0].tier === "TROUBLING" && typeof orphaned[0].keepUntil === "string",
    "the deleted troubling letter's record stays, without its letter, as TROUBLING with a keep-until date",
    `records: ${remaining.length}, without a letter: ${orphaned.length}`
  );
  const sealedCopies: Array<Record<string, unknown>> = afterDelete.json?.sealedCopies ?? [];
  check(
    Array.isArray(afterDelete.json?.sealedCopies) &&
      sealedCopies.every(
        (copy) => Object.keys(copy).sort().join(",") === "deletedAt,id,keepUntil,letterId" && copy.letterId === troublingLetterId
      ),
    "a sealed copy is listed as its id, its letter, when it was made and until when it is kept",
    `copies: ${sealedCopies.length}`
  );
  check(
    !afterDelete.text.includes(LETTER) && !afterDelete.text.includes("verify_web P7 escalation") && !SEALED_FIELD.test(afterDelete.text),
    "My records carries no letter text, no staff reason and no sealed value after the delete"
  );

  await requestsFlow(origin, hz, staff, writer, { letterId, writerId: String(onboard.json?.user?.id ?? "") });

  // A suspended person is turned away from the letterbox but may still see what is kept about them.
  must(responderId.length > 0, "the responder's id is known");
  const suspension = await staff.json("POST", `/api/v1/admin/users/${encodeURIComponent(responderId)}/suspend`, 200, "admin suspends the responder", {
    reason: "verify_web P11 suspended access"
  });
  check(suspension.json?.suspended === true, "the responder is suspended");
  const turnedAway = await responder.json("GET", "/api/v1/letters/inbox", 403, "a suspended user's inbox is closed");
  check(turnedAway.json?.error?.code === "SUSPENDED", "the inbox answers SUSPENDED");
  const suspendedMe = await responder.json("GET", "/api/v1/session/me", 200, "suspended /session/me");
  check(suspendedMe.json?.user?.suspended === true, "/session/me tells the page the user is suspended (it then links My records from EXIT)");
  const suspendedRecords = await myRecords(responder, "suspended responder");
  const suspendedOrigins: MyOrigin[] = suspendedRecords.json?.origins ?? [];
  check(
    suspendedOrigins.length === 1 && suspendedOrigins[0].targetType === "REPLY" && !suspendedRecords.text.includes("verify_web P11 suspended access"),
    "a suspended user still reads their own records, without the staff reason",
    `records: ${suspendedOrigins.length}`
  );

  await checkDiagnosis(origin, hz, nextProc, writer, "standalone");

  const logout = await writer.request("POST", "/api/v1/session/logout", { body: {} });
  await logout.arrayBuffer();
  check(logout.status === 204, `writer logout (${logout.status})`);
  const after = await writer.json("GET", "/api/v1/session/me", 200, "/session/me after logout");
  check(after.json?.user === null, "session cleared after logout");
  await myRecords(writer, "signed-out writer", 401);

  await counselorFlow(origin, hz, staff, letterId, consentVersion);
  await staffAccounts(origin, hz, staff);
}

/** A letter of someone aged 14 to 17 and a counselor's answer to it (both free of the offline crisis lexicon). */
const MINOR_LETTER =
  "요즘 학교에서 친구들과 조금 멀어진 것 같아서 마음이 허전해요. 누군가 제 이야기를 들어 주면 좋겠어요. 어떻게 하면 다시 가까워질 수 있을지 모르겠어요.";
const COUNSELOR_REPLY =
  "편지 잘 읽었어요. 친구들과 멀어진 것 같은 마음이 많이 허전했겠어요. 천천히 한 사람에게 먼저 말을 건네 보면 어떨까요? 언제든 또 편지해 주세요.";
/** Every key of a counselor queue item and of the counselor's letter view: no author, no raw text, no origin. */
const COUNSEL_ITEM_KEYS = "answeredByMe,counselorReplyCount,createdAt,excerpt,id,language,preferredReplyType,riskLevel,status";
const COUNSEL_DETAIL_KEYS = "answeredByMe,createdAt,id,language,preferredReplyType,processedText,replies,riskLevel,status";

/**
 * The counselor pool (people aged 14 to 17) through the web origin, the way the console and the user pages call it:
 * the public config says the pool exists; the development counselor enrolls with its public words, counsels and
 * moderates nothing (403 on the moderation routes); someone aged 14 to 17 is counselor-only (an empty pool, a claim
 * refused with `MINOR_PEER_REPLY`), and their letter goes to the counselor pool, reaches the counselor's stream as
 * `counsel.letter` (no text) and never an adult's pool; the counselor reads its masked text only, replies once
 * (`409 ALREADY_REPLIED` the second time), and the reply reaches the writer's inbox as a counselor's; ADMIN sees the
 * queue and the dashboard numbers, a moderator does not open the console.
 */
async function counselorFlow(origin: string, hz: Hz, admin: Browser, adultLetterId: string, consentVersion: string): Promise<void> {
  log("\n[api] counselor pool (ages 14 to 17)");
  const config = await new Browser(origin).json("GET", "/api/v1/config/public", 200, "public config (counselor pool)");
  check(config.json?.counselorPool === true, "public config says the server has the counselor pool");

  const counselor = new Browser(origin);
  const enrolled = await enrollPasskey(counselor, hz.counselor.passphrase, "the development counselor enrolls a passkey with its words");
  hz.counselor.passkey = enrolled.passkey;
  check(
    enrolled.json?.role === "COUNSELOR" && enrolled.json?.account?.loginId === hz.counselor.loginId,
    "enrollment answers with the development counselor account"
  );
  const signedIn = new Browser(origin);
  const login = await passkeyLogin(signedIn, enrolled.passkey, "the development counselor signs in with its passkey");
  check(login.json?.role === "COUNSELOR", "the passkey sign-in is a COUNSELOR session");
  const session = await counselor.json("GET", "/api/v1/admin/session", 200, "counselor /admin/session");
  const capabilities = session.json?.capabilities ?? {};
  check(
    capabilities.canCounsel === true && capabilities.canModerateContent === false && capabilities.canManageUsers === false,
    "a counselor counsels and moderates nothing (capabilities)"
  );
  await counselor.json("GET", "/api/v1/admin/dashboard", 403, "a counselor cannot open the moderation dashboard");
  await counselor.json("GET", "/api/v1/admin/letters", 403, "a counselor cannot list letters for moderation");
  await counselor.json("GET", "/api/v1/admin/staff", 403, "a counselor cannot open account management");
  await counselor.json("GET", "/api/v1/admin/account", 200, "a counselor opens My account");
  const stream = await openStream(counselor, "counselor");

  const minor = new Browser(origin);
  const onboarded = await minor.json("POST", "/api/v1/session/onboard", 201, "onboarding as 14 to 17", {
    language: "ko_KR",
    ageRange: "UNDER_18",
    preferredReplyType: "COMFORT",
    sensitiveConsent: true,
    consentVersion
  });
  check(
    onboarded.json?.user?.ageRange === "UNDER_18" && onboarded.json?.user?.counselorOnly === true,
    "the profile of someone aged 14 to 17 says counselorOnly"
  );
  const pool = await minor.json("GET", "/api/v1/reply-pool?limit=8&language=ko_KR", 200, "the pool for someone aged 14 to 17");
  check(
    pool.json?.counselorOnly === true && Array.isArray(pool.json?.letters) && pool.json.letters.length === 0,
    "their pool is empty and says counselorOnly"
  );
  const claim = await minor.json("POST", `/api/v1/letters/${encodeURIComponent(adultLetterId)}/claim`, 403, "their claim of an adult's letter is refused");
  check(
    claim.json?.error?.code === "MINOR_PEER_REPLY" && typeof claim.json?.error?.message === "string",
    "the refusal is MINOR_PEER_REPLY with a localized message"
  );

  const draft = await minor.json("POST", "/api/v1/letters/preview", 201, "the young writer's preview", { rawText: MINOR_LETTER, language: "ko_KR" });
  const minorLetterId = String(draft.json?.id ?? "");
  const confirm = await minor.request("POST", "/api/v1/letters", { body: { letterId: minorLetterId, processedText: draft.json?.processedText } });
  const confirmed = await confirm.json().catch(() => null);
  must(confirm.status === 200 || confirm.status === 201, `the young writer confirms (${confirm.status})`);
  check(confirmed?.letter?.pool === "COUNSELOR", "the letter goes to the counselor pool");
  const event = await stream.wait("counsel.letter", (data) => data?.letterId === minorLetterId, 10_000);
  stream.close();
  check(
    event !== null && Object.keys(event.data ?? {}).sort().join(",") === "at,letterId,riskLevel",
    "the counselor's stream gets counsel.letter with no text"
  );
  const minorDetail = await minor.json("GET", `/api/v1/letters/${encodeURIComponent(minorLetterId)}`, 200, "the young writer's letter page");
  check(
    minorDetail.json?.pool === "COUNSELOR" && minorDetail.json?.resonance?.canExpand === false,
    "their letter page says counselor pool, with no resonance to expand"
  );

  const adult = new Browser(origin);
  await adult.json("POST", "/api/v1/session/onboard", 201, "another adult onboards", {
    language: "ko_KR",
    ageRange: "ADULT",
    preferredReplyType: "COMFORT",
    sensitiveConsent: true,
    consentVersion
  });
  const adultPool = await adult.json("GET", "/api/v1/reply-pool?limit=8&language=ko_KR", 200, "an adult's pool");
  check(
    adultPool.json?.counselorOnly !== true && !(adultPool.json?.letters ?? []).some((letter: { id?: string }) => letter.id === minorLetterId),
    "an adult's pool never lists the letter of someone aged 14 to 17"
  );

  const queue = await counselor.json("GET", "/api/v1/admin/counsel/letters", 200, "the counselor queue");
  const queueText = JSON.stringify(queue.json ?? {});
  const item = (queue.json?.items ?? []).find((entry: { id?: string }) => entry.id === minorLetterId);
  check(
    item !== undefined && Object.keys(item).sort().join(",") === COUNSEL_ITEM_KEYS && item.answeredByMe === false,
    "the queue lists the letter with no author, raw text or origin",
    item ? `keys: ${Object.keys(item).sort().join(",")}` : "not listed"
  );
  check(!/"(rawText|authorId|authorHandle|anonymousHandle|trustScore|origin)"\s*:/.test(queueText), "the queue carries nothing about the writer");
  const letterPath = `/api/v1/admin/counsel/letters/${encodeURIComponent(minorLetterId)}`;
  const detail = await counselor.json("GET", letterPath, 200, "the counselor opens the letter");
  check(
    Object.keys(detail.json ?? {}).sort().join(",") === COUNSEL_DETAIL_KEYS && typeof detail.json?.processedText === "string",
    "the counselor reads the processed (masked) text only"
  );
  const sent = await counselor.json("POST", "/api/v1/admin/counsel/replies", 201, "the counselor replies", {
    letterId: minorLetterId,
    text: COUNSELOR_REPLY
  });
  check(
    sent.json?.reply?.status === "APPROVED" && sent.json?.reply?.mine === true && sent.json?.reply?.letterId === minorLetterId,
    "the counselor's reply is stored APPROVED and marked as theirs"
  );
  const again = await counselor.json("POST", "/api/v1/admin/counsel/replies", 409, "a second reply to the same letter is refused", {
    letterId: minorLetterId,
    text: COUNSELOR_REPLY
  });
  check(again.json?.error?.code === "ALREADY_REPLIED", "one reply per counselor per letter (ALREADY_REPLIED)");
  const answered = await counselor.json("GET", "/api/v1/admin/counsel/letters?state=answered", 200, "the answered part of the queue");
  check(
    (answered.json?.items ?? []).some((entry: { id?: string; answeredByMe?: boolean }) => entry.id === minorLetterId && entry.answeredByMe === true),
    "the letter moves to the answered part, answered by this counselor"
  );

  // Delivery to the writer's inbox (this run delivers at once).
  let delivered: { fromCounselor?: boolean; coachedText?: string } | undefined;
  for (let attempt = 0; attempt < 20 && !delivered; attempt++) {
    const inbox = await minor.json("GET", "/api/v1/letters/inbox", 200, attempt === 0 ? "the young writer's inbox" : "the young writer's inbox again");
    delivered = (inbox.json?.receivedReplies ?? []).find(
      (reply: { letterId?: string; fromCounselor?: boolean }) => reply.letterId === minorLetterId && reply.fromCounselor === true
    );
    if (!delivered) await sleep(500);
  }
  check(delivered?.coachedText === COUNSELOR_REPLY, "the counselor's reply reaches the writer's inbox as a counselor's");

  const adminQueue = await admin.json("GET", "/api/v1/admin/counsel/letters?state=all", 200, "ADMIN opens the counselor queue");
  check((adminQueue.json?.items ?? []).some((entry: { id?: string }) => entry.id === minorLetterId), "ADMIN sees the letter in the queue");
  const dashboard = await admin.json("GET", "/api/v1/admin/dashboard?tz=Asia%2FSeoul", 200, "the dashboard with the counselor numbers");
  check(
    typeof dashboard.json?.counselorQueue === "number" && typeof dashboard.json?.activeCounselors === "number" && dashboard.json.activeCounselors >= 1,
    "the dashboard shows the counselor queue and the active counselors"
  );
  const peerList = await admin.json("GET", "/api/v1/admin/letters?page=1&pageSize=50&tz=Asia%2FSeoul", 200, "the admin letter list (peer pool)");
  check(
    !(peerList.json?.items ?? []).some((letter: { id?: string }) => letter.id === minorLetterId),
    "the moderation list leaves the counselor pool out by default"
  );
  const counselList = await admin.json("GET", "/api/v1/admin/letters?pool=COUNSELOR&page=1&pageSize=50&tz=Asia%2FSeoul", 200, "the admin letter list (counselor pool)");
  check(
    (counselList.json?.items ?? []).some((letter: { id?: string; pool?: string }) => letter.id === minorLetterId && letter.pool === "COUNSELOR"),
    "pool=COUNSELOR lists it, marked as the counselor pool"
  );
  if (hz.moderator.passkey) {
    const moderator = new Browser(origin);
    await passkeyLogin(moderator, hz.moderator.passkey, "the development moderator signs in");
    await moderator.json("GET", "/api/v1/admin/counsel/letters", 403, "a moderator cannot open the counselor console");
  }
}
/** `field:code` of every field error in an error envelope. */
function fieldCodesOf(json: any): string[] {
  return (json?.error?.fields ?? []).map((field: { field?: string; code?: string }) => `${field.field}:${field.code}`);
}

const DAY_MS = 24 * 60 * 60 * 1000;

/**
 * Requests from authorities (P9), the calls of `/admin/requests`: only the account the server console marked as the
 * representative's is answered (the development admin before the mark, and a moderator, get 403; the mark counts at
 * once, both ways). A preservation request opens nothing, extends once and releases, and leaves no trace in the
 * writer's "My records" (byte for byte) or in the letter's delete notice. A provision names only what a paper names:
 * an emergency may carry the text too, a preservation exports nothing, a paper needs its scan's digest, and a server
 * without seal keys makes none (nothing is recorded then). The register chains every entry, only the server writes it
 * (the retired notes route answers 404), and the half-year counts match. Digests are random, and nothing sealed or
 * secret is printed.
 */
async function requestsFlow(origin: string, hz: Hz, staff: Browser, writer: Browser, ids: { letterId: string; writerId: string }): Promise<void> {
  log("\n[requests] preservation requests, provisions and the disclosure register (P9)");
  must(ids.letterId.length > 0 && ids.writerId.length > 0, "the writer and the letter are known");

  const refused = await staff.json("GET", "/api/v1/admin/requests", 403, "an unmarked ADMIN cannot open the requests screen");
  check(refused.json?.error?.code === "FORBIDDEN", "the refusal is FORBIDDEN");
  const unmarked = await staff.json("GET", "/api/v1/admin/session", 200, "/admin/session before the mark");
  check(unmarked.json?.capabilities?.canExportCompliancePacket === false, "the web console is told the account is not the representative's (no nav link)");

  const mark = await runServerCli(hz, ["staff", "representative", hz.admin.loginId]);
  must(mark.code === 0, "hz-server staff representative marks the development admin (exit 0)", mark.stderr.trim().split(/\r?\n/).slice(-3).join(" | "));
  check(mark.stdout.includes("representative's account"), "the console says what the mark means");
  const marked = await staff.json("GET", "/api/v1/admin/session", 200, "/admin/session after the mark");
  check(marked.json?.capabilities?.canExportCompliancePacket === true, "the mark counts at once: the web console shows the requests screen");

  const overview = await staff.json("GET", "/api/v1/admin/requests", 200, "the representative opens the requests overview");
  const settings = overview.json?.settings ?? {};
  check(
    Number.isInteger(settings.preservationHoldDays) &&
      Number.isInteger(settings.preservationExtensionDays) &&
      Number.isInteger(settings.disclosureNoticeDelayDays) &&
      Number.isInteger(overview.json?.limits?.maxTargets),
    "the overview states the live requests settings and the form limits"
  );
  check(overview.json?.seal === null, "a development server without seal keys says so (it can make no provision)");
  const registerBefore = overview.json?.register;
  check(registerBefore?.ok === true && Number.isInteger(registerBefore?.headSeq), "the register verifies before any request");
  const headBefore: number = registerBefore?.headSeq ?? 0;

  // What the writer can see about themselves, before anything is asked of the server.
  const recordsBefore = await myRecords(writer, "writer before the preservation request");
  const letterPath = `/api/v1/letters/${encodeURIComponent(ids.letterId)}`;

  const unknownTarget = await staff.json("POST", "/api/v1/admin/requests/holds", 422, "a preservation request naming nothing that exists is refused", {
    agency: "verify_web agency",
    documentNumber: "VW-0",
    requestSha256: randomBytes(32).toString("hex"),
    targets: [{ targetType: "LETTER", targetId: randomUUID() }]
  });
  check(
    fieldCodesOf(unknownTarget.json).some((code) => code === "targets[0]:not_found" || code === "targets[0]:invalid_id"),
    "the refusal names the target"
  );

  const requestDigest = randomBytes(32).toString("hex");
  const documentNumber = `VW-${randomBytes(3).toString("hex")}`;
  const created = await staff.json("POST", "/api/v1/admin/requests/holds", 201, "the representative records a preservation request", {
    agency: "verify_web agency",
    documentNumber,
    requestSha256: requestDigest.toUpperCase(),
    targets: [
      { targetType: "LETTER", targetId: ids.letterId },
      { targetType: "USER", targetId: ids.writerId }
    ]
  });
  const hold = created.json ?? {};
  const holdPath = `/api/v1/admin/requests/holds/${encodeURIComponent(String(hold.id ?? ""))}`;
  check(
    hold.active === true && hold.canExtend === true && hold.end === null && hold.requestSha256 === requestDigest && hold.targets?.length === 2,
    "the request is active, can be extended once, keeps the scan's digest (lowercased) and names both targets"
  );
  check(
    Date.parse(hold.expiresAt) - Date.parse(hold.receivedAt) === settings.preservationHoldDays * DAY_MS,
    "it holds for the live preservationHoldDays from its receipt"
  );

  const recordsHeld = await myRecords(writer, "writer while the request holds");
  check(recordsHeld.text === recordsBefore.text, "a preservation request leaves no trace in the writer's My records (byte for byte)");
  const heldDetail = await writer.json("GET", letterPath, 200, "the writer's letter while the request holds");
  check(
    heldDetail.json?.retainedOnDelete === false && heldDetail.json?.retainedUntil === undefined,
    "the letter's delete notice does not reveal the request (an ordinary letter keeps no copy in the author's eyes)"
  );

  const extended = await staff.json("POST", `${holdPath}/extend`, 200, "the representative extends the request once");
  check(
    Date.parse(extended.json?.expiresAt) - Date.parse(hold.expiresAt) === settings.preservationExtensionDays * DAY_MS &&
      extended.json?.canExtend === false &&
      typeof extended.json?.extendedAt === "string",
    "the extension adds the live preservationExtensionDays, once"
  );
  const again = await staff.json("POST", `${holdPath}/extend`, 409, "a second extension is refused");
  check(fieldCodesOf(again.json).includes("hold:already_extended"), "the refusal says it was extended already");

  // Provisions: every refusal comes before anything is read or recorded.
  const paper = { agency: "verify_web court", documentNumber: `${documentNumber}-W` };
  const emergencyText = await staff.json(
    "POST",
    "/api/v1/admin/requests/provisions",
    409,
    "an emergency provision may ask for the text (this server has no seal keys, so it makes none)",
    {
      ...paper,
      ground: "EMERGENCY",
      targets: [{ targetType: "LETTER", targetId: ids.letterId, origin: true, text: true }]
    }
  );
  check(fieldCodesOf(emergencyText.json).includes("seal:not_configured"), "the text is not refused on an emergency: only the missing seal keys stop it");
  const preservationExport = await staff.json("POST", "/api/v1/admin/requests/provisions", 422, "a preservation request exports nothing", {
    ...paper,
    ground: "PRESERVATION",
    requestSha256: randomBytes(32).toString("hex"),
    targets: [{ targetType: "LETTER", targetId: ids.letterId, origin: true }]
  });
  check(fieldCodesOf(preservationExport.json).includes("ground:no_export"), "the refusal is ground: no_export");
  const noDigest = await staff.json("POST", "/api/v1/admin/requests/provisions", 422, "a warrant without its scan's digest is refused", {
    ...paper,
    ground: "WARRANT",
    targets: [{ targetType: "LETTER", targetId: ids.letterId, origin: true }]
  });
  check(fieldCodesOf(noDigest.json).includes("requestSha256:required"), "the refusal is requestSha256: required");
  const noKeys = await staff.json("POST", "/api/v1/admin/requests/provisions", 409, "a server without seal keys makes no provision", {
    ...paper,
    ground: "WARRANT",
    requestSha256: randomBytes(32).toString("hex"),
    targets: [{ targetType: "LETTER", targetId: ids.letterId, origin: true }]
  });
  check(fieldCodesOf(noKeys.json).includes("seal:not_configured"), "the refusal is seal: not_configured");
  check(!("bundleBase64" in (noKeys.json ?? {})), "no bundle leaves a refused provision");

  // The register: one entry per step, chained, nothing sealed and no letter text.
  const register = await staff.json("GET", `/api/v1/admin/requests/register?afterSeq=${headBefore}&limit=50`, 200, "the register after the request");
  const entries: Array<Record<string, any>> = register.json?.items ?? [];
  check(
    entries.map((entry) => entry.kind).join(",") === "PRESERVATION,PRESERVATION_EXTENDED",
    "the request and its extension are one entry each; the refused provisions recorded nothing",
    `kinds: ${entries.map((entry) => entry.kind).join(",") || "none"}`
  );
  check(
    entries.every((entry, index) => index === 0 || entry.prevHash === entries[index - 1].entryHash) && register.json?.verification?.ok === true,
    "each entry carries the hash of the one before it and the chain verifies"
  );
  check(
    entries[0]?.payload?.documentNumber === documentNumber &&
      entries[0]?.payload?.requestSha256 === requestDigest &&
      entries[0]?.staffLogin === hz.admin.loginId &&
      entries[0]?.holdId === hold.id,
    "the request's entry names the paper, the scan's digest, the request and the acting account"
  );
  check(!register.json || !JSON.stringify(register.json).includes(LETTER.slice(0, 20)), "the register carries no letter text");

  // Only the server writes the register: the hand-written monthly manifest and shredded disc entries are gone
  // (schema 17), and so is their route.
  const noteRes = await staff.request("POST", "/api/v1/admin/requests/register/notes", { body: { kind: "MANIFEST" } });
  const noteJson = await noteRes.json().catch(() => null);
  check(
    noteRes.status === 404 && noteJson?.error?.code === "NOT_FOUND",
    "the retired register notes route answers 404 NOT_FOUND",
    `${noteRes.status} ${String(noteJson?.error?.code ?? "")}`
  );

  const released = await staff.json("POST", `${holdPath}/release`, 200, "the representative releases the request");
  check(released.json?.active === false && released.json?.end === "RELEASED" && typeof released.json?.releasedAt === "string", "the request ended RELEASED");
  const releasedAgain = await staff.json("POST", `${holdPath}/release`, 409, "an ended request cannot be released again");
  check(fieldCodesOf(releasedAgain.json).includes("hold:ended"), "the refusal says it ended");

  const from = new Date(Date.now() - DAY_MS).toISOString();
  const to = new Date(Date.now() + DAY_MS).toISOString();
  const report = await staff.json(
    "GET",
    `/api/v1/admin/requests/report?from=${encodeURIComponent(from)}&to=${encodeURIComponent(to)}`,
    200,
    "the half-year counts"
  );
  const byKind = report.json?.entriesByKind ?? {};
  check(
    report.json?.preservationRequests === 1 &&
      byKind.PRESERVATION === 1 &&
      byKind.PRESERVATION_EXTENDED === 1 &&
      byKind.PRESERVATION_RELEASED === 1 &&
      !("MANIFEST" in byKind) &&
      !("DISC_SHREDDED" in byKind) &&
      Object.values(report.json?.provisionsByGround ?? {}).every((count) => count === 0) &&
      report.json?.people === 0,
    "the counts match what happened (one request, its steps, no provision)"
  );
  check(!JSON.stringify(report.json ?? {}).includes(documentNumber), "the counts carry no request content");

  const after = await staff.json("GET", "/api/v1/admin/requests", 200, "the overview after the release");
  const listed = (after.json?.holds ?? []).find((item: { id?: string }) => item.id === hold.id);
  check(listed?.active === false && listed?.end === "RELEASED", "the overview lists the released request");
  check(
    after.json?.register?.ok === true && after.json?.register?.headSeq === headBefore + 3,
    "the register verifies with three new entries (the request, its extension, its release)",
    `head ${String(after.json?.register?.headSeq)} after ${headBefore}`
  );

  const recordsAfter = await myRecords(writer, "writer after the request ended");
  check(recordsAfter.text === recordsBefore.text, "nothing of the request ever reached the writer's My records (byte for byte)");

  const moderator = new Browser(origin);
  const moderatorEnrolled = await enrollPasskey(moderator, hz.moderator.passphrase, "the development moderator enrolls a passkey and signs in");
  hz.moderator.passkey = moderatorEnrolled.passkey;
  await moderator.json("GET", "/api/v1/admin/requests", 403, "a moderator cannot open the requests screen");
  await moderator.json("GET", "/api/v1/admin/requests/register", 403, "a moderator cannot read the register");

  const unmark = await runServerCli(hz, ["staff", "representative", hz.admin.loginId, "--clear"]);
  must(unmark.code === 0, "hz-server staff representative --clear takes the mark away (exit 0)", unmark.stderr.trim().split(/\r?\n/).slice(-3).join(" | "));
  await staff.json("GET", "/api/v1/admin/requests", 403, "without the mark the screen closes at once");
}

/**
 * Personal staff accounts and their passkeys through the web origin, the way the console's pages call them. The
 * admin creates a moderator (`/admin/staff`): its three enrollment words enroll one passkey in a fresh browser and are
 * used up (wrong words and a words-only sign-in sign nobody in). The holder adds a second, synced passkey after a
 * fresh check with the first (one challenge, answered once), renames it, signs in with it, removes the first (their
 * other session ends, this one continues) and cannot remove the last. The admin lists the account's passkeys, resets
 * it (every passkey and session gone, new words enroll again), removes the new passkey (the session ends), cannot
 * remove their own passkey there, and disables the account. Words, credentials and keys are never printed.
 */
async function staffAccounts(origin: string, hz: Hz, admin: Browser): Promise<void> {
  log("\n[staff] personal accounts and passkeys in browser sessions");
  const listed = await admin.json("GET", "/api/v1/admin/staff", 200, "admin lists the staff accounts");
  const items: Array<Record<string, unknown>> = listed.json?.items ?? [];
  const devAdminItem = items.find((item) => item.loginId === hz.admin.loginId);
  check(
    devAdminItem?.role === "ADMIN" && devAdminItem?.status === "ACTIVE" && Number(devAdminItem?.passkeys) >= 1 && devAdminItem?.enrollmentPending === false,
    "the development admin is listed ACTIVE with its passkey"
  );
  check(
    items.every((item) => !("passphraseDigest" in item) && !("passwordHash" in item) && !("totpSecret" in item) && !("totpEnabled" in item) && !("locked" in item)) &&
      !PASSKEY_SECRET_FIELD.test(JSON.stringify(items)),
    "the staff list carries no word digest, authenticator secret, passkey key, credential id or counter"
  );

  const loginId = `verify-${randomBytes(4).toString("hex")}`;
  const created = await admin.request("POST", "/api/v1/admin/staff", { body: { loginId, displayName: "Verify moderator", role: "MODERATOR" } });
  const createdJson = await created.json().catch(() => null);
  must(created.status === 201, `admin creates a moderator account (${created.status})`);
  check((created.headers.get("cache-control") ?? "").includes("no-store"), "the enrollment words answer is not cached");
  const words: string = createdJson?.passphrase ?? "";
  must(words.trim().split(/\s+/).length === 3, "three enrollment words are returned once");
  const accountId: string = createdJson?.account?.id ?? "";
  const expiresAt = Date.parse(createdJson?.account?.enrollmentExpiresAt ?? "");
  check(
    createdJson?.account?.status === "ACTIVE" &&
      createdJson?.account?.enrollmentPending === true &&
      createdJson?.account?.passkeys === 0 &&
      createdJson?.account?.needsReset === false &&
      expiresAt > Date.now() + 6 * DAY_MS &&
      expiresAt < Date.now() + 8 * DAY_MS,
    "the new account is ACTIVE and waits for its first passkey, with words valid for the default seven days"
  );

  const holder = new Browser(origin);
  const wrong = await holder.json("POST", "/api/v1/admin/enroll/options", 401, "wrong enrollment words are refused", { passphrase: "wrong words test" });
  check(wrong.json?.error?.code === "INVALID_CREDENTIALS", "wrong words answer INVALID_CREDENTIALS");
  const wordsOnly = await holder.json("POST", "/api/v1/admin/login", 422, "the words alone sign nobody in", { passphrase: words });
  check(wordsOnly.json?.error?.code === "CLIENT_UPDATE_REQUIRED" && !holder.jar.has("46hz_admin"), "a words sign-in body sets no staff cookie");

  const first = SoftPasskey.es256();
  const enrolled = await enrollPasskey(holder, words, "the holder enrolls a passkey with the three words", first);
  check(holder.jar.has("46hz_admin") && !enrolled.json?.staffToken, "enrollment signs the browser in with the cookie only");
  check(enrolled.json?.account?.loginId === loginId && enrolled.json?.role === "MODERATOR", "enrollment answers with the moderator account");
  check(enrolled.options?.user?.name === loginId && enrolled.options?.excludeCredentials?.length === 0, "the creation options name the account and exclude nothing yet");
  const reused = await new Browser(origin).json("POST", "/api/v1/admin/enroll/options", 401, "used-up enrollment words are refused", { passphrase: words });
  check(reused.json?.error?.code === "INVALID_CREDENTIALS", "the words worked once");

  const holderMe = await holder.json("GET", "/api/v1/session/me", 200, "holder /session/me");
  check(holderMe.json?.staffRole === "MODERATOR", "the holder's browser is a MODERATOR session");
  await holder.json("GET", "/api/v1/admin/staff", 403, "a moderator cannot open account management");
  await holder.json("GET", "/api/v1/admin/access-log", 403, "a moderator cannot open the staff access log");
  const holderSession = await holder.json("GET", "/api/v1/admin/session", 200, "holder /admin/session");
  check(holderSession.json?.role === "MODERATOR" && holderSession.json?.account?.loginId === loginId, "the browser session is the holder's account");

  const own = await holder.json("GET", "/api/v1/admin/account/passkeys", 200, "My account lists the holder's passkeys");
  const firstId: string = own.json?.items?.[0]?.id ?? "";
  check(
    own.json?.items?.length === 1 && typeof own.json.items[0].nickname === "string" && own.json.items[0].nickname.length > 0 && Number.isInteger(own.json?.limits?.max),
    "one passkey, named by number, with the form rules"
  );
  check(!PASSKEY_SECRET_FIELD.test(JSON.stringify(own.json)), "the passkey list carries no key, credential id, counter or device detail");

  // Adding a passkey: one challenge, a fresh check with the passkey held, the new one, both sent together.
  const addOptions = await holder.json("POST", "/api/v1/admin/account/passkeys/options", 200, "add-passkey options");
  check((addOptions.res.headers.get("cache-control") ?? "").includes("no-store"), "add-passkey options are not cached");
  check(
    addOptions.json?.stepUp?.challenge === addOptions.json?.creation?.challenge &&
      addOptions.json?.stepUp?.allowCredentials?.some((entry: { id: string }) => entry.id === first.id) &&
      addOptions.json?.creation?.excludeCredentials?.some((entry: { id: string }) => entry.id === first.id),
    "the fresh check allows and the creation excludes the passkey already held, under one challenge"
  );
  const second = SoftPasskey.ed25519().synced();
  const addBody = {
    stepUp: first.assert(addOptions.json.stepUp, holder.origin),
    credential: second.register(addOptions.json.creation, holder.origin),
    nickname: "Verify tablet"
  };
  const added = await holder.json("POST", "/api/v1/admin/account/passkeys", 201, "the holder adds a synced EdDSA passkey after a fresh check", addBody);
  const secondId: string = added.json?.id ?? "";
  check(added.json?.nickname === "Verify tablet" && added.json?.backedUp === true, "the new passkey keeps its name and reads as synced");
  const replay = await holder.json("POST", "/api/v1/admin/account/passkeys", 400, "the same answers sent again are refused", addBody);
  check(replay.json?.error?.code === "PASSKEY_REFUSED", "the challenge answered once (PASSKEY_REFUSED)");
  await holder.json("PATCH", `/api/v1/admin/account/passkeys/${encodeURIComponent(secondId)}`, 200, "the holder renames the new passkey", {
    nickname: "Verify phone"
  });
  await holder.json("GET", "/api/v1/admin/account", 200, "adding a passkey ended no session");

  const holderLogout = await holder.request("POST", "/api/v1/admin/logout", { body: {} });
  await holderLogout.arrayBuffer();
  check(holderLogout.status === 204 && !holder.jar.has("46hz_admin"), `holder signs out (${holderLogout.status})`);
  await passkeyLogin(holder, second, "the holder signs in with the synced passkey (counter 0)");
  const otherDevice = new Browser(origin);
  await passkeyLogin(otherDevice, first, "the holder signs in on another device with the first passkey");

  const removed = await holder.request("DELETE", `/api/v1/admin/account/passkeys/${encodeURIComponent(firstId)}`);
  await removed.arrayBuffer();
  check(removed.status === 200 && holder.jar.has("46hz_admin"), `the holder removes the first passkey and keeps a fresh cookie (${removed.status})`);
  await holder.json("GET", "/api/v1/admin/account", 200, "the removing browser stays signed in");
  await otherDevice.json("GET", "/api/v1/admin/account", 401, "removing a passkey ends the account's other sessions");
  await passkeyLogin(new Browser(origin), first, "a removed passkey signs nobody in", 401);
  const last = await holder.json("DELETE", `/api/v1/admin/account/passkeys/${encodeURIComponent(secondId)}`, 409, "the last passkey cannot be removed");
  check(last.json?.error?.code === "LAST_PASSKEY", "the refusal is LAST_PASSKEY");

  must(hz.moderator.passkey !== null, "the development moderator holds a passkey");
  const devModeratorBrowser = new Browser(origin);
  const devLogin = await passkeyLogin(devModeratorBrowser, hz.moderator.passkey!, "the development moderator signs in with its passkey");
  check(devLogin.json?.role === "MODERATOR" && devLogin.json?.account?.loginId === hz.moderator.loginId, "the seeded moderator account works");

  // The admin's view of the account's passkeys, then a reset: every passkey and session goes, new words enroll again.
  const adminView = await admin.json("GET", `/api/v1/admin/staff/${encodeURIComponent(accountId)}/passkeys`, 200, "the admin lists the account's passkeys");
  check(
    adminView.json?.items?.length === 1 && adminView.json.items[0].nickname === "Verify phone" && !PASSKEY_SECRET_FIELD.test(JSON.stringify(adminView.json)),
    "the admin sees names and dates only"
  );
  const resetRes = await admin.request("POST", `/api/v1/admin/staff/${encodeURIComponent(accountId)}/reset`, { body: {} });
  const resetJson = await resetRes.json().catch(() => null);
  must(resetRes.status === 200, `admin resets the account (${resetRes.status})`);
  check((resetRes.headers.get("cache-control") ?? "").includes("no-store"), "reset words response is not cached");
  const resetWords: string = resetJson?.passphrase ?? "";
  must(resetWords.trim().split(/\s+/).length === 3 && resetWords !== words, "reset returns new enrollment words");
  check(resetJson?.account?.passkeys === 0 && resetJson?.account?.enrollmentPending === true, "the reset removed every passkey");
  await holder.json("GET", "/api/v1/admin/account", 401, "reset ends existing sessions");
  await passkeyLogin(holder, second, "a passkey from before the reset signs nobody in", 401);
  const third = await enrollPasskey(holder, resetWords, "the new words enroll a new passkey after the reset");
  check(third.options?.user?.id === enrolled.options?.user?.id, "the account keeps its user handle across the reset");

  // The admin removes that passkey: the holder's session ends, and the account now needs a reset.
  const thirdList = await admin.json("GET", `/api/v1/admin/staff/${encodeURIComponent(accountId)}/passkeys`, 200, "the admin lists the new passkey");
  const thirdId: string = thirdList.json?.items?.[0]?.id ?? "";
  const adminRemoved = await admin.json(
    "DELETE",
    `/api/v1/admin/staff/${encodeURIComponent(accountId)}/passkeys/${encodeURIComponent(thirdId)}`,
    200,
    "the admin removes the account's last passkey"
  );
  check(adminRemoved.json?.passkeys === 0 && adminRemoved.json?.needsReset === true, "without passkey or words the account needs a reset");
  await holder.json("GET", "/api/v1/admin/account", 401, "the admin's removal ends the holder's session");

  // Your own passkeys are managed in My account, not here.
  const adminOwn = await admin.json("GET", "/api/v1/admin/account/passkeys", 200, "the admin lists their own passkeys");
  const adminSelf = await admin.json("GET", "/api/v1/admin/session", 200, "the admin's session");
  const selfRefused = await admin.json(
    "DELETE",
    `/api/v1/admin/staff/${encodeURIComponent(adminSelf.json?.account?.id ?? "")}/passkeys/${encodeURIComponent(adminOwn.json?.items?.[0]?.id ?? "")}`,
    409,
    "account management refuses removing your own passkey"
  );
  check(selfRefused.json?.error?.code === "SELF_CHANGE_REFUSED", "the refusal is SELF_CHANGE_REFUSED");

  // The admin disables the new account.
  const disabled = await admin.json("PATCH", `/api/v1/admin/staff/${encodeURIComponent(accountId)}`, 200, "admin disables the account", { status: "DISABLED" });
  check(disabled.json?.status === "DISABLED", "the account is DISABLED");
}

// ───────────────────────────── standalone + embedded ─────────────────────────────

function buildStandalone(hzUrl: string): void {
  log(`building the standalone web server (HZ_SERVER_URL → ${hzUrl})…`);
  const nextBin = join(REPO_ROOT, "node_modules", "next", "dist", "bin", "next");
  const result = spawnSync(process.execPath, [nextBin, "build"], {
    cwd: WEB_ROOT,
    env: { ...cleanEnvironment(), HZ_SERVER_URL: hzUrl, NEXT_BUILD_MODE: "standalone", NEXT_TELEMETRY_DISABLED: "1" },
    stdio: ["ignore", "pipe", "pipe"],
    encoding: "utf8"
  });
  if (result.status !== 0) {
    throw new CheckError(`next build failed:\n${`${result.stdout}\n${result.stderr}`.split(/\r?\n/).slice(-25).join("\n")}`);
  }
}

/** The rewrite target frozen into an existing standalone build. */
function builtRewriteTarget(): string | null {
  try {
    const manifest = JSON.parse(readFileSync(join(WEB_ROOT, ".next", "routes-manifest.json"), "utf8"));
    const rewrites = Array.isArray(manifest.rewrites) ? manifest.rewrites : manifest.rewrites?.beforeFiles ?? [];
    const api = rewrites.find((rule: { source: string }) => rule.source.startsWith("/api/v1"));
    return api ? new URL(api.destination.replace(/\/api\/v1.*$/, "")).origin : null;
  } catch {
    return null;
  }
}

async function verifyStandalone(options: Options): Promise<void> {
  log("\n== standalone (Next server proxying to hz-server) ==");
  const bin = ensureServerBin(options);
  let hzPort = await freePort();
  if (options.skipBuild) {
    const target = builtRewriteTarget();
    must(target !== null, "existing standalone build found (--skip-build)");
    hzPort = Number(new URL(target as string).port);
  } else {
    buildStandalone(`http://127.0.0.1:${hzPort}`);
  }
  const serverJs = join(STANDALONE_DIR, "server.js");
  must(existsSync(serverJs), "apps/web/.next/standalone/apps/web/server.js exists");
  // `next build` leaves static assets outside the standalone folder.
  cpSync(join(WEB_ROOT, ".next", "static"), join(STANDALONE_DIR, ".next", "static"), { recursive: true });
  if (existsSync(join(WEB_ROOT, "public"))) cpSync(join(WEB_ROOT, "public"), join(STANDALONE_DIR, "public"), { recursive: true });

  const webPort = await freePort();
  // The page origin a browser shows (the relying party id is localhost); connections go to 127.0.0.1.
  const origin = `http://localhost:${webPort}`;
  const listen = `http://127.0.0.1:${webPort}`;
  const hz = await startHz(bin, hzPort, origin, [origin, listen], "standalone");
  pass(`hz-server healthy on 127.0.0.1:${hzPort}`);
  const dir = mkdtempSync(join(tmpdir(), "46hz-verify-web-next-"));
  tempDirs.push(dir);
  const next = startProcess(
    "next-standalone",
    process.execPath,
    [serverJs],
    STANDALONE_DIR,
    { ...cleanEnvironment(), NODE_ENV: "production", PORT: String(webPort), HOSTNAME: "127.0.0.1", NEXT_TELEMETRY_DISABLED: "1" },
    dir
  );
  await waitHttp(next, `${listen}/`, (status) => status === 200);
  pass(`standalone web server ready on ${listen} (page origin ${origin})`);

  const ko = readLocale("ko_KR");
  const title = readBrandTitle();
  log("\n[pages] every route through the web origin");
  await checkPages(new Browser(origin), title, ko, false);
  await checkSecurityHeaders(new Browser(origin), "standalone");
  await flow(origin, hz, next);
}

/** BUILD_DEFAULTS.brand.title (the static `<title>`), read from the generated defaults. */
function readBrandTitle(): string {
  const source = readFileSync(join(WEB_ROOT, "lib", "config", "defaults.gen.ts"), "utf8");
  const match = /brand:\s*\{[^}]*title:\s*"([^"]+)"/.exec(source);
  return match ? match[1] : "46Hz";
}

/** BUILD_DEFAULTS.brand.name (what `{brand}` reads in the prerendered pages), read from the generated defaults. */
function readBrandName(): string {
  const source = readFileSync(join(WEB_ROOT, "lib", "config", "defaults.gen.ts"), "utf8");
  const match = /brand:\s*\{[^}]*name:\s*"([^"]+)"/.exec(source);
  return match ? match[1] : "46Hz";
}

async function verifyEmbedded(options: Options): Promise<void> {
  log("\n== static export embedded in hz-server (--features embed-web) ==");
  must(existsSync(join(WEB_ROOT, "out", "index.html")), "apps/web/out exists (npm run build:export -w apps/web)");
  const bin = ensureServerBin(options, ["embed-web"]);
  const port = await freePort();
  const origin = `http://localhost:${port}`;
  const hz = await startHz(bin, port, origin, [origin], "embedded");
  pass(`embed-web hz-server healthy on 127.0.0.1:${port} (page origin ${origin})`);
  const browser = new Browser(origin);
  const ko = readLocale("ko_KR");
  log("\n[pages] export served by hz-server");
  await checkPages(browser, readBrandTitle(), ko, true);
  await checkSecurityHeaders(browser, "embedded");

  const id = randomBytes(6).toString("hex");
  for (const path of [`/letters/${id}`, `/reply/${id}/`, `/admin/letters/${id}`, `/admin/replies/${id}/`]) {
    const res = await browser.request("GET", path, { accept: "text/html" });
    await res.arrayBuffer();
    check(res.status === 200 && (res.headers.get("cache-control") ?? "") === "no-cache", `placeholder fallback ${path.replace(id, "<id>")} → 200 no-cache`);
  }
  const txt = await browser.request("GET", `/letters/${id}/index.txt`, { accept: "*/*" });
  await txt.arrayBuffer();
  check(txt.status === 200 && (txt.headers.get("content-type") ?? "").startsWith("text/plain"), "RSC payload /letters/<id>/index.txt → text/plain");
  const html = await (await browser.request("GET", "/", { accept: "text/html" })).text();
  const asset = /\/_next\/static\/[^"']+\.js/.exec(html)?.[0];
  if (asset) {
    const res = await browser.request("GET", asset, { accept: "*/*" });
    await res.arrayBuffer();
    check(res.status === 200 && (res.headers.get("cache-control") ?? "").includes("immutable"), "/_next/static/* → immutable caching");
  } else {
    check(false, "page references a /_next/static script");
  }
  const api = await browser.request("GET", "/api/v1/does-not-exist", { accept: "text/html" });
  const apiText = await api.text();
  check(api.status === 404 && !apiText.includes("<html"), "/api/v1/* is never served from the UI");
  const traversal = await browser.request("GET", "/..%2f..%2fCargo.toml", { accept: "*/*" });
  await traversal.arrayBuffer();
  check(traversal.status === 404 || traversal.status === 400, `path traversal refused (${traversal.status})`);
  await flowOnboardingOnly(browser);
  await checkDiagnosis(origin, hz, null, browser, "embedded");
  await embeddedStaffSignIn(origin, hz);
}

/**
 * The staff console of the export on the server's own origin: the development admin enrolls a passkey with its public
 * words and signs in with it (cookie only), and `/admin/session` names the account.
 */
async function embeddedStaffSignIn(origin: string, hz: Hz): Promise<void> {
  const staff = new Browser(origin);
  const enrolled = await enrollPasskey(staff, hz.admin.passphrase, "export: the development admin enrolls a passkey");
  check(staff.jar.has("46hz_admin") && !enrolled.json?.staffToken, "export: enrollment sets the staff cookie, no token");
  const signedIn = new Browser(origin);
  await passkeyLogin(signedIn, enrolled.passkey, "export: passkey sign-in on the server's own origin");
  const session = await signedIn.json("GET", "/api/v1/admin/session", 200, "export: /admin/session");
  check(session.json?.role === "ADMIN" && session.json?.account?.loginId === hz.admin.loginId, "export: the session is the development admin's");
}

async function flowOnboardingOnly(browser: Browser): Promise<void> {
  const onboard = await browser.json("POST", "/api/v1/session/onboard", 201, "same-origin onboarding (export)", {
    language: "ko_KR",
    ageRange: "ADULT",
    preferredReplyType: "COMFORT",
    sensitiveConsent: true,
    consentVersion: readLocale("ko_KR")["onboarding.consentVersion"]
  });
  check(!onboard.json?.sessionToken && browser.jar.has("46hz_session"), "export: cookie session, no token in the body");
  const records = await myRecords(browser, "export visitor");
  check(
    typeof records.json?.sensitiveConsentAt === "string" && Array.isArray(records.json?.origins) && records.json.origins.length === 0,
    "export: My records shows the consent and no record yet"
  );
}

async function main(): Promise<number> {
  let options: Options | null;
  try {
    options = parseOptions(process.argv.slice(2));
  } catch (error) {
    console.error((error as Error).message);
    return 2;
  }
  if (!options) {
    log(HELP);
    return 0;
  }
  const started = Date.now();
  try {
    await verifyStandalone(options);
    if (options.embedded) {
      await stopAll(options.keep);
      procs.length = 0;
      tempDirs.length = 0;
      await verifyEmbedded(options);
    }
  } catch (error) {
    failures += 1;
    log(`  FAIL ${(error as Error).message}`);
  } finally {
    await stopAll(options.keep);
  }
  const seconds = Math.round((Date.now() - started) / 1000);
  log(failures === 0 ? `\nverify_web: all checks passed (${seconds} s)` : `\nverify_web: ${failures} check(s) failed (${seconds} s)`);
  return failures === 0 ? 0 : 1;
}

process.exitCode = await main();
