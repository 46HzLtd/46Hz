#!/usr/bin/env -S node
/**
 * 46Hz Trinity launcher (Node.js >= 24 native TypeScript, zero dependencies).
 * Windows (x64 / arm64), macOS and Linux.
 *
 *   node start.ts            release hz-server + standalone Next server (build both first)
 *   node start.ts --dev      hz-server (prebuilt debug binary, else `cargo run`) + `next dev`
 *   node start.ts --embedded the `--features embed-web` hz-server alone (serves apps/web/out)
 *   node start.ts --verify   scripts/verify_backend.ts (extra arguments are passed through)
 *
 * Everything binds to 127.0.0.1 unless --host says otherwise; the URL to open is printed as http://localhost:<port>/,
 * because staff passkeys need a domain (an IP address can never be a WebAuthn relying party id). The launcher waits
 * for `/api/v1/health`, then for the web server, and stops every child on Ctrl+C or when one of them exits.
 */
import { spawn, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const ROOT_DIR = path.dirname(fileURLToPath(import.meta.url));
const EXE = process.platform === "win32" ? ".exe" : "";

export type LauncherMode = "start" | "dev" | "embedded" | "verify" | "help";

export interface LauncherOptions {
  mode: LauncherMode;
  /** hz-server port (default 4646 — the URL a default standalone build proxies to). */
  serverPort: number;
  /** Web port for `start` / `dev` (default 3000). */
  webPort: number;
  host: string;
  /** Explicit hz-server binary. */
  serverBin: string | null;
  /** Arguments after `--` (or unknown ones in `--verify`) for the delegated tool. */
  passthrough: string[];
}

function parsePort(value: string | undefined, flag: string): number {
  const port = Number(value);
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error(`Invalid ${flag} value: ${value ?? ""}`);
  return port;
}

/** Pure argument parser (unit-tested in start.test.ts). */
export function parseLauncherArgs(argv: readonly string[], env: Record<string, string | undefined> = {}): LauncherOptions {
  const options: LauncherOptions = {
    mode: "start",
    serverPort: env.HZ_PORT ? parsePort(env.HZ_PORT, "HZ_PORT") : 4646,
    webPort: env.PORT ? parsePort(env.PORT, "PORT") : 3000,
    host: "127.0.0.1",
    serverBin: null,
    passthrough: []
  };
  const modes: Record<string, LauncherMode> = {
    "--dev": "dev",
    "-d": "dev",
    "--embedded": "embedded",
    "--verify": "verify",
    "--help": "help",
    "-h": "help",
    "/?": "help"
  };
  let modeSet = false;
  let help = false;
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i]!;
    const [flag, inline] = arg.startsWith("--") && arg.includes("=") ? [arg.slice(0, arg.indexOf("=")), arg.slice(arg.indexOf("=") + 1)] : [arg, undefined];
    const value = () => inline ?? argv[++i];
    if (arg === "--") {
      options.passthrough.push(...argv.slice(i + 1));
      break;
    }
    if (flag in modes) {
      const mode = modes[flag]!;
      if (mode === "help") {
        help = true;
      } else {
        if (modeSet && options.mode !== mode) throw new Error(`Conflicting modes: --${options.mode} and ${flag}`);
        options.mode = mode;
        modeSet = true;
      }
    } else if (flag === "--port" || flag === "--web-port") {
      options.webPort = parsePort(value(), flag);
    } else if (flag === "--server-port") {
      options.serverPort = parsePort(value(), flag);
    } else if (flag === "--host") {
      const host = value();
      if (!host) throw new Error("--host needs a value");
      options.host = host;
    } else if (flag === "--server-bin") {
      const bin = value();
      if (!bin) throw new Error("--server-bin needs a path");
      options.serverBin = bin;
    } else if (options.mode === "verify") {
      options.passthrough.push(arg);
    } else {
      throw new Error(`Unknown option: ${arg} (see --help)`);
    }
  }
  if (help) return { ...options, mode: "help" };
  if (options.mode !== "verify" && options.mode !== "embedded" && options.webPort === options.serverPort) {
    throw new Error(`The web port and the server port must differ (${options.webPort})`);
  }
  return options;
}

export interface CommandSpec {
  command: string;
  args: string[];
  cwd: string;
}

/** Default hz-server binary for a mode (`debug` for --dev, `release` otherwise; embed-web has its own target dir). */
export function defaultServerBin(mode: LauncherMode, root = ROOT_DIR, exe = EXE): string {
  if (mode === "dev") return path.join(root, "target", "debug", `hz-server${exe}`);
  if (mode === "embedded") return path.join(root, "target", "embed-web", "release", `hz-server${exe}`);
  return path.join(root, "target", "release", `hz-server${exe}`);
}

/** How hz-server is started: an existing binary, or (dev only) `cargo run`. Null = nothing runnable. */
export function serverCommand(options: LauncherOptions, exists: (file: string) => boolean, root = ROOT_DIR): CommandSpec | null {
  const bin = options.serverBin ? path.resolve(root, options.serverBin) : defaultServerBin(options.mode, root);
  if (exists(bin)) return { command: bin, args: ["serve"], cwd: root };
  if (options.mode === "dev" && !options.serverBin) {
    return { command: "cargo", args: ["run", "-q", "-p", "hz-server", "--", "serve"], cwd: root };
  }
  return null;
}

/** How the web server is started (`next dev` or the standalone `server.js`). */
export function webCommand(options: LauncherOptions, nodePath: string, root = ROOT_DIR): CommandSpec {
  const webRoot = path.join(root, "apps", "web");
  if (options.mode === "dev") {
    const nextBin = path.join(root, "node_modules", "next", "dist", "bin", "next");
    return { command: nodePath, args: [nextBin, "dev", "--port", String(options.webPort), "--hostname", options.host], cwd: webRoot };
  }
  const standalone = path.join(webRoot, ".next", "standalone", "apps", "web");
  return { command: nodePath, args: [path.join(standalone, "server.js")], cwd: standalone };
}

/** Origins the browser uses for the web UI (hz-server's credentialed CORS / origin allow-list). */
export function webOrigins(options: LauncherOptions): string[] {
  const port = options.mode === "embedded" ? options.serverPort : options.webPort;
  const hosts = new Set([options.host, "127.0.0.1", "localhost"]);
  return [...hosts].map((host) => `http://${host.includes(":") ? `[${host}]` : host}:${port}`);
}

const LOOPBACK_HOSTS = new Set(["127.0.0.1", "localhost", "::1", "[::1]"]);

/** Whether `--host` keeps both servers on this machine (where the development relying party `localhost` works). */
export function isLoopbackHost(host: string): boolean {
  return LOOPBACK_HOSTS.has(host.toLowerCase());
}

/**
 * The URL a person opens for `port`: `localhost` for a loopback bind (a browser runs passkeys there over plain http,
 * and a development hz-server accepts any localhost origin), the bind host otherwise.
 */
export function browserUrl(options: LauncherOptions, port: number): string {
  const host = isLoopbackHost(options.host) ? "localhost" : options.host.includes(":") ? `[${options.host}]` : options.host;
  return `http://${host}:${port}/`;
}

/** hz-server environment: explicit values win over the launcher's defaults. */
export function serverEnv(options: LauncherOptions, base: Record<string, string | undefined>): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(base)) if (value !== undefined) env[key] = value;
  env.HZ_BIND ??= `${options.host.includes(":") ? `[${options.host}]` : options.host}:${options.serverPort}`;
  env.HZ_CORS_ORIGINS ??= webOrigins(options).join(",");
  if (options.mode === "dev") env.HZ_ENV ??= "development";
  return env;
}

/** Web server environment: where `/api/v1/*` goes (dev rewrites read it at startup; standalone froze it at build). */
export function webEnv(options: LauncherOptions, base: Record<string, string | undefined>): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(base)) if (value !== undefined) env[key] = value;
  env.HZ_SERVER_URL ??= `http://127.0.0.1:${options.serverPort}`;
  env.PORT = String(options.webPort);
  env.HOSTNAME = options.host;
  env.NEXT_TELEMETRY_DISABLED ??= "1";
  if (options.mode !== "dev") env.NODE_ENV = "production";
  return env;
}

/** The URL the standalone build proxies `/api/v1/*` to (read from `.next/routes-manifest.json`), or null. */
export function standaloneApiTarget(manifest: unknown): string | null {
  const rewrites = (manifest as { rewrites?: unknown })?.rewrites;
  const rules: Array<{ source?: string; destination?: string }> = Array.isArray(rewrites)
    ? rewrites
    : ((rewrites as { beforeFiles?: Array<{ source?: string; destination?: string }> })?.beforeFiles ?? []);
  const api = rules.find((rule) => rule.source?.startsWith("/api/v1"));
  if (!api?.destination) return null;
  try {
    return new URL(api.destination.replace(/\/api\/v1.*$/, "")).origin;
  } catch {
    return null;
  }
}

const HELP = `46Hz launcher
Usage: node start.ts [--dev | --embedded | --verify] [options]

Modes:
  (default)          release hz-server (target/release) + standalone web server (apps/web/.next/standalone)
                     build first: npm run build:server && npm run build:web
  --dev, -d          hz-server (target/debug binary, else cargo run) + next dev with live reload
  --embedded         hz-server built with --features embed-web serving the static export alone
                     build first: npm run build:web:export && cargo build --release -p hz-server
                     --features embed-web --target-dir target/embed-web
  --verify           run scripts/verify_backend.ts (other arguments are passed through)

Options:
  --port <n>         web port (default 3000, or PORT)
  --server-port <n>  hz-server port (default 4646, or HZ_PORT)
  --host <addr>      bind address for both servers (default 127.0.0.1)
  --server-bin <p>   hz-server binary to run
  --help, -h         this help

Environment for hz-server (HZ_*, DATABASE_URL, …) is passed through; see crates/hz-server/src/config.rs.
Open the printed http://localhost:<port>/ address: staff sign in with a passkey only, and a passkey
needs a domain (127.0.0.1 never works). A development server (HZ_ENV unset or development, as --dev
sets it) uses the relying party localhost and creates the accounts admin / moderator / counselor with
the public enrollment words "local dev admin" / "local dev moderator" / "local dev counselor": on
/admin choose to create a passkey and type them to register one, then sign in with it (a development
server never uses these words up; the counselor answers the letters of people aged 14 to 17).
With HZ_ENV=production set HZ_WEBAUTHN_RP_ID and HZ_WEBAUTHN_ORIGINS (https only), create the
first admin with hz-server staff add <loginId> --role admin (it prints one-time enrollment words;
--role moderator and --role counselor create the other staff roles) and register the passkey at
https://<your domain>/admin.`;

const color = (code: string, text: string) => (process.stdout.isTTY ? `\x1b[${code}m${text}\x1b[0m` : text);
const say = (text: string) => console.log(color("36", "[46hz]"), text);
const warn = (text: string) => console.error(color("33", "[46hz]"), text);

async function waitFor(url: string, child: ChildProcess, label: string, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    if (child.exitCode !== null) throw new Error(`${label} exited (code ${child.exitCode})`);
    try {
      const res = await fetch(url, { signal: AbortSignal.timeout(2000) });
      await res.arrayBuffer();
      if (res.status < 500) return;
    } catch {
      // not up yet
    }
    if (Date.now() > deadline) throw new Error(`${label} did not answer ${url} within ${Math.round(timeoutMs / 1000)} s`);
    await sleep(250);
  }
}

function launch(label: string, spec: CommandSpec, env: Record<string, string>): ChildProcess {
  say(`${label}: ${path.basename(spec.command)} ${spec.args.map((a) => (a.includes(ROOT_DIR) ? path.relative(ROOT_DIR, a) : a)).join(" ")}`);
  // `shell` only for bare commands (cargo) on Windows, where PATHEXT resolution needs it; never with user input.
  const useShell = process.platform === "win32" && !path.isAbsolute(spec.command);
  return spawn(spec.command, spec.args, { cwd: spec.cwd, env, stdio: "inherit", shell: useShell, windowsHide: false });
}

async function run(options: LauncherOptions): Promise<number> {
  if (options.mode === "verify") {
    const child = launch("verify", { command: process.execPath, args: [path.join(ROOT_DIR, "scripts", "verify_backend.ts"), ...options.passthrough], cwd: ROOT_DIR }, Object.fromEntries(Object.entries(process.env).filter((entry): entry is [string, string] => entry[1] !== undefined)));
    return await new Promise((done) => child.once("exit", (code) => done(code ?? 1)));
  }

  const server = serverCommand(options, fs.existsSync);
  if (!server) {
    warn(
      options.mode === "embedded"
        ? "No embed-web hz-server binary. Build it: npm run build:web:export && cargo build --release -p hz-server --features embed-web --target-dir target/embed-web"
        : "No release hz-server binary. Build it: npm run build:server"
    );
    return 1;
  }
  let web: CommandSpec | null = null;
  if (options.mode !== "embedded") {
    web = webCommand(options, process.execPath);
    if (options.mode === "start") {
      const serverJs = web.args[0]!;
      if (!fs.existsSync(serverJs)) {
        warn("No standalone web build. Build it: npm run build:web");
        return 1;
      }
      const webRoot = path.join(ROOT_DIR, "apps", "web");
      const target = (() => {
        try {
          return standaloneApiTarget(JSON.parse(fs.readFileSync(path.join(webRoot, ".next", "routes-manifest.json"), "utf8")));
        } catch {
          return null;
        }
      })();
      const expected = `http://127.0.0.1:${options.serverPort}`;
      if (target && target !== expected) {
        warn(`The standalone build proxies /api/v1 to ${target}, not ${expected}; rebuild with HZ_SERVER_URL=${expected} or pass --server-port.`);
      }
      // `next build` leaves static assets beside the standalone folder.
      const staticDir = path.join(web.cwd, ".next", "static");
      if (!fs.existsSync(staticDir)) fs.cpSync(path.join(webRoot, ".next", "static"), staticDir, { recursive: true });
      const publicDir = path.join(webRoot, "public");
      if (fs.existsSync(publicDir) && !fs.existsSync(path.join(web.cwd, "public"))) {
        fs.cpSync(publicDir, path.join(web.cwd, "public"), { recursive: true });
      }
    }
  }

  const children: ChildProcess[] = [];
  let stopping = false;
  const stop = (code: number) => {
    if (stopping) return;
    stopping = true;
    for (const child of children) if (child.exitCode === null) child.kill();
    process.exitCode = code;
  };
  process.once("SIGINT", () => stop(0));
  process.once("SIGTERM", () => stop(0));

  if (!isLoopbackHost(options.host)) {
    warn(
      `--host ${options.host}: a browser offers passkeys only on https or localhost, so staff cannot sign in at http://${options.host}; ` +
        "staff open http://localhost:<port>/ on this machine, or put the server behind https and set HZ_WEBAUTHN_RP_ID / HZ_WEBAUTHN_ORIGINS."
    );
  }
  const hz = launch("hz-server", server, serverEnv(options, process.env));
  children.push(hz);
  hz.once("exit", (code) => {
    if (!stopping) warn(`hz-server exited (code ${code})`);
    stop(code ?? 1);
  });
  const apiUrl = `http://127.0.0.1:${options.serverPort}/api/v1/health`;
  try {
    // `cargo run` may compile first.
    await waitFor(apiUrl, hz, "hz-server", server.command === "cargo" ? 15 * 60_000 : 60_000);
  } catch (error) {
    warn((error as Error).message);
    stop(1);
    return 1;
  }
  say(`hz-server healthy: ${apiUrl}`);

  if (web) {
    const next = launch(options.mode === "dev" ? "next dev" : "web", web, webEnv(options, process.env));
    children.push(next);
    next.once("exit", (code) => {
      if (!stopping) warn(`web server exited (code ${code})`);
      stop(code ?? 1);
    });
    const webUrl = `http://${options.host.includes(":") ? `[${options.host}]` : options.host}:${options.webPort}/`;
    try {
      await waitFor(webUrl, next, "web server", 3 * 60_000);
      say(`46Hz is ready: ${browserUrl(options, options.webPort)}`);
    } catch (error) {
      warn((error as Error).message);
      stop(1);
      return 1;
    }
  } else {
    say(`46Hz (embedded UI) is ready: ${browserUrl(options, options.serverPort)}`);
  }

  await new Promise<void>((done) => {
    const check = setInterval(() => {
      if (stopping && children.every((child) => child.exitCode !== null || child.signalCode !== null)) {
        clearInterval(check);
        done();
      }
    }, 200);
  });
  return Number(process.exitCode ?? 0);
}

async function main(): Promise<void> {
  let options: LauncherOptions;
  try {
    options = parseLauncherArgs(process.argv.slice(2), process.env);
  } catch (error) {
    warn((error as Error).message);
    process.exitCode = 2;
    return;
  }
  if (options.mode === "help") {
    console.log(HELP);
    return;
  }
  process.exitCode = await run(options);
}

const isDirectExecution = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isDirectExecution) await main();
