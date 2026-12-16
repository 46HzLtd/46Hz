// Launch check of the server manager Hz46.Mgr.exe (private spec: server-manager-spec.md, M6).
//
//   node scripts/verify_mgr.ts [--no-build] [--rid win-arm64|win-x64] [--exe <path>] [--keep]
//
// Windows only: anywhere else it prints a skip message and exits 0.
//   1. Builds hz-server + hz-indexer (debug) and the Debug manager for the host runtime (win-arm64 on Arm64, win-x64 on
//      x64; --rid overrides it, --no-build skips both builds, --exe uses that build of Hz46.Mgr.exe instead of
//      building and looking one up under apps/native/mgr/bin).
//   2. A throwaway installation in a temp directory: hz-server.env (development, embedded database, random secrets
//      made here and never printed, a log folder) with hz-server running on exactly those variables, and indexer.toml
//      + servers.toml with a fresh signing key and hz-indexer running on them.
//   3. Launches the manager with --tools-dir (the debug build folder), --env-file, --indexer-config and --preferences
//      (a throwaway preferences file, never the operator's own) and __COMPAT_LAYER=RunAsInvoker, so it runs without the
//      administrator rights its manifest asks for: no UAC prompt, and this unelevated script's UI Automation can read
//      it. It must stay alive >= 10 s.
//   4. UI Automation from a child powershell.exe (killed after a hard timeout) on the maximized manager window: it
//      selects every page of the left navigation (order from Views/ShellPage.xaml, names from
//      Strings/<language>/Resources.resw), waits until the page shows what proves the manager talked to the programs (the
//      Overview the server's address, the Indexer page the indexer's key ID), then records the page at the top and,
//      scrolled, at the bottom. On every page each on-screen, enabled Button, RadioButton, CheckBox, ComboBox, Edit,
//      Hyperlink and navigation item needs a name and at least 44 x 44 device-independent pixels (the KWCAG 2.2 target
//      of AGENTS.md section 3), and no page may show one of the manager's "could not be asked / read / checked"
//      notices. It never presses a button, so the check changes nothing.
//   5. The manager must still be alive afterwards.
// The manager and the servers are always stopped (also on failure or Ctrl+C); exit code != 0 on any failure. The
// process helpers duplicate verify_winui.ts on purpose (that script's are not exported): keep them in step.
// Pure helpers are exported for scripts/verify_mgr.test.ts. Zero dependencies (Node >= 24 runs this file directly).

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
import {
  buildErrors,
  clippedByViewport,
  describeControl,
  describeExitCode,
  hostRuntime,
  meetsMinimum,
  parseTasklist,
  physicalPerUiaUnit,
  runtimeFor,
  SCROLL_BAR_PARTS,
  TARGET_TYPES,
  type MeasuredControl,
  type Runtime,
  type TargetViolation,
  type UiaElement,
  type UiaSnapshot
} from "./verify_winui.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const EXE = process.platform === "win32" ? ".exe" : "";
export const MANAGER_DIR = "apps/native/mgr";
export const MANAGER_PROJECT = `${MANAGER_DIR}/Hz46.Mgr.csproj`;
export const MANAGER_EXE = "Hz46.Mgr.exe";
const SHELL_XAML = `${MANAGER_DIR}/Views/ShellPage.xaml`;
const RESW = `${MANAGER_DIR}/Strings/<language>/Resources.resw`;
const SERVER_ID = "mgr-check-1";
export const KEY_ID = "mgr-check-key";
/** The minimum target size in device-independent pixels (accessibility.touchTargetMin of shared/tokens). */
const DEFAULT_MIN_DIP = 44;
/** How long the manager must stay up after launch. */
const ALIVE_MS = 10_000;
/** How long the UI Automation pass waits for the manager's window. */
const WINDOW_WAIT_MS = 20_000;
/** How long a page may take to show what it must (its commands run hz-server or hz-indexer). */
const PAGE_WAIT_MS = 30_000;
/** Settle time after a page showed what it must, so its last command can finish. */
const SETTLE_MS = 1_500;
/** Hard limit for the whole UI Automation pass (powershell.exe is killed after it). */
const UIA_TIMEOUT_MS = 300_000;
const USAGE = "usage: node scripts/verify_mgr.ts [--no-build] [--rid win-arm64|win-x64] [--exe <path to Hz46.Mgr.exe>] [--keep]";

/** The manager's own "could not" notices: a page showing one did not get its document from hz-server or hz-indexer. */
export const FAILURE_TITLE_KEYS: readonly string[] = [
  "ServerMissingTitle",
  "ServerStatusFailedTitle",
  "IndexerStatusFailedTitle",
  "IndexerCheckFailedTitle",
  "ConfigCheckFailedTitle",
  "DescribeFailedTitle",
  "ShowFailedTitle",
  "HistoryFailedTitle",
  "SealStatusFailedTitle"
];

class CheckError extends Error {}

function log(message: string): void {
  console.log(`[verify:mgr] ${message}`);
}

// ---------------------------------------------------------------------------------------------------------------
// Pure helpers
// ---------------------------------------------------------------------------------------------------------------

/** The `dotnet` arguments that build the Debug manager for a runtime. */
export function managerBuildArgs(runtime: Runtime): string[] {
  return ["build", MANAGER_PROJECT, "-c", "Debug", "-r", runtime.rid, `-p:Platform=${runtime.platform}`, "-nologo", "-v", "q"];
}

/**
 * The newest Debug build of the manager for `rid` among `files` (paths relative to the project's bin folder), wherever
 * the SDK put the platform and target-framework folders. Publish output does not count.
 */
export function pickManagerExe(files: readonly { path: string; mtimeMs: number }[], rid: string): string | null {
  let best: { path: string; mtimeMs: number } | null = null;
  for (const file of files) {
    const segments = file.path.split(/[\\/]+/).map((segment) => segment.toLowerCase());
    if (segments.at(-1) !== MANAGER_EXE.toLowerCase()) continue;
    if (!segments.includes(rid.toLowerCase()) || !segments.includes("debug") || segments.includes("publish")) continue;
    if (best === null || file.mtimeMs > best.mtimeMs) best = file;
  }
  return best?.path ?? null;
}

function unescapeXml(text: string): string {
  return text
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&quot;", '"')
    .replaceAll("&apos;", "'")
    .replaceAll("&amp;", "&");
}

/** The `<data name>` entries of a .resw file and their values. */
export function reswStrings(resw: string): Map<string, string> {
  const entries = new Map<string, string>();
  for (const match of resw.matchAll(/<data\s+name="([^"]+)"[^>]*>\s*<value>([\s\S]*?)<\/value>/g)) {
    entries.set(unescapeXml(match[1]!), unescapeXml(match[2]!));
  }
  return entries;
}

/** The x:Uid of every navigation item of ShellPage.xaml, in order (menu items, then footer items). */
export function navigationUids(shellXaml: string): string[] {
  const uids: string[] = [];
  for (const match of shellXaml.matchAll(/<NavigationViewItem\b[^>]*\bx:Uid="([^"]+)"/g)) uids.push(match[1]!);
  return uids;
}

export interface PageSpec {
  /** The navigation item's x:Uid (NavOverview, NavIndexer, ...). */
  uid: string;
  /** Its text, which is its UI Automation name. */
  name: string;
  /** Texts the page must show once it read its documents. */
  expect: string[];
}

/** The pages to visit: every navigation item with its localized name, and what each must show. */
export function pageSpecs(shellXaml: string, resw: ReadonlyMap<string, string>, expectations: Readonly<Record<string, readonly string[]>>): PageSpec[] {
  return navigationUids(shellXaml).map((uid) => {
    const name = resw.get(`${uid}.Content`);
    if (name === undefined || name.trim() === "") throw new Error(`${uid}.Content is missing in ${RESW}`);
    return { uid, name, expect: [...(expectations[uid] ?? [])] };
  });
}

/** The failure notices' titles; a title with a placeholder is matched by the text before it. */
export function failureTexts(resw: ReadonlyMap<string, string>): string[] {
  return FAILURE_TITLE_KEYS.map((key) => {
    const value = resw.get(key);
    if (value === undefined) throw new Error(`${key} is missing in ${RESW}`);
    const placeholder = value.indexOf("{");
    return (placeholder >= 0 ? value.slice(0, placeholder) : value).trim();
  }).filter((text) => text.length > 0);
}

/** An env file's text: one `NAME=value` line per variable (values are written as they are; none has a line break). */
export function envFileText(variables: Readonly<Record<string, string>>): string {
  const lines = ["# Throwaway environment of scripts/verify_mgr.ts (development mode; deleted after the check)."];
  for (const [name, value] of Object.entries(variables)) {
    if (/[\r\n]/.test(value)) throw new Error(`${name} has a line break`);
    lines.push(`${name}=${value}`);
  }
  return `${lines.join("\n")}\n`;
}

/** The manager's command line for a check. */
export function managerArgs(paths: { toolsDir: string; envFile: string; indexerConfig: string; preferences: string }): string[] {
  return [
    "--tools-dir",
    paths.toolsDir,
    "--env-file",
    paths.envFile,
    "--indexer-config",
    paths.indexerConfig,
    "--preferences",
    paths.preferences
  ];
}

export type WindowInfo = Omit<UiaSnapshot, "elements">;

/** One page as the collector recorded it. */
export interface PageCapture {
  uid: string;
  name: string;
  found: boolean;
  selected: boolean;
  /** Expected texts the page did not show in time. */
  missing: string[];
  /** The page at its top. */
  top: UiaElement[];
  /** The page scrolled to its bottom; null when it does not scroll. */
  bottom: UiaElement[] | null;
}

export interface MgrSnapshot extends WindowInfo {
  pages: PageCapture[];
}

function onScreen(element: UiaElement): element is UiaElement & { rect: number[] } {
  return !element.offscreen && element.rect !== null && element.rect.length === 4 && element.rect[2] > 0 && element.rect[3] > 0;
}

/** Scrolling viewports and the window's content area, which clip what UI Automation reports for XAML inside them. */
function isViewport(element: UiaElement): boolean {
  if (!onScreen(element)) return false;
  if (element.className === "Microsoft.UI.Content.DesktopChildSiteBridge") return true;
  return element.frameworkId === "XAML" && (element.scrollable || element.className === "ScrollViewer" || element.className === "ScrollView");
}

/** A part of a platform scroll bar (shown only while a mouse rests on it; not a touch target of the app). */
function isScrollBarPart(element: UiaElement): boolean {
  return element.frameworkId === "XAML" && element.type === "Button" && SCROLL_BAR_PARTS.includes(element.automationId ?? "");
}

/** A control that must be named and large enough: the WinUI check's types, plus the left navigation's items. */
export function isTarget(element: UiaElement): boolean {
  return TARGET_TYPES.includes(element.type) || (element.type === "ListItem" && element.className === "NavigationViewItem");
}

export interface ControlReport {
  checked: MeasuredControl[];
  violations: TargetViolation[];
  /** Controls that measured short only because a viewport clips them (not violations). */
  clipped: MeasuredControl[];
}

/** The name and target-size check of one recorded view (the same rules as scripts/verify_winui.ts). */
export function checkControls(
  elements: readonly UiaElement[],
  window: Pick<WindowInfo, "dpi" | "windowRect" | "uiaWindowRect">,
  minDip: number,
  extraViewports: readonly (readonly number[])[] = []
): ControlReport {
  const report: ControlReport = { checked: [], violations: [], clipped: [] };
  const dpi = window.dpi;
  if (!(dpi > 0)) return report;
  const usable = elements.filter((element): element is UiaElement => element !== null && typeof element === "object");
  const toPhysical = physicalPerUiaUnit(window);
  const viewports = [...usable.filter(isViewport).map((element) => element.rect as number[]), ...extraViewports];
  for (const element of usable) {
    if (!isTarget(element) || !element.enabled || !onScreen(element) || isScrollBarPart(element)) continue;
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
    if ((element.name ?? "").normalize("NFC").trim() === "") problems.push("no name");
    if ((narrow || short) && !clipped) problems.push(`smaller than ${minDip}×${minDip} DIP`);
    report.checked.push(measured);
    if (clipped) report.clipped.push(measured);
    if (problems.length > 0) report.violations.push({ ...measured, problems });
  }
  return report;
}

/** Problems with the window itself. */
export function windowProblems(window: WindowInfo): string[] {
  const problems: string[] = [];
  if (window.responding === false) problems.push("the main window is not responding (hung)");
  if (!window.visible) problems.push("the main window is not visible");
  if (window.minimized) problems.push("the main window is minimized");
  if (!window.dpiAware) problems.push("the UI Automation pass could not switch to physical pixels (SetThreadDpiAwarenessContext failed)");
  if (!(window.dpi > 0)) problems.push("GetDpiForWindow returned no DPI for the main window");
  return problems;
}

export interface PageReport extends ControlReport {
  uid: string;
  name: string;
  /** Problems that are not about one control (not found, nothing shown, a failure notice). */
  problems: string[];
}

/** Checks every recorded page: reachable, showing what it must, no failure notice, named and large enough controls. */
export function checkPages(snapshot: MgrSnapshot, minDip: number, failures: readonly string[]): PageReport[] {
  const pages = Array.isArray(snapshot.pages) ? snapshot.pages : [];
  return pages.map((page) => {
    const report: PageReport = { uid: page.uid, name: page.name, problems: [], checked: [], violations: [], clipped: [] };
    if (!page.found) {
      report.problems.push("not found in the left navigation");
      return report;
    }
    if (!page.selected) report.problems.push("could not be selected");
    for (const text of page.missing ?? []) report.problems.push(`did not show "${text}" within ${PAGE_WAIT_MS / 1000} s`);
    const views = [page.top ?? [], ...(page.bottom === null || page.bottom === undefined ? [] : [page.bottom])];
    // Once a ScrollViewer has scrolled, UI Automation reports its rectangle with the content (it moves up the screen),
    // not where its viewport stays: the scrolled view is also measured against the scrollers' places before scrolling.
    const unscrolled = (page.top ?? []).filter((element): element is UiaElement => element !== null && typeof element === "object" && isViewport(element)).map((element) => element.rect as number[]);
    const shown = new Set<string>();
    for (const [index, view] of views.entries()) {
      for (const element of view) {
        const name = element?.name ?? "";
        for (const failure of failures) {
          if (name.includes(failure) && !shown.has(failure)) {
            shown.add(failure);
            report.problems.push(`shows the notice "${failure}"`);
          }
        }
      }
      const controls = checkControls(view, snapshot, minDip, index === 0 ? [] : unscrolled);
      report.checked.push(...controls.checked);
      report.clipped.push(...controls.clipped);
      for (const violation of controls.violations) {
        const seen = report.violations.some((v) => describeControl(v) === describeControl(violation));
        if (!seen) report.violations.push(violation);
      }
    }
    if (report.checked.length === 0) report.problems.push("no on-screen, enabled control to check");
    return report;
  });
}

/** The lines this script prints for the page reports. */
export function formatPageReports(reports: readonly PageReport[], window: WindowInfo, minDip: number): string[] {
  const lines = [`UI Automation at ${window.dpi} dpi, minimum ${minDip}×${minDip} DIP:`];
  for (const problem of windowProblems(window)) lines.push(`  window: ${problem}`);
  for (const report of reports) {
    const ok = report.problems.length === 0 && report.violations.length === 0;
    lines.push(`  ${report.name}: ${ok ? "ok" : "FAILED"} (${report.checked.length} controls checked)`);
    for (const problem of report.problems) lines.push(`    ${problem}`);
    for (const violation of report.violations) lines.push(`    ${describeControl(violation)}: ${violation.problems.join(", ")}`);
    for (const control of report.clipped) lines.push(`    partly scrolled out of view, size not judged: ${describeControl(control)}`);
  }
  return lines;
}

/** Quotes a value for a PowerShell single-quoted string (which also ends at the typographic single quotes). */
export function powerShellQuote(value: string): string {
  return `'${value.replace(/['\u2018\u2019\u201A\u201B]/g, "$&$&")}'`;
}

/**
 * Windows PowerShell 5.1 that maximizes the manager window of process `pid`, visits `pages` through UI Automation and
 * writes a MgrSnapshot (or { "error": message }) to `outFile` as UTF-8 JSON. The thread is made per-monitor DPI aware
 * first, so rectangles are physical pixels.
 */
export function mgrUiaScript(pid: number, outFile: string, pages: readonly PageSpec[], waits: { windowMs: number; pageMs: number; settleMs: number }): string {
  const pagesJson = JSON.stringify(pages.map((page) => ({ uid: page.uid, name: page.name, expect: page.expect })));
  // The quoted values go in last, so nothing in them can be taken for a placeholder.
  return MGR_UIA_SCRIPT.replace("__PID__", () => String(Math.trunc(pid)))
    .replace("__WAIT__", () => String(Math.trunc(waits.windowMs)))
    .replace("__PAGE_WAIT__", () => String(Math.trunc(waits.pageMs)))
    .replace("__SETTLE__", () => String(Math.trunc(waits.settleMs)))
    .replace("__PAGES__", () => powerShellQuote(pagesJson))
    .replace("__OUT__", () => powerShellQuote(outFile));
}

const MGR_UIA_SCRIPT = String.raw`$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$outFile = __OUT__
$utf8 = New-Object System.Text.UTF8Encoding($false)
try {
  $pages = ConvertFrom-Json __PAGES__
  $pageWaitMs = __PAGE_WAIT__
  $settleMs = __SETTLE__
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
namespace HzMgrUia {
  public static class Native {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    public delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsHungAppWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr hwnd, StringBuilder lpClassName, int nMaxCount);

    public static IntPtr FindMainWindow(int pid) {
      IntPtr found = IntPtr.Zero;
      uint target = (uint)pid;
      EnumWindowsProc callback = delegate(IntPtr hwnd, IntPtr lParam) {
        uint winPid = 0;
        GetWindowThreadProcessId(hwnd, out winPid);
        if (winPid != target || !IsWindowVisible(hwnd)) return true;
        StringBuilder cls = new StringBuilder(256);
        int len = GetClassName(hwnd, cls, cls.Capacity);
        if (len > 0 && cls.ToString(0, len) == "WinUIDesktopWin32WindowClass") {
          found = hwnd;
          return false;
        }
        return true;
      };
      EnumWindows(callback, IntPtr.Zero);
      GC.KeepAlive(callback);
      return found;
    }
  }
}
'@
  # DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 before any window or UI Automation call: physical pixels.
  $dpiAware = [HzMgrUia.Native]::SetThreadDpiAwarenessContext([IntPtr](-4)) -ne [IntPtr]::Zero
  $appPid = __PID__
  $deadline = [DateTime]::UtcNow.AddMilliseconds(__WAIT__)
  $hwnd = [IntPtr]::Zero
  while ($true) {
    if ([System.Diagnostics.Process]::GetProcessById($appPid).HasExited) {
      throw "the manager (pid $appPid) exited before its window appeared"
    }
    $hwnd = [HzMgrUia.Native]::FindMainWindow($appPid)
    if ($hwnd -ne [IntPtr]::Zero) { break }
    if ([DateTime]::UtcNow -ge $deadline) { throw "the manager (pid $appPid) shows no window" }
    Start-Sleep -Milliseconds 250
  }
  # SW_MAXIMIZE: every page shows as much as it can.
  $null = [HzMgrUia.Native]::ShowWindow($hwnd, 3)
  Start-Sleep -Milliseconds 800
  Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
  $AE = [System.Windows.Automation.AutomationElement]
  $Scope = [System.Windows.Automation.TreeScope]
  $window = $AE::FromHandle($hwnd)

  function ConvertTo-HzRect($r) { if ($r.IsEmpty) { return $null }; return @([Math]::Round($r.X, 2), [Math]::Round($r.Y, 2), [Math]::Round($r.Width, 2), [Math]::Round($r.Height, 2)) }

  function Get-HzElements {
    $request = New-Object System.Windows.Automation.CacheRequest
    $request.AutomationElementMode = [System.Windows.Automation.AutomationElementMode]::None
    foreach ($property in @($AE::NameProperty, $AE::ControlTypeProperty, $AE::BoundingRectangleProperty, $AE::IsEnabledProperty, $AE::IsOffscreenProperty, $AE::AutomationIdProperty, $AE::ClassNameProperty, $AE::FrameworkIdProperty, $AE::IsScrollPatternAvailableProperty)) { $request.Add($property) }
    $request.Push()
    try { $found = $window.FindAll($Scope::Descendants, [System.Windows.Automation.Condition]::TrueCondition) } finally { $request.Pop() }
    $list = New-Object System.Collections.Generic.List[object]
    foreach ($element in $found) {
      $cached = $element.Cached
      $type = ''
      if ($cached.ControlType) { $type = $cached.ControlType.ProgrammaticName -replace '^ControlType\.', '' }
      $list.Add([ordered]@{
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
    return ,$list.ToArray()
  }

  function Get-HzNames {
    $request = New-Object System.Windows.Automation.CacheRequest
    $request.AutomationElementMode = [System.Windows.Automation.AutomationElementMode]::None
    $request.Add($AE::NameProperty)
    $request.Push()
    try { $found = $window.FindAll($Scope::Descendants, [System.Windows.Automation.Condition]::TrueCondition) } finally { $request.Pop() }
    $names = New-Object System.Collections.Generic.List[string]
    foreach ($element in $found) {
      $name = [string]$element.Cached.Name
      if ($name.Length -gt 0) { $names.Add($name) }
    }
    return ,$names.ToArray()
  }

  function Find-HzNavItem([string]$name) {
    $isItem = New-Object System.Windows.Automation.PropertyCondition($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::ListItem)
    $isNamed = New-Object System.Windows.Automation.PropertyCondition($AE::NameProperty, $name)
    $both = New-Object System.Windows.Automation.AndCondition($isItem, $isNamed)
    return $window.FindFirst($Scope::Descendants, $both)
  }

  function Select-HzItem($item) {
    try { $item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select(); return $true } catch { }
    try { $item.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke(); return $true } catch { }
    return $false
  }

  # The largest vertically scrollable viewer: the page's own (the navigation pane and the text boxes are smaller).
  function Find-HzPageScroller {
    $scrolls = New-Object System.Windows.Automation.PropertyCondition($AE::IsScrollPatternAvailableProperty, $true)
    $best = $null
    $bestArea = 0
    foreach ($candidate in $window.FindAll($Scope::Descendants, $scrolls)) {
      try {
        $pattern = $candidate.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        if (-not $pattern.Current.VerticallyScrollable) { continue }
        $r = $candidate.Current.BoundingRectangle
        $area = $r.Width * $r.Height
        if ($area -gt $bestArea) { $best = $pattern; $bestArea = $area }
      } catch { }
    }
    return $best
  }

  $results = New-Object System.Collections.Generic.List[object]
  foreach ($page in $pages) {
    $expect = @($page.expect | ForEach-Object { [string]$_ })
    $item = Find-HzNavItem ([string]$page.name)
    if ($null -eq $item) {
      $results.Add([ordered]@{ uid = [string]$page.uid; name = [string]$page.name; found = $false; selected = $false; missing = $expect; top = @(); bottom = $null })
      continue
    }
    $selected = Select-HzItem $item
    $missing = New-Object System.Collections.Generic.List[string]
    $until = [DateTime]::UtcNow.AddMilliseconds($pageWaitMs)
    do {
      Start-Sleep -Milliseconds 500
      $names = Get-HzNames
      $missing.Clear()
      foreach ($text in $expect) {
        $hit = $false
        foreach ($name in $names) { if ($name.Contains($text)) { $hit = $true; break } }
        if (-not $hit) { $missing.Add($text) }
      }
    } while ($missing.Count -gt 0 -and [DateTime]::UtcNow -lt $until)
    Start-Sleep -Milliseconds $settleMs
    $top = Get-HzElements
    $bottom = $null
    $scroller = Find-HzPageScroller
    if ($null -ne $scroller) {
      try {
        $scroller.SetScrollPercent([System.Windows.Automation.ScrollPattern]::NoScroll, 100)
        Start-Sleep -Milliseconds 600
        $bottom = Get-HzElements
        $scroller.SetScrollPercent([System.Windows.Automation.ScrollPattern]::NoScroll, 0)
      } catch { }
    }
    $results.Add([ordered]@{ uid = [string]$page.uid; name = [string]$page.name; found = $true; selected = $selected; missing = $missing.ToArray(); top = $top; bottom = $bottom })
  }

  $rect = New-Object HzMgrUia.Native+RECT
  $null = [HzMgrUia.Native]::GetWindowRect($hwnd, [ref]$rect)
  $result = [ordered]@{
    dpi = [int][HzMgrUia.Native]::GetDpiForWindow($hwnd)
    dpiAware = $dpiAware
    visible = [HzMgrUia.Native]::IsWindowVisible($hwnd)
    minimized = [HzMgrUia.Native]::IsIconic($hwnd)
    responding = -not [HzMgrUia.Native]::IsHungAppWindow($hwnd)
    windowRect = @($rect.Left, $rect.Top, ($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top))
    uiaWindowRect = ConvertTo-HzRect $window.Current.BoundingRectangle
    uiCulture = [System.Globalization.CultureInfo]::CurrentUICulture.Name
    pages = $results.ToArray()
  }
  [System.IO.File]::WriteAllText($outFile, (ConvertTo-Json -InputObject $result -Depth 8 -Compress), $utf8)
} catch {
  [System.IO.File]::WriteAllText($outFile, (ConvertTo-Json -InputObject @{ error = [string]$_.Exception.Message } -Compress), $utf8)
  exit 2
}
`;

// ---------------------------------------------------------------------------------------------------------------
// Processes (the minimum of verify_winui.ts)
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
    if (["ADMIN_PASSCODE", "MODERATOR_PASSCODE", "DATABASE_URL", "RUST_LOG", "__COMPAT_LAYER"].includes(upper)) continue;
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

interface Installation {
  envFile: string;
  indexerConfig: string;
  serverPort: number;
  indexerPort: number;
}

/**
 * hz-server and hz-indexer on 127.0.0.1 in `dir`. The server runs on the same variables its env file holds, so the
 * manager's commands (which read the file) and the running server agree. The secrets are made here and never printed.
 */
async function startInstallation(dir: string, serverBin: string, indexerBin: string): Promise<Installation> {
  const [serverPort, indexerPort] = [await freePort(), await freePort()];

  // hz-server
  const serverDir = join(dir, "server");
  mkdirSync(join(serverDir, "data"), { recursive: true });
  mkdirSync(join(serverDir, "logs"), { recursive: true });
  const variables: Record<string, string> = {
    HZ_ENV: "development",
    HZ_BIND: `127.0.0.1:${serverPort}`,
    HZ_SERVER_ID: SERVER_ID,
    HZ_DB_ENGINE: "embedded",
    HZ_DATABASE_PATH: join(serverDir, "data", "46hz.db"),
    HZ_SETTINGS_PATH: join(REPO_ROOT, "settings.toml"),
    HZ_SETTINGS_OVERRIDE_PATH: join(serverDir, "data", ".settings.override.json"),
    HZ_LOG_DIR: join(serverDir, "logs"),
    HZ_SESSION_SECRET: secret(48),
    HZ_MIGRATION_CODE_PEPPER: secret(32),
    HZ_SETTINGS_ENCRYPTION_KEY: secret(32),
    HZ_MCP_TOKEN: randomBytes(32).toString("base64url"),
    HZ_MCP_ALLOW_LOOPBACK: "false"
  };
  const envFile = join(serverDir, "hz-server.env");
  writeFileSync(envFile, envFileText(variables), "utf8");
  const server = start("hz-server", serverBin, ["serve"], serverDir, { ...cleanEnvironment(), ...variables, RUST_LOG: "warn" });
  await waitFor("hz-server health", server, async () => {
    const res = await fetch(`http://127.0.0.1:${serverPort}/api/v1/health`, { signal: AbortSignal.timeout(1000) });
    return res.status === 200 && ((await res.json()) as { status?: string }).status === "ok";
  });
  log(`hz-server ${SERVER_ID} on http://127.0.0.1:${serverPort}`);

  // hz-indexer with a fresh signing key (its public half is printed by keygen and is not a secret)
  const indexerDir = join(dir, "indexer");
  mkdirSync(indexerDir, { recursive: true });
  const keyPath = join(indexerDir, "indexer.pk8");
  const keygen = spawnSync(indexerBin, ["keygen", keyPath], { cwd: indexerDir, encoding: "utf8", windowsHide: true, env: cleanEnvironment() });
  const publicKey = (keygen.stdout ?? "").trim();
  if (keygen.status !== 0 || !/^[A-Za-z0-9_-]{43}$/.test(publicKey)) throw new CheckError(`hz-indexer keygen failed:\n${keygen.stderr}`);
  const toml = (path: string) => path.replaceAll("\\", "/");
  writeFileSync(
    join(indexerDir, "servers.toml"),
    [
      "[[server]]",
      `id = "${SERVER_ID}"`,
      `url = "http://127.0.0.1:${serverPort}"`,
      'region = "KR"',
      "[server.name]",
      'ko_KR = "관리 앱 검사"',
      'en_US = "Manager check"',
      ""
    ].join("\n"),
    "utf8"
  );
  const indexerConfig = join(indexerDir, "indexer.toml");
  writeFileSync(
    indexerConfig,
    [
      `bind = "127.0.0.1:${indexerPort}"`,
      `servers_file = "${toml(join(indexerDir, "servers.toml"))}"`,
      `signing_key_file = "${toml(keyPath)}"`,
      `key_id = "${KEY_ID}"`,
      `log_dir = "${toml(join(indexerDir, "logs"))}"`,
      "probe_interval_seconds = 2",
      "probe_timeout_ms = 1500",
      ""
    ].join("\n"),
    "utf8"
  );
  const indexer = start("hz-indexer", indexerBin, ["--config", indexerConfig, "serve"], indexerDir, { ...cleanEnvironment(), HZ_INDEXER_LOG: "warn" });
  await waitFor("hz-indexer health", indexer, async () => {
    const res = await fetch(`http://127.0.0.1:${indexerPort}/api/v1/health`, { signal: AbortSignal.timeout(1000) });
    return res.status === 200 && ((await res.json()) as { status?: string }).status === "ok";
  });
  log(`hz-indexer on http://127.0.0.1:${indexerPort} (signed, key id ${KEY_ID})`);
  return { envFile, indexerConfig, serverPort, indexerPort };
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
  try {
    const tokens = readJson(join(REPO_ROOT, "shared/tokens/design-tokens.json")) as { accessibility?: { touchTargetMin?: { $value?: unknown } } };
    const value = tokens.accessibility?.touchTargetMin?.$value;
    return typeof value === "number" && value > 0 ? value : DEFAULT_MIN_DIP;
  } catch {
    return DEFAULT_MIN_DIP;
  }
}

function findManagerExe(rid: string): string | null {
  const bin = join(REPO_ROOT, MANAGER_DIR, "bin");
  if (!existsSync(bin)) return null;
  const files = globSync(`**/${MANAGER_EXE}`, { cwd: bin }).map((path) => ({ path, mtimeMs: statSync(join(bin, path)).mtimeMs }));
  const picked = pickManagerExe(files, rid);
  return picked === null ? null : join(bin, picked);
}

async function collectSnapshot(pid: number, dir: string, pages: readonly PageSpec[]): Promise<MgrSnapshot> {
  const outFile = join(dir, "uia.json");
  rmSync(outFile, { force: true });
  const script = mgrUiaScript(pid, outFile, pages, { windowMs: WINDOW_WAIT_MS, pageMs: PAGE_WAIT_MS, settleMs: SETTLE_MS });
  const result = await runPowerShell(script, UIA_TIMEOUT_MS);
  if (result.timedOut) throw new CheckError(`UI Automation did not finish within ${UIA_TIMEOUT_MS / 1000} s (is the manager hung?)`);
  let parsed: unknown;
  try {
    parsed = readJson(outFile);
  } catch {
    throw new CheckError(`UI Automation wrote no result (powershell.exe exit ${describeExitCode(result.code)}):\n${result.output.trim() || "(no output)"}`);
  }
  const error = (parsed as { error?: unknown }).error;
  if (typeof error === "string") throw new CheckError(`UI Automation failed: ${error}`);
  return parsed as MgrSnapshot;
}

type Step = "build" | "installation" | "launch" | "pages" | "after UIA";
const STEPS: readonly Step[] = ["build", "installation", "launch", "pages", "after UIA"];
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
  const shellXaml = readFileSync(join(REPO_ROOT, SHELL_XAML), "utf8");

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
  const toolsDir = join(target, "debug");
  const serverBin = join(toolsDir, `hz-server${EXE}`);
  const indexerBin = join(toolsDir, `hz-indexer${EXE}`);
  for (const bin of [serverBin, indexerBin]) {
    if (!existsSync(bin)) {
      record("build", false, `missing ${shown(bin)}`);
      throw new CheckError(`missing ${bin}`);
    }
  }
  let exe = options.exe;
  if (exe === null) {
    if (options.build) {
      const argv = managerBuildArgs(options.runtime);
      log(`dotnet ${argv.join(" ")}`);
      const built = run("dotnet", argv);
      if (built.code !== 0) {
        record("build", false, `dotnet build (${options.runtime.rid}) failed`);
        throw new CheckError(`manager build failed:\n${buildErrors(built.output)}`);
      }
    }
    exe = findManagerExe(options.runtime.rid);
    if (exe === null) {
      record("build", false, `no Debug ${options.runtime.rid} ${MANAGER_EXE}`);
      throw new CheckError(`no Debug ${options.runtime.rid} build of ${MANAGER_EXE} under ${MANAGER_DIR}/bin${options.build ? "" : " (build it, or drop --no-build)"}`);
    }
  } else if (!existsSync(exe)) {
    record("build", false, `--exe ${exe} does not exist`);
    throw new CheckError(`--exe ${exe} does not exist`);
  }
  record("build", true, `${options.exe === null ? `${options.runtime.rid} Debug, ` : ""}${shown(exe)}`);

  // 2. The throwaway installation
  const dir = mkdtempSync(join(tmpdir(), "46hz-mgr-"));
  dirRef.dir = dir;
  log(`temp dir ${dir}`);
  let installation: Installation;
  try {
    installation = await startInstallation(dir, serverBin, indexerBin);
  } catch (error) {
    record("installation", false, "did not start");
    throw error;
  }
  record("installation", true, `hz-server 127.0.0.1:${installation.serverPort}, hz-indexer 127.0.0.1:${installation.indexerPort}`);

  for (const language of ["ko-KR", "en-US"]) {
    const resw = reswStrings(readFileSync(join(REPO_ROOT, RESW.replace("<language>", language)), "utf8"));
    const failures = failureTexts(resw);
    // 3. Launch: alive for 10 s
    const image = basename(exe);
    const others = parseTasklist(run("tasklist", ["/FI", `IMAGENAME eq ${image}`, "/FO", "CSV", "/NH"]).output, image);
    if (others.length > 0) {
      record("launch", false, `another ${image} is running`);
      throw new CheckError(`${image} is already running (pid ${others.join(", ")}): close it first, this check launches its own instance`);
    }
    const argv = managerArgs({ toolsDir, envFile: installation.envFile, indexerConfig: installation.indexerConfig, preferences: join(dir, "preferences.json") });
    argv.push("--lang", language);
    log(`launching ${language} ${shown(exe)} (as invoker, without elevation)`);
    // RunAsInvoker: the manifest's requireAdministrator would otherwise need a UAC prompt, and an elevated window cannot
    // be read by this script's UI Automation.
    const app = start("manager", exe, argv, dir, { ...cleanEnvironment(), __COMPAT_LAYER: "RunAsInvoker" }, true);
    const launchedAt = Date.now();
    while (Date.now() - launchedAt < ALIVE_MS && !exited(app)) await sleep(250);
    if (exited(app)) {
      const seconds = ((Date.now() - launchedAt) / 1000).toFixed(1);
      const elevation = app.spawnError !== null && /EACCES|740|elevation/i.test(app.spawnError.message)
        ? " (Windows asked for elevation: run this check from an elevated prompt)"
        : "";
      const how = app.spawnError ? `could not start: ${app.spawnError.message}${elevation}` : `exited after ${seconds} s (exit code ${describeExitCode(app.child.exitCode, app.child.signalCode)})`;
      record("launch", false, how);
      throw new CheckError(`the manager ${how}\n--- manager output ---\n${tail(app.logPath)}`);
    }
    record("launch", true, `alive ${ALIVE_MS / 1000} s`);

    // 4. Every page through UI Automation
    const pages = pageSpecs(shellXaml, resw, {
      NavOverview: [`127.0.0.1:${installation.serverPort}`],
      NavIndexer: [KEY_ID]
    });
    log(`visiting ${pages.length} pages through UI Automation: ${pages.map((page) => page.name).join(", ")}`);
    let snapshot: MgrSnapshot;
    try {
      snapshot = await collectSnapshot(app.child.pid ?? 0, dir, pages);
    } catch (error) {
      record("pages", false, error instanceof Error ? (error.message.split("\n")[0] ?? error.message) : String(error));
      throw error;
    }
    const reports = checkPages(snapshot, minDip, failures);
    const problems = windowProblems(snapshot);
    for (const line of formatPageReports(reports, snapshot, minDip)) log(line);
    const failedPages = reports.filter((report) => report.problems.length > 0 || report.violations.length > 0);
    const checked = reports.reduce((sum, report) => sum + report.checked.length, 0);
    record(
      "pages",
      failedPages.length === 0 && problems.length === 0 && reports.length === pages.length,
      `${reports.length} pages, ${checked} controls, ${failedPages.length} page(s) with problems${problems.length > 0 ? `, ${problems.length} window problem(s)` : ""}`
    );

    // 5. Still alive after the pass
    const alive = !exited(app);
    record("after UIA", alive, alive ? "still alive" : `the manager exited (exit code ${describeExitCode(app.child.exitCode, app.child.signalCode)})`);
    await stop(app);

    const messages: string[] = [];
    if (problems.length > 0) messages.push(problems.join("; "));
    if (reports.length !== pages.length) messages.push(`UI Automation recorded ${reports.length} of ${pages.length} pages`);
    for (const report of failedPages) {
      messages.push(`${report.name}: ${[...report.problems, ...report.violations.map((v) => `${describeControl(v)}: ${v.problems.join(", ")}`)].join("; ")}`);
    }
    if (!alive) messages.push(`the manager exited during the UI Automation pass:\n${tail(app.logPath)}`);
    if (messages.length > 0) throw new CheckError(messages.join("\n"));
  }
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
    log(`skipped: the server manager runs on Windows only (this is ${process.platform})`);
    return;
  }
  const runtime = args.rid === undefined ? hostRuntime(process.arch, process.env) : runtimeFor(args.rid);
  if (runtime === null) {
    console.error(`[verify:mgr] FAILED: ${args.rid === undefined ? `no runtime for the host architecture ${process.arch}` : `--rid ${args.rid}: use win-arm64 or win-x64`}`);
    process.exitCode = 2;
    return;
  }
  process.once("SIGINT", () => {
    for (const proc of running) proc.child.kill();
    console.error("[verify:mgr] interrupted: stopped the manager and the servers");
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
        log(`kept ${dirRef.dir} (it holds a throwaway env file with random secrets: delete it when done)`);
      } else {
        try {
          rmSync(dirRef.dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
        } catch (error) {
          log(`(could not remove ${dirRef.dir}: ${(error as Error).message})`);
        }
      }
    }
  }
  if (failure !== null) console.error(`[verify:mgr] FAILED: ${failure}`);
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
    console.error(`[verify:mgr] FAILED: ${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 1;
  });
}
