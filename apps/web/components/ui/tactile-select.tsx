"use client";

import { useState, useRef, useEffect, useId } from "react";
import { Check, ChevronDown } from "lucide-react";
import { cn } from "@/lib/utils";
import { TactileIcon, type TactileIconName } from "@/components/ui/icon";

/** Icons are registry names; component values are accepted for client-only callers (never across the RSC boundary). */
export type TactileSelectIcon =
  | TactileIconName
  | React.ComponentType<{ className?: string }>;

export interface TactileSelectOption {
  value: string;
  label: string;
  description?: string;
  icon?: TactileSelectIcon;
  /** The option label's language (`ko-KR`), e.g. for language names written in their own language. */
  lang?: string;
}

export interface TactileSelectProps {
  /** Id of the focusable trigger (so `<label htmlFor={id}>` focuses it); the hidden input gets `${id}-value`. */
  id?: string;
  name: string;
  defaultValue?: string;
  value?: string;
  onChange?: (value: string) => void;
  options: TactileSelectOption[];
  /** The control's name when no visible label names it (prefer `ariaLabelledBy` when one does). */
  ariaLabel?: string;
  /** Id(s) of the visible text that names the control. */
  ariaLabelledBy?: string;
  /** Id(s) of a hint, or of an error while it shows, read with the control. */
  ariaDescribedBy?: string;
  icon?: TactileSelectIcon;
  disabled?: boolean;
  /**
   * A change is being saved: the trigger keeps its focus and its value (`aria-busy`) but does not open, so no second
   * change races the first. Unlike `disabled`, focus never drops to the page.
   */
  busy?: boolean;
  /**
   * `field` (default): a full-width field that shows the chosen label. `icon`: a round 44×44 button that shows the
   * chosen option's icon (its label is read by screen readers), with the list opening under its end edge.
   */
  variant?: "field" | "icon";
  className?: string;
  required?: boolean;
}

function renderTactileSelectIcon(
  icon: TactileSelectIcon | undefined,
  className?: string
) {
  if (!icon) return null;
  if (typeof icon === "string") {
    return <TactileIcon name={icon} className={className} />;
  }
  const IconComp = icon;
  return <IconComp className={className} aria-hidden="true" />;
}

export function TactileSelect({
  id,
  name,
  defaultValue,
  value,
  onChange,
  options,
  ariaLabel,
  ariaLabelledBy,
  ariaDescribedBy,
  icon: leadingIcon,
  disabled = false,
  busy = false,
  variant = "field",
  className,
  required = false
}: TactileSelectProps) {
  const iconOnly = variant === "icon";
  const generatedId = useId();
  const selectId = id || generatedId;
  const listboxId = `${selectId}-listbox`;
  const optionId = (index: number) => `${selectId}-option-${index}`;

  const initialValue =
    value !== undefined ? value : (defaultValue ?? options[0]?.value ?? "");
  const [current, setCurrent] = useState<string>(initialValue);
  const [menuOpen, setMenuOpen] = useState(false);
  const [highlightedIndex, setHighlightedIndex] = useState<number>(-1);
  const highlightedIndexRef = useRef<number>(-1);

  const dropdownRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  // Sync controlled value prop
  useEffect(() => {
    if (value !== undefined) {
      setCurrent(value);
    }
  }, [value]);

  // Click outside listener
  useEffect(() => {
    function handleClickOutside(event: MouseEvent) {
      if (dropdownRef.current && !dropdownRef.current.contains(event.target as Node)) {
        setMenuOpen(false);
      }
    }
    document.addEventListener("mousedown", handleClickOutside);
    return () => document.removeEventListener("mousedown", handleClickOutside);
  }, []);

  function updateHighlightedIndex(next: number | ((prev: number) => number)) {
    setHighlightedIndex((prev) => {
      const computed = typeof next === "function" ? next(prev) : next;
      highlightedIndexRef.current = computed;
      return computed;
    });
  }

  // Sync highlighted item with current selection when menu opens
  useEffect(() => {
    if (menuOpen && highlightedIndexRef.current < 0) {
      const idx = options.findIndex((opt) => opt.value === current);
      updateHighlightedIndex(idx >= 0 ? idx : 0);
    } else if (!menuOpen) {
      highlightedIndexRef.current = -1;
      setHighlightedIndex(-1);
    }
  }, [menuOpen, current, options]);

  function handleSelect(nextVal: string) {
    setCurrent(nextVal);
    setMenuOpen(false);
    onChange?.(nextVal);
    triggerRef.current?.focus();
  }

  function handleKeyDown(e: React.KeyboardEvent<HTMLButtonElement>) {
    if (disabled) return;
    if (busy) {
      // Saving: Tab still leaves, but nothing opens or changes until the save settles.
      if (e.key !== "Tab") e.preventDefault();
      return;
    }

    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (!menuOpen) {
        setMenuOpen(true);
        const idx = options.findIndex((opt) => opt.value === current);
        const nextIdx = idx >= 0 ? (idx + 1) % options.length : 0;
        updateHighlightedIndex(nextIdx);
      } else {
        updateHighlightedIndex((prev) => (prev + 1) % options.length);
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (!menuOpen) {
        setMenuOpen(true);
        const idx = options.findIndex((opt) => opt.value === current);
        const nextIdx =
          idx >= 0 ? (idx - 1 + options.length) % options.length : options.length - 1;
        updateHighlightedIndex(nextIdx);
      } else {
        updateHighlightedIndex((prev) => (prev - 1 + options.length) % options.length);
      }
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      if (!menuOpen) {
        setMenuOpen(true);
      } else {
        const targetIdx = highlightedIndexRef.current;
        if (targetIdx >= 0 && targetIdx < options.length && options[targetIdx]) {
          handleSelect(options[targetIdx].value);
        }
      }
    } else if (e.key === "Escape") {
      if (menuOpen) e.preventDefault();
      setMenuOpen(false);
    } else if (e.key === "Home") {
      e.preventDefault();
      if (menuOpen) updateHighlightedIndex(0);
    } else if (e.key === "End") {
      e.preventDefault();
      if (menuOpen) updateHighlightedIndex(options.length - 1);
    } else if (e.key === "Tab") {
      setMenuOpen(false);
    }
  }

  const selectedOption = options.find((opt) => opt.value === current) ?? options[0];
  const activeIcon = selectedOption?.icon ?? leadingIcon;
  const activeDescendant =
    menuOpen && highlightedIndex >= 0 && highlightedIndex < options.length ? optionId(highlightedIndex) : undefined;

  return (
    <div className={cn("relative", iconOnly ? "inline-flex" : "w-full", className)} ref={dropdownRef}>
      {/* Hidden input so native form submissions / FormData still carry the value */}
      <input
        type="hidden"
        id={`${selectId}-value`}
        name={name}
        value={current}
        required={required}
      />

      {/* Tactile trigger button (focus target of <label htmlFor={id}>) */}
      <button
        id={selectId}
        ref={triggerRef}
        type="button"
        role="combobox"
        aria-expanded={menuOpen}
        aria-haspopup="listbox"
        aria-controls={listboxId}
        aria-activedescendant={activeDescendant}
        aria-label={ariaLabelledBy ? undefined : ariaLabel}
        aria-labelledby={ariaLabelledBy}
        aria-describedby={ariaDescribedBy}
        aria-busy={busy || undefined}
        disabled={disabled}
        onClick={() => {
          if (!busy) setMenuOpen((prev) => !prev);
        }}
        onKeyDown={handleKeyDown}
        className={cn(
          iconOnly
            ? "min-h-[44px] min-w-[44px] inline-flex items-center justify-center rounded-full border bg-surface/90 px-3.5 text-xs font-medium text-foreground transition-all select-none shadow-2xs hover:bg-muted/60 active:scale-95"
            : "w-full min-h-[44px] flex items-center justify-between px-3.5 py-2.5 rounded-xl border bg-background/60 text-sm font-medium text-foreground transition-all select-none shadow-2xs hover:bg-muted/40",
          "focus-visible:border-accent",
          disabled && "opacity-50 cursor-not-allowed",
          busy && "cursor-progress",
          menuOpen ? "border-accent ring-2 ring-accent/20 bg-background" : "border-input"
        )}
      >
        {iconOnly ? (
          <>
            {renderTactileSelectIcon(activeIcon, "h-4 w-4 text-foreground/85 shrink-0")}
            {/* The chosen value, read as the combobox value; the icon alone shows it on screen. */}
            <span className="sr-only" lang={selectedOption?.lang}>
              {selectedOption?.label ?? current}
            </span>
          </>
        ) : (
          <>
            <span className="flex items-center gap-2.5 truncate">
              {renderTactileSelectIcon(activeIcon, "h-4 w-4 text-accent/80 shrink-0")}
              <span className="truncate font-medium text-foreground" lang={selectedOption?.lang}>
                {selectedOption?.label ?? current}
              </span>
            </span>
            <ChevronDown
              className={cn(
                "h-4 w-4 text-muted-foreground transition-transform duration-200 shrink-0 ml-2",
                menuOpen && "rotate-180 text-accent"
              )}
              aria-hidden="true"
            />
          </>
        )}
      </button>

      {/* Floating tactile listbox */}
      {menuOpen && (
        <div
          id={listboxId}
          role="listbox"
          aria-label={ariaLabelledBy ? undefined : ariaLabel}
          aria-labelledby={ariaLabelledBy}
          className={cn(
            "animate-entry absolute mt-1.5 rounded-2xl border border-border/80 bg-surface p-1.5 shadow-tactile z-50 max-h-60 overflow-y-auto",
            iconOnly ? "right-0 top-full w-52" : "left-0 right-0 w-full"
          )}
        >
          {options.map((option, index) => {
            const isSelected = option.value === current;
            const isHighlighted = index === highlightedIndex;

            return (
              <button
                key={option.value}
                id={optionId(index)}
                type="button"
                role="option"
                tabIndex={-1}
                lang={option.lang}
                aria-selected={isSelected}
                onClick={() => handleSelect(option.value)}
                onMouseEnter={() => updateHighlightedIndex(index)}
                className={cn(
                  "w-full flex items-center justify-between min-h-[44px] px-3.5 py-2.5 rounded-xl text-left text-sm transition-colors cursor-pointer",
                  isHighlighted && !isSelected && "bg-muted/60 text-foreground",
                  isHighlighted && "outline-2 -outline-offset-2 outline-focus-ring",
                  isSelected
                    ? "bg-accent/15 text-accent font-semibold"
                    : "text-foreground hover:bg-muted/40"
                )}
              >
                <span className="flex items-center gap-2.5 truncate">
                  {renderTactileSelectIcon(
                    option.icon,
                    cn("h-4 w-4 shrink-0", isSelected ? "text-accent" : "text-muted-foreground")
                  )}
                  <span className={iconOnly ? "whitespace-nowrap" : "truncate"}>{option.label}</span>
                </span>
                {isSelected && (
                  <Check className="h-4 w-4 text-accent shrink-0 ml-2" aria-hidden="true" />
                )}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
