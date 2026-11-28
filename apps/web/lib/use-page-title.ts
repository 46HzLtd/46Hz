"use client";

import { useCallback, useEffect, useLayoutEffect } from "react";
import { useConfig } from "@/lib/config/provider";

// Page titles and the focus move after an in-app navigation.
//
// Every view names its page with the text of its own h1: `<page title> | <brand name>`, and the home page keeps the
// brand title. Next's route announcer reads the new title to screen readers after each navigation. A navigation in
// the App Router keeps focus where it was (on a link that has just been removed, so on <body>); the shell notes each
// navigation and the next view's h1 (tabIndex={-1}) takes the focus once it is on the page, unless the person has
// already moved focus somewhere else in the meantime. The first load never moves focus.

/** The path the shell last saw; null until the shell's first render in this tab. */
let shellPath: string | null = null;
/** An in-app navigation whose page heading has not taken the focus yet, with what had focus when it happened. */
let pendingFocus: { from: Element | null } | null = null;

const useIsomorphicLayoutEffect = typeof window === "undefined" ? useEffect : useLayoutEffect;

/** Called once by the page shell: notes every in-app navigation (a new pathname after the first). */
export function useNavigationFocus(pathname: string): void {
  // The shell going away (a test unmounting it, a full reload) ends the tracking: the next shell starts a first load.
  useEffect(
    () => () => {
      shellPath = null;
      pendingFocus = null;
    },
    []
  );
  useIsomorphicLayoutEffect(() => {
    if (shellPath === null) {
      shellPath = pathname;
      return;
    }
    if (pathname === shellPath) return;
    shellPath = pathname;
    pendingFocus = { from: document.activeElement };
  }, [pathname]);
}

function focusAfterNavigation(heading: HTMLElement): void {
  const pending = pendingFocus;
  if (!pending || !heading.isConnected) return;
  pendingFocus = null;
  const active = document.activeElement;
  const untouched = !active || active === document.body || active === document.documentElement || active === pending.from;
  if (untouched) heading.focus();
}

/**
 * A ref for a page's h1 (give it tabIndex={-1}): after an in-app navigation it takes the focus when it appears. Use
 * it on a heading that stands in for the page, such as a guard or not-found panel, without changing the title.
 */
export function useHeadingFocus(): (heading: HTMLElement | null) => void {
  return useCallback((heading: HTMLElement | null) => {
    if (!heading) return;
    // After the commit: the shell notes the navigation in the same commit, after this ref is attached.
    queueMicrotask(() => focusAfterNavigation(heading));
  }, []);
}

/** The document title for a page: `<page title> | <brand name>`, or the brand title for the home page (null). */
export function pageTitle(title: string | null, brand: { name: string; title: string }): string {
  const trimmed = title?.trim();
  return trimmed ? `${trimmed} | ${brand.name}` : brand.title;
}

/** The page whose title is current: the most recently mounted (or updated) caller of usePageTitle. */
let titleOwner = 0;
let titleOwners = 0;

/**
 * Sets the document title from the view's h1 text (null on the home page) and returns the ref for that h1, which
 * takes the focus after an in-app navigation. Follows the locale and the live brand name.
 *
 * Next streams the route's metadata into <head> after hydration (and again on navigations), which writes the
 * layout's `<title>` back over a title set earlier; the hook watches <head> and puts its title back. Only the latest
 * caller does this, so two views mounted at once can never take turns rewriting the title.
 */
export function usePageTitle(title: string | null): (heading: HTMLElement | null) => void {
  const { config } = useConfig();
  const { name, title: brandTitle } = config.brand;
  useEffect(() => {
    const id = ++titleOwners;
    titleOwner = id;
    const wanted = pageTitle(title, { name, title: brandTitle });
    const apply = () => {
      if (titleOwner === id && document.title !== wanted) document.title = wanted;
    };
    apply();
    const observer = new MutationObserver(apply);
    observer.observe(document.head, { childList: true, subtree: true, characterData: true });
    return () => {
      observer.disconnect();
      if (titleOwner === id) titleOwner = 0;
    };
  }, [title, name, brandTitle]);
  return useHeadingFocus();
}
