// Live end-to-end verification of the .NET MAUI client (spec-maui §5).
//
//   node scripts/verify_maui.ts [--no-build] [--keep]
//
// Builds hz-server + hz-indexer (debug), starts them on 127.0.0.1 in a temp directory (fresh indexer signing
// key, servers.toml listing the server plus one unreachable entry, deliveryDelaySeconds = 0), then runs the
// xUnit tests with Category=E2E twice:
//   1. HZ46_E2E_PHASE=online  — signed directory + signature check, pick + onboard, letter → staff approval →
//      second device reply → approval → reply.delivered over SSE → keep in vault → relaunch reconnects to the
//      saved server without contacting the indexer;
//   2. hz-server stopped, HZ46_E2E_PHASE=offline — the saved server is down: fallback to the directory with the
//      saved server first, and the letter read back from the vault offline.
// The apps sign no staff in (staff use the web console, which the settings screen opens in the browser). The tests
// approve through the staff API as the development moderator account the server creates at start: they enroll a
// software passkey with its public enrollment words, handed to them as HZ46_E2E_MODERATOR_PASSPHRASE. This script
// checks first that those words enroll a passkey that signs in (scripts/passkey.ts, origin http://localhost:<port>).
// The MAUI app has no Windows head (Android, plus iOS / Mac Catalyst on macOS); the Windows client's launch check is
// scripts/verify_winui.ts. Everything started
// here is stopped; exit code ≠ 0 on any failure. Zero dependencies (Node ≥ 24 runs this file directly).

import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { randomBytes } from "node:crypto";
import { createWriteStream, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, type WriteStream } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { setTimeout as sleep } from "node:timers/promises";
import { SoftPasskey } from "./passkey.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const EXE = process.platform === "win32" ? ".exe" : "";
const SERVER_ID = "e2e-seoul-1";
const DOWN_SERVER_ID = "e2e-down-1";
const KEY_ID = "e2e-key";
/**
 * The development moderator account a development hz-server creates at start, with its public enrollment words (a
 * development server never uses them up; a production start disables and empties the account). The E2E approves
 * letters and replies as this account, with a passkey it enrolls with these words.
 */
const DEV_MODERATOR = { loginId: "moderator", words: "local dev moderator" } as const;
/**
 * Staff passkey ceremonies per client address per window on this server (`[security.admin_login]`): every call
 * comes from 127.0.0.1, and the preflight (enrollment options, enrollment, sign-in) and the tests' own enrollment
 * would otherwise meet the factory limit of five.
 */
const ADMIN_LOGIN_MAX_REQUESTS = 30;

const { values: args } = parseArgs({
  options: {
    "no-build": { type: "boolean", default: false },
    keep: { type: "boolean", default: false },
    help: { type: "boolean", default: false }
  }
});
if (args.help) {
  console.log("usage: node scripts/verify_maui.ts [--no-build] [--keep]");
  process.exit(0);
}

class CheckError extends Error {}

function log(message: string): void {
  console.log(`[verify:maui] ${message}`);
}

interface Proc {
  name: string;
  child: ChildProcess;
  logPath: string;
  log: WriteStream;
}

const running: Proc[] = [];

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

/** The parent environment minus anything that could configure an AI provider, staff, storage or the indexer. */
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

function tail(path: string, lines = 30): string {
  try {
    return readFileSync(path, "utf8").split(/\r?\n/).slice(-lines).join("\n");
  } catch {
    return "(no log)";
  }
}

function start(name: string, bin: string, argv: string[], cwd: string, env: Record<string, string>): Proc {
  const logPath = join(cwd, `${name}.log`);
  const stream = createWriteStream(logPath);
  const child = spawn(bin, argv, { cwd, env, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  child.stdout?.pipe(stream, { end: false });
  child.stderr?.pipe(stream, { end: false });
  const proc = { name, child, logPath, log: stream };
  running.push(proc);
  return proc;
}

async function stop(proc: Proc): Promise<void> {
  if (proc.child.exitCode === null && proc.child.signalCode === null) {
    const exited = new Promise<void>((done) => proc.child.once("exit", () => done()));
    proc.child.kill();
    await Promise.race([exited, sleep(10_000)]);
  }
  proc.log.end();
  const index = running.indexOf(proc);
  if (index >= 0) running.splice(index, 1);
}

async function waitFor(what: string, proc: Proc, probe: () => Promise<boolean>, timeoutMs = 60_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    if (proc.child.exitCode !== null) {
      throw new CheckError(`${proc.name} exited while waiting for ${what}:\n${tail(proc.logPath)}`);
    }
    try {
      if (await probe()) return;
    } catch {
      // not ready yet
    }
    if (Date.now() > deadline) throw new CheckError(`${what} not ready within ${timeoutMs / 1000} s:\n${tail(proc.logPath)}`);
    await sleep(200);
  }
}

function run(command: string, argv: string[], env?: Record<string, string>): { code: number; output: string } {
  const result = spawnSync(command, argv, {
    cwd: REPO_ROOT,
    env: env ?? process.env,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    windowsHide: true
  });
  if (result.error) throw new CheckError(`${command} failed to start: ${result.error.message}`);
  return { code: result.status ?? 1, output: `${result.stdout ?? ""}${result.stderr ?? ""}` };
}

interface StaffAnswer {
  status: number;
  json: {
    role?: string;
    staffToken?: string;
    account?: { loginId?: string };
    error?: { code?: string };
    // biome-ignore lint: WebAuthn options are passed through to the software passkey
    [key: string]: any;
  } | null;
}

/** A JSON POST to the server as a non-web client (staff tokens come back in the body); `staff` signs the call. */
async function postStaff(serverUrl: string, path: string, body: unknown, staff?: string): Promise<StaffAnswer> {
  const headers: Record<string, string> = { "content-type": "application/json", accept: "application/json", "x-hz-client": "maui" };
  if (staff) headers["x-hz-staff-token"] = staff;
  const res = await fetch(`${serverUrl}${path}`, { method: "POST", headers, body: JSON.stringify(body), signal: AbortSignal.timeout(15_000) });
  return { status: res.status, json: (await res.json().catch(() => null)) as StaffAnswer["json"] };
}

/**
 * Before the E2E runs, the development moderator's enrollment words enroll a software passkey and that passkey signs
 * in (a clear failure instead of approvals that never get a staff token). The page origin is the server's with
 * 127.0.0.1 written as localhost: an IP address is never a relying party id, and a development server accepts any
 * localhost origin. Both tokens are signed out again; the passkey stays on the throwaway server.
 */
async function checkModeratorPasskey(serverUrl: string): Promise<void> {
  const origin = serverUrl.replace("://127.0.0.1", "://localhost");
  const passkey = SoftPasskey.es256();
  const options = await postStaff(serverUrl, "/api/v1/admin/enroll/options", { passphrase: DEV_MODERATOR.words });
  if (options.status !== 200) {
    throw new CheckError(
      `the development moderator's enrollment words open no enrollment (HTTP ${options.status} ${options.json?.error?.code ?? ""}): is the server a development build with staff passkeys?`
    );
  }
  const enrolled = await postStaff(serverUrl, "/api/v1/admin/enroll", { passphrase: DEV_MODERATOR.words, credential: passkey.register(options.json as never, origin) });
  if (enrolled.status !== 200 || enrolled.json?.role !== "MODERATOR" || typeof enrolled.json.staffToken !== "string") {
    throw new CheckError(`the development moderator cannot enroll a passkey (HTTP ${enrolled.status} ${enrolled.json?.error?.code ?? ""})`);
  }
  await postStaff(serverUrl, "/api/v1/admin/logout", {}, enrolled.json.staffToken).catch(() => undefined);
  const loginOptions = await postStaff(serverUrl, "/api/v1/admin/login/options", {});
  const login = loginOptions.status === 200 ? await postStaff(serverUrl, "/api/v1/admin/login", { credential: passkey.assert(loginOptions.json as never, origin) }) : loginOptions;
  if (login.status !== 200 || login.json?.role !== "MODERATOR" || typeof login.json.staffToken !== "string") {
    throw new CheckError(`the development moderator's passkey does not sign in (HTTP ${login.status} ${login.json?.error?.code ?? ""})`);
  }
  // The preflight token is not needed: sign it out again so it does not outlive the check.
  await postStaff(serverUrl, "/api/v1/admin/logout", {}, login.json.staffToken).catch(() => undefined);
  log(`development moderator account "${login.json.account?.loginId ?? DEV_MODERATOR.loginId}" enrolls a passkey and signs in with it (origin ${origin})`);
}

/** Runs the E2E tests for one phase and returns the number of passed tests. */
function runE2E(phase: "online" | "offline", env: Record<string, string>): number {
  log(`dotnet test (Category=E2E, phase ${phase})`);
  const { code, output } = run(
    "dotnet",
    ["test", "apps/native/tests", "--filter", "Category=E2E", "--logger", "console;verbosity=normal"],
    { ...process.env, ...env, HZ46_E2E: "1", HZ46_E2E_PHASE: phase } as Record<string, string>
  );
  // "Passed!  - Failed: 0, Passed: 2, ..." (minimal) or "Total tests: 3 / Passed: 2 / Failed: 0" (normal verbosity).
  const compact = /(?:Passed|Failed)!\s+-\s+Failed:\s+(\d+),\s+Passed:\s+(\d+)/.exec(output);
  const failedCount = compact ? Number(compact[1]) : Number(/^\s*Failed:\s+(\d+)/m.exec(output)?.[1] ?? "0");
  const passedCount = compact ? Number(compact[2]) : Number(/^\s*Passed:\s+(\d+)/m.exec(output)?.[1] ?? "-1");
  const lines = output.split(/\r?\n/);
  const relevant: string[] = [];
  lines.forEach((line, i) => {
    if (/^\s*(Passed|Skipped) |Passed!|Failed!|error [A-Z]+\d+/.test(line)) relevant.push(line);
    // A failed test: its message and the first stack frames.
    if (/^\s*Failed /.test(line)) relevant.push(...lines.slice(i, i + 14));
  });
  console.log(relevant.slice(0, 120).join("\n"));
  if (code !== 0 || failedCount !== 0 || passedCount < 0) {
    throw new CheckError(`E2E phase ${phase} failed (exit ${code}, ${failedCount} failed)`);
  }
  return passedCount;
}

async function main(): Promise<void> {
  if (!args["no-build"]) {
    log("cargo build -p hz-server -p hz-indexer");
    const built = run("cargo", ["build", "-q", "-p", "hz-server", "-p", "hz-indexer"]);
    if (built.code !== 0) throw new CheckError(`cargo build failed:\n${built.output.split(/\r?\n/).slice(-20).join("\n")}`);
  }
  const target = process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(REPO_ROOT, "target");
  const serverBin = join(target, "debug", `hz-server${EXE}`);
  const indexerBin = join(target, "debug", `hz-indexer${EXE}`);
  for (const bin of [serverBin, indexerBin]) if (!existsSync(bin)) throw new CheckError(`missing ${bin}`);

  const dir = mkdtempSync(join(tmpdir(), "46hz-maui-"));
  log(`temp dir ${dir}`);
  let failed = true;
  try {
    const [serverPort, indexerPort, downPort] = [await freePort(), await freePort(), await freePort()];
    const serverUrl = `http://127.0.0.1:${serverPort}`;
    const indexerUrl = `http://127.0.0.1:${indexerPort}`;

    // hz-server
    const serverDir = join(dir, "server");
    mkdirSync(serverDir, { recursive: true });
    writeFileSync(
      join(serverDir, "settings.toml"),
      `[delivery]\ndelivery_delay_seconds = 0\n\n[security.admin_login]\nmax_requests = ${ADMIN_LOGIN_MAX_REQUESTS}\nwindow_seconds = 300\n`,
      "utf8"
    );
    const server = start("hz-server", serverBin, ["serve"], serverDir, {
      ...cleanEnvironment(),
      HZ_ENV: "development",
      HZ_BIND: `127.0.0.1:${serverPort}`,
      HZ_SERVER_ID: SERVER_ID,
      HZ_SETTINGS_PATH: join(serverDir, "settings.toml"),
      HZ_SETTINGS_OVERRIDE_PATH: join(serverDir, ".settings.override.json"),
      HZ_SESSION_SECRET: secret(48),
      HZ_MIGRATION_CODE_PEPPER: secret(32),
      HZ_SETTINGS_ENCRYPTION_KEY: secret(32),
      HZ_MCP_TOKEN: randomBytes(32).toString("base64url"),
      HZ_MCP_ALLOW_LOOPBACK: "false",
      // Staff: the development accounts the server creates at start (DEV_MODERATOR below); no HZ_WEBAUTHN_* (the
      // development relying party: id localhost, any localhost origin).
      HZ_DB_ENGINE: "embedded",
      HZ_DATABASE_PATH: join(serverDir, "data", "46hz.db"),
      RUST_LOG: "warn"
    });
    await waitFor("hz-server health", server, async () => {
      const res = await fetch(`${serverUrl}/api/v1/health`, { signal: AbortSignal.timeout(1000) });
      return res.status === 200 && ((await res.json()) as { status?: string }).status === "ok";
    });
    log(`hz-server ${SERVER_ID} on ${serverUrl}`);
    await checkModeratorPasskey(serverUrl);

    // hz-indexer with a fresh signing key
    const indexerDir = join(dir, "indexer");
    mkdirSync(indexerDir, { recursive: true });
    const keyPath = join(indexerDir, "indexer.pk8");
    const keygen = spawnSync(indexerBin, ["keygen", keyPath], { cwd: indexerDir, encoding: "utf8", windowsHide: true, env: cleanEnvironment() });
    const publicKey = (keygen.stdout ?? "").trim();
    if (keygen.status !== 0 || !/^[A-Za-z0-9_-]{43}$/.test(publicKey)) throw new CheckError(`hz-indexer keygen failed:\n${keygen.stderr}`);
    const pinnedKey = `${KEY_ID}:${publicKey}`;
    const toml = (path: string) => path.replaceAll("\\", "/");
    writeFileSync(
      join(indexerDir, "servers.toml"),
      [
        "[[server]]",
        `id = "${SERVER_ID}"`,
        `url = "${serverUrl}"`,
        'region = "KR"',
        "[server.name]",
        'ko_KR = "검증 서버"',
        'en_US = "Verification server"',
        "",
        "[[server]]",
        `id = "${DOWN_SERVER_ID}"`,
        `url = "http://127.0.0.1:${downPort}"`,
        'region = "KR"',
        "[server.name]",
        'ko_KR = "꺼진 서버"',
        ""
      ].join("\n"),
      "utf8"
    );
    writeFileSync(
      join(indexerDir, "indexer.toml"),
      [
        `bind = "127.0.0.1:${indexerPort}"`,
        `servers_file = "${toml(join(indexerDir, "servers.toml"))}"`,
        `signing_key_file = "${toml(keyPath)}"`,
        `key_id = "${KEY_ID}"`,
        "probe_interval_seconds = 1",
        "probe_timeout_ms = 1500",
        "degraded_latency_ms = 1500",
        "cache_ttl_seconds = 0",
        "rate_limit_requests = 0",
        ""
      ].join("\n"),
      "utf8"
    );
    const indexer = start("hz-indexer", indexerBin, ["--config", join(indexerDir, "indexer.toml"), "serve"], indexerDir, {
      ...cleanEnvironment(),
      HZ_INDEXER_LOG: "warn"
    });
    await waitFor("hz-indexer directory", indexer, async () => {
      const res = await fetch(`${indexerUrl}/api/v1/servers?locale=ko_KR`, { signal: AbortSignal.timeout(1000) });
      if (res.status !== 200 || !res.headers.get("x-hz-signature")) return false;
      const body = (await res.json()) as { servers?: { id: string; status: string }[] };
      return body.servers?.some((s) => s.id === SERVER_ID && s.status === "ONLINE") === true
        && body.servers?.some((s) => s.id === DOWN_SERVER_ID && s.status === "OFFLINE") === true;
    });
    log(`hz-indexer on ${indexerUrl} (signed, key id ${KEY_ID})`);

    const env = {
      HZ46_E2E_SERVER: serverUrl,
      HZ46_E2E_SERVER_ID: SERVER_ID,
      HZ46_E2E_DOWN_SERVER_ID: DOWN_SERVER_ID,
      HZ46_E2E_INDEXER: indexerUrl,
      HZ46_E2E_INDEXER_URL: indexerUrl,
      HZ46_E2E_INDEXER_KEY: pinnedKey,
      // The enrollment words the tests' software passkey enrolls with (apps/native/tests/E2E/E2EStaff.cs).
      HZ46_E2E_MODERATOR_PASSPHRASE: DEV_MODERATOR.words,
      HZ46_E2E_STATE_DIR: join(dir, "device")
    };

    const online = runE2E("online", env);
    if (online < 2) throw new CheckError(`expected ≥ 2 online E2E tests to run, ran ${online}`);

    log("stopping hz-server (the saved server goes down)");
    await stop(server);
    await waitFor("hz-server port closed", indexer, async () => {
      try {
        await fetch(`${serverUrl}/api/v1/health`, { signal: AbortSignal.timeout(500) });
        return false;
      } catch {
        return true;
      }
    }, 15_000);

    const offline = runE2E("offline", env);
    if (offline < 1) throw new CheckError(`expected ≥ 1 offline E2E test to run, ran ${offline}`);

    await stop(indexer);
    failed = false;
    log(`OK — online ${online}, offline ${offline} E2E tests passed`);
  } finally {
    for (const proc of [...running]) {
      if (failed) console.error(`--- ${proc.name} log (tail) ---\n${tail(proc.logPath)}`);
      await stop(proc);
    }
    if (args.keep) {
      log(`kept ${dir}`);
    } else {
      try {
        rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
      } catch (error) {
        log(`(could not remove ${dir}: ${(error as Error).message})`);
      }
    }
  }
}

main().catch((error: unknown) => {
  console.error(`[verify:maui] FAILED: ${error instanceof Error ? error.message : String(error)}`);
  process.exitCode = 1;
});
