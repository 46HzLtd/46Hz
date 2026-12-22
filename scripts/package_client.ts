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

export function signingEnabled(env: NodeJS.ProcessEnv) {
  const present = credentials.filter(name => env[name]);
  if (present.length && present.length !== credentials.length) throw new Error("Incomplete Android signing environment");
  return present.length > 0;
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

function run(exe: string, args: string[], signing = false) {
  const env = { ...process.env };
  if (!signing) for (const key of credentials) delete env[key];
  const result = spawnSync(exe, args, { cwd: root, windowsHide: true, stdio: signing ? "ignore" : "inherit", env });
  if (result.status !== 0) throw new Error(`${basename(exe)} failed (${result.status ?? result.error?.message})`);
}

function checksum(file: string) {
  const line = sumLine(createHash("sha256").update(readFileSync(file)).digest("hex"), basename(file));
  writeFileSync(file + ".sha256", line + "\n");
  console.log(line);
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
  if (args.length > 1 || (args.length && !["android", "winui"].includes(args[0]))) throw new Error("Expected android or winui");
  const baseVersion = workspaceVersion(readFileSync(join(root, "Cargo.toml"), "utf8"));
  const buildNumber = resolveBuildNumber(root, baseVersion);
  const version = fullBuildVersion(baseVersion, buildNumber);
  const sourceDateEpoch = resolveSourceDateEpoch(root);
  const sign = args[0] !== "winui" && signingEnabled(process.env);
  mkdirSync(output, { recursive: true });
  const temp = mkdtempSync(join(output, ".clients-"));
  try {
    if (args[0] !== "android") {
      for (const arch of ["arm64", "x64"] as const) windows(join(temp, arch), version, buildNumber, sourceDateEpoch, arch);
    }
    if (args[0] !== "winui") {
      for (const format of ["aab", "apk"] as const) android(join(temp, format), version, buildNumber, format, sign);
    }
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

if (import.meta.main) main(process.argv.slice(2));
