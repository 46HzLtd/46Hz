// Unit tests for the server manager launch check's pure helpers: node --test scripts/verify_mgr.test.ts
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import {
  checkControls,
  checkPages,
  envFileText,
  FAILURE_TITLE_KEYS,
  failureTexts,
  formatPageReports,
  isTarget,
  KEY_ID,
  MANAGER_PROJECT,
  managerArgs,
  managerBuildArgs,
  mgrUiaScript,
  navigationUids,
  pageSpecs,
  pickManagerExe,
  powerShellQuote,
  reswStrings,
  windowProblems,
  type MgrSnapshot,
  type PageCapture,
  type WindowInfo
} from "./verify_mgr.ts";
import type { UiaElement } from "./verify_winui.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const SHELL = readFileSync(join(REPO_ROOT, "apps/native/mgr/Views/ShellPage.xaml"), "utf8");
const RESW = reswStrings(readFileSync(join(REPO_ROOT, "apps/native/mgr/Strings/en-US/Resources.resw"), "utf8"));

function element(overrides: Partial<UiaElement>): UiaElement {
  return {
    type: "Button",
    name: "Refresh",
    automationId: "",
    className: "Button",
    frameworkId: "XAML",
    enabled: true,
    offscreen: false,
    scrollable: false,
    rect: [0, 0, 100, 100],
    ...overrides
  };
}

/** A 100 % (96 dpi) maximized window (rectangles in physical pixels, which equal DIPs here). */
const WINDOW: WindowInfo = {
  dpi: 96,
  dpiAware: true,
  visible: true,
  minimized: false,
  responding: true,
  windowRect: [0, 0, 1920, 1040],
  uiaWindowRect: [0, 0, 1920, 1040],
  uiCulture: "en-US"
};

function page(overrides: Partial<PageCapture>): PageCapture {
  return {
    uid: "NavOverview",
    name: "Overview",
    found: true,
    selected: true,
    missing: [],
    top: [element({})],
    bottom: null,
    ...overrides
  };
}

function snapshot(pages: PageCapture[], overrides: Partial<WindowInfo> = {}): MgrSnapshot {
  return { ...WINDOW, ...overrides, pages };
}

describe("pages of the manager", () => {
  it("visits every navigation item with its English name, the Indexer page included", () => {
    const uids = navigationUids(SHELL);
    assert.ok(uids.includes("NavOverview"));
    assert.ok(uids.includes("NavIndexer"), "the Indexer page has a navigation item");
    assert.ok(!uids.includes("NavView"), "the NavigationView itself is not a page");
    const specs = pageSpecs(SHELL, RESW, { NavOverview: ["127.0.0.1:4646"], NavIndexer: [KEY_ID] });
    assert.equal(specs.length, uids.length);
    assert.deepEqual(specs.find((spec) => spec.uid === "NavIndexer"), { uid: "NavIndexer", name: "Indexer", expect: [KEY_ID] });
    assert.deepEqual(specs.find((spec) => spec.uid === "NavOverview")?.expect, ["127.0.0.1:4646"]);
    assert.deepEqual(specs.find((spec) => spec.uid === "NavLogs")?.expect, []);
    assert.ok(specs.every((spec) => spec.name.trim() !== ""));
    assert.throws(() => pageSpecs('<NavigationViewItem x:Uid="NavNowhere" />', RESW, {}), /NavNowhere\.Content/);
  });

  it("reads resource strings and unescapes them", () => {
    const strings = reswStrings(
      '<root><data name="A.Content" xml:space="preserve">\n    <value>Use the service&apos;s file &amp; more</value>\n  </data><data name="B"><value>x &lt;y&gt;</value></data></root>'
    );
    assert.equal(strings.get("A.Content"), "Use the service's file & more");
    assert.equal(strings.get("B"), "x <y>");
    assert.equal(RESW.get("NavIndexer.Content"), "Indexer");
  });

  it("knows the manager's failure notices, a template by the text before its placeholder", () => {
    const texts = failureTexts(RESW);
    assert.equal(texts.length, FAILURE_TITLE_KEYS.length);
    assert.ok(texts.includes("hz-server could not be asked"));
    assert.ok(texts.includes("hz-indexer could not be asked"));
    assert.ok(texts.includes("hz-indexer could not check"), "IndexerCheckFailedTitle has a placeholder");
    assert.ok(texts.every((text) => !text.includes("{")));
    assert.throws(() => failureTexts(new Map()), /ServerMissingTitle/);
  });
});

describe("controls", () => {
  it("judges buttons, boxes and navigation items, not text or list lines", () => {
    assert.ok(isTarget(element({ type: "Button" })));
    assert.ok(isTarget(element({ type: "Edit" })));
    assert.ok(isTarget(element({ type: "ListItem", className: "NavigationViewItem" })));
    assert.ok(!isTarget(element({ type: "ListItem", className: "ListViewItem" })));
    assert.ok(!isTarget(element({ type: "Text" })));
  });

  it("flags a small or unnamed control and leaves a clipped one unjudged", () => {
    const scroller = element({ type: "Pane", className: "ScrollViewer", scrollable: true, rect: [300, 100, 1000, 800] });
    const report = checkControls(
      [
        scroller,
        element({ name: "Refresh", rect: [320, 120, 120, 44] }),
        element({ name: "Open Navigation", rect: [0, 40, 40, 40] }),
        element({ type: "Edit", name: "", rect: [320, 200, 400, 44] }),
        element({ name: "Save", rect: [320, 880, 120, 20] }),
        element({ name: "Hidden", offscreen: true, rect: [0, 0, 10, 10] }),
        element({ name: "Disabled", enabled: false, rect: [0, 0, 10, 10] })
      ],
      WINDOW,
      44
    );
    assert.equal(report.checked.length, 4);
    assert.deepEqual(
      report.violations.map((v) => [v.name, v.problems]),
      [
        ["Open Navigation", ["smaller than 44×44 DIP"]],
        ["", ["no name"]]
      ]
    );
    assert.deepEqual(report.clipped.map((c) => c.name), ["Save"]);
    assert.deepEqual(checkControls([element({})], { ...WINDOW, dpi: 0 }, 44).checked, []);
  });

  it("measures at 200 % in device-independent pixels", () => {
    const report = checkControls([element({ rect: [0, 0, 88, 88] }), element({ name: "Tiny", rect: [0, 100, 80, 80] })], { ...WINDOW, dpi: 192 }, 44);
    assert.deepEqual(report.violations.map((v) => v.name), ["Tiny"]);
  });
});

describe("checkPages", () => {
  const failures = failureTexts(RESW);

  it("passes a page that showed what it must and has good controls", () => {
    const [report] = checkPages(snapshot([page({})]), 44, failures);
    assert.deepEqual(report?.problems, []);
    assert.deepEqual(report?.violations, []);
    assert.equal(report?.checked.length, 1);
  });

  it("reports a missing page, an unmet expectation and a failure notice", () => {
    const reports = checkPages(
      snapshot([
        page({ uid: "NavIndexer", name: "Indexer", found: false, top: [] }),
        page({ missing: ["127.0.0.1:4646"] }),
        page({ uid: "NavSettings", name: "Settings", top: [element({}), element({ type: "Text", name: "hz-server could not list its settings" })] })
      ]),
      44,
      failures
    );
    assert.deepEqual(reports[0]?.problems, ["not found in the left navigation"]);
    assert.match(reports[1]?.problems[0] ?? "", /did not show "127\.0\.0\.1:4646"/);
    assert.deepEqual(reports[2]?.problems, ['shows the notice "hz-server could not list its settings"']);
  });

  it("checks the scrolled bottom too and reports one violation once", () => {
    const small = element({ name: "Save", rect: [10, 10, 30, 30] });
    const [report] = checkPages(snapshot([page({ top: [element({}), small], bottom: [small, element({ name: "Revert", rect: [10, 60, 120, 44] })] })]), 44, failures);
    assert.equal(report?.checked.length, 4);
    assert.equal(report?.violations.length, 1);
  });

  it("measures the scrolled view against where the scroller sat before scrolling", () => {
    // UI Automation reports a scrolled ScrollViewer with its content (moved up the screen), so a box cut by the
    // viewport's top edge after scrolling only matches the scroller's unscrolled place.
    const before = element({ type: "Pane", name: "", className: "ScrollViewer", scrollable: true, rect: [600, 80, 1200, 9000] });
    const after = element({ type: "Pane", name: "", className: "ScrollViewer", scrollable: true, rect: [600, -7000, 1200, 9000] });
    const cut = element({ type: "Edit", name: "OPENAI_BASE_URL", className: "TextBox", rect: [1400, 80, 240, 24] });
    const [clipped] = checkPages(snapshot([page({ top: [before, element({})], bottom: [after, cut] })]), 44, failures);
    assert.deepEqual(clipped?.violations, []);
    assert.equal(clipped?.clipped.length, 1);
    // The same box in the middle of the viewport is still reported.
    const middle = element({ type: "Edit", name: "OPENAI_BASE_URL", className: "TextBox", rect: [1400, 500, 240, 24] });
    const [small] = checkPages(snapshot([page({ top: [before, element({})], bottom: [after, middle] })]), 44, failures);
    assert.equal(small?.violations.length, 1);
  });

  it("says when a page has nothing to check and when the window is not usable", () => {
    const [report] = checkPages(snapshot([page({ top: [element({ type: "Text", name: "Overview" })] })]), 44, failures);
    assert.deepEqual(report?.problems, ["no on-screen, enabled control to check"]);
    assert.deepEqual(windowProblems({ ...WINDOW, responding: false, minimized: true }), [
      "the main window is not responding (hung)",
      "the main window is minimized"
    ]);
    const lines = formatPageReports([report!], WINDOW, 44);
    assert.match(lines[0] ?? "", /96 dpi, minimum 44×44 DIP/);
    assert.match(lines[1] ?? "", /Overview: FAILED/);
  });
});

describe("launch helpers", () => {
  it("builds and finds the Debug manager for the runtime", () => {
    assert.ok(existsSync(join(REPO_ROOT, MANAGER_PROJECT)), MANAGER_PROJECT);
    assert.deepEqual(managerBuildArgs({ rid: "win-x64", platform: "x64" }), [
      "build",
      MANAGER_PROJECT,
      "-c",
      "Debug",
      "-r",
      "win-x64",
      "-p:Platform=x64",
      "-nologo",
      "-v",
      "q"
    ]);
    const files = [
      { path: "ARM64/Debug/net11.0-windows10.0.26100.0/win-arm64/Hz46.Mgr.exe", mtimeMs: 1 },
      { path: "ARM64\\Debug\\net11.0-windows10.0.26100.0\\win-arm64\\publish\\Hz46.Mgr.exe", mtimeMs: 9 },
      { path: "x64/Debug/net11.0-windows10.0.26100.0/win-x64/Hz46.Mgr.exe", mtimeMs: 5 },
      { path: "ARM64/Release/net11.0-windows10.0.26100.0/win-arm64/Hz46.Mgr.exe", mtimeMs: 7 }
    ];
    assert.equal(pickManagerExe(files, "win-arm64"), files[0]?.path);
    assert.equal(pickManagerExe(files, "win-x64"), files[2]?.path);
    assert.equal(pickManagerExe([], "win-x64"), null);
  });

  it("starts the manager on the throwaway installation and preferences", () => {
    assert.deepEqual(managerArgs({ toolsDir: "T", envFile: "E", indexerConfig: "I", preferences: "P" }), [
      "--tools-dir",
      "T",
      "--env-file",
      "E",
      "--indexer-config",
      "I",
      "--preferences",
      "P"
    ]);
    // The manager parses exactly these options (Core/Services/Preferences.cs).
    const preferences = readFileSync(join(REPO_ROOT, "apps/native/mgr/Core/Services/Preferences.cs"), "utf8");
    for (const flag of ["--tools-dir", "--env-file", "--indexer-config", "--preferences"]) assert.ok(preferences.includes(`"${flag}"`), flag);
  });

  it("writes an env file of plain NAME=value lines", () => {
    const text = envFileText({ HZ_ENV: "development", HZ_BIND: "127.0.0.1:4700", HZ_DATABASE_PATH: "C:\\Users\\Some One\\46hz.db" });
    assert.ok(text.startsWith("# "));
    assert.ok(text.endsWith("\n"));
    assert.ok(text.includes("\nHZ_ENV=development\n"));
    assert.ok(text.includes("\nHZ_DATABASE_PATH=C:\\Users\\Some One\\46hz.db\n"));
    assert.throws(() => envFileText({ BAD: "a\nb" }), /BAD/);
  });

  it("fills the UI Automation script without leaving a placeholder", () => {
    const specs = pageSpecs(SHELL, RESW, { NavOverview: ["127.0.0.1:4646"] });
    const script = mgrUiaScript(4242.7, "C:\\Temp\\it's\\uia.json", specs, { windowMs: 20_000, pageMs: 30_000, settleMs: 1_500 });
    assert.doesNotMatch(script, /__(PID|WAIT|PAGE_WAIT|SETTLE|PAGES|OUT)__/);
    assert.match(script, /\$appPid = 4242\r?\n/);
    assert.ok(script.includes("$outFile = 'C:\\Temp\\it''s\\uia.json'"), "a quote in the path is doubled");
    assert.ok(script.includes('"name":"Indexer"'), "the pages go in as JSON");
    assert.ok(script.includes("ShowWindow($hwnd, 3)"), "the window is maximized first");
    // The pass only selects navigation items: it looks up list items and never searches for a button to press.
    assert.ok(script.includes("[System.Windows.Automation.ControlType]::ListItem"));
    assert.ok(!script.includes("ControlType]::Button"));
    assert.equal(powerShellQuote("a'b\u2019c"), "'a''b\u2019\u2019c'");
  });
});

it("supports Korean navigation and preserves every resource and format argument", () => {
  const ko = reswStrings(readFileSync(join(REPO_ROOT, "apps/native/mgr/Strings/ko-KR/Resources.resw"), "utf8"));
  assert.deepEqual([...ko.keys()], [...RESW.keys()]);
  assert.equal(pageSpecs(SHELL, ko, {})[0].name, "개요");
  assert.equal(failureTexts(ko).length, failureTexts(RESW).length);
  for (const [key, value] of ko) {
    assert.ok(value.trim(), key);
    assert.deepEqual(value.match(/\{\d+\}/g)?.sort(), RESW.get(key)?.match(/\{\d+\}/g)?.sort(), key);
  }
});
