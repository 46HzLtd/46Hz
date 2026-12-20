// deploy/windows/Watch-CaddyBind.ps1 (HTTP/3 on a DHCP address): node --test scripts/watch_caddy_bind.test.ts
//
// Runs the script with Windows PowerShell 5.1 (as on a fresh Windows Server) against a Caddyfile in a temporary
// folder and a stand-in caddy.cmd that records what it was asked to validate (and with which data folder) and exits
// with FAKE_CADDY_EXIT. The service is either one that does not exist, or a stand-in: Get-Service, Start-Service and
// Restart-Service defined as functions before the script runs (functions win over cmdlets), which report
// FAKE_SERVICE_STATUS / FAKE_SERVICE_START and record each call. Nothing on this PC changes. Skipped where Windows
// PowerShell is missing.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { after, describe, it } from "node:test";
import { fileURLToPath } from "node:url";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const SCRIPT = join(REPO_ROOT, "deploy", "windows", "Watch-CaddyBind.ps1");
const POWERSHELL = join(process.env.SystemRoot ?? "C:\\Windows", "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
const available = process.platform === "win32" && existsSync(POWERSHELL);
const NO_SERVICE = "hz46-test-no-such-service";
const FAKE_SERVICE = "hz46-test-fake-service";

const FAKE_CADDY = [
  "@echo off",
  'echo %*> "%~dp0args.txt"',
  'echo %XDG_DATA_HOME%> "%~dp0xdg.txt"',
  'copy /y %3 "%~dp0seen.txt" >nul',
  // What caddy validate prints never reaches the log or the task's output (the Cloudflare module can print its token).
  "echo FAKE-CADDY-STDOUT",
  "echo FAKE-CADDY-STDERR 1>&2",
  "exit /b %FAKE_CADDY_EXIT%",
  ""
].join("\r\n");

// Stand-ins for the service cmdlets (Windows PowerShell 5.1 syntax), defined globally before the script runs.
const FAKE_SERVICE_CMDLETS = [
  "function global:Get-Service { [CmdletBinding()] param([string]$Name)",
  "  [pscustomobject]@{ Name = $Name; Status = $env:FAKE_SERVICE_STATUS; StartType = $env:FAKE_SERVICE_START } }",
  "function global:Start-Service { [CmdletBinding()] param([string]$Name)",
  "  Add-Content -LiteralPath $env:FAKE_SERVICE_LOG -Value \"start $Name\"",
  "  if ($env:FAKE_SERVICE_FAIL) { throw \"fake: $Name did not start\" }",
  "  $env:FAKE_SERVICE_STATUS = 'Running' }",
  "function global:Restart-Service { [CmdletBinding()] param([string]$Name, [switch]$Force)",
  "  Add-Content -LiteralPath $env:FAKE_SERVICE_LOG -Value \"restart $Name\"",
  "  if ($env:FAKE_SERVICE_FAIL) { throw \"fake: $Name did not restart\" }",
  "  $env:FAKE_SERVICE_STATUS = 'Running' }"
].join("\n");

const folders: string[] = [];
after(() => {
  for (const folder of folders) rmSync(folder, { recursive: true, force: true });
});

function setup(caddyfile: string | Buffer) {
  const dir = mkdtempSync(join(tmpdir(), "hz46-bind-watch-"));
  folders.push(dir);
  writeFileSync(join(dir, "Caddyfile"), caddyfile);
  writeFileSync(join(dir, "caddy.cmd"), FAKE_CADDY);
  return dir;
}

interface FakeService {
  status: "Running" | "Stopped" | "StartPending";
  startType?: "Automatic" | "Manual" | "Disabled";
  fail?: boolean;
}

interface FakeNetRoute {
  interfaceIndex: number;
  nextHop: string;
  routeMetric: number;
}

interface FakeNetInterface {
  interfaceIndex: number;
  interfaceAlias: string;
  connectionState: "Connected" | "Disconnected";
  interfaceMetric: number;
}

interface FakeNetAddress {
  interfaceIndex: number;
  interfaceAlias: string;
  ipAddress: string;
  addressState?: "Preferred" | "Tentative";
  prefixOrigin?: "Dhcp" | "Manual";
}

interface FakeNetwork {
  routes: FakeNetRoute[];
  interfaces: FakeNetInterface[];
  addresses: FakeNetAddress[];
}

interface WatchOptions {
  caddyExit?: number;
  /** A stand-in service; without it the script talks to a service that does not exist. */
  service?: FakeService;
  /** Stand-in NetTCPIP cmdlets for testing default-route and interface selection without touching host networking. */
  network?: FakeNetwork;
}

// Stand-ins for NetTCPIP cmdlets, reading JSON from FAKE_NET_JSON.
const FAKE_NET_CMDLETS = [
  "function global:Get-NetRoute { [CmdletBinding()] param([string]$AddressFamily, [string]$DestinationPrefix, [string]$PolicyStore)",
  "  $net = Get-Content -LiteralPath $env:FAKE_NET_JSON -Raw | ConvertFrom-Json",
  "  @($net.routes | ForEach-Object { [pscustomobject]@{ InterfaceIndex = [int]$_.interfaceIndex; NextHop = [string]$_.nextHop; RouteMetric = [int]$_.routeMetric } }) }",
  "function global:Get-NetIPInterface { [CmdletBinding()] param([int]$InterfaceIndex = -1, [string]$InterfaceAlias, [string]$AddressFamily, [string]$PolicyStore)",
  "  $net = Get-Content -LiteralPath $env:FAKE_NET_JSON -Raw | ConvertFrom-Json",
  "  @($net.interfaces | Where-Object { ($InterfaceIndex -lt 0 -or [int]$_.interfaceIndex -eq $InterfaceIndex) -and ([string]::IsNullOrEmpty($InterfaceAlias) -or [string]$_.interfaceAlias -eq $InterfaceAlias) } |",
  "    ForEach-Object { [pscustomobject]@{ InterfaceIndex = [int]$_.interfaceIndex; InterfaceAlias = [string]$_.interfaceAlias; ConnectionState = [string]$_.connectionState; InterfaceMetric = [int]$_.interfaceMetric } }) }",
  "function global:Get-NetIPAddress { [CmdletBinding()] param([int]$InterfaceIndex = -1, [string]$IPAddress, [string]$AddressFamily, [string]$PolicyStore)",
  "  $net = Get-Content -LiteralPath $env:FAKE_NET_JSON -Raw | ConvertFrom-Json",
  "  @($net.addresses | Where-Object { ($InterfaceIndex -lt 0 -or [int]$_.interfaceIndex -eq $InterfaceIndex) -and ([string]::IsNullOrEmpty($IPAddress) -or [string]$_.ipAddress -eq $IPAddress) } |",
  "    ForEach-Object { $st = $_.PSObject.Properties['addressState']; $or = $_.PSObject.Properties['prefixOrigin']; [pscustomobject]@{ InterfaceIndex = [int]$_.interfaceIndex; InterfaceAlias = [string]$_.interfaceAlias; IPAddress = [string]$_.ipAddress; AddressState = if ($st) { [string]$st.Value } else { 'Preferred' }; PrefixOrigin = if ($or) { [string]$or.Value } else { 'Dhcp' } } }) }"
].join("\n");

/** This process's environment without PSModulePath: a PowerShell 7 module path breaks Windows PowerShell 5.1. */
function powershellEnv(dir: string, options: WatchOptions): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (value !== undefined && key.toUpperCase() !== "PSMODULEPATH" && !key.toUpperCase().startsWith("FAKE_")) env[key] = value;
  }
  env.FAKE_CADDY_EXIT = String(options.caddyExit ?? 0);
  if (options.service) {
    env.FAKE_SERVICE_STATUS = options.service.status;
    env.FAKE_SERVICE_START = options.service.startType ?? "Automatic";
    env.FAKE_SERVICE_LOG = join(dir, "service.txt");
    if (options.service.fail) env.FAKE_SERVICE_FAIL = "1";
  }
  if (options.network) {
    const netPath = join(dir, "fake-net.json");
    writeFileSync(netPath, JSON.stringify(options.network));
    env.FAKE_NET_JSON = netPath;
  }
  return env;
}

const quote = (value: string) => `'${value.replace(/'/g, "''")}'`;

function watch(dir: string, args: string[], options: WatchOptions = {}) {
  const scriptArgs = [
    "-CaddyfilePath",
    join(dir, "Caddyfile"),
    "-CaddyPath",
    join(dir, "caddy.cmd"),
    "-ServiceName",
    options.service ? FAKE_SERVICE : NO_SERVICE,
    ...args
  ];
  // -EncodedCommand so the stand-in cmdlets can be defined first; the script's own exit code is passed on.
  const command = [
    options.service ? FAKE_SERVICE_CMDLETS : "",
    options.network ? FAKE_NET_CMDLETS : "",
    `& ${quote(SCRIPT)} ${scriptArgs.map((arg) => (/^-[A-Za-z]+$/.test(arg) ? arg : quote(arg))).join(" ")}`,
    "exit $LASTEXITCODE"
  ].join("\n");
  const result = spawnSync(
    POWERSHELL,
    ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", Buffer.from(command, "utf16le").toString("base64")],
    { encoding: "utf8", env: powershellEnv(dir, options), timeout: 120_000 }
  );
  const read = (name: string) => (existsSync(join(dir, name)) ? readFileSync(join(dir, name), "utf8") : "");
  return { status: result.status, out: `${result.stdout}${result.stderr}`, log: read("bind-watch.log"), service: read("service.txt") };
}

/** Files and folders the script leaves next to the Caddyfile besides the backup: candidate copies and data folders. */
function leftovers(dir: string) {
  return readdirSync(dir).filter((name) => name.startsWith(".bind-watch-") || /^Caddyfile\.bind-watch-.*\.new$/.test(name));
}

const CRLF_CADDYFILE =
  "{\r\n\tadmin off\r\n\t# default_bind 203.0.113.10\r\n\tdefault_bind 198.51.100.7 [2001:db8::7] # bound by hand\r\n\tservers {\r\n\t\tprotocols h1 h2 h3\r\n\t}\r\n}\r\nzetin.example {\r\n\treverse_proxy 127.0.0.1:4646\r\n}\r\n";
const LOG_TIME = String.raw`\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ`;

describe("Watch-CaddyBind.ps1", { skip: available ? false : "needs Windows PowerShell" }, () => {
  it("does nothing without an active default_bind line, or when the address is unchanged and Caddy runs", () => {
    const commented = "{\n\t# default_bind 203.0.113.10\n\tadmin off\n}\n";
    const dir = setup(commented);
    const none = watch(dir, ["-CurrentAddress", "198.51.100.8"]);
    assert.equal(none.status, 0, none.out);
    assert.equal(readFileSync(join(dir, "Caddyfile"), "utf8"), commented);

    const bound = setup(CRLF_CADDYFILE);
    const same = watch(bound, ["-CurrentAddress", "198.51.100.7"], { service: { status: "Running" } });
    assert.equal(same.status, 0, same.out);
    assert.equal(readFileSync(join(bound, "Caddyfile"), "utf8"), CRLF_CADDYFILE);
    assert.equal(same.log, "", "nothing changed, nothing logged");
    assert.equal(same.service, "", "the service was left alone");
    assert.equal(existsSync(join(bound, "args.txt")), false, "caddy was not run");

    // A service that does not exist is a configuration problem, reported by the exit code only.
    const missing = watch(bound, ["-CurrentAddress", "198.51.100.7"]);
    assert.equal(missing.status, 2, missing.out);
    assert.match(missing.out, /no service named hz46-test-no-such-service/);
    assert.equal(missing.log, "");
  });

  it("starts a stopped Caddy whose address is still assigned, and logs it", () => {
    const dir = setup(CRLF_CADDYFILE);
    const run = watch(dir, ["-CurrentAddress", "198.51.100.7"], { service: { status: "Stopped" } });
    assert.equal(run.status, 0, run.out);
    assert.equal(run.service.trim(), `start ${FAKE_SERVICE}`);
    assert.match(run.log, new RegExp(`^${LOG_TIME} default_bind 198\\.51\\.100\\.7 is assigned, ${FAKE_SERVICE} was stopped: started\\r?\\n$`));
    assert.equal(readFileSync(join(dir, "Caddyfile"), "utf8"), CRLF_CADDYFILE, "the Caddyfile is untouched");
    assert.equal(existsSync(join(dir, "args.txt")), false, "caddy was not validated");

    const failing = setup(CRLF_CADDYFILE);
    const failed = watch(failing, ["-CurrentAddress", "198.51.100.7"], { service: { status: "Stopped", fail: true } });
    assert.equal(failed.status, 1, failed.out);
    assert.match(failed.log, /default_bind 198\.51\.100\.7 is assigned, hz46-test-fake-service was stopped: starting it failed: fake: hz46-test-fake-service did not start/);
    assert.equal(failed.log.split("\n").filter(Boolean).length, 1, "one line per attempt");
  });

  it("leaves a disabled or starting service alone, and only says what it would do with -WhatIf", () => {
    for (const service of [{ status: "Stopped", startType: "Disabled" }, { status: "StartPending" }] as FakeService[]) {
      const dir = setup(CRLF_CADDYFILE);
      const run = watch(dir, ["-CurrentAddress", "198.51.100.7"], { service });
      assert.equal(run.status, 0, run.out);
      assert.equal(run.service, "", JSON.stringify(service));
      assert.equal(run.log, "");
    }
    const dir = setup(CRLF_CADDYFILE);
    const whatIf = watch(dir, ["-CurrentAddress", "198.51.100.7", "-WhatIf"], { service: { status: "Stopped" } });
    assert.equal(whatIf.status, 0, whatIf.out);
    assert.match(whatIf.out, /Start the stopped service/);
    assert.equal(whatIf.service, "");
    assert.equal(whatIf.log, "");
  });

  it("validates a candidate copy and never touches the live Caddyfile when caddy validate fails", () => {
    const original = Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from(CRLF_CADDYFILE, "utf8")]);
    const dir = setup(original);
    const past = new Date(Date.now() - 3_600_000);
    utimesSync(join(dir, "Caddyfile"), past, past);
    const before = statSync(join(dir, "Caddyfile")).mtimeMs;

    const run = watch(dir, ["-CurrentAddress", "198.51.100.8"], { caddyExit: 1, service: { status: "Running" } });
    assert.equal(run.status, 1, run.out);
    assert.deepEqual(readFileSync(join(dir, "Caddyfile")), original, "the Caddyfile is the same");
    assert.equal(statSync(join(dir, "Caddyfile")).mtimeMs, before, "and was never written");
    // caddy validate ran on a copy next to the Caddyfile: the IPv4 address replaced, the IPv6 address and the
    // comment kept, the byte order mark too.
    const args = readFileSync(join(dir, "args.txt"), "utf8");
    const validated = /^validate --config (\S+) --adapter caddyfile/.exec(args)?.[1] ?? "";
    assert.match(basename(validated), /^Caddyfile\.bind-watch-[0-9a-f]{32}\.new$/, args);
    assert.equal(dirname(validated).toLowerCase(), dir.toLowerCase());
    const seen = readFileSync(join(dir, "seen.txt"));
    assert.deepEqual([...seen.subarray(0, 3)], [0xef, 0xbb, 0xbf]);
    assert.ok(seen.includes("\tdefault_bind 198.51.100.8 [2001:db8::7] # bound by hand\r\n"), seen.toString());
    assert.ok(seen.includes("\t# default_bind 203.0.113.10\r\n"), "comments are left alone");
    assert.match(run.log, new RegExp(`^${LOG_TIME} default_bind 198\\.51\\.100\\.7 -> 198\\.51\\.100\\.8: caddy validate failed \\(exit 1\\), Caddyfile unchanged, ${FAKE_SERVICE} left as it was\\r?\\n$`));
    assert.equal(run.service, "", "Caddy was not restarted");
    assert.doesNotMatch(`${run.out}${run.log}`, /FAKE-CADDY/, "caddy's own output is discarded");
    assert.deepEqual(leftovers(dir), [], "the candidate copy and the data folder are gone");
    assert.equal(existsSync(join(dir, "Caddyfile.bind-watch-backup")), false, "nothing was replaced, so no backup");
  });

  it("swaps a validated copy in, keeps the previous file as the backup and restarts Caddy", () => {
    const original = Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from(CRLF_CADDYFILE, "utf8")]);
    const dir = setup(original);
    const run = watch(dir, ["-CurrentAddress", "198.51.100.8"], { service: { status: "Running" } });
    assert.equal(run.status, 0, run.out);
    const first = Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from(CRLF_CADDYFILE.replace("default_bind 198.51.100.7 ", "default_bind 198.51.100.8 "), "utf8")]);
    assert.deepEqual(readFileSync(join(dir, "Caddyfile")), first, "only the address changed");
    assert.deepEqual(readFileSync(join(dir, "Caddyfile.bind-watch-backup")), original, "the previous file, byte for byte");
    assert.equal(run.service.trim(), `restart ${FAKE_SERVICE}`);
    assert.match(run.log, new RegExp(`^${LOG_TIME} default_bind 198\\.51\\.100\\.7 -> 198\\.51\\.100\\.8: validated, ${FAKE_SERVICE} restarted\\r?\\n$`));
    // caddy validate used a fresh data folder next to the Caddyfile, deleted afterwards.
    const dataDir = readFileSync(join(dir, "xdg.txt"), "utf8").trim();
    assert.match(basename(dataDir), /^\.bind-watch-[0-9a-f]{32}$/);
    assert.equal(dirname(dataDir).toLowerCase(), dir.toLowerCase());
    assert.equal(existsSync(dataDir), false);
    assert.deepEqual(leftovers(dir), []);

    // The next change replaces the backup with the file it replaces.
    const second = watch(dir, ["-CurrentAddress", "198.51.100.9"], { service: { status: "Running" } });
    assert.equal(second.status, 0, second.out);
    assert.ok(readFileSync(join(dir, "Caddyfile"), "utf8").includes("\tdefault_bind 198.51.100.9 [2001:db8::7] # bound by hand\r\n"));
    assert.deepEqual(readFileSync(join(dir, "Caddyfile.bind-watch-backup")), first);
    assert.deepEqual(leftovers(dir), []);
  });

  it("keeps the validated file and reports a restart that fails", () => {
    const dir = setup(CRLF_CADDYFILE);
    const run = watch(dir, ["-CurrentAddress", "198.51.100.8"]);
    assert.equal(run.status, 1, run.out);
    const after = readFileSync(join(dir, "Caddyfile"), "utf8");
    assert.equal(after, CRLF_CADDYFILE.replace("default_bind 198.51.100.7 ", "default_bind 198.51.100.8 "), "only the address changed");
    assert.equal(readFileSync(join(dir, "Caddyfile.bind-watch-backup"), "utf8"), CRLF_CADDYFILE);
    assert.match(run.log, /default_bind 198\.51\.100\.7 -> 198\.51\.100\.8: validated, restarting hz46-test-no-such-service failed/);
    assert.deepEqual(leftovers(dir), []);
  });

  it("refuses an unclear default_bind line and changes nothing with -WhatIf", () => {
    const two = "{\n\tdefault_bind 198.51.100.7\n\tdefault_bind 198.51.100.9\n}\n";
    const twoDir = setup(two);
    assert.equal(watch(twoDir, ["-CurrentAddress", "198.51.100.8"]).status, 2);
    assert.equal(readFileSync(join(twoDir, "Caddyfile"), "utf8"), two);

    const v6only = "{\n\tdefault_bind [2001:db8::7]\n}\n";
    const v6Dir = setup(v6only);
    assert.equal(watch(v6Dir, ["-CurrentAddress", "198.51.100.8"]).status, 2);

    const dir = setup(CRLF_CADDYFILE);
    const whatIf = watch(dir, ["-CurrentAddress", "198.51.100.8", "-WhatIf"]);
    assert.equal(whatIf.status, 0, whatIf.out);
    assert.match(whatIf.out, /Rewrite default_bind 198\.51\.100\.7 -> 198\.51\.100\.8/);
    assert.doesNotMatch(whatIf.out, /Set Alias|New Alias/, "no module noise");
    assert.equal(readFileSync(join(dir, "Caddyfile"), "utf8"), CRLF_CADDYFILE);
    assert.equal(whatIf.log, "");
    assert.equal(existsSync(join(dir, "args.txt")), false);
  });

  it("-Check validates the unchanged Caddyfile and logs only the result", () => {
    const dir = setup(CRLF_CADDYFILE);
    const past = new Date(Date.now() - 3_600_000);
    utimesSync(join(dir, "Caddyfile"), past, past);
    const before = statSync(join(dir, "Caddyfile")).mtimeMs;
    // What a run killed half way left behind more than 10 minutes ago goes; what a running one uses stays.
    mkdirSync(join(dir, ".bind-watch-stale"));
    writeFileSync(join(dir, ".bind-watch-stale", "key"), "x");
    writeFileSync(join(dir, "Caddyfile.bind-watch-stale.new"), "x");
    utimesSync(join(dir, ".bind-watch-stale"), past, past);
    utimesSync(join(dir, "Caddyfile.bind-watch-stale.new"), past, past);
    mkdirSync(join(dir, ".bind-watch-fresh"));

    const passed = watch(dir, ["-Check"]);
    assert.equal(passed.status, 0, passed.out);
    assert.match(passed.log, new RegExp(`^${LOG_TIME} check: caddy validate of the unchanged Caddyfile passed\\r?\\n$`));
    const args = readFileSync(join(dir, "args.txt"), "utf8");
    assert.equal(/^validate --config (\S+) --adapter caddyfile/.exec(args)?.[1]?.toLowerCase(), join(dir, "Caddyfile").toLowerCase(), args);
    assert.equal(readFileSync(join(dir, "Caddyfile"), "utf8"), CRLF_CADDYFILE);
    assert.equal(statSync(join(dir, "Caddyfile")).mtimeMs, before, "the Caddyfile was not written");
    assert.match(basename(readFileSync(join(dir, "xdg.txt"), "utf8").trim()), /^\.bind-watch-[0-9a-f]{32}$/, "a fresh data folder");
    assert.deepEqual(leftovers(dir), [".bind-watch-fresh"]);
    assert.doesNotMatch(`${passed.out}${passed.log}`, /FAKE-CADDY/, "caddy's own output is discarded");

    const failing = setup("{\n\tadmin off\n}\n");
    const failed = watch(failing, ["-Check"], { caddyExit: 1 });
    assert.equal(failed.status, 1, failed.out);
    assert.match(failed.log, new RegExp(`^${LOG_TIME} check: caddy validate of the unchanged Caddyfile failed \\(exit 1\\)\\r?\\n$`));

    const whatIf = setup(CRLF_CADDYFILE);
    const shown = watch(whatIf, ["-Check", "-WhatIf"]);
    assert.equal(shown.status, 0, shown.out);
    assert.match(shown.out, /Run caddy validate on the unchanged Caddyfile/);
    assert.equal(existsSync(join(whatIf, "args.txt")), false);
    assert.equal(shown.log, "");
  });

  it("shows the SYSTEM tasks it would register, the check included", () => {
    const dir = setup(CRLF_CADDYFILE);
    const run = watch(dir, ["-Install", "-WhatIf"]);
    assert.equal(run.status, 0, run.out);
    assert.match(run.out, /\\46Hz\\Caddy bind watch/);
    assert.match(run.out, /at startup \(after 1 minute\) and every 5 minutes/);
    assert.match(run.out, /Register a scheduled task that runs Watch-CaddyBind\.ps1 as SYSTEM/);
    assert.match(run.out, /\\46Hz\\Caddy bind watch check/);
    assert.match(run.out, /Register a scheduled task that runs Watch-CaddyBind\.ps1 -Check as SYSTEM and run it once now/);

    const both = watch(dir, ["-Install", "-Check", "-WhatIf"]);
    assert.notEqual(both.status, 0);
    assert.match(both.out, /Use only one of -Check, -Install and -Uninstall/);

    const pinned = watch(dir, ["-Install", "-InterfaceAlias", "Ethernet", "-WhatIf"]);
    assert.equal(pinned.status, 0, pinned.out);
    assert.match(pinned.out, /-InterfaceAlias "Ethernet"/);
  });

  it("ignores ZeroTier/VPN placeholder routes and private VPNs during a public DHCP blip", () => {
    const dir = setup(CRLF_CADDYFILE);
    // Ethernet briefly lost its DHCP lease while ZeroTier keeps its placeholder 0.0.0.0/0 route.
    const ztOnly = watch(dir, [], {
      service: { status: "Running" },
      network: {
        routes: [{ interfaceIndex: 14, nextHop: "25.255.255.254", routeMetric: 9999 }],
        interfaces: [{ interfaceIndex: 14, interfaceAlias: "ZeroTier One [deadbeef]", connectionState: "Connected", interfaceMetric: 35 }],
        addresses: [{ interfaceIndex: 14, interfaceAlias: "ZeroTier One [deadbeef]", ipAddress: "10.0.0.17", prefixOrigin: "Manual" }]
      }
    });
    assert.equal(ztOnly.status, 3, ztOnly.out);
    assert.equal(readFileSync(join(dir, "Caddyfile"), "utf8"), CRLF_CADDYFILE, "Caddyfile stays on public IP");
    assert.equal(ztOnly.service, "", "Caddy is not restarted onto ZeroTier");

    // Even an unknown low-metric VPN adapter with an RFC 1918 address cannot hijack a public default_bind.
    const unknownVpn = watch(dir, [], {
      service: { status: "Running" },
      network: {
        routes: [{ interfaceIndex: 20, nextHop: "10.8.0.1", routeMetric: 5 }],
        interfaces: [{ interfaceIndex: 20, interfaceAlias: "CustomTunnel", connectionState: "Connected", interfaceMetric: 10 }],
        addresses: [{ interfaceIndex: 20, interfaceAlias: "CustomTunnel", ipAddress: "10.8.0.2", prefixOrigin: "Manual" }]
      }
    });
    assert.equal(unknownVpn.status, 3, unknownVpn.out);
    assert.equal(readFileSync(join(dir, "Caddyfile"), "utf8"), CRLF_CADDYFILE);
    assert.equal(unknownVpn.service, "");
  });

  it("recovers automatically from a stuck overlay bind and tracks real DHCP changes on public or LAN hosts", () => {
    // Stuck on ZeroTier (10.0.0.17) while Ethernet is back with 198.51.100.8.
    const stuckDir = setup(CRLF_CADDYFILE.replace("198.51.100.7", "10.0.0.17"));
    const recovered = watch(stuckDir, [], {
      service: { status: "Running" },
      network: {
        routes: [
          { interfaceIndex: 14, nextHop: "25.255.255.254", routeMetric: 9999 },
          { interfaceIndex: 7, nextHop: "198.51.100.1", routeMetric: 0 }
        ],
        interfaces: [
          { interfaceIndex: 14, interfaceAlias: "ZeroTier One [deadbeef]", connectionState: "Connected", interfaceMetric: 35 },
          { interfaceIndex: 7, interfaceAlias: "Ethernet", connectionState: "Connected", interfaceMetric: 25 }
        ],
        addresses: [
          { interfaceIndex: 14, interfaceAlias: "ZeroTier One [deadbeef]", ipAddress: "10.0.0.17", prefixOrigin: "Manual" },
          { interfaceIndex: 7, interfaceAlias: "Ethernet", ipAddress: "198.51.100.8", prefixOrigin: "Dhcp" }
        ]
      }
    });
    assert.equal(recovered.status, 0, recovered.out);
    assert.ok(readFileSync(join(stuckDir, "Caddyfile"), "utf8").includes("default_bind 198.51.100.8 "));
    assert.equal(recovered.service.trim(), `restart ${FAKE_SERVICE}`);

    // Legitimate LAN-behind-NAT DHCP change (192.168.1.50 -> 192.168.1.51) still works alongside ZeroTier.
    const lanDir = setup(CRLF_CADDYFILE.replace("198.51.100.7", "192.168.1.50"));
    const lanMoved = watch(lanDir, [], {
      service: { status: "Running" },
      network: {
        routes: [
          { interfaceIndex: 14, nextHop: "25.255.255.254", routeMetric: 9999 },
          { interfaceIndex: 7, nextHop: "192.168.1.1", routeMetric: 0 }
        ],
        interfaces: [
          { interfaceIndex: 14, interfaceAlias: "ZeroTier One [deadbeef]", connectionState: "Connected", interfaceMetric: 35 },
          { interfaceIndex: 7, interfaceAlias: "Ethernet", connectionState: "Connected", interfaceMetric: 25 }
        ],
        addresses: [
          { interfaceIndex: 14, interfaceAlias: "ZeroTier One [deadbeef]", ipAddress: "10.0.0.17", prefixOrigin: "Manual" },
          { interfaceIndex: 7, interfaceAlias: "Ethernet", ipAddress: "192.168.1.51", prefixOrigin: "Dhcp" }
        ]
      }
    });
    assert.equal(lanMoved.status, 0, lanMoved.out);
    assert.ok(readFileSync(join(lanDir, "Caddyfile"), "utf8").includes("default_bind 192.168.1.51 "));
    assert.equal(lanMoved.service.trim(), `restart ${FAKE_SERVICE}`);

    // -InterfaceAlias pins both assignment check and address selection strictly to the named interface.
    const pinDir = setup(CRLF_CADDYFILE);
    const pinned = watch(pinDir, ["-InterfaceAlias", "Ethernet"], {
      service: { status: "Running" },
      network: {
        routes: [
          { interfaceIndex: 8, nextHop: "203.0.113.1", routeMetric: 0 },
          { interfaceIndex: 7, nextHop: "198.51.100.1", routeMetric: 50 }
        ],
        interfaces: [
          { interfaceIndex: 8, interfaceAlias: "Ethernet 2", connectionState: "Connected", interfaceMetric: 10 },
          { interfaceIndex: 7, interfaceAlias: "Ethernet", connectionState: "Connected", interfaceMetric: 25 }
        ],
        addresses: [
          { interfaceIndex: 8, interfaceAlias: "Ethernet 2", ipAddress: "203.0.113.9", prefixOrigin: "Dhcp" },
          { interfaceIndex: 7, interfaceAlias: "Ethernet", ipAddress: "198.51.100.8", prefixOrigin: "Dhcp" }
        ]
      }
    });
    assert.equal(pinned.status, 0, pinned.out);
    assert.ok(readFileSync(join(pinDir, "Caddyfile"), "utf8").includes("default_bind 198.51.100.8 "));
    assert.equal(pinned.service.trim(), `restart ${FAKE_SERVICE}`);
  });
});
