// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { BUILD_CONFIG } from "@/lib/config/provider";
import { pageTitle, useNavigationFocus, usePageTitle } from "@/lib/use-page-title";

let root: Root | undefined;
let container: HTMLDivElement;

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
});

function View({ title, loaded = true }: { title: string | null; loaded?: boolean }) {
  const headingRef = usePageTitle(title);
  if (!loaded) return <p>loading</p>;
  return (
    <h1 ref={headingRef} tabIndex={-1}>
      {title ?? "Home"}
    </h1>
  );
}

/** The shell (it notes navigations) around the current view, with a link that keeps focus across navigations. */
function Shell({ pathname, children }: { pathname: string; children: React.ReactNode }) {
  useNavigationFocus(pathname);
  return (
    <>
      <a href="#nav" id="header-link">
        nav
      </a>
      <main>{children}</main>
    </>
  );
}

async function show(pathname: string, view: React.ReactNode) {
  await act(async () => {
    root?.render(<Shell pathname={pathname}>{view}</Shell>);
  });
  // The heading takes the focus in a microtask after the commit.
  await act(async () => {
    await Promise.resolve();
  });
}

describe("page titles", () => {
  it("names a page `<title> | <brand name>` and keeps the brand title on the home page", () => {
    const brand = { name: "Zetin", title: "Zetin — letters" };
    expect(pageTitle("Write a letter", brand)).toBe("Write a letter | Zetin");
    expect(pageTitle(null, brand)).toBe("Zetin — letters");
    expect(pageTitle("   ", brand)).toBe("Zetin — letters");
  });

  it("sets the document title from the view's heading text and follows it", async () => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await show("/settings", <View title="Settings" />);
    expect(document.title).toBe(`Settings | ${BUILD_CONFIG.brand.name}`);
    await show("/settings", <View title="设置" />);
    expect(document.title).toBe(`设置 | ${BUILD_CONFIG.brand.name}`);
    await show("/", <View title={null} />);
    expect(document.title).toBe(BUILD_CONFIG.brand.title);
  });

  it("puts its title back when the route's metadata rewrites <title> after hydration", async () => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await show("/privacy", <View title="Privacy" />);
    expect(document.title).toBe(`Privacy | ${BUILD_CONFIG.brand.name}`);
    // What Next's streamed metadata does: the layout's title lands in <head> again.
    await act(async () => {
      document.title = BUILD_CONFIG.brand.title;
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(document.title).toBe(`Privacy | ${BUILD_CONFIG.brand.name}`);
  });

  it("lets only the latest view keep its title, so two mounted views never fight over it", async () => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await show(
      "/admin",
      <>
        <View key="first" title="First" />
        <View key="second" title="Second" />
      </>
    );
    expect(document.title).toBe(`Second | ${BUILD_CONFIG.brand.name}`);
    await act(async () => {
      document.title = "Something else";
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(document.title).toBe(`Second | ${BUILD_CONFIG.brand.name}`);
  });

  it("moves focus to the new view's h1 after an in-app navigation, never on the first load", async () => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);

    // First load: focus stays where it is.
    await show("/inbox", <View key="inbox" title="Inbox" />);
    expect(document.activeElement).toBe(document.body);

    // A link in <main> was followed: the old view (and its link) went away, focus lands on the new h1.
    await show("/write", <View key="write" title="Write" />);
    expect(document.activeElement?.tagName).toBe("H1");
    expect(document.activeElement?.textContent).toBe("Write");

    // A header link that stays on the page: focus moves from it to the h1 that arrives later (after loading).
    (container.querySelector("#header-link") as HTMLAnchorElement).focus();
    await show("/settings", <View key="settings" title="Settings" loaded={false} />);
    expect(document.activeElement?.id).toBe("header-link");
    await show("/settings", <View key="settings" title="Settings" />);
    expect(document.activeElement?.textContent).toBe("Settings");
  });

  it("leaves focus alone when the person moved it while the new view loaded", async () => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await show("/inbox", <View key="inbox" title="Inbox" />);
    await show("/write", <View key="write" title="Write" loaded={false} />);
    const elsewhere = document.createElement("button");
    container.appendChild(elsewhere);
    elsewhere.focus();
    await show("/write", <View key="write" title="Write" />);
    expect(document.activeElement).toBe(elsewhere);
    elsewhere.remove();
  });
});
