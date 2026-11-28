// Keeps the shipped proxy examples in step with each other: node --test scripts/deploy_examples.test.ts
//
// hz-server believes a proxy header only when the proxy overwrites it. The Windows package ships
// deploy/windows/Caddyfile.example and hz-server.env.example together, so every header the environment
// file tells hz-server to read must be one the Caddyfile sets with header_up; otherwise a visitor could
// choose what gets sealed in an origin record (their port, or the address the request arrived at).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path: string): string => readFileSync(join(REPO_ROOT, path), "utf8");

/** The variables naming a header that hz-server reads besides the client address. */
const HEADER_VARIABLES = [
  "HZ_CLIENT_PORT_HEADER",
  "HZ_SERVER_IP_HEADER",
  "HZ_SERVER_PORT_HEADER",
  "HZ_HTTP_PROTO_HEADER",
  "HZ_TLS_VERSION_HEADER",
  "HZ_TLS_CIPHER_HEADER",
  "HZ_TLS_ECH_HEADER",
  "HZ_TLS_GROUP_HEADER"
] as const;

/** `header_up <Name> <value>` lines of a Caddyfile (comments left out): lowercase header name → value. */
function headerUps(caddyfile: string): Map<string, string> {
  const map = new Map<string, string>();
  for (const line of caddyfile.split(/\r?\n/)) {
    const match = /^\s*header_up\s+(\S+)\s+(\S+)\s*$/.exec(line);
    if (match) map.set(match[1].toLowerCase(), match[2]);
  }
  return map;
}

/** `KEY=VALUE` lines of an environment file (comments left out). */
function settings(envFile: string): Map<string, string> {
  const map = new Map<string, string>();
  for (const line of envFile.split(/\r?\n/)) {
    const match = /^([A-Z][A-Z0-9_]*)=(.*)$/.exec(line);
    if (match) map.set(match[1], match[2].trim());
  }
  return map;
}

describe("deploy examples", () => {
  const caddyfile = read("deploy/windows/Caddyfile.example");
  const serviceEnv = settings(read("hz-server.env.example"));

  it("the Caddyfile overwrites the client port, arrival address and display-only connection info with Caddy's own values", () => {
    assert.deepEqual(
      [...headerUps(caddyfile)],
      [
        ["x-hz-client-port", "{remote_port}"],
        ["x-hz-server-ip", "{http.request.local.host}"],
        ["x-hz-server-port", "{http.request.local.port}"],
        ["x-hz-http-proto", "{http.request.proto}"],
        ["x-hz-tls-version", "{http.request.tls.version}"],
        ["x-hz-tls-cipher", "{http.request.tls.cipher_suite}"],
        ["x-hz-tls-ech", "{http.request.tls.ech}"],
        ["x-hz-tls-group", "{hz.tls.group}"]
      ]
    );
  });

  it("the site block sets {hz.tls.group} with the 46Hz module and leaves HTTP/3 opt-in", () => {
    const active = caddyfile.split(/\r?\n/).filter((line) => !/^\s*#/.test(line));
    // The module's directive: one line in the site block, before reverse_proxy, with no order option needed.
    const directive = active.findIndex((line) => /^\s+hz_tls_info\s*$/.test(line));
    const proxy = active.findIndex((line) => /^\s+reverse_proxy\s/.test(line));
    assert.ok(directive > 0 && directive < proxy, "hz_tls_info sits in the site block before reverse_proxy");
    assert.equal(active.filter((line) => /^\s*order\s/.test(line)).length, 0, "the module orders itself");
    // HTTP/3 stays off unless the operator binds Caddy to the server's address (default_bind) and adds h3.
    assert.ok(active.some((line) => /^\s+protocols h1 h2\s*$/.test(line)), "protocols h1 h2");
    assert.equal(active.filter((line) => /^\s*default_bind\s/.test(line)).length, 0, "default_bind is commented out");
    assert.match(caddyfile, /^\s*# default_bind \d+\.\d+\.\d+\.\d+\s*$/m, "the commented default_bind line Watch-CaddyBind.ps1 rewrites once enabled");
    assert.ok(caddyfile.includes("Watch-CaddyBind.ps1 -Install"), "the Caddyfile names the address watcher");
  });

  it("the service environment reads only headers the Caddyfile overwrites", () => {
    const overwritten = headerUps(caddyfile);
    assert.equal(serviceEnv.get("HZ_CLIENT_IP_HEADER"), "x-forwarded-for");
    assert.match(serviceEnv.get("HZ_BIND") ?? "", /^127\.0\.0\.1:\d+$/, "only Caddy on this machine reaches hz-server");
    for (const variable of HEADER_VARIABLES) {
      const header = serviceEnv.get(variable);
      assert.ok(header, `${variable} is set in hz-server.env.example`);
      assert.ok(overwritten.has(header.toLowerCase()), `${variable}=${header} is a header the Caddyfile sets with header_up`);
      // The Caddyfile's own note of what hz-server.env must hold says the same.
      assert.ok(caddyfile.includes(`#   ${variable}=${header}`), `the Caddyfile note names ${variable}=${header}`);
    }
    assert.equal(
      new Set(HEADER_VARIABLES.map((variable) => serviceEnv.get(variable))).size,
      HEADER_VARIABLES.length,
      "each variable names its own header"
    );
  });

  it("compose passes every proxy variable through and .env.example documents it", () => {
    const compose = read("compose.yaml");
    const envExample = read(".env.example");
    for (const variable of ["HZ_CLIENT_IP_HEADER", ...HEADER_VARIABLES, "HZ_TRUSTED_PROXIES"]) {
      assert.match(compose, new RegExp(`^\\s+${variable}: \\$\\{${variable}:-[^}]*\\}$`, "m"), `compose.yaml passes ${variable}`);
      assert.match(envExample, new RegExp(`^(# )?${variable}=`, "m"), `.env.example documents ${variable}`);
    }
    // Opt-in: a template must not switch on a header that the reader's proxy may not overwrite.
    const active = settings(envExample);
    for (const variable of HEADER_VARIABLES) assert.equal(active.has(variable), false, `${variable} is commented out in .env.example`);
  });

  it("the staff passkey relying party is wired across compose, .env.example and hz-server.env.example", () => {
    const compose = read("compose.yaml");
    const envExample = read(".env.example");
    for (const variable of ["HZ_WEBAUTHN_RP_ID", "HZ_WEBAUTHN_ORIGINS"]) {
      assert.match(compose, new RegExp(`^\\s+${variable}: \\$\\{${variable}:-\\}$`, "m"), `compose.yaml passes ${variable} (empty by default)`);
      // A development template leaves both unset (relying party localhost, any localhost origin): documented only.
      assert.match(envExample, new RegExp(`^# ${variable}=`, "m"), `.env.example documents ${variable}`);
      assert.equal(settings(envExample).has(variable), false, `${variable} is commented out in .env.example`);
    }
    assert.match(envExample, /^# HZ_WEBAUTHN_RP_ID=localhost$/m, "the documented development id is localhost (never 127.0.0.1)");
    // The Windows service is a production server behind Caddy: its relying party is the Caddyfile's site, https only.
    const rpId = serviceEnv.get("HZ_WEBAUTHN_RP_ID") ?? "";
    const origins = (serviceEnv.get("HZ_WEBAUTHN_ORIGINS") ?? "").split(",").map((origin) => origin.trim());
    assert.match(rpId, /^[a-z0-9-]+(\.[a-z0-9-]+)+$/, "hz-server.env.example sets a domain as the relying party id");
    assert.notEqual(rpId, "localhost");
    assert.ok(origins.length > 0 && origins.every((origin) => origin.startsWith("https://")), "every origin is https");
    for (const origin of origins) {
      const host = new URL(origin).hostname;
      assert.ok(host === rpId || host.endsWith(`.${rpId}`), `${origin} is on the relying party id ${rpId}`);
    }
    const sites = caddyfile
      .split(/\r?\n/)
      .filter((line) => /^\S.*\{\s*$/.test(line) && !line.startsWith("#") && !line.startsWith("{"))
      .flatMap((line) => line.replace("{", "").split(",").map((site) => site.trim()));
    assert.ok(sites.includes(rpId), `the Caddyfile serves the relying party id ${rpId} (sites: ${sites.join(", ")})`);
    // The Caddyfile's own note of what hz-server.env must hold says the same.
    assert.ok(caddyfile.includes(`#   HZ_WEBAUTHN_RP_ID=${rpId} `), `the Caddyfile note names HZ_WEBAUTHN_RP_ID=${rpId}`);
    assert.ok(caddyfile.includes(`#   HZ_WEBAUTHN_ORIGINS=${origins.join(",")} `), "the Caddyfile note names the same origins");
  });

  it("no template mentions the removed UDP origin probe", () => {
    // The probe is gone (seal reset, schema 17): hz-server no longer knows HZ_ORIGIN_PROBE_BIND / _HOST, so a
    // template that set one would only earn an UNKNOWN_VARIABLE warning, and its firewall line would open a port
    // nothing listens on.
    for (const path of ["hz-server.env.example", ".env.example", "compose.yaml", "deploy/windows/Caddyfile.example"]) {
      const text = read(path);
      assert.doesNotMatch(text, /HZ_ORIGIN_PROBE_/, `${path} names no HZ_ORIGIN_PROBE_* variable`);
      assert.doesNotMatch(text, /\b3478\b/, `${path} opens no UDP 3478 (the probe's port)`);
    }
  });

  it("the seal templates point at the key hz-unseal makes, and say classical keys are refused", () => {
    // HZ_SEAL_PUBLIC_KEYS takes only the post-quantum public.asc that hz-unseal writes on the key PC.
    for (const path of ["hz-server.env.example", ".env.example", "compose.yaml"]) {
      const text = read(path);
      assert.match(text, /HZ_SEAL_PUBLIC_KEYS/, `${path} documents HZ_SEAL_PUBLIC_KEYS`);
      assert.match(text, /hz-unseal/, `${path} names hz-unseal as the maker of the public key`);
      assert.doesNotMatch(text, /\bgpg\b|GnuPG/, `${path} no longer tells anyone to make the key with GnuPG`);
    }
    assert.match(read("compose.yaml"), /classical keys are refused/, "compose.yaml says classical keys are refused");
  });

  it("HZ_ASN_DATA_PATH is wired consistently across compose, .env.example and hz-server.env.example", () => {
    const compose = read("compose.yaml");
    const envExample = read(".env.example");
    assert.match(compose, /^\s+HZ_ASN_DATA_PATH: \$\{HZ_ASN_DATA_PATH:-[^}]*\}$/m, "compose.yaml passes HZ_ASN_DATA_PATH");
    assert.match(envExample, /^(# )?HZ_ASN_DATA_PATH=/m, ".env.example documents HZ_ASN_DATA_PATH");
    assert.equal(serviceEnv.get("HZ_ASN_DATA_PATH"), "data\\ip2asn-combined.tsv", "hz-server.env.example sets HZ_ASN_DATA_PATH");
  });
});
