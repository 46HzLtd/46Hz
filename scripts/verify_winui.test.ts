// Unit tests for the WinUI launch check's pure helpers: node --test scripts/verify_winui.test.ts
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import {
  appBuildArgs,
  appLocale,
  buildErrors,
  checkAccessibility,
  clippedByViewport,
  describeExitCode,
  findExitButton,
  formatAccessibilityReport,
  hostRuntime,
  meetsMinimum,
  parseTasklist,
  physicalPerUiaUnit,
  pickAppExe,
  readTrace,
  runtimeFor,
  uiaScript,
  type Locale,
  type UiaElement,
  type UiaSnapshot
} from "./verify_winui.ts";

const EXIT_NAMES: Record<Locale, string> = {
  ko_KR: "EXIT: 지원 정보 열기",
  en_US: "Open EXIT: Support Resources",
  zh_CN: "开启 EXIT：援助信息"
};

function element(overrides: Partial<UiaElement>): UiaElement {
  return {
    type: "Button",
    name: "",
    automationId: "",
    className: "",
    frameworkId: "XAML",
    enabled: true,
    offscreen: false,
    scrollable: false,
    rect: [0, 0, 100, 100],
    ...overrides
  };
}

/** A 200 % (192 dpi) window shaped like a WinUI 3 window with a tall title bar (rectangles in physical pixels). */
function snapshot(elements: UiaElement[], overrides: Partial<UiaSnapshot> = {}): UiaSnapshot {
  return {
    dpi: 192,
    dpiAware: true,
    visible: true,
    minimized: false,
    responding: true,
    windowRect: [196, 196, 2880, 1474],
    uiaWindowRect: [196, 196, 2880, 1474],
    uiCulture: "ko-KR",
    elements,
    ...overrides
  };
}

const BRIDGE = element({ type: "Pane", className: "Microsoft.UI.Content.DesktopChildSiteBridge", frameworkId: "Win32", rect: [209, 197, 2854, 1460] });
const SCROLLER = element({ type: "Pane", className: "ScrollViewer", scrollable: true, rect: [851, 654, 2212, 437] });

describe("hostRuntime / runtimeFor / appBuildArgs", () => {
  it("builds win-arm64 on Arm64 and win-x64 on x64", () => {
    assert.deepEqual(hostRuntime("arm64", {}), { rid: "win-arm64", platform: "ARM64" });
    assert.deepEqual(hostRuntime("x64", { PROCESSOR_IDENTIFIER: "Intel64 Family 6 Model 154 Stepping 3, GenuineIntel" }), { rid: "win-x64", platform: "x64" });
    assert.equal(hostRuntime("ia32", {}), null);
  });

  it("builds the native Arm64 app from an emulated x64 Node on an Arm64 PC", () => {
    const arm = { rid: "win-arm64", platform: "ARM64" };
    assert.deepEqual(hostRuntime("x64", { PROCESSOR_IDENTIFIER: "ARMv8 (64-bit) Family 8 Model 2 Revision 201, Qualcomm Technologies Inc" }), arm);
    assert.deepEqual(hostRuntime("x64", { PROCESSOR_ARCHITEW6432: "ARM64" }), arm);
  });

  it("accepts only the runtimes the app builds for", () => {
    assert.deepEqual(runtimeFor("win-x64"), { rid: "win-x64", platform: "x64" });
    assert.equal(runtimeFor("win-x86"), null);
    assert.equal(runtimeFor("constructor"), null);
  });

  it("builds the Debug app for the runtime and its platform", () => {
    assert.deepEqual(appBuildArgs({ rid: "win-arm64", platform: "ARM64" }), [
      "build",
      "apps/native/winui/Hz46.WinUI.csproj",
      "-c",
      "Debug",
      "-r",
      "win-arm64",
      "-p:Platform=ARM64",
      "-nologo",
      "-v",
      "q"
    ]);
  });
});

describe("pickAppExe", () => {
  const files = [
    { path: "ARM64\\Debug\\net11.0-windows10.0.26100.0\\win-arm64\\Hz46.WinUI.exe", mtimeMs: 200 },
    { path: "Debug\\net11.0-windows10.0.26100.0\\win-arm64\\Hz46.WinUI.exe", mtimeMs: 100 },
    { path: "x64\\Debug\\net11.0-windows10.0.26100.0\\win-x64\\Hz46.WinUI.exe", mtimeMs: 300 },
    { path: "ARM64\\Release\\net11.0-windows10.0.26100.0\\win-arm64\\Hz46.WinUI.exe", mtimeMs: 400 },
    { path: "ARM64\\Debug\\net11.0-windows10.0.26100.0\\win-arm64\\publish\\Hz46.WinUI.exe", mtimeMs: 500 },
    { path: "ARM64/Debug/net11.0-windows10.0.26100.0/win-arm64/Hz46.WinUI.dll", mtimeMs: 600 }
  ];

  it("picks the newest Debug build for the runtime, whatever the folder layout", () => {
    assert.equal(pickAppExe(files, "win-arm64"), files[0].path);
    assert.equal(pickAppExe(files, "win-x64"), files[2].path);
    const newerFlat = [...files.slice(0, 1), { ...files[1], mtimeMs: 250 }];
    assert.equal(pickAppExe(newerFlat, "win-arm64"), files[1].path);
  });

  it("ignores Release, publish output, other runtimes and other files", () => {
    assert.equal(pickAppExe(files.slice(3), "win-arm64"), null);
    assert.equal(pickAppExe(files.slice(2, 3), "win-arm64"), null);
    assert.equal(pickAppExe([], "win-arm64"), null);
  });
});

describe("readTrace", () => {
  const clean = [
    "2026-11-06T01:00:00.0000000+00:00 start",
    "2026-11-06T01:00:01.0000000+00:00 route //startup",
    "2026-11-06T01:00:01.5000000+00:00 appearing StartupPage",
    "2026-11-06T01:00:03.0000000+00:00 route //servers",
    "2026-11-06T01:00:03.1000000+00:00 appearing ServerPickerPage",
    ""
  ].join("\r\n");

  it("finds the first screen of a clean trace", () => {
    assert.deepEqual(readTrace(clean), { failures: [], screen: "ServerPickerPage", notes: [] });
    assert.equal(readTrace("x appearing OnboardingPage").screen, "OnboardingPage");
    assert.equal(readTrace("x appearing InboxPage").screen, "InboxPage");
    assert.equal(readTrace("x appearing ShellPage\nx appearing StartupPage").screen, null);
    assert.equal(readTrace("").screen, null);
  });

  it("fails on unhandled, unobserved and startup-failed lines in any case", () => {
    const trace = `${clean}x Unhandled System.InvalidOperationException at A.B\nx unobserved (null)\nx startup-failed System.Exception at C.D\n`;
    assert.equal(readTrace(trace).failures.length, 3);
  });

  it("notes failed and missing routes without failing", () => {
    const report = readTrace(`${clean}x route-failed //inbox System.Exception at A.B\nx route-missing //pool\nx appearing-failed InboxPage\n`);
    assert.deepEqual(report.failures, []);
    assert.equal(report.notes.length, 3);
  });
});

describe("appLocale", () => {
  it("follows Hz46.Core: ko, en or zh, anything else Korean", () => {
    assert.equal(appLocale("ko-KR"), "ko_KR");
    assert.equal(appLocale("en-US"), "en_US");
    assert.equal(appLocale("en-GB"), "en_US");
    assert.equal(appLocale("zh-CN"), "zh_CN");
    assert.equal(appLocale("zh-Hans-CN"), "zh_CN");
    assert.equal(appLocale("zh-TW"), "zh_CN");
    assert.equal(appLocale("ja-JP"), "ko_KR");
    assert.equal(appLocale(""), "ko_KR");
  });
});

describe("meetsMinimum", () => {
  it("compares physical pixels with the minimum at the window DPI", () => {
    assert.equal(meetsMinimum(44, 96, 44), true);
    assert.equal(meetsMinimum(43, 96, 44), false);
    assert.equal(meetsMinimum(88, 192, 44), true);
    assert.equal(meetsMinimum(87, 192, 44), false);
    assert.equal(meetsMinimum(55, 120, 44), true);
    assert.equal(meetsMinimum(54, 120, 44), false);
    assert.equal(meetsMinimum(66, 144, 44), true);
    assert.equal(meetsMinimum(77, 168, 44), true);
    assert.equal(meetsMinimum(76, 168, 44), false);
  });

  it("allows what rounding to whole pixels takes away", () => {
    // 44 DIP at 115 % is 50.6 px: layout may round it to 50.
    assert.equal(meetsMinimum(50, 110.4, 44), true);
    assert.equal(meetsMinimum(49, 110.4, 44), false);
    assert.equal(meetsMinimum(87.6, 192, 44), true);
  });
});

describe("physicalPerUiaUnit", () => {
  it("is 1 when UI Automation reports physical pixels", () => {
    assert.equal(physicalPerUiaUnit({ windowRect: [0, 0, 2880, 1474], uiaWindowRect: [0, 0, 2880, 1474] }), 1);
    assert.equal(physicalPerUiaUnit({ windowRect: [0, 0, 2880, 1474], uiaWindowRect: [0, 0, 2870, 1474] }), 1);
    assert.equal(physicalPerUiaUnit({ windowRect: [0, 0, 2880, 1474], uiaWindowRect: null }), 1);
  });

  it("measures the ratio when UI Automation coordinates are scaled", () => {
    assert.equal(physicalPerUiaUnit({ windowRect: [0, 0, 2880, 1474], uiaWindowRect: [0, 0, 1440, 737] }), 2);
  });
});

describe("clippedByViewport", () => {
  const viewport = [851, 654, 2212, 437];

  it("treats a control flush with a viewport edge on its short axis as clipped", () => {
    assert.equal(clippedByViewport([3003, 701, 60, 344], [viewport], true, false), true);
    assert.equal(clippedByViewport([851, 701, 60, 344], [viewport], true, false), true);
    assert.equal(clippedByViewport([1000, 1061, 300, 30], [viewport], false, true), true);
  });

  it("measures controls inside the viewport, outside it, or flush only on their long axis", () => {
    assert.equal(clippedByViewport([1000, 700, 60, 60], [viewport], true, true), false);
    assert.equal(clippedByViewport([100, 100, 60, 60], [viewport], true, true), false);
    assert.equal(clippedByViewport([3003, 701, 60, 344], [viewport], false, true), false);
    assert.equal(clippedByViewport([3003, 701, 60, 344], [], true, true), false);
  });
});

describe("findExitButton", () => {
  it("matches home.crisisButton of any locale, trimmed and NFC-normalized", () => {
    const korean = findExitButton([element({ name: `${EXIT_NAMES.ko_KR.normalize("NFD")}  ` })], EXIT_NAMES);
    assert.equal(korean?.locale, "ko_KR");
    assert.equal(findExitButton([element({ name: EXIT_NAMES.en_US, type: "Hyperlink" })], EXIT_NAMES)?.type, "Hyperlink");
    assert.equal(findExitButton([element({ name: EXIT_NAMES.zh_CN })], EXIT_NAMES)?.locale, "zh_CN");
  });

  it("prefers an on-screen match and is null when nothing matches", () => {
    const hidden = element({ name: EXIT_NAMES.ko_KR, offscreen: true, rect: null });
    const shown = element({ name: EXIT_NAMES.en_US });
    assert.deepEqual(findExitButton([hidden, shown], EXIT_NAMES), { locale: "en_US", name: EXIT_NAMES.en_US, type: "Button", onScreen: true });
    assert.equal(findExitButton([hidden], EXIT_NAMES)?.onScreen, false);
    assert.equal(findExitButton([element({ name: "EXIT" }), element({ name: "" })], EXIT_NAMES), null);
  });
});

describe("checkAccessibility", () => {
  const close = element({ name: "Close", automationId: "Close", frameworkId: "", rect: [2967, 196, 96, 96] });
  const toggle = element({ name: "Toggle Navigation", automationId: "PART_PaneToggleButton", rect: [213, 201, 80, 88] });
  const nameless = element({ type: "CheckBox", automationId: "Probe", rect: [209, 943, 240, 64] });
  const clipped = element({ type: "Hyperlink", name: "Code samples", rect: [3003, 701, 60, 344] });
  const small = element({ name: "Refresh", rect: [1000, 700, 60, 60] });
  const exit = element({ name: EXIT_NAMES.ko_KR, automationId: "ExitButton", rect: [2500, 200, 200, 88] });
  const edit = element({ type: "Edit", rect: [900, 300, 800, 88] });
  const ignored = [
    element({ name: "Disabled", enabled: false, rect: [10, 10, 10, 10] }),
    element({ type: "Hyperlink", name: "Away", offscreen: true, rect: null }),
    element({ type: "Text", name: "Label", rect: [10, 10, 10, 10] }),
    element({ type: "ListItem", name: "Item", rect: [10, 10, 10, 10] }),
    element({ name: "Zero", rect: [10, 10, 0, 0] })
  ];

  it("reports nameless and small controls in DIP, skips clipped and ignored ones, and finds EXIT", () => {
    const report = checkAccessibility(snapshot([BRIDGE, SCROLLER, close, toggle, nameless, clipped, small, exit, edit, ...ignored]), 44, EXIT_NAMES);
    assert.deepEqual(report.windowProblems, []);
    assert.equal(report.checked.length, 7);
    assert.deepEqual(
      report.violations.map((v) => [v.type, v.name, v.problems]),
      [
        ["Button", "Toggle Navigation", ["smaller than 44×44 DIP"]],
        ["CheckBox", "", ["no name", "smaller than 44×44 DIP"]],
        ["Button", "Refresh", ["smaller than 44×44 DIP"]],
        ["Edit", "", ["no name"]]
      ]
    );
    assert.deepEqual([report.violations[0].widthDip, report.violations[0].heightDip], [40, 44]);
    assert.deepEqual(report.clipped.map((c) => c.name), ["Code samples"]);
    assert.deepEqual(report.exit, { locale: "ko_KR", name: EXIT_NAMES.ko_KR, type: "Button", onScreen: true });
    assert.equal(report.expectedLocale, "ko_KR");
  });

  it("never treats a system caption button as clipped", () => {
    const shortCaption = element({ name: "Minimize", automationId: "Minimize", frameworkId: "", rect: [2775, 196, 92, 64] });
    const report = checkAccessibility(snapshot([BRIDGE, shortCaption, exit]), 44, EXIT_NAMES);
    assert.deepEqual(report.violations.map((v) => v.name), ["Minimize"]);
  });

  it("leaves out the platform scroll bar's pointer-only parts, but not an app button of the same size", () => {
    const arrow = element({ name: "Vertical Small Decrease", automationId: "VerticalSmallDecrease", rect: [3040, 300, 24, 24] });
    const page = element({ name: "Vertical Large Increase", automationId: "VerticalLargeIncrease", rect: [3040, 330, 24, 1019] });
    const appButton = element({ name: "Tiny", automationId: "TinyButton", rect: [1000, 700, 24, 24] });
    const systemPart = element({ name: "Vertical Small Increase", automationId: "VerticalSmallIncrease", frameworkId: "", rect: [900, 700, 24, 24] });
    const report = checkAccessibility(snapshot([BRIDGE, arrow, page, appButton, systemPart, exit]), 44, EXIT_NAMES);
    assert.deepEqual(report.violations.map((v) => v.name), ["Tiny", "Vertical Small Increase"]);
    assert.equal(report.checked.length, 3);
  });

  it("converts scaled UI Automation coordinates to physical pixels first", () => {
    const scaled = snapshot([element({ name: "Half", rect: [100, 100, 22, 22] }), element({ name: "Ok", rect: [200, 100, 44, 44] })], {
      uiaWindowRect: [98, 98, 1440, 737]
    });
    assert.deepEqual(checkAccessibility(scaled, 44, EXIT_NAMES).violations.map((v) => [v.name, v.widthDip]), [["Half", 22]]);
  });

  it("reports a hung, hidden, minimized or empty window", () => {
    const report = checkAccessibility(snapshot([], { visible: false, minimized: true }), 44, EXIT_NAMES);
    assert.equal(report.windowProblems.length, 3);
    assert.equal(report.exit, null);
    assert.match(checkAccessibility(snapshot([], { responding: false }), 44, EXIT_NAMES).windowProblems[0], /not responding/);
    assert.equal(checkAccessibility(snapshot([exit], { dpi: 0 }), 44, EXIT_NAMES).windowProblems.length, 1);
    assert.equal(checkAccessibility(snapshot([exit], { dpiAware: false }), 44, EXIT_NAMES).windowProblems.length, 1);
  });

  it("prints every violation with control type, name and size", () => {
    const report = checkAccessibility(snapshot([BRIDGE, SCROLLER, toggle, nameless, clipped, exit], { uiCulture: "en-US" }), 44, EXIT_NAMES);
    const text = formatAccessibilityReport(report).join("\n");
    assert.match(text, /UI Automation at 192 dpi: 4 on-screen controls checked \(Button 2, CheckBox 1, Hyperlink 1\), minimum 44×44 DIP/);
    assert.match(text, /Button "Toggle Navigation" \[PART_PaneToggleButton\] 40×44 DIP: smaller than 44×44 DIP/);
    assert.match(text, /CheckBox "" \[Probe\] 120×32 DIP: no name, smaller than 44×44 DIP/);
    assert.match(text, /partly scrolled out of view, size not judged: Hyperlink "Code samples" 30×172 DIP/);
    assert.match(text, /EXIT button: Button "EXIT: 지원 정보 열기" \(ko_KR, on screen, display language suggests en_US/);
  });
});

describe("uiaScript", () => {
  it("embeds the process id, the wait and a PowerShell-quoted output path", () => {
    const script = uiaScript(1234, "C:\\Temp\\it's ‘q’\\uia.json", 5000);
    assert.match(script, /\$appPid = 1234\n/);
    assert.match(script, /AddMilliseconds\(5000\)/);
    assert.ok(script.includes("$outFile = 'C:\\Temp\\it''s ‘‘q’’\\uia.json'\n"));
    assert.doesNotMatch(script, /__PID__|__WAIT__|__OUT__|`/);
  });

  it("enumerates visible top-level windows for the WinUI class and ignores input overlays", () => {
    const script = uiaScript(42, "C:\\Temp\\uia.json", 1000);
    for (const api of ["EnumWindows", "GetWindowThreadProcessId", "IsWindowVisible", "GetClassName"]) {
      assert.ok(script.includes(api), `expected ${api} in uiaScript`);
    }
    assert.ok(script.includes("WinUIDesktopWin32WindowClass"));
    assert.ok(script.includes("UAC_InputIndicatorOverlayWnd"));
    assert.doesNotMatch(script, /\.MainWindowHandle/);
  });

  it("leaves placeholder-like text in the path alone", () => {
    const script = uiaScript(7, "C:\\__PID__\\$&\\uia.json", 1);
    assert.ok(script.includes("$outFile = 'C:\\__PID__\\$&\\uia.json'"));
    assert.match(script, /\$appPid = 7\n/);
  });
});

describe("buildErrors / parseTasklist / describeExitCode", () => {
  it("keeps each MSBuild error line once", () => {
    const output = [
      "C:\\a\\Page.xaml.cs(10,5): warning CS0168: unused [C:\\a\\Hz46.WinUI.csproj]",
      "C:\\a\\Page.xaml.cs(12,1): error CS1002: ; expected [C:\\a\\Hz46.WinUI.csproj]",
      "MSBUILD : error MSB1009: Project file does not exist.",
      "    0 Warning(s)",
      "    1 Error(s)",
      "C:\\a\\Page.xaml.cs(12,1): error CS1002: ; expected [C:\\a\\Hz46.WinUI.csproj]"
    ].join("\n");
    assert.deepEqual(buildErrors(output).split("\n"), [
      "C:\\a\\Page.xaml.cs(12,1): error CS1002: ; expected [C:\\a\\Hz46.WinUI.csproj]",
      "MSBUILD : error MSB1009: Project file does not exist."
    ]);
    assert.equal(buildErrors("a\n\nb\nc", 2), "b\nc");
  });

  it("reads running instances from tasklist CSV", () => {
    const output = [
      '"Hz46.WinUI.exe","1234","Console","1","180,512 K"',
      '"hz46.winui.exe","5678","Console","1","1,024 K"',
      '"notepad.exe","42","Console","1","10,000 K"'
    ].join("\r\n");
    assert.deepEqual(parseTasklist(output), [1234, 5678]);
    assert.deepEqual(parseTasklist("INFO: No tasks are running which match the specified criteria.\r\n"), []);
  });

  it("shows NTSTATUS exit codes in hex", () => {
    assert.equal(describeExitCode(0), "0");
    assert.equal(describeExitCode(1), "1");
    assert.equal(describeExitCode(3221226107), "3221226107 (0xC000027B)");
    assert.equal(describeExitCode(-1073741189), "-1073741189 (0xC000027B)");
    assert.equal(describeExitCode(null, "SIGTERM"), "signal SIGTERM");
    assert.equal(describeExitCode(null), "no exit code");
  });
});

describe("the hotline buttons", () => {
  // A test run must call nobody, and an app people install must never lose its way to a crisis line.
  it("are held back only in a Debug build on a throwaway profile", () => {
    const source = readFileSync(new URL("../apps/native/winui/Services/PlatformServices.cs", import.meta.url), "utf8").replaceAll("\r\n", "\n");
    const open = /public void Open\(string number\)\n {4}\{\n([\s\S]*?)\n {4}\}\n/.exec(source)?.[1];
    assert.ok(open, "WinUiPhoneDialer.Open");
    const debugOnly = /#if DEBUG\n([\s\S]*?)#endif\n/.exec(open)?.[1] ?? "";
    assert.match(debugOnly, /"HZ46_DATA_DIR"[\s\S]*return;/);
    assert.equal(open.replace(/#if DEBUG\n[\s\S]*?#endif\n/, "").trim(), '_ = Launcher.LaunchUriAsync(new Uri("tel:" + number));');
  });
});
