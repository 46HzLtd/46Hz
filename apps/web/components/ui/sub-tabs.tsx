"use client";

// Sub-tabs inside one screen (the WAI-ARIA tabs pattern): a `tablist` of buttons and one `tabpanel` per tab. Every
// panel stays mounted and only the selected one is shown (`hidden` on the others), so a half-filled form survives a
// switch. Icons are `TactileIconName` strings and every tab is plain data, never a component (the RSC rule); the
// owner keeps the selection and passes `onSelect`, so the owner is a Client Component.
import { useEffect, useRef } from "react";
import { TactileIcon, type TactileIconName } from "@/components/ui/icon";
import { cn } from "@/lib/utils";

export type SubTabBadgeTone = "neutral" | "warning" | "danger";

export interface SubTab {
  /** Stable key: part of the element ids (`subTabId`, `subTabPanelId`). */
  id: string;
  label: string;
  icon?: TactileIconName;
  /** A short visible badge such as a count; omitted or empty for none. */
  badge?: string;
  /** What assistive technology hears for the badge (the tab's description, e.g. "2 active"). */
  badgeLabel?: string;
  badgeTone?: SubTabBadgeTone;
}

/** The id of a tab's button. */
export function subTabId(idPrefix: string, id: string): string {
  return `${idPrefix}-tab-${id}`;
}

/** The id of a tab's panel. */
export function subTabPanelId(idPrefix: string, id: string): string {
  return `${idPrefix}-panel-${id}`;
}

/** Moves the keyboard focus to a tab's button (after a confirmation, or a link that selected it). */
export function focusSubTab(idPrefix: string, id: string): void {
  document.getElementById(subTabId(idPrefix, id))?.focus();
}

const BADGE_TONES: Record<SubTabBadgeTone, string> = {
  neutral: "border-border/70 bg-muted/70 text-muted-foreground",
  warning: "border-amber-500/30 bg-amber-500/10 text-amber-800 dark:text-amber-300",
  danger: "border-rose-500/30 bg-rose-500/10 text-rose-700 dark:text-rose-300"
};

/**
 * The tab bar. Selection is by activation: Left/Right (wrapping), Home and End move the focus between the tabs, and
 * Enter, Space or a click selects one (`onSelect`; the caller decides, and may ask first). Only the selected tab is in
 * the Tab order (roving tabindex), so Tab from outside lands on it. The selected tab is marked by its state
 * (`aria-selected`), a surface and an underline, never by color alone. On a narrow screen the bar scrolls sideways
 * inside itself, never the page.
 */
export function SubTabs({
  idPrefix,
  label,
  tabs,
  selected,
  onSelect,
  className
}: {
  idPrefix: string;
  /** The tablist's accessible name. */
  label: string;
  tabs: readonly SubTab[];
  selected: string;
  onSelect: (id: string) => void;
  className?: string;
}) {
  const listRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    // Keeps the selected tab inside the visible part of a bar that scrolls (on arrival with `?tab=` on a phone, or a
    // selection made from a link). Only the bar scrolls: `scrollIntoView` would also move the page in browsers without
    // its `container` option.
    const list = listRef.current;
    const tab = document.getElementById(subTabId(idPrefix, selected));
    if (!list || !tab || list.scrollWidth <= list.clientWidth) return;
    const padding = Number.parseFloat(getComputedStyle(list).scrollPaddingInlineStart) || 0;
    const bar = list.getBoundingClientRect();
    const box = tab.getBoundingClientRect();
    if (box.left < bar.left + padding) list.scrollLeft -= bar.left + padding - box.left;
    else if (box.right > bar.right - padding) list.scrollLeft += box.right - (bar.right - padding);
  }, [idPrefix, selected]);

  function onKeyDown(event: React.KeyboardEvent<HTMLDivElement>) {
    const buttons = Array.from(listRef.current?.querySelectorAll<HTMLButtonElement>('[role="tab"]') ?? []);
    const current = buttons.indexOf(event.target as HTMLButtonElement);
    if (current < 0 || buttons.length === 0) return;
    let next: number;
    switch (event.key) {
      case "ArrowRight":
        next = (current + 1) % buttons.length;
        break;
      case "ArrowLeft":
        next = (current - 1 + buttons.length) % buttons.length;
        break;
      case "Home":
        next = 0;
        break;
      case "End":
        next = buttons.length - 1;
        break;
      default:
        return;
    }
    event.preventDefault();
    buttons[next].focus();
  }

  return (
    <div className={cn("inline-flex max-w-full rounded-xl border border-border/70 bg-muted/30 p-1", className)}>
      <div
        ref={listRef}
        role="tablist"
        aria-label={label}
        aria-orientation="horizontal"
        onKeyDown={onKeyDown}
        className="tab-scroller scrollbar-none flex min-w-0 snap-x snap-proximity gap-1 overflow-x-auto overscroll-x-contain"
      >
        {tabs.map((tab) => {
          const isSelected = tab.id === selected;
          const tabId = subTabId(idPrefix, tab.id);
          const badgeId = tab.badge && tab.badgeLabel ? `${tabId}-badge` : undefined;
          return (
            <button
              key={tab.id}
              type="button"
              role="tab"
              id={tabId}
              aria-selected={isSelected}
              aria-controls={subTabPanelId(idPrefix, tab.id)}
              aria-describedby={badgeId}
              tabIndex={isSelected ? 0 : -1}
              onClick={() => onSelect(tab.id)}
              className={cn(
                "relative inline-flex min-h-[44px] min-w-[44px] shrink-0 snap-start items-center justify-center gap-1.5 whitespace-nowrap rounded-lg px-3 py-2 text-xs font-semibold text-muted-foreground transition-colors",
                "focus-visible:-outline-offset-2",
                "aria-[selected=false]:hover:bg-muted/70 aria-[selected=false]:hover:text-foreground",
                "aria-selected:bg-surface aria-selected:text-foreground aria-selected:shadow-2xs",
                // Under forced colors every border is painted in a system color: globals.css hides the unselected underline.
                "after:pointer-events-none after:absolute after:inset-x-3 after:bottom-1 after:border-b-2 after:border-transparent aria-selected:after:border-accent"
              )}
            >
              {tab.icon ? (
                <TactileIcon name={tab.icon} className={cn("h-3.5 w-3.5", isSelected ? "text-accent" : "text-muted-foreground")} />
              ) : null}
              <span>{tab.label}</span>
              {tab.badge ? (
                <span
                  aria-hidden={badgeId ? true : undefined}
                  className={cn(
                    "inline-flex min-w-5 items-center justify-center rounded-full border px-1.5 text-2xs font-bold leading-4 tabular-nums",
                    BADGE_TONES[tab.badgeTone ?? "neutral"]
                  )}
                >
                  {tab.badge}
                </span>
              ) : null}
              {badgeId ? (
                // `hidden`: left out of the tab's name, still read as its description through aria-describedby.
                <span id={badgeId} hidden>
                  {tab.badgeLabel}
                </span>
              ) : null}
            </button>
          );
        })}
      </div>
    </div>
  );
}

/** One tab's panel: always mounted, `hidden` while its tab is not selected, named by its tab. */
export function SubTabPanel({
  idPrefix,
  id,
  selected,
  focusable = false,
  className,
  children
}: {
  idPrefix: string;
  id: string;
  selected: boolean;
  /** Puts the shown panel in the Tab order: only for a panel with nothing focusable in it. */
  focusable?: boolean;
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <div
      role="tabpanel"
      id={subTabPanelId(idPrefix, id)}
      aria-labelledby={subTabId(idPrefix, id)}
      hidden={!selected}
      tabIndex={focusable && selected ? 0 : undefined}
      className={cn(focusable && "rounded-2xl focus-visible:outline-offset-4", className)}
    >
      {children}
    </div>
  );
}
