// Launch check of the native WinUI 3 Windows client (private UI design doc §8.3.9).
//
//   node scripts/verify_winui.ts [--no-build] [--rid win-arm64|win-x64] [--exe <path>] [--keep]
//
// Windows only: anywhere else it prints a skip message and exits 0.
//   1. Builds hz-server + hz-indexer (debug) and the Debug app for the host runtime (win-arm64 on Arm64, win-x64 on
//      x64; --rid overrides it, --no-build skips both builds, --exe uses that Debug build of Hz46.WinUI.exe instead
//      of building and looking one up under apps/native/winui/bin).
//   2. Starts hz-server and hz-indexer on 127.0.0.1 in a temp directory exactly as `verify_maui.ts` does (fresh
//      indexer signing key, servers.toml listing the server plus one unreachable entry, delivery delay 0).
//   3. Launches the app with the Debug-only discovery overrides (HZ46_DEV_INDEXER_URL / _KEY), a fresh
//      HZ46_TRACE_FILE and a throwaway profile (HZ46_DATA_DIR in the temp directory: never the PC user's own
//      %LOCALAPPDATA%\46Hz, whose saved session would open their real inbox, also on a self-hosted CI runner): it must
//      stay alive ≥ 15 s, its trace must have no unhandled / unobserved / startup-failed line and reach a first screen
//      ("appearing ServerPickerPage|OnboardingPage|InboxPage"; the inbox fails, since an empty profile has no session).
//   4. UI Automation from a child powershell.exe (killed after a hard timeout, so a hung app cannot hang this
//      script) on the app's main window: every on-screen, enabled Button, RadioButton, CheckBox, ComboBox, Edit and
//      Hyperlink needs a name and at least accessibility.touchTargetMin (shared/tokens) × the same in
//      device-independent pixels (physical pixels ÷ GetDpiForWindow / 96), and an element named like the EXIT button
//      (home.crisisButton of any shared/locales file) must exist. XAML reports only the visible part of a control that
//      is partly scrolled out of view, so a short control flush with a viewport edge is listed but its size is not
//      judged. The app must still be alive with a clean trace afterwards.
// The app and the servers are always stopped (also on failure or Ctrl+C); exit code ≠ 0 on any failure. The server
// start-up duplicates verify_maui.ts on purpose (that script runs on import): keep the two in step.
// Pure helpers are exported for scripts/verify_winui.test.ts. Zero dependencies (Node ≥ 24 runs this file directly).

import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { randomBytes } from "node:crypto";
import {
  createWriteStream,
  existsSync,
  globSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
  type WriteStream
} from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { setTimeout as sleep } from "node:timers/promises";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const EXE = process.platform === "win32" ? ".exe" : "";
const APP_DIR = "apps/native/winui";
const APP_PROJECT = `${APP_DIR}/Hz46.WinUI.csproj`;
const APP_EXE = "Hz46.WinUI.exe";
const SERVER_ID = "e2e-seoul-1";
const DOWN_SERVER_ID = "e2e-down-1";
const KEY_ID = "e2e-key";
/** How long the app must stay up after launch. */
const ALIVE_MS = 15_000;
/** How long the UI Automation pass waits for the main window handle. */
const WINDOW_WAIT_MS = 10_000;
/** Hard limit for the whole UI Automation pass (powershell.exe is killed after it). */
const UIA_TIMEOUT_MS = 60_000;
const USAGE = "usage: node scripts/verify_winui.ts [--no-build] [--rid win-arm64|win-x64] [--exe <path to Hz46.WinUI.exe>] [--keep]";

export const LOCALES = ["ko_KR", "en_US", "zh_CN"] as const;
export type Locale = (typeof LOCALES)[number];
/** UI Automation control types that must be named and large enough (KWCAG 2.2 target size). */
export const TARGET_TYPES: readonly string[] = ["Button", "RadioButton", "CheckBox", "ComboBox", "Edit", "Hyperlink"];
/** A trace line that fails the check. */
export const FAILURE_LINE = /unhandled|unobserved|startup-failed/i;
/** The trace line of a first screen. */
export const FIRST_SCREEN = /appearing (ServerPickerPage|OnboardingPage|InboxPage)/;
/** Trace lines worth showing that do not fail the check on their own (route-failed, appearing-failed, route-missing). */
const NOTEWORTHY_LINE = /-failed|route-missing/;

class CheckError extends Error {}

function log(message: string): void {
  console.log(`[verify:winui] ${message}`);
}

// ---------------------------------------------------------------------------------------------------------------
// Pure helpers
// ---------------------------------------------------------------------------------------------------------------

export interface Runtime {
  rid: "win-arm64" | "win-x64";
  /** The MSBuild Platform for that runtime. */
  platform: "ARM64" | "x64";
}

const RUNTIMES: Readonly<Record<Runtime["rid"], Runtime>> = {
  "win-arm64": { rid: "win-arm64", platform: "ARM64" },
  "win-x64": { rid: "win-x64", platform: "x64" }
};

/** The runtime for a --rid value, or null when it is not one the app builds for. */
export function runtimeFor(rid: string): Runtime | null {
  return Object.hasOwn(RUNTIMES, rid) ? RUNTIMES[rid as Runtime["rid"]] : null;
}

/**
 * The host's runtime: win-arm64 on Arm64, win-x64 on x64. An x64 Node emulated on an Arm64 PC still builds the
 * native app, because PROCESSOR_IDENTIFIER (and PROCESSOR_ARCHITEW6432, when set) names the real processor.
 */
export function hostRuntime(arch: string, env: Readonly<Record<string, string | undefined>>): Runtime | null {
  const armHost = /^ARM/i.test(env.PROCESSOR_IDENTIFIER ?? "") || (env.PROCESSOR_ARCHITEW6432 ?? "").toUpperCase() === "ARM64";
  if (arch === "arm64" || armHost) return RUNTIMES["win-arm64"];
  return arch === "x64" ? RUNTIMES["win-x64"] : null;
}

/** The `dotnet` arguments that build the Debug app for a runtime. */
export function appBuildArgs(runtime: Runtime): string[] {
  return ["build", APP_PROJECT, "-c", "Debug", "-r", runtime.rid, `-p:Platform=${runtime.platform}`, "-nologo", "-v", "q"];
}

/**
 * The newest Debug build of the app for `rid` among `files` (paths relative to the project's bin folder), wherever
 * the SDK put the platform and target-framework folders. Publish output does not count.
 */
export function pickAppExe(files: readonly { path: string; mtimeMs: number }[], rid: string): string | null {
  let best: { path: string; mtimeMs: number } | null = null;
  for (const file of files) {
    const segments = file.path.split(/[\\/]+/).map((segment) => segment.toLowerCase());
    if (segments.at(-1) !== APP_EXE.toLowerCase()) continue;
    if (!segments.includes(rid.toLowerCase()) || !segments.includes("debug") || segments.includes("publish")) continue;
    if (best === null || file.mtimeMs > best.mtimeMs) best = file;
  }
  return best?.path ?? null;
}

/** The MSBuild error lines of a failed build (each once), or its last lines when it printed none. */
export function buildErrors(output: string, max = 20): string {
  const lines = output.split(/\r?\n/).filter((line) => line.trim() !== "");
  const errors = [...new Set(lines.filter((line) => /(^|[\s:])error( [A-Z]+\d+)?\s*:/i.test(line)).map((line) => line.trim()))];
  return (errors.length > 0 ? errors.slice(0, max) : lines.slice(-max)).join("\n");
}

/** Process ids of running instances of `image` in `tasklist /FO CSV /NH` output. */
export function parseTasklist(output: string, image = APP_EXE): number[] {
  const pids: number[] = [];
  for (const line of output.split(/\r?\n/)) {
    const match = /^"([^"]+)","(\d+)"/.exec(line.trim());
    if (match && match[1].toLowerCase() === image.toLowerCase()) pids.push(Number(match[2]));
  }
  return pids;
}

/** An exit code as Windows reports it: NTSTATUS values (crashes) also in hex. */
export function describeExitCode(code: number | null, signal: string | null = null): string {
  if (code === null) return signal ? `signal ${signal}` : "no exit code";
  const unsigned = code >>> 0;
  return unsigned > 0xff ? `${code} (0x${unsigned.toString(16).toUpperCase().padStart(8, "0")})` : String(code);
}

export interface TraceReport {
  /** Lines matching FAILURE_LINE. */
  failures: string[];
  /** The first screen reached (ServerPickerPage, OnboardingPage or InboxPage), or null. */
  screen: string | null;
  /** Other failed or missing routes and pages, shown as notes. */
  notes: string[];
}

/** Reads an HZ46_TRACE_FILE ("<timestamp> <event>" lines, the format of the apps' AppTrace). */
export function readTrace(text: string): TraceReport {
  const lines = text.split(/\r?\n/).filter((line) => line.trim() !== "");
  return {
    failures: lines.filter((line) => FAILURE_LINE.test(line)),
    screen: FIRST_SCREEN.exec(text)?.[1] ?? null,
    notes: lines.filter((line) => !FAILURE_LINE.test(line) && NOTEWORTHY_LINE.test(line))
  };
}

/** The app's first-launch language (Hz46.Core I18nService.ResolveFromCulture): ko, en or zh, anything else ko_KR. */
export function appLocale(uiCulture: string): Locale {
  const language = uiCulture.split(/[-_]/)[0]?.toLowerCase();
  return language === "en" ? "en_US" : language === "zh" ? "zh_CN" : "ko_KR";
}

/** One element of the main window's UI Automation control view, as the collector records it. */
export interface UiaElement {
  /** The control type without its "ControlType." prefix: Button, Edit, Pane, … */
  type: string;
  name: string;
  automationId: string;
  className: string;
  /** XAML for the app's own controls, Win32 for window parts, empty for the system caption buttons. */
  frameworkId: string;
  enabled: boolean;
  offscreen: boolean;
  /** Whether it supports the Scroll pattern (a ScrollViewer). */
  scrollable: boolean;
  /** [left, top, width, height] in UI Automation coordinates, or null when empty. */
  rect: number[] | null;
}

export interface UiaSnapshot {
  /** GetDpiForWindow of the main window. */
  dpi: number;
  /** Whether the collector thread became per-monitor DPI aware (its coordinates are then physical pixels). */
  dpiAware: boolean;
  visible: boolean;
  minimized: boolean;
  /** False when Windows considers the main window hung (IsHungAppWindow). */
  responding: boolean;
  /** GetWindowRect of the main window on that thread: physical pixels. */
  windowRect: number[];
  /** The main window's UI Automation bounding rectangle. */
  uiaWindowRect: number[] | null;
  /** The UI culture of the collector, which is the user's display language. */
  uiCulture: string;
  elements: UiaElement[];
}

/**
 * Physical pixels per UI Automation unit: 1 when UI Automation reports physical pixels (it does for the
 * per-monitor-aware collector), otherwise the ratio of the window's physical width to its UI Automation width.
 */
export function physicalPerUiaUnit(snapshot: Pick<UiaSnapshot, "windowRect" | "uiaWindowRect">): number {
  const physical = snapshot.windowRect?.[2] ?? 0;
  const uia = snapshot.uiaWindowRect?.[2] ?? 0;
  if (!(physical > 0) || !(uia > 0)) return 1;
  const ratio = physical / uia;
  return Math.abs(ratio - 1) <= 0.02 ? 1 : ratio;
}

/**
 * Whether a length of `physicalPx` physical pixels is at least `minDip` device-independent pixels at `dpi`. Layout
 * rounds sizes to whole physical pixels, so the minimum is the whole number of pixels below the exact value.
 */
export function meetsMinimum(physicalPx: number, dpi: number, minDip: number): boolean {
  return Math.round(physicalPx) >= Math.floor((minDip * dpi) / 96 + 1e-6);
}

function onScreen(element: UiaElement): element is UiaElement & { rect: number[] } {
  return !element.offscreen && element.rect !== null && element.rect.length === 4 && element.rect[2] > 0 && element.rect[3] > 0;
}

/** The automation ids of the parts of WinUI's own ScrollBar template (its arrow and page buttons). */
export const SCROLL_BAR_PARTS: readonly string[] = [
  "VerticalSmallDecrease",
  "VerticalSmallIncrease",
  "VerticalLargeDecrease",
  "VerticalLargeIncrease",
  "HorizontalSmallDecrease",
  "HorizontalSmallIncrease",
  "HorizontalLargeDecrease",
  "HorizontalLargeIncrease"
];

/**
 * A part of a platform scroll bar. WinUI shows these only while a mouse pointer rests on the scroll bar (touch pans
 * the content and never sees them), so whether they are in the tree depends on where the PC's pointer happens to be
 * during the check. They are the platform's pointer-only affordance, not a touch target of the app.
 */
function isScrollBarPart(element: UiaElement): boolean {
  return element.frameworkId === "XAML" && element.type === "Button" && SCROLL_BAR_PARTS.includes(element.automationId ?? "");
}

/** Scrolling viewports and the window's content area, which clip what UI Automation reports for XAML inside them. */
function isViewport(element: UiaElement): boolean {
  if (!onScreen(element)) return false;
  if (element.className === "Microsoft.UI.Content.DesktopChildSiteBridge") return true;
  return element.frameworkId === "XAML" && (element.scrollable || element.className === "ScrollViewer" || element.className === "ScrollView");
}

/**
 * Whether `rect` (left, top, width, height) lies in a viewport and touches its edge on an axis where it measures
 * short: XAML reports only the visible part of a control that is partly scrolled out of view.
 */
export function clippedByViewport(rect: readonly number[], viewports: readonly (readonly number[])[], width: boolean, height: boolean): boolean {
  const [left, top, w, h] = rect;
  const right = left + w;
  const bottom = top + h;
  const near = (a: number, b: number) => Math.abs(a - b) <= 1;
  return viewports.some(([vLeft, vTop, vWidth, vHeight]) => {
    const vRight = vLeft + vWidth;
    const vBottom = vTop + vHeight;
    const inside = left >= vLeft - 1 && top >= vTop - 1 && right <= vRight + 1 && bottom <= vBottom + 1;
    return inside && ((width && (near(left, vLeft) || near(right, vRight))) || (height && (near(top, vTop) || near(bottom, vBottom))));
  });
}

export interface MeasuredControl {
  type: string;
  name: string;
  automationId: string;
  widthDip: number;
  heightDip: number;
}

export interface TargetViolation extends MeasuredControl {
  problems: string[];
}

export interface ExitMatch {
  locale: Locale;
  name: string;
  type: string;
  onScreen: boolean;
}

export interface AccessibilityReport {
  dpi: number;
  minDip: number;
  /** The language the app picks from the display language when nothing is saved. */
  expectedLocale: Locale;
  /** Every on-screen, enabled control of a TARGET_TYPES type that was measured. */
  checked: MeasuredControl[];
  violations: TargetViolation[];
  /** Controls that measured short only because a viewport clips them (not violations). */
  clipped: MeasuredControl[];
  exit: ExitMatch | null;
  /** Problems with the window itself (hung, hidden, minimized, no DPI, nothing to check). */
  windowProblems: string[];
}

function normalizedName(name: string | null | undefined): string {
  return (name ?? "").normalize("NFC").trim();
}

/** The element named like the EXIT button in any locale, preferring one on screen. */
export function findExitButton(elements: readonly UiaElement[], names: Readonly<Record<Locale, string>>): ExitMatch | null {
  let offscreen: ExitMatch | null = null;
  for (const element of elements) {
    const name = normalizedName(element.name);
    const locale = name === "" ? undefined : LOCALES.find((candidate) => normalizedName(names[candidate]) === name);
    if (locale === undefined) continue;
    const match: ExitMatch = { locale, name: element.name, type: element.type, onScreen: onScreen(element) };
    if (match.onScreen) return match;
    offscreen ??= match;
  }
  return offscreen;
}

/** Runs the name, target-size and EXIT checks on a snapshot. */
export function checkAccessibility(snapshot: UiaSnapshot, minDip: number, exitNames: Readonly<Record<Locale, string>>): AccessibilityReport {
  const elements = (Array.isArray(snapshot.elements) ? snapshot.elements : []).filter((element): element is UiaElement => element !== null && typeof element === "object");
  const dpi = snapshot.dpi;
  const report: AccessibilityReport = {
    dpi,
    minDip,
    expectedLocale: appLocale(snapshot.uiCulture ?? ""),
    checked: [],
    violations: [],
    clipped: [],
    exit: findExitButton(elements, exitNames),
    windowProblems: []
  };
  if (snapshot.responding === false) report.windowProblems.push("the main window is not responding (hung)");
  if (!snapshot.visible) report.windowProblems.push("the main window is not visible");
  if (snapshot.minimized) report.windowProblems.push("the main window is minimized");
  if (!snapshot.dpiAware) report.windowProblems.push("the UI Automation pass could not switch to physical pixels (SetThreadDpiAwarenessContext failed)");
  if (!(dpi > 0)) {
    report.windowProblems.push("GetDpiForWindow returned no DPI for the main window");
    return report;
  }
  const toPhysical = physicalPerUiaUnit(snapshot);
  const viewports = elements.filter(isViewport).map((element) => element.rect as number[]);
  for (const element of elements) {
    if (!TARGET_TYPES.includes(element.type) || !element.enabled || !onScreen(element) || isScrollBarPart(element)) continue;
    const widthPx = element.rect[2] * toPhysical;
    const heightPx = element.rect[3] * toPhysical;
    const measured: MeasuredControl = {
      type: element.type,
      name: element.name ?? "",
      automationId: element.automationId ?? "",
      widthDip: (widthPx * 96) / dpi,
      heightDip: (heightPx * 96) / dpi
    };
    const narrow = !meetsMinimum(widthPx, dpi, minDip);
    const short = !meetsMinimum(heightPx, dpi, minDip);
    const clipped = (narrow || short) && element.frameworkId === "XAML" && clippedByViewport(element.rect, viewports, narrow, short);
    const problems: string[] = [];
    if (normalizedName(element.name) === "") problems.push("no name");
    if ((narrow || short) && !clipped) problems.push(`smaller than ${minDip}×${minDip} DIP`);
    report.checked.push(measured);
    if (clipped) report.clipped.push(measured);
    if (problems.length > 0) report.violations.push({ ...measured, problems });
  }
  if (report.checked.length === 0) report.windowProblems.push("no on-screen, enabled control to check (is the window showing its first screen?)");
  return report;
}

function dip(value: number): string {
  return String(Math.round(value * 10) / 10);
}

/** "Button \"Close\" [CloseButton] 40×40 DIP" */
export function describeControl(control: MeasuredControl): string {
  const id = control.automationId ? ` [${control.automationId}]` : "";
  const name = control.name.replace(/\s+/g, " ").trim();
  return `${control.type} "${name}"${id} ${dip(control.widthDip)}×${dip(control.heightDip)} DIP`;
}

/** The lines this script prints for a report. */
export function formatAccessibilityReport(report: AccessibilityReport): string[] {
  const lines: string[] = [];
  const byType = new Map<string, number>();
  for (const control of report.checked) byType.set(control.type, (byType.get(control.type) ?? 0) + 1);
  const types = [...byType].map(([type, count]) => `${type} ${count}`).join(", ");
  lines.push(`UI Automation at ${report.dpi} dpi: ${report.checked.length} on-screen controls checked${types ? ` (${types})` : ""}, minimum ${report.minDip}×${report.minDip} DIP`);
  for (const problem of report.windowProblems) lines.push(`  window: ${problem}`);
  if (report.violations.length > 0) {
    lines.push(`  ${report.violations.length} violation(s):`);
    for (const violation of report.violations) lines.push(`    ${describeControl(violation)}: ${violation.problems.join(", ")}`);
  }
  for (const control of report.clipped) lines.push(`  partly scrolled out of view, size not judged: ${describeControl(control)}`);
  if (report.exit === null) {
    lines.push("  EXIT button: no element is named like home.crisisButton (ko_KR, en_US or zh_CN)");
  } else {
    const where = report.exit.onScreen ? "on screen" : "off screen";
    const language = report.exit.locale === report.expectedLocale ? "" : `, display language suggests ${report.expectedLocale} (a saved app language?)`;
    lines.push(`  EXIT button: ${report.exit.type} "${report.exit.name}" (${report.exit.locale}, ${where}${language})`);
  }
  return lines;
}

/** Quotes a value for a PowerShell single-quoted string (which also ends at the typographic single quotes). */
function powerShellQuote(value: string): string {
  return `'${value.replace(/['\u2018\u2019\u201A\u201B]/g, "$&$&")}'`;
}

/**
 * Windows PowerShell 5.1 that records the main window of process `pid` through UI Automation into `outFile` as
 * UTF-8 JSON (a UiaSnapshot, or { "error": message }). The thread is made per-monitor DPI aware first, so
 * rectangles are physical pixels.
 */
export function uiaScript(pid: number, outFile: string, windowWaitMs: number): string {
  // The path goes in last, so nothing in it can be taken for a placeholder.
  return UIA_SCRIPT.replace("__PID__", () => String(Math.trunc(pid)))
    .replace("__WAIT__", () => String(Math.trunc(windowWaitMs)))
    .replace("__OUT__", () => powerShellQuote(outFile));
}

const UIA_SCRIPT = String.raw`$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$outFile = __OUT__
$utf8 = New-Object System.Text.UTF8Encoding($false)
try {
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
namespace HzUia {
  public static class Native {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    public delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsHungAppWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hwnd, StringBuilder lpClassName, int nMaxCount);

    public static IntPtr FindMainWindow(int pid, bool allowFallback) {
      IntPtr preferred = IntPtr.Zero;
      IntPtr fallback = IntPtr.Zero;
      uint target = (uint)pid;
      EnumWindowsProc callback = delegate(IntPtr hwnd, IntPtr lParam) {
        uint winPid = 0;
        GetWindowThreadProcessId(hwnd, out winPid);
        if (winPid != target || !IsWindowVisible(hwnd)) return true;
        StringBuilder cls = new StringBuilder(256);
        int len = GetClassName(hwnd, cls, cls.Capacity);
        string className = len > 0 ? cls.ToString(0, len) : string.Empty;
        if (className == "WinUIDesktopWin32WindowClass") {
          preferred = hwnd;
          return false;
        }
        if (allowFallback && className != "UAC_InputIndicatorOverlayWnd" && fallback == IntPtr.Zero) {
          fallback = hwnd;
        }
        return true;
      };
      EnumWindows(callback, IntPtr.Zero);
      GC.KeepAlive(callback);
      return preferred != IntPtr.Zero ? preferred : fallback;
    }
  }
}
'@
  # DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 before any window or UI Automation call: physical pixels.
  $dpiAware = [HzUia.Native]::SetThreadDpiAwarenessContext([IntPtr](-4)) -ne [IntPtr]::Zero
  $appPid = __PID__
  $deadline = [DateTime]::UtcNow.AddMilliseconds(__WAIT__)
  $hwnd = [IntPtr]::Zero
  while ($true) {
    if ([System.Diagnostics.Process]::GetProcessById($appPid).HasExited) {
      throw "the app (pid $appPid) exited before its window appeared"
    }
    $hwnd = [HzUia.Native]::FindMainWindow($appPid, $false)
    if ($hwnd -ne [IntPtr]::Zero) { break }
    if ([DateTime]::UtcNow -ge $deadline) {
      $hwnd = [HzUia.Native]::FindMainWindow($appPid, $true)
      break
    }
    Start-Sleep -Milliseconds 250
  }
  if ($hwnd -eq [IntPtr]::Zero) { throw "the app (pid $appPid) has no visible main window" }
  Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
  $AE = [System.Windows.Automation.AutomationElement]
  $window = $AE::FromHandle($hwnd)
  $request = New-Object System.Windows.Automation.CacheRequest
  $request.AutomationElementMode = [System.Windows.Automation.AutomationElementMode]::None
  foreach ($property in @($AE::NameProperty, $AE::ControlTypeProperty, $AE::BoundingRectangleProperty, $AE::IsEnabledProperty, $AE::IsOffscreenProperty, $AE::AutomationIdProperty, $AE::ClassNameProperty, $AE::FrameworkIdProperty, $AE::IsScrollPatternAvailableProperty)) { $request.Add($property) }
  $request.Push()
  try { $found = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) } finally { $request.Pop() }
  function ConvertTo-HzRect($r) { if ($r.IsEmpty) { return $null }; return @([Math]::Round($r.X, 2), [Math]::Round($r.Y, 2), [Math]::Round($r.Width, 2), [Math]::Round($r.Height, 2)) }
  $elements = New-Object System.Collections.Generic.List[object]
  foreach ($element in $found) {
    $cached = $element.Cached
    $type = ''
    if ($cached.ControlType) { $type = $cached.ControlType.ProgrammaticName -replace '^ControlType\.', '' }
    $elements.Add([ordered]@{
      type = $type
      name = [string]$cached.Name
      automationId = [string]$cached.AutomationId
      className = [string]$cached.ClassName
      frameworkId = [string]$cached.FrameworkId
      enabled = [bool]$cached.IsEnabled
      offscreen = [bool]$cached.IsOffscreen
      scrollable = [bool]$element.GetCachedPropertyValue($AE::IsScrollPatternAvailableProperty)
      rect = ConvertTo-HzRect $cached.BoundingRectangle
    })
  }
  $rect = New-Object HzUia.Native+RECT
  $null = [HzUia.Native]::GetWindowRect($hwnd, [ref]$rect)
  $result = [ordered]@{
    dpi = [int][HzUia.Native]::GetDpiForWindow($hwnd)
    dpiAware = $dpiAware
    visible = [HzUia.Native]::IsWindowVisible($hwnd)
    minimized = [HzUia.Native]::IsIconic($hwnd)
    responding = -not [HzUia.Native]::IsHungAppWindow($hwnd)
    windowRect = @($rect.Left, $rect.Top, ($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top))
    uiaWindowRect = ConvertTo-HzRect $window.Current.BoundingRectangle
    uiCulture = [System.Globalization.CultureInfo]::CurrentUICulture.Name
    elements = $elements.ToArray()
  }
  [System.IO.File]::WriteAllText($outFile, (ConvertTo-Json -InputObject $result -Depth 6 -Compress), $utf8)
} catch {
  [System.IO.File]::WriteAllText($outFile, (ConvertTo-Json -InputObject @{ error = [string]$_.Exception.Message } -Compress), $utf8)
  exit 2
}
`;

// ---------------------------------------------------------------------------------------------------------------
// Processes (the minimum of verify_maui.ts, plus a hidden-window switch and spawn errors)
// ---------------------------------------------------------------------------------------------------------------

interface Proc {
  name: string;
  child: ChildProcess;
  logPath: string;
  log: WriteStream;
  spawnError: Error | null;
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

function readText(path: string): string {
  try {
    return readFileSync(path, "utf8").replace(/^\uFEFF/, "");
  } catch {
    return "";
  }
}

function tail(path: string, lines = 30): string {
  const text = readText(path);
  return text === "" ? "(empty)" : text.split(/\r?\n/).slice(-lines).join("\n");
}

/** Starts a process with its output in `<cwd>/<name>.log`. `showWindow` lets a desktop app show its window. */
function start(name: string, bin: string, argv: string[], cwd: string, env: Record<string, string>, showWindow = false): Proc {
  const logPath = join(cwd, `${name}.log`);
  const stream = createWriteStream(logPath);
  const child = spawn(bin, argv, { cwd, env, stdio: ["ignore", "pipe", "pipe"], windowsHide: !showWindow });
  child.stdout?.pipe(stream, { end: false });
  child.stderr?.pipe(stream, { end: false });
  const proc: Proc = { name, child, logPath, log: stream, spawnError: null };
  child.once("error", (error) => {
    proc.spawnError = error;
  });
  running.push(proc);
  return proc;
}

function exited(proc: Proc): boolean {
  return proc.spawnError !== null || proc.child.exitCode !== null || proc.child.signalCode !== null;
}

async function stop(proc: Proc): Promise<void> {
  if (!exited(proc)) {
    const done = new Promise<void>((resolved) => proc.child.once("exit", () => resolved()));
    proc.child.kill();
    await Promise.race([done, sleep(10_000)]);
  }
  proc.log.end();
  const index = running.indexOf(proc);
  if (index >= 0) running.splice(index, 1);
}

async function waitFor(what: string, proc: Proc, probe: () => Promise<boolean>, timeoutMs = 60_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    if (exited(proc)) throw new CheckError(`${proc.name} exited while waiting for ${what}:\n${tail(proc.logPath)}`);
    try {
      if (await probe()) return;
    } catch {
      // not ready yet
    }
    if (Date.now() > deadline) throw new CheckError(`${what} not ready within ${timeoutMs / 1000} s:\n${tail(proc.logPath)}`);
    await sleep(200);
  }
}

function run(command: string, argv: string[]): { code: number; output: string } {
  const result = spawnSync(command, argv, { cwd: REPO_ROOT, encoding: "utf8", maxBuffer: 64 * 1024 * 1024, windowsHide: true });
  if (result.error) throw new CheckError(`${command} failed to start: ${result.error.message}`);
  return { code: result.status ?? 1, output: `${result.stdout ?? ""}${result.stderr ?? ""}` };
}

/** Runs Windows PowerShell 5.1 (it ships System.Windows.Automation) and kills it after `timeoutMs`. */
async function runPowerShell(script: string, timeoutMs: number): Promise<{ code: number | null; output: string; timedOut: boolean }> {
  const exe = join(process.env.SystemRoot ?? "C:\\Windows", "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
  const encoded = Buffer.from(script, "utf16le").toString("base64");
  const child = spawn(exe, ["-NoLogo", "-NoProfile", "-NonInteractive", "-EncodedCommand", encoded], {
    cwd: REPO_ROOT,
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true
  });
  let output = "";
  child.stdout?.setEncoding("utf8").on("data", (chunk: string) => (output += chunk));
  child.stderr?.setEncoding("utf8").on("data", (chunk: string) => (output += chunk));
  const closed = new Promise<void>((done) => child.once("close", () => done()));
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    child.kill();
  }, timeoutMs);
  const code = await new Promise<number | null>((done) => {
    child.once("error", (error) => {
      output += error.message;
      done(null);
    });
    child.once("exit", (exitCode) => done(exitCode));
  });
  clearTimeout(timer);
  await Promise.race([closed, sleep(2_000)]);
  return { code, output, timedOut };
}

// ---------------------------------------------------------------------------------------------------------------
// Steps
// ---------------------------------------------------------------------------------------------------------------

interface Servers {
  serverUrl: string;
  indexerUrl: string;
  pinnedKey: string;
}

/** hz-server + hz-indexer on 127.0.0.1, exactly as verify_maui.ts starts them. */
async function startServers(dir: string, serverBin: string, indexerBin: string): Promise<Servers> {
  const [serverPort, indexerPort, downPort] = [await freePort(), await freePort(), await freePort()];
  const serverUrl = `http://127.0.0.1:${serverPort}`;
  const indexerUrl = `http://127.0.0.1:${indexerPort}`;

  // hz-server
  const serverDir = join(dir, "server");
  mkdirSync(serverDir, { recursive: true });
  writeFileSync(join(serverDir, "settings.toml"), "[delivery]\ndelivery_delay_seconds = 0\n", "utf8");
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
    // Staff: the development accounts the server creates at start. The app signs no staff in (its settings open the
    // web console in the browser, which the UIA pass never presses).
    HZ_DB_ENGINE: "embedded",
    HZ_DATABASE_PATH: join(serverDir, "data", "46hz.db"),
    RUST_LOG: "warn"
  });
  await waitFor("hz-server health", server, async () => {
    const res = await fetch(`${serverUrl}/api/v1/health`, { signal: AbortSignal.timeout(1000) });
    return res.status === 200 && ((await res.json()) as { status?: string }).status === "ok";
  });
  log(`hz-server ${SERVER_ID} on ${serverUrl}`);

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
  return { serverUrl, indexerUrl, pinnedKey };
}

function readJson(path: string): unknown {
  return JSON.parse(readFileSync(path, "utf8").replace(/^\uFEFF/, ""));
}

/** A path relative to the repository when it is inside it. */
function shown(path: string): string {
  const inRepo = relative(REPO_ROOT, path);
  return inRepo.startsWith("..") || isAbsolute(inRepo) ? path : inRepo;
}

/** accessibility.touchTargetMin of shared/tokens/design-tokens.json (44). */
function touchTargetMin(): number {
  const tokens = readJson(join(REPO_ROOT, "shared/tokens/design-tokens.json")) as { accessibility?: { touchTargetMin?: { $value?: unknown } } };
  const value = tokens.accessibility?.touchTargetMin?.$value;
  if (typeof value !== "number" || !(value > 0)) throw new CheckError("shared/tokens/design-tokens.json has no accessibility.touchTargetMin");
  return value;
}

/** home.crisisButton, the EXIT button's accessible name, in every locale. */
function exitButtonNames(): Record<Locale, string> {
  const names: Partial<Record<Locale, string>> = {};
  for (const locale of LOCALES) {
    const value = (readJson(join(REPO_ROOT, "shared/locales", `${locale}.json`)) as Record<string, unknown>)["home.crisisButton"];
    if (typeof value !== "string" || value.trim() === "") throw new CheckError(`home.crisisButton is missing in shared/locales/${locale}.json`);
    names[locale] = value;
  }
  return names as Record<Locale, string>;
}

function findAppExe(rid: string): string | null {
  const bin = join(REPO_ROOT, APP_DIR, "bin");
  if (!existsSync(bin)) return null;
  const files = globSync(`**/${APP_EXE}`, { cwd: bin }).map((path) => ({ path, mtimeMs: statSync(join(bin, path)).mtimeMs }));
  const picked = pickAppExe(files, rid);
  return picked === null ? null : join(bin, picked);
}

async function collectSnapshot(pid: number, dir: string): Promise<UiaSnapshot> {
  const outFile = join(dir, "uia.json");
  rmSync(outFile, { force: true });
  const result = await runPowerShell(uiaScript(pid, outFile, WINDOW_WAIT_MS), UIA_TIMEOUT_MS);
  if (result.timedOut) throw new CheckError(`UI Automation did not finish within ${UIA_TIMEOUT_MS / 1000} s (is the app hung?)`);
  let parsed: unknown;
  try {
    parsed = readJson(outFile);
  } catch {
    throw new CheckError(`UI Automation wrote no result (powershell.exe exit ${describeExitCode(result.code)}):\n${result.output.trim() || "(no output)"}`);
  }
  const error = (parsed as { error?: unknown }).error;
  if (typeof error === "string") throw new CheckError(`UI Automation failed: ${error}`);
  return parsed as UiaSnapshot;
}

type Step = "build" | "servers" | "launch" | "targets" | "exit button" | "after UIA";
const STEPS: readonly Step[] = ["build", "servers", "launch", "targets", "exit button", "after UIA"];
const results = new Map<Step, { ok: boolean; detail: string }>();

function record(step: Step, ok: boolean, detail: string): void {
  results.set(step, { ok, detail });
}

function printSummary(failure: string | null): void {
  log(`summary: ${failure === null ? "OK" : "FAILED"}`);
  for (const step of STEPS) {
    const result = results.get(step);
    const status = result === undefined ? "not run" : result.ok ? "ok" : "FAILED";
    console.log(`  ${step.padEnd(12)} ${status.padEnd(8)} ${result?.detail ?? ""}`.trimEnd());
  }
}

interface Options {
  build: boolean;
  runtime: Runtime;
  exe: string | null;
  keep: boolean;
}

async function verify(options: Options, dirRef: { dir: string | null }): Promise<void> {
  const minDip = touchTargetMin();
  const exitNames = exitButtonNames();

  // 1. Builds
  if (options.build) {
    log("cargo build -p hz-server -p hz-indexer");
    const built = run("cargo", ["build", "-q", "-p", "hz-server", "-p", "hz-indexer"]);
    if (built.code !== 0) {
      record("build", false, "cargo build failed");
      throw new CheckError(`cargo build failed:\n${built.output.split(/\r?\n/).slice(-20).join("\n")}`);
    }
  }
  const target = process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(REPO_ROOT, "target");
  const serverBin = join(target, "debug", `hz-server${EXE}`);
  const indexerBin = join(target, "debug", `hz-indexer${EXE}`);
  for (const bin of [serverBin, indexerBin]) {
    if (!existsSync(bin)) {
      record("build", false, `missing ${shown(bin)}`);
      throw new CheckError(`missing ${bin}`);
    }
  }
  let exe = options.exe;
  if (exe === null) {
    if (options.build) {
      const argv = appBuildArgs(options.runtime);
      log(`dotnet ${argv.join(" ")}`);
      const built = run("dotnet", argv);
      if (built.code !== 0) {
        record("build", false, `dotnet build (${options.runtime.rid}) failed`);
        throw new CheckError(`app build failed:\n${buildErrors(built.output)}`);
      }
    }
    exe = findAppExe(options.runtime.rid);
    if (exe === null) {
      record("build", false, `no Debug ${options.runtime.rid} ${APP_EXE}`);
      throw new CheckError(`no Debug ${options.runtime.rid} build of ${APP_EXE} under ${APP_DIR}/bin${options.build ? "" : " (build it, or drop --no-build)"}`);
    }
  } else if (!existsSync(exe)) {
    record("build", false, `--exe ${exe} does not exist`);
    throw new CheckError(`--exe ${exe} does not exist`);
  }
  record("build", true, `${options.exe === null ? `${options.runtime.rid} Debug, ` : ""}${shown(exe)}`);

  // 2. Servers
  const dir = mkdtempSync(join(tmpdir(), "46hz-winui-"));
  dirRef.dir = dir;
  log(`temp dir ${dir}`);
  let servers: Servers;
  try {
    servers = await startServers(dir, serverBin, indexerBin);
  } catch (error) {
    record("servers", false, "did not start");
    throw error;
  }
  record("servers", true, `hz-server ${servers.serverUrl}, hz-indexer ${servers.indexerUrl}`);

  // 3. Launch: alive for 15 s, a clean trace and a first screen
  const image = basename(exe);
  const others = parseTasklist(run("tasklist", ["/FI", `IMAGENAME eq ${image}`, "/FO", "CSV", "/NH"]).output, image);
  if (others.length > 0) {
    record("launch", false, `another ${image} is running`);
    throw new CheckError(`${image} is already running (pid ${others.join(", ")}): close it first, this check launches its own instance`);
  }
  const tracePath = join(dir, "app-trace.log");
  // A throwaway profile (Debug builds honour HZ46_DATA_DIR): the app must not read or write the user's own one.
  const profileDir = join(dir, "profile");
  mkdirSync(profileDir, { recursive: true });
  log(`launching ${shown(exe)}`);
  const app = start(
    "app",
    exe,
    [],
    dir,
    {
      ...cleanEnvironment(),
      HZ46_DEV_INDEXER_URL: servers.indexerUrl,
      HZ46_DEV_INDEXER_KEY: servers.pinnedKey,
      HZ46_TRACE_FILE: tracePath,
      HZ46_DATA_DIR: profileDir
    },
    true
  );
  const launchedAt = Date.now();
  while (Date.now() - launchedAt < ALIVE_MS && !exited(app)) await sleep(250);
  const traceText = () => readText(tracePath) || "(no trace)";
  if (exited(app)) {
    const seconds = ((Date.now() - launchedAt) / 1000).toFixed(1);
    const how = app.spawnError ? `could not start: ${app.spawnError.message}` : `exited after ${seconds} s (exit code ${describeExitCode(app.child.exitCode, app.child.signalCode)})`;
    record("launch", false, how);
    throw new CheckError(`the app ${how}\n--- trace ---\n${traceText()}`);
  }
  const trace = readTrace(readText(tracePath));
  for (const note of trace.notes) log(`trace note: ${note}`);
  if (trace.failures.length > 0) {
    record("launch", false, `trace: ${trace.failures.length} failure line(s)`);
    throw new CheckError(`the app reported a failure:\n${traceText()}`);
  }
  if (trace.screen === null) {
    record("launch", false, "no first screen in the trace");
    throw new CheckError(`the app did not reach the server picker, onboarding or inbox:\n${traceText()}`);
  }
  if (trace.screen === "InboxPage") {
    // An empty profile has no session: the app read a saved one, so it ignored HZ46_DATA_DIR (not a Debug build?).
    record("launch", false, "opened the inbox: the throwaway profile was not used");
    throw new CheckError(`the app opened a saved session's inbox instead of the throwaway profile ${profileDir}: is ${shown(exe)} a Debug build?`);
  }
  record("launch", true, `alive ${ALIVE_MS / 1000} s, first screen ${trace.screen}`);
  log(`app alive for ${ALIVE_MS / 1000} s and reached ${trace.screen}`);

  // 4. UI Automation: names, 44 × 44 DIP and the EXIT button
  log("checking the main window through UI Automation");
  let report: AccessibilityReport;
  try {
    report = checkAccessibility(await collectSnapshot(app.child.pid ?? 0, dir), minDip, exitNames);
  } catch (error) {
    record("targets", false, error instanceof Error ? error.message.split("\n")[0] : String(error));
    throw error;
  }
  for (const line of formatAccessibilityReport(report)) log(line);
  const targetsOk = report.violations.length === 0 && report.windowProblems.length === 0;
  record(
    "targets",
    targetsOk,
    `${report.checked.length} controls, ${report.violations.length} violation(s)${report.windowProblems.length > 0 ? `, ${report.windowProblems.length} window problem(s)` : ""} (≥ ${minDip}×${minDip} DIP at ${report.dpi} dpi)`
  );
  record("exit button", report.exit !== null, report.exit === null ? "not found" : `"${report.exit.name}" (${report.exit.locale})`);

  // The UI Automation pass runs the app's automation peers: it must still be up with a clean trace.
  const after = readTrace(readText(tracePath));
  const alive = !exited(app);
  const afterOk = alive && after.failures.length === 0;
  record("after UIA", afterOk, !alive ? `the app exited (exit code ${describeExitCode(app.child.exitCode, app.child.signalCode)})` : after.failures.length > 0 ? "trace failure line(s)" : "still alive, trace clean");
  await stop(app);

  const failures: string[] = [];
  if (report.windowProblems.length > 0) failures.push(report.windowProblems.join("; "));
  if (report.violations.length > 0) failures.push(`${report.violations.length} control(s) without a name or smaller than ${minDip}×${minDip} DIP`);
  if (report.exit === null) failures.push("no EXIT button (an element named like home.crisisButton)");
  if (!alive) failures.push(`the app exited during the UI Automation pass:\n--- trace ---\n${traceText()}\n--- app log (tail) ---\n${tail(app.logPath)}`);
  else if (after.failures.length > 0) failures.push(`the app reported a failure during the UI Automation pass:\n${traceText()}`);
  if (failures.length > 0) throw new CheckError(failures.join("\n"));
}

async function main(): Promise<void> {
  let args;
  try {
    ({ values: args } = parseArgs({
      options: {
        "no-build": { type: "boolean", default: false },
        rid: { type: "string" },
        exe: { type: "string" },
        keep: { type: "boolean", default: false },
        help: { type: "boolean", default: false }
      }
    }));
  } catch (error) {
    console.error(`${(error as Error).message}\n${USAGE}`);
    process.exitCode = 2;
    return;
  }
  if (args.help) {
    console.log(USAGE);
    return;
  }
  if (process.platform !== "win32") {
    log(`skipped: the WinUI app runs on Windows only (this is ${process.platform})`);
    return;
  }
  const runtime = args.rid === undefined ? hostRuntime(process.arch, process.env) : runtimeFor(args.rid);
  if (runtime === null) {
    console.error(`[verify:winui] FAILED: ${args.rid === undefined ? `no WinUI runtime for the host architecture ${process.arch}` : `--rid ${args.rid}: use win-arm64 or win-x64`}`);
    process.exitCode = 2;
    return;
  }
  process.once("SIGINT", () => {
    for (const proc of running) proc.child.kill();
    console.error("[verify:winui] interrupted: stopped the app and the servers");
    process.exit(130);
  });

  const options: Options = { build: !args["no-build"], runtime, exe: args.exe === undefined ? null : resolve(args.exe), keep: args.keep };
  const dirRef: { dir: string | null } = { dir: null };
  let failure: string | null = null;
  try {
    await verify(options, dirRef);
  } catch (error) {
    failure = error instanceof Error ? error.message : String(error);
  } finally {
    // Process logs explain a failure up to the launch; after that the checks print what they found.
    const showLogs = failure !== null && results.get("launch")?.ok !== true;
    for (const proc of [...running].reverse()) {
      if (showLogs) console.error(`--- ${proc.name} log (tail) ---\n${tail(proc.logPath)}`);
      await stop(proc);
    }
    if (dirRef.dir !== null) {
      if (options.keep) {
        log(`kept ${dirRef.dir}`);
      } else {
        try {
          rmSync(dirRef.dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
        } catch (error) {
          log(`(could not remove ${dirRef.dir}: ${(error as Error).message})`);
        }
      }
    }
  }
  if (failure !== null) console.error(`[verify:winui] FAILED: ${failure}`);
  printSummary(failure);
  if (failure !== null) process.exitCode = 1;
}

function isMainModule(): boolean {
  if (typeof import.meta.main === "boolean") return import.meta.main;
  // Node < 24.2 has no import.meta.main.
  if (process.argv[1] === undefined) return false;
  const canonical = (path: string) => {
    try {
      return realpathSync(path).toLowerCase();
    } catch {
      return resolve(path).toLowerCase();
    }
  };
  return canonical(process.argv[1]) === canonical(fileURLToPath(import.meta.url));
}

if (isMainModule()) {
  main().catch((error: unknown) => {
    console.error(`[verify:winui] FAILED: ${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 1;
  });
}
