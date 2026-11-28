"use client";

import { useEffect, useId, useRef, useState, useTransition } from "react";
import { Check, ChevronDown, Sparkles, Loader2 } from "lucide-react";
import { StatusBadge } from "@/components/ui/status-badge";
import { errorKey } from "@/lib/api/client";
import { updateDesiredReplyType } from "@/lib/api/endpoints";
import { useI18n } from "@/lib/i18n/context";

const REPLY_TYPES = [
  "COMFORT",
  "ADVICE",
  "SIMILAR_EXPERIENCES",
  "JUST_BEING_HEARD"
] as const;

type ReplyType = (typeof REPLY_TYPES)[number];

interface DesiredReplyTypeEditorProps {
  letterId: string;
  currentType: ReplyType;
  isAuthor: boolean;
  t?: (key: string, replacements?: Record<string, string>) => string;
  /** Called after the server accepted the change (refetch the letter detail). */
  onUpdated?: (type: ReplyType) => void;
}

/**
 * The author's desired reply type: a menu button whose menu holds one radio item per type (modern-web-guidance: menu,
 * checkable items). Up/Down, Home and End move between the items; Enter, Space or a click chooses one and saves it;
 * Escape closes the menu and Tab leaves it. Choosing or closing puts focus back on the button, which stays focusable
 * (busy, not disabled) while the change is saved.
 */
export function DesiredReplyTypeEditor({
  letterId,
  currentType,
  isAuthor,
  t: propT,
  onUpdated
}: DesiredReplyTypeEditorProps) {
  const { t: contextT } = useI18n();
  const t = propT ?? contextT;
  const id = useId();
  const triggerId = `${id}-trigger`;
  const menuId = `${id}-menu`;
  const helpId = `${id}-help`;
  const [isOpen, setIsOpen] = useState(false);
  const [selectedType, setSelectedType] = useState<ReplyType>(currentType);
  const [isPending, startTransition] = useTransition();
  const [error, setError] = useState<unknown>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const wrapperRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  /** The item to focus once the menu is open: only a keyboard open enters the menu. */
  const enterAt = useRef<number | null>(null);

  useEffect(() => {
    setSelectedType(currentType);
  }, [currentType]);

  useEffect(() => {
    if (!isOpen) return;
    if (enterAt.current !== null) {
      itemRefs.current[enterAt.current]?.focus();
      enterAt.current = null;
    }
    // A press outside closes the menu; focus stays where the press put it.
    const onPointerDown = (event: PointerEvent) => {
      if (!wrapperRef.current?.contains(event.target as Node)) setIsOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [isOpen]);

  if (!isAuthor) {
    return (
      <StatusBadge tone="neutral">
        {t(`replyType.${currentType}`)}
      </StatusBadge>
    );
  }

  const checkedIndex = Math.max(0, REPLY_TYPES.indexOf(selectedType));

  function open(at: number | null) {
    if (isPending) return;
    enterAt.current = at;
    setIsOpen(true);
  }

  function closeToTrigger() {
    setIsOpen(false);
    triggerRef.current?.focus();
  }

  const handleSelect = (type: ReplyType) => {
    closeToTrigger();
    if (type === selectedType) return;

    const previous = selectedType;
    setSelectedType(type);
    setError(null);
    startTransition(async () => {
      try {
        await updateDesiredReplyType(letterId, { desiredReplyType: type });
        onUpdated?.(type);
      } catch (failure) {
        setSelectedType(previous);
        setError(failure);
      }
    });
  };

  function onTriggerKeyDown(event: React.KeyboardEvent<HTMLButtonElement>) {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (isOpen) itemRefs.current[event.key === "ArrowDown" ? 0 : REPLY_TYPES.length - 1]?.focus();
      else open(event.key === "ArrowDown" ? checkedIndex : REPLY_TYPES.length - 1);
    }
  }

  function onMenuKeyDown(event: React.KeyboardEvent<HTMLDivElement>) {
    const items = itemRefs.current.filter((item): item is HTMLButtonElement => item !== null);
    const current = items.indexOf(event.target as HTMLButtonElement);
    let next: number | null = null;
    switch (event.key) {
      case "ArrowDown":
        next = (current + 1) % items.length;
        break;
      case "ArrowUp":
        next = (current - 1 + items.length) % items.length;
        break;
      case "Home":
        next = 0;
        break;
      case "End":
        next = items.length - 1;
        break;
      case "Escape":
        event.preventDefault();
        event.stopPropagation();
        closeToTrigger();
        return;
      case "Tab":
        // Leaves the menu (no trap); the menu closes behind it.
        setIsOpen(false);
        return;
      default:
        return;
    }
    event.preventDefault();
    items[next]?.focus();
  }

  return (
    <div ref={wrapperRef} className="relative inline-block">
      <button
        ref={triggerRef}
        id={triggerId}
        type="button"
        onClick={(event) => {
          if (isOpen) {
            setIsOpen(false);
            return;
          }
          // `detail` is 0 for a click made with Enter or Space: a keyboard open enters the menu.
          open(event.detail === 0 ? checkedIndex : null);
        }}
        onKeyDown={onTriggerKeyDown}
        aria-haspopup="menu"
        aria-expanded={isOpen}
        aria-controls={isOpen ? menuId : undefined}
        aria-describedby={helpId}
        aria-busy={isPending || undefined}
        className="group inline-flex min-h-[44px] items-center gap-1.5 rounded-full border border-border/80 bg-surface px-3 py-1 text-xs font-semibold text-foreground shadow-xs transition-all hover:border-accent hover:bg-muted/50 active:scale-98 aria-busy:cursor-progress"
        aria-label={`${t("letter.changeDesiredReplyType")}: ${t(`replyType.${selectedType}`)}`}
      >
        {isPending ? (
          <Loader2 className="h-3 w-3 animate-spin text-accent" aria-hidden="true" />
        ) : (
          <Sparkles className="h-3 w-3 text-accent" aria-hidden="true" />
        )}
        <span>{t(`replyType.${selectedType}`)}</span>
        <ChevronDown className={`h-3 w-3 text-muted-foreground transition-transform ${isOpen ? "rotate-180" : ""}`} aria-hidden="true" />
      </button>
      {/* Read with the button; shown in the open menu's header. */}
      <span id={helpId} hidden>
        {t("letter.desiredReplyTypeHelp")}
      </span>

      {isOpen && (
        <div className="absolute left-0 mt-2 z-50 w-64 rounded-2xl border border-border/90 bg-surface p-2 shadow-tactile animate-entry">
          <div className="px-2 py-1.5 border-b border-border/50 mb-1" aria-hidden="true">
            <span className="text-2xs font-bold text-foreground block">{t("letter.changeDesiredReplyType")}</span>
            <span className="text-3xs text-muted-foreground block mt-0.5 leading-relaxed">
              {t("letter.desiredReplyTypeHelp")}
            </span>
          </div>

          <div id={menuId} role="menu" aria-labelledby={triggerId} onKeyDown={onMenuKeyDown}>
            <div role="group" aria-label={t("letter.changeDesiredReplyType")} className="space-y-1">
              {REPLY_TYPES.map((type, index) => {
                const isSelected = selectedType === type;
                return (
                  <button
                    key={type}
                    ref={(item) => {
                      itemRefs.current[index] = item;
                    }}
                    type="button"
                    role="menuitemradio"
                    aria-checked={isSelected}
                    tabIndex={-1}
                    onClick={() => handleSelect(type)}
                    className={`w-full min-h-[44px] flex items-center justify-between rounded-xl px-3 py-2 text-xs text-left transition-colors focus-visible:-outline-offset-2 ${
                      isSelected ? "bg-accent/15 text-accent font-bold" : "text-foreground hover:bg-muted focus:bg-muted"
                    }`}
                  >
                    <span>{t(`replyType.${type}`)}</span>
                    {isSelected && <Check className="h-3.5 w-3.5 text-accent shrink-0" aria-hidden="true" />}
                  </button>
                );
              })}
            </div>
          </div>
        </div>
      )}
      {error ? (
        <p role="alert" className="mt-1 text-xs font-semibold text-danger">
          {t(errorKey(error))}
        </p>
      ) : null}
    </div>
  );
}
