// Client builds run locally on Windows. No upload or signing credentials in command lines.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import {
  fullBuildVersion,
  resolveBuildNumber,
  resolveSourceDateEpoch,
  writeDeterministicZip
} from "./lib/reproducible.ts";
import { workspaceVersion, sumLine } from "./package_windows.ts";

const root = resolve(import.meta.dirname, "..");
const output = join(root, "target", "package");
const credentials = ["HZ_ANDROID_KEYSTORE", "HZ_ANDROID_KEY_ALIAS", "HZ_ANDROID_KEYSTORE_PASS", "HZ_ANDROID_KEY_PASS"];

const DEFAULT_MSIX_IDENTITY = "kr.hz46.letterbox";
const DEFAULT_MSIX_PUBLISHER = "CN=46Hz";
const DEFAULT_MSIX_PUBLISHER_DISPLAY = "46Hz";
const DEFAULT_TIMESTAMP_URL = "http://timestamp.digicert.com";

export type WindowsSigningConfig =
  | { readonly mode: "none" }
  | { readonly mode: "thumbprint"; readonly sha1: string; readonly store: "user" | "machine"; readonly timestampUrl: string | null };

export interface AppInstallerOptions {
  readonly version: string;
  readonly identityName: string;
  readonly publisher: string;
  readonly baseUrl: string;
  readonly bundleFileName: string;
  readonly appInstallerFileName?: string;
}

export function signingEnabled(env: NodeJS.ProcessEnv) {
  const present = credentials.filter(name => env[name]);
  if (present.length && present.length !== credentials.length) throw new Error("Incomplete Android signing environment");
  return present.length > 0;
}

function resolveTimestampUrl(raw: string | undefined): string | null {
  if (raw === undefined || raw.trim() === "") return DEFAULT_TIMESTAMP_URL;
  const trimmed = raw.trim();
  if (trimmed.toLowerCase() === "none") return null;
  if (!/^https?:\/\/\S+$/i.test(trimmed)) throw new Error("Invalid HZ_WINDOWS_TIMESTAMP_URL");
  return trimmed;
}

export function windowsSigningConfig(env: NodeJS.ProcessEnv): WindowsSigningConfig {
  const rawSha1 = env.HZ_WINDOWS_CERT_SHA1?.trim() ?? "";
  if (rawSha1.length === 0) return { mode: "none" };

  const normalized = rawSha1.replace(/[\s:]/g, "").toUpperCase();
  if (!/^[0-9A-F]{40}$/.test(normalized)) throw new Error("Invalid HZ_WINDOWS_CERT_SHA1 thumbprint");
  const rawStore = (env.HZ_WINDOWS_CERT_STORE?.trim() || "user").toLowerCase();
  if (rawStore !== "user" && rawStore !== "machine") throw new Error("Invalid HZ_WINDOWS_CERT_STORE (expected user or machine)");
  const timestampUrl = resolveTimestampUrl(env.HZ_WINDOWS_TIMESTAMP_URL);
  return { mode: "thumbprint", sha1: normalized, store: rawStore, timestampUrl };
}

export function publishArgs(target: "arm64" | "x64" | "aab" | "apk", stage: string, buildNumber?: number) {
  const flags = [
    "-c",
    "Release",
    "-o",
    stage,
    "-nologo",
    "-p:ContinuousIntegrationBuild=true",
    ...(buildNumber !== undefined ? [`-p:HzBuildNumber=${buildNumber}`] : []),
    "-p:DebugType=None",
    "-p:DebugSymbols=false"
  ];
  if (target === "aab" || target === "apk") {
    return ["publish", "apps/native/maui/Hz46.Maui.csproj", "-f", "net11.0-android",
      `-p:AndroidPackageFormat=${target}`, `-p:AndroidPackageFormats=${target}`, "-p:HzAllowLoopbackHttp=false", ...flags];
  }
  return ["publish", "apps/native/winui/Hz46.WinUI.csproj", "-r", "win-" + target,
    "-p:Platform=" + (target === "arm64" ? "ARM64" : "x64"), "--self-contained", "true", ...flags];
}

export function msixPublishArgs(
  arch: "arm64" | "x64",
  stage: string,
  appxDir: string,
  buildNumber?: number
): string[] {
  const trailingDir = appxDir.endsWith("\\") || appxDir.endsWith("/") ? appxDir : appxDir + "\\";
  return [
    ...publishArgs(arch, stage, buildNumber),
    "-p:WindowsPackageType=MSIX",
    "-p:GenerateAppxPackageOnBuild=true",
    "-p:AppxPackageSigningEnabled=false",
    `-p:AppxPackageDir=${trailingDir}`
  ];
}

function sortVersionsDesc(entries: string[]): string[] {
  return [...entries].sort((a, b) => b.localeCompare(a, "en", { numeric: true }));
}

export function findWindowsSdkTool(
  toolName: "makeappx.exe" | "signtool.exe",
  env: NodeJS.ProcessEnv = process.env,
  hostArch: string = process.arch
): string {
  const arches = hostArch === "arm64" ? ["arm64", "x64", "x86"] : ["x64", "x86", "arm64"];
  const nugetRoot = env.NUGET_PACKAGES?.trim() || join(env.USERPROFILE || env.HOME || "", ".nuget", "packages");
  const buildToolsRoot = join(nugetRoot, "microsoft.windows.sdk.buildtools");
  if (existsSync(buildToolsRoot)) {
    const pkgVersions = sortVersionsDesc(readdirSync(buildToolsRoot).filter(v => /^\d+\.\d+/.test(v)));
    for (const pkgVer of pkgVersions) {
      const binRoot = join(buildToolsRoot, pkgVer, "bin");
      if (!existsSync(binRoot)) continue;
      const sdkVersions = sortVersionsDesc(readdirSync(binRoot).filter(v => /^\d+\.\d+/.test(v)));
      for (const sdkVer of sdkVersions) {
        for (const arch of arches) {
          const candidate = join(binRoot, sdkVer, arch, toolName);
          if (existsSync(candidate)) return candidate;
        }
      }
    }
  }

  const kitsBin = join(env["ProgramFiles(x86)"] || "C:\\Program Files (x86)", "Windows Kits", "10", "bin");
  if (existsSync(kitsBin)) {
    const sdkVersions = sortVersionsDesc(readdirSync(kitsBin).filter(v => /^\d+\.\d+/.test(v)));
    for (const sdkVer of sdkVersions) {
      for (const arch of arches) {
        const candidate = join(kitsBin, sdkVer, arch, toolName);
        if (existsSync(candidate)) return candidate;
      }
    }
  }

  throw new Error(`${toolName} not found in NuGet Microsoft.Windows.SDK.BuildTools or Windows Kits 10 (run dotnet restore apps/native/Hz46.WinUI.sln first)`);
}

function xmlEscape(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&apos;");
}

export function renderAppInstallerXml(options: AppInstallerOptions): string {
  if (!/^\d+\.\d+\.\d+\.\d+$/.test(options.version)) {
    throw new Error(`Invalid 4-part MSIX version: ${options.version}`);
  }
  const baseUrl = options.baseUrl.trim().replace(/\/+$/, "");
  if (!/^https:\/\/\S+$/i.test(baseUrl)) {
    throw new Error("HZ_MSIX_BASE_URL must be an https:// URL");
  }
  const appInstallerName = options.appInstallerFileName ?? "46hz-client-windows.appinstaller";
  const appInstallerUri = `${baseUrl}/${appInstallerName}`;
  const bundleUri = `${baseUrl}/${options.bundleFileName}`;
  return [
    '<?xml version="1.0" encoding="utf-8"?>',
    "<AppInstaller",
    '  xmlns="http://schemas.microsoft.com/appx/appinstaller/2018"',
    `  Version="${xmlEscape(options.version)}"`,
    `  Uri="${xmlEscape(appInstallerUri)}">`,
    "  <MainBundle",
    `    Name="${xmlEscape(options.identityName)}"`,
    `    Publisher="${xmlEscape(options.publisher)}"`,
    `    Version="${xmlEscape(options.version)}"`,
    `    Uri="${xmlEscape(bundleUri)}" />`,
    "  <UpdateSettings>",
    '    <OnLaunch HoursBetweenUpdateChecks="24" />',
    "  </UpdateSettings>",
    "</AppInstaller>",
    ""
  ].join("\n");
}

function run(exe: string, args: string[], signing = false, extraEnv?: Record<string, string>) {
  const env: NodeJS.ProcessEnv = { ...process.env, ...extraEnv };
  if (!signing) {
    for (const key of credentials) delete env[key];
  }
  const result = spawnSync(exe, args, { cwd: root, windowsHide: true, stdio: signing ? "ignore" : "inherit", env });
  if (result.status !== 0) throw new Error(`${basename(exe)} failed (${result.status ?? result.error?.message})`);
}

function runPowerShell(script: string, extraEnv: Record<string, string>): string {
  const env: NodeJS.ProcessEnv = { ...process.env, ...extraEnv };
  for (const key of credentials) delete env[key];
  const result = spawnSync(
    "powershell.exe",
    ["-NoProfile", "-NonInteractive", "-Command", script],
    { cwd: root, windowsHide: true, encoding: "utf8", env }
  );
  if (result.status !== 0) {
    const detail = (result.stderr ?? "").trim() || (result.stdout ?? "").trim() || `exit ${result.status ?? result.error?.message}`;
    throw new Error(`powershell failed: ${detail}`);
  }
  return (result.stdout ?? "").trim();
}

function checksum(file: string) {
  const line = sumLine(createHash("sha256").update(readFileSync(file)).digest("hex"), basename(file));
  writeFileSync(file + ".sha256", line + "\n");
  console.log(line);
}

function findSingleMsix(dir: string): string {
  const found: string[] = [];
  const walk = (current: string) => {
    for (const entry of readdirSync(current, { withFileTypes: true })) {
      const full = join(current, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.name.toLowerCase().endsWith(".msix")) found.push(full);
    }
  };
  walk(dir);
  if (found.length !== 1) throw new Error(`Expected 1 .msix in ${dir}, found ${found.length}`);
  return found[0]!;
}

function resolveWindowsCertificateInfo(config: WindowsSigningConfig): { subject: string; thumbprint: string } | null {
  if (config.mode === "none") return null;
  const storeLocation = config.store === "machine" ? "LocalMachine" : "CurrentUser";
  const ps = [
    "$ErrorActionPreference = 'Stop'",
    `$c = Get-ChildItem -LiteralPath "Cert:\\${storeLocation}\\My\\$env:HZ_CERT_SHA1" -ErrorAction Stop`,
    "Write-Output ($c.Thumbprint + \"`n\" + $c.Subject)"
  ].join("; ");
  const lines = runPowerShell(ps, { HZ_CERT_SHA1: config.sha1 }).split(/\r?\n/);
  if (lines.length < 2 || !lines[0] || !lines[1]) throw new Error("Failed to read Windows signing certificate subject");
  return { thumbprint: lines[0].trim().toUpperCase(), subject: lines[1].trim() };
}

function signWindowsFile(file: string, config: WindowsSigningConfig, expectedThumbprint: string, signTool: string) {
  if (config.mode === "none") return;
  const args = ["sign", "/fd", "SHA256", "/sha1", config.sha1];
  if (config.store === "machine") args.push("/sm");
  if (config.timestampUrl) args.push("/tr", config.timestampUrl, "/td", "SHA256");
  args.push(file);
  run(signTool, args, true);

  // Verify the embedded AppX signature integrity and signer certificate thumbprint.
  const verifyPs = [
    "$ErrorActionPreference = 'Stop'",
    "$sig = Get-AuthenticodeSignature -LiteralPath $env:HZ_SIGN_FILE",
    "if (-not $sig.SignerCertificate) { throw \"Missing signature on $env:HZ_SIGN_FILE ($($sig.Status))\" }",
    "if ($sig.Status -in @('NotSigned', 'HashMismatch', 'Incompatible')) { throw \"Invalid signature: $($sig.Status) ($($sig.StatusMessage))\" }",
    "Write-Output ($sig.Status.ToString() + \"`n\" + $sig.SignerCertificate.Thumbprint)"
  ].join("; ");
  const [status, thumbprint] = runPowerShell(verifyPs, { HZ_SIGN_FILE: file }).split(/\r?\n/);
  if (!thumbprint || thumbprint.trim().toUpperCase() !== expectedThumbprint) {
    throw new Error(`Signature thumbprint mismatch on ${basename(file)}`);
  }
  const requireTrusted = process.env.HZ_WINDOWS_REQUIRE_TRUSTED_CHAIN === "1";
  if (requireTrusted && status !== "Valid") {
    throw new Error(`Signature chain is not trusted (${status}) on ${basename(file)}`);
  }
  if (status === "Valid") {
    console.log(`${basename(file)}: signed and verified (trusted chain)`);
  } else {
    console.warn(`${basename(file)}: signed (${status} — install signer root certificate before sideloading)`);
  }
}

function windows(stage: string, version: string, buildNumber: number, sourceDateEpoch: number, arch: "arm64" | "x64") {
  run("dotnet", publishArgs(arch, stage, buildNumber));
  for (const name of ["Hz46.WinUI.exe", "Hz46.WinUI.dll", "Hz46.WinUI.pri"]) {
    if (!existsSync(join(stage, name))) throw new Error("Missing " + name);
  }
  mkdirSync(join(stage, "LICENSES"), { recursive: true });
  for (const file of ["LICENSE", "THIRD_PARTY_NOTICES.md", "LICENSES/Apache-2.0.txt"]) {
    copyFileSync(join(root, file), join(stage, file));
  }
  const zip = join(output, `46hz-client-${version}-windows-${arch}.zip`);
  rmSync(zip, { force: true });
  writeDeterministicZip(stage, readdirSync(stage).sort(), zip, sourceDateEpoch);
  checksum(zip);
}

function msix(temp: string, version: string, buildNumber: number, winSign: WindowsSigningConfig) {
  const makeAppx = findWindowsSdkTool("makeappx.exe");
  const signTool = winSign.mode === "thumbprint" ? findWindowsSdkTool("signtool.exe") : "";
  const certInfo = resolveWindowsCertificateInfo(winSign);
  const identityName = process.env.HZ_MSIX_IDENTITY?.trim() || DEFAULT_MSIX_IDENTITY;
  const publisher = process.env.HZ_WINDOWS_PUBLISHER?.trim() || certInfo?.subject || DEFAULT_MSIX_PUBLISHER;
  const publisherDisplayName = process.env.HZ_MSIX_PUBLISHER_DISPLAY?.trim() || DEFAULT_MSIX_PUBLISHER_DISPLAY;

  if (certInfo && publisher !== certInfo.subject) {
    throw new Error(`HZ_WINDOWS_PUBLISHER (${publisher}) does not match signing certificate subject (${certInfo.subject})`);
  }

  const template = join(root, "apps", "native", "winui", "Package.appxmanifest");
  const templateBefore = readFileSync(template);
  const bundleStage = join(temp, "bundle-input");
  mkdirSync(bundleStage, { recursive: true });
  const producedMsix: string[] = [];

  for (const arch of ["arm64", "x64"] as const) {
    const pubStage = join(temp, `msix-pub-${arch}`);
    const appxDir = join(temp, `msix-appx-${arch}`);
    mkdirSync(appxDir, { recursive: true });
    // Pass Identity/Publisher via environment so X.500 Distinguished Names with commas, quotes, or '&' are never split by MSBuild -p: parsing.
    run("dotnet", msixPublishArgs(arch, pubStage, appxDir, buildNumber), false, {
      HZ_MSIX_IDENTITY: identityName,
      HZ_WINDOWS_PUBLISHER: publisher,
      HZ_MSIX_PUBLISHER_DISPLAY: publisherDisplayName
    });
    if (!readFileSync(template).equals(templateBefore)) {
      writeFileSync(template, templateBefore);
      throw new Error("The MSIX build changed the tracked Package.appxmanifest (restored)");
    }
    const built = findSingleMsix(appxDir);
    copyFileSync(built, join(bundleStage, `Hz46.WinUI_${version}_${arch}.msix`));
    const dest = join(output, `46hz-client-${version}-windows-${arch}.msix`);
    rmSync(dest, { force: true });
    copyFileSync(built, dest);
    producedMsix.push(dest);
  }

  const bundleVersion = version.replace(/-.*$/, "");
  const bundleName = `46hz-client-${version}-windows.msixbundle`;
  const bundlePath = join(output, bundleName);
  rmSync(bundlePath, { force: true });
  run(makeAppx, ["bundle", "/bv", bundleVersion, "/d", bundleStage, "/p", bundlePath, "/o"]);

  if (winSign.mode === "none") {
    console.warn("msix: unsigned — sign before distribution");
  } else {
    for (const file of [...producedMsix, bundlePath]) {
      signWindowsFile(file, winSign, certInfo!.thumbprint, signTool);
    }
  }

  for (const file of [...producedMsix, bundlePath]) checksum(file);

  const baseUrl = process.env.HZ_MSIX_BASE_URL?.trim();
  if (baseUrl) {
    const appInstallerPath = join(output, "46hz-client-windows.appinstaller");
    writeFileSync(
      appInstallerPath,
      renderAppInstallerXml({
        version: bundleVersion,
        identityName,
        publisher,
        baseUrl,
        bundleFileName: bundleName
      }),
      "utf8"
    );
    checksum(appInstallerPath);
  }
}

function android(stage: string, version: string, buildNumber: number, format: "apk" | "aab", sign: boolean) {
  run("dotnet", publishArgs(format, stage, buildNumber));
  const unsigned = join(stage, "kr.hz46.letterbox." + format);
  const file = join(output, `46hz-client-${version}-android.${format}`);
  const jdk = join(process.env.JAVA_HOME!, "bin");
  if (!sign) {
    const fallback = join(stage, "kr.hz46.letterbox-Signed." + format);
    const useUnsigned = existsSync(unsigned);
    copyFileSync(useUnsigned ? unsigned : fallback, file);
    console.warn(`${format}: ${useUnsigned ? "unsigned" : "SDK test signature"} — not for distribution`);
  } else {
    const store = process.env.HZ_ANDROID_KEYSTORE!;
    const alias = process.env.HZ_ANDROID_KEY_ALIAS!;
    if (format === "aab") {
      run(join(jdk, "jarsigner.exe"), ["-keystore", store, "-storepass:env", "HZ_ANDROID_KEYSTORE_PASS",
        "-keypass:env", "HZ_ANDROID_KEY_PASS", "-signedjar", file, unsigned, alias], true);
      run(join(jdk, "jarsigner.exe"), ["-verify", file]);
    } else {
      const tools = join(process.env.ANDROID_HOME!, "build-tools");
      const latest = readdirSync(tools).filter(v => /^\d+\.\d+\.\d+$/.test(v))
        .sort((a, b) => a.localeCompare(b, "en", { numeric: true })).at(-1);
      if (!latest) throw new Error("Android build tools are missing");
      const sdk = join(tools, latest);
      const aligned = join(stage, "aligned.apk");
      run(join(sdk, "zipalign.exe"), ["-P", "16", "-f", "4", unsigned, aligned]);
      const signer = ["-jar", join(sdk, "lib", "apksigner.jar")];
      const java = join(jdk, "java.exe");
      run(java, [...signer, "sign", "--ks", store, "--ks-key-alias", alias, "--ks-pass", "env:HZ_ANDROID_KEYSTORE_PASS",
        "--key-pass", "env:HZ_ANDROID_KEY_PASS", "--out", file, aligned], true);
      run(java, [...signer, "verify", file]);
    }
    console.log(format + ": signed and verified");
  }
  checksum(file);
}

function main(args: string[]) {
  if (args.length > 1 || (args.length && !["android", "winui", "msix"].includes(args[0]!))) {
    throw new Error("Expected android, winui, or msix");
  }
  const target = args[0];
  const baseVersion = workspaceVersion(readFileSync(join(root, "Cargo.toml"), "utf8"));
  const buildNumber = resolveBuildNumber(root, baseVersion);
  const version = fullBuildVersion(baseVersion, buildNumber);
  const sourceDateEpoch = resolveSourceDateEpoch(root);
  const runWinui = !target || target === "winui";
  const runMsix = !target || target === "msix";
  const runAndroid = !target || target === "android";
  const signAndroid = runAndroid && signingEnabled(process.env);
  const winSign = runMsix ? windowsSigningConfig(process.env) : { mode: "none" as const };
  mkdirSync(output, { recursive: true });
  const temp = mkdtempSync(join(output, ".clients-"));
  try {
    if (runWinui) {
      for (const arch of ["arm64", "x64"] as const) windows(join(temp, arch), version, buildNumber, sourceDateEpoch, arch);
    }
    if (runMsix) {
      msix(join(temp, "msix"), version, buildNumber, winSign);
    }
    if (runAndroid) {
      for (const format of ["aab", "apk"] as const) android(join(temp, format), version, buildNumber, format, signAndroid);
    }
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

if (import.meta.main) main(process.argv.slice(2));
