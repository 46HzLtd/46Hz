// Unit tests for the launcher's pure helpers: node --test start.test.ts
import assert from "node:assert/strict";
import path from "node:path";
import { describe, it } from "node:test";
import {
  browserUrl,
  defaultServerBin,
  isLoopbackHost,
  parseLauncherArgs,
  serverCommand,
  serverEnv,
  standaloneApiTarget,
  webCommand,
  webEnv,
  webOrigins
} from "./start.ts";

const ROOT = path.resolve("/repo");

describe("parseLauncherArgs", () => {
  it("defaults to the release start mode on 127.0.0.1 (web 3000, server 4646)", () => {
    const options = parseLauncherArgs([]);
    assert.equal(options.mode, "start");
    assert.equal(options.webPort, 3000);
    assert.equal(options.serverPort, 4646);
    assert.equal(options.host, "127.0.0.1");
  });

  it("parses modes, ports (both spellings) and environment defaults", () => {
    assert.equal(parseLauncherArgs(["--dev"]).mode, "dev");
    assert.equal(parseLauncherArgs(["-d"]).mode, "dev");
    assert.equal(parseLauncherArgs(["--embedded"]).mode, "embedded");
    const options = parseLauncherArgs(["--dev", "--port", "3100", "--server-port=4700", "--host", "0.0.0.0"]);
    assert.deepEqual([options.webPort, options.serverPort, options.host], [3100, 4700, "0.0.0.0"]);
    const fromEnv = parseLauncherArgs([], { PORT: "3200", HZ_PORT: "4800" });
    assert.deepEqual([fromEnv.webPort, fromEnv.serverPort], [3200, 4800]);
  });

  it("returns help for --help / -h even next to a mode", () => {
    assert.equal(parseLauncherArgs(["--help"]).mode, "help");
    assert.equal(parseLauncherArgs(["--dev", "-h"]).mode, "help");
  });

  it("passes unknown arguments through only in --verify mode", () => {
    assert.deepEqual(parseLauncherArgs(["--verify", "--skip-sse", "--keep"]).passthrough, ["--skip-sse", "--keep"]);
    assert.deepEqual(parseLauncherArgs(["--dev", "--", "--anything"]).passthrough, ["--anything"]);
    assert.throws(() => parseLauncherArgs(["--bogus"]), /Unknown option/);
  });

  it("rejects bad ports, conflicting modes and equal ports", () => {
    assert.throws(() => parseLauncherArgs(["--port", "0"]), /Invalid --port/);
    assert.throws(() => parseLauncherArgs(["--server-port", "70000"]), /Invalid --server-port/);
    assert.throws(() => parseLauncherArgs(["--dev", "--embedded"]), /Conflicting modes/);
    assert.throws(() => parseLauncherArgs(["--port", "4646"]), /must differ/);
    assert.doesNotThrow(() => parseLauncherArgs(["--embedded", "--port", "4646"]));
  });
});

describe("process plans", () => {
  it("picks the hz-server binary per mode and falls back to cargo run only in dev", () => {
    assert.equal(defaultServerBin("dev", ROOT, ".exe"), path.join(ROOT, "target", "debug", "hz-server.exe"));
    assert.equal(defaultServerBin("start", ROOT, ""), path.join(ROOT, "target", "release", "hz-server"));
    assert.equal(defaultServerBin("embedded", ROOT, ""), path.join(ROOT, "target", "embed-web", "release", "hz-server"));

    const dev = parseLauncherArgs(["--dev"]);
    assert.deepEqual(serverCommand(dev, () => false, ROOT), {
      command: "cargo",
      args: ["run", "-q", "-p", "hz-server", "--", "serve"],
      cwd: ROOT
    });
    const prebuilt = serverCommand(dev, () => true, ROOT);
    assert.deepEqual(prebuilt?.args, ["serve"]);
    assert.equal(serverCommand(parseLauncherArgs([]), () => false, ROOT), null);
    assert.equal(serverCommand(parseLauncherArgs(["--server-bin", "bin/hz"]), (f) => f === path.join(ROOT, "bin", "hz"), ROOT)?.command, path.join(ROOT, "bin", "hz"));
  });

  it("runs next dev on the chosen host/port, or the standalone server.js", () => {
    const dev = webCommand(parseLauncherArgs(["--dev", "--port", "3100"]), "node", ROOT);
    assert.equal(dev.cwd, path.join(ROOT, "apps", "web"));
    assert.deepEqual(dev.args.slice(1), ["dev", "--port", "3100", "--hostname", "127.0.0.1"]);
    const start = webCommand(parseLauncherArgs([]), "node", ROOT);
    assert.equal(start.args[0], path.join(ROOT, "apps", "web", ".next", "standalone", "apps", "web", "server.js"));
  });

  it("wires HZ_SERVER_URL, HZ_CORS_ORIGINS and HZ_BIND without overriding explicit values", () => {
    const options = parseLauncherArgs(["--dev", "--port", "3100", "--server-port", "4700"]);
    assert.deepEqual(webOrigins(options), ["http://127.0.0.1:3100", "http://localhost:3100"]);
    const env = serverEnv(options, { HZ_ENV: undefined, PATH: "x" });
    assert.equal(env.HZ_BIND, "127.0.0.1:4700");
    assert.equal(env.HZ_CORS_ORIGINS, "http://127.0.0.1:3100,http://localhost:3100");
    assert.equal(env.HZ_ENV, "development");
    assert.equal(serverEnv(options, { HZ_CORS_ORIGINS: "https://46hz.example" }).HZ_CORS_ORIGINS, "https://46hz.example");
    const web = webEnv(options, {});
    assert.equal(web.HZ_SERVER_URL, "http://127.0.0.1:4700");
    assert.equal(web.PORT, "3100");
    assert.equal(web.NODE_ENV, undefined);
    assert.equal(webEnv(parseLauncherArgs([]), {}).NODE_ENV, "production");
    assert.equal(serverEnv(parseLauncherArgs([]), {}).HZ_ENV, undefined);
  });

  it("prints a localhost URL for a loopback bind (staff passkeys need a domain, never an IP address)", () => {
    assert.equal(browserUrl(parseLauncherArgs([]), 3000), "http://localhost:3000/");
    assert.equal(browserUrl(parseLauncherArgs(["--embedded"]), 4646), "http://localhost:4646/");
    assert.equal(browserUrl(parseLauncherArgs(["--host", "::1"]), 3000), "http://localhost:3000/");
    assert.equal(browserUrl(parseLauncherArgs(["--host", "192.168.0.10"]), 3000), "http://192.168.0.10:3000/");
    assert.equal(browserUrl(parseLauncherArgs(["--host", "fd00::1"]), 3000), "http://[fd00::1]:3000/");
    assert.deepEqual(["127.0.0.1", "localhost", "LOCALHOST", "::1", "[::1]"].map(isLoopbackHost), [true, true, true, true, true]);
    assert.deepEqual(["0.0.0.0", "10.0.0.5", "46hz.example"].map(isLoopbackHost), [false, false, false]);
    // The browser origins hz-server allows for credentialed calls still include the localhost one.
    assert.ok(webOrigins(parseLauncherArgs([])).includes("http://localhost:3000"));
    // A development server needs no relying party settings: the launcher sets none.
    const env = serverEnv(parseLauncherArgs(["--dev"]), {});
    assert.equal(env.HZ_WEBAUTHN_RP_ID, undefined);
    assert.equal(env.HZ_WEBAUTHN_ORIGINS, undefined);
  });

  it("reads the rewrite target frozen into a standalone build", () => {
    const manifest = { rewrites: { beforeFiles: [{ source: "/api/v1/:path*", destination: "http://127.0.0.1:4646/api/v1/:path*" }] } };
    assert.equal(standaloneApiTarget(manifest), "http://127.0.0.1:4646");
    assert.equal(standaloneApiTarget({ rewrites: [] }), null);
    assert.equal(standaloneApiTarget(null), null);
  });
});
