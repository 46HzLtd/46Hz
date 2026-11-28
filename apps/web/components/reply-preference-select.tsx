"use client";

import { useEffect, useId, useState, useTransition } from "react";
import { TactileSelect } from "@/components/ui/tactile-select";
import { errorKey } from "@/lib/api/client";
import type { ReplyType, UserProfile } from "@/lib/api/types.gen";
import { updatePreferences } from "@/lib/api/endpoints";
import { useI18n } from "@/lib/i18n/context";

type Option = {
  value: string;
  label: string;
};

/**
 * The preferred reply type on `/settings`: a select-only combobox (TactileSelect) named by the visible label next to
 * it. A change is saved at once; while it saves, the control keeps its focus (busy, never disabled), and a failed save
 * puts the previous value back and says why (`role=alert`, linked to the control while it shows).
 */
export function ReplyPreferenceSelect({
  value,
  options,
  label,
  labelledBy,
  onUpdated
}: {
  value: string;
  options: Option[];
  /** The control's name when no visible label is given through `labelledBy`. */
  label: string;
  /** Id of the visible label that names the control. */
  labelledBy?: string;
  /** Receives the updated profile (e.g. SessionProvider setUser). */
  onUpdated?: (user: UserProfile | null) => void;
}) {
  const { t } = useI18n();
  const [current, setCurrent] = useState(value);
  const [error, setError] = useState<unknown>(null);
  const [isPending, startTransition] = useTransition();
  const errorId = `${useId()}-error`;

  useEffect(() => {
    setCurrent(value);
  }, [value]);

  function handleChange(next: string) {
    if (next === current) return;
    const previous = current;
    setCurrent(next);
    setError(null);

    startTransition(async () => {
      try {
        const result = await updatePreferences({ preferredReplyType: next as ReplyType });
        onUpdated?.(result.user);
      } catch (failure) {
        setCurrent(previous);
        setError(failure);
      }
    });
  }

  return (
    <div className="flex flex-col items-end gap-1.5">
      <TactileSelect
        name="preferredReplyType"
        icon="heart-handshake"
        value={current}
        options={options}
        ariaLabel={label}
        ariaLabelledBy={labelledBy}
        ariaDescribedBy={error ? errorId : undefined}
        busy={isPending}
        onChange={handleChange}
        className="min-w-48 sm:min-w-56"
      />
      {error ? (
        <p id={errorId} role="alert" className="text-xs font-semibold text-danger">
          {t(errorKey(error))}
        </p>
      ) : null}
    </div>
  );
}
