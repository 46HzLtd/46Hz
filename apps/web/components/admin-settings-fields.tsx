"use client";

import type { ReactNode } from "react";
import { NumberInput } from "@/components/ui/number-input";
import type { Bounds, SystemSettings } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

export type SettingsFieldElement = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;

export type NumberSetting = {
  [K in keyof SystemSettings]: SystemSettings[K] extends number ? K : never;
}[keyof SystemSettings];

/** What the settings form lends to a part of it that lives in a file of its own. */
export interface SettingsFields {
  /** What the server runs with. */
  baseline: SystemSettings;
  /** What is being edited. */
  draft: SystemSettings;
  disabled: boolean;
  /** Changes values of the draft. */
  patch: (values: Partial<SystemSettings>) => void;
  bound: (name: keyof SystemSettings) => Bounds | undefined;
  /** `{min}` and `{max}` for copy that states a bound. */
  replacements: (name: keyof SystemSettings, step?: number) => Record<string, string>;
  isInvalid: (name: string) => boolean;
  /** Validates a field when it is left, and while it is marked invalid also when it changes. */
  events: (name: string) => {
    onBlur: (event: React.FocusEvent<SettingsFieldElement>) => void;
    onInput: (event: React.FormEvent<SettingsFieldElement>) => void;
    "aria-invalid": true | undefined;
  };
}

export const FIELD_INPUT =
  "w-full min-h-[48px] rounded-xl border border-input bg-surface px-3.5 py-2.5 text-base text-foreground transition-colors hover:border-accent/55 focus:border-accent disabled:cursor-not-allowed disabled:opacity-60 validated-field";
export const FIELD_HINT = "text-sm leading-relaxed text-muted-foreground";
/** The name of a thing in the margin, the thing itself beside it; on a phone below it. */
export const MARGIN_GRID = "grid gap-x-10 gap-y-1.5 md:grid-cols-[9rem_minmax(0,1fr)]";

/** `htmlFor`: the control the name belongs to, when there is one. */
export function SettingsRow({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) {
  const Name = htmlFor ? "label" : "p";
  return (
    <div className={MARGIN_GRID}>
      <Name htmlFor={htmlFor} className="text-base text-foreground md:pt-3">
        {label}
      </Name>
      <div className="min-w-0 max-w-xl space-y-2">{children}</div>
    </div>
  );
}

/** A number of the draft, within what `PUT` accepts. */
export function NumberSettingRow({
  fields,
  name,
  labelKey,
  hint,
  step = 1,
  needed
}: {
  fields: SettingsFields;
  name: NumberSetting;
  labelKey: string;
  hint: ReactNode;
  step?: number;
  /** Why `0` will not do right now. */
  needed?: string | false;
}) {
  const { t } = useI18n();
  const range = fields.bound(name);
  const replacements = fields.replacements(name, step);
  const value = fields.draft[name];
  return (
    <SettingsRow label={t(labelKey, replacements)} htmlFor={name}>
      <NumberInput
        id={name}
        name={name}
        required
        min={needed ? step : range?.min}
        max={range?.max}
        step={step}
        disabled={fields.disabled}
        value={value}
        emptyValue={range?.min}
        onValueChange={(next) => fields.patch({ [name]: next })}
        aria-describedby={cn(`${name}-desc`, fields.isInvalid(name) && `${name}-error`)}
        {...fields.events(name)}
        className={cn(FIELD_INPUT, "max-w-[12rem] tabular-nums", fields.isInvalid(name) && "user-invalid-fallback")}
      />
      {/* Right after the input: the stylesheet shows `.field-error-msg` only as the invalid field's next sibling. */}
      <p id={`${name}-error`} className="field-error-msg text-sm text-danger">
        {needed && value === 0 ? needed : t("admin.settingsNumberRangeError", replacements)}
      </p>
      <p id={`${name}-desc`} className={FIELD_HINT}>
        {hint}
      </p>
    </SettingsRow>
  );
}
