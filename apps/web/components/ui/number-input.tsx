"use client";

import { useState } from "react";
import { flushSync } from "react-dom";

export interface NumberInputProps extends Omit<React.ComponentProps<"input">, "type" | "value" | "onChange" | "min" | "step"> {
  value: number;
  min?: number;
  /** Paces the arrows. A value between two steps is as good as any other. */
  step?: number;
  /** What an emptied field stands for. */
  emptyValue?: number;
  onValueChange: (value: number) => void;
}

/**
 * A number field that leaves alone what is being typed. The browser reads no number in an emptied field, nor in "3." on
 * the way to "3.3"; writing the value back at that moment would take the dot away, or put a digit in front of the next
 * one. The field shows its number again once it is left.
 */
export function NumberInput({ value, min, step = 1, emptyValue = 0, onValueChange, onBlur, ...input }: NumberInputProps) {
  /** The text as typed, and the number it stands for: a number set from elsewhere since then ends it. */
  const [typed, setTyped] = useState<{ text: string; value: number } | null>(null);
  const steps = (value - (min ?? 0)) / step;
  // The browser would call a value between two steps invalid, and the stylesheet paint it red.
  const onStep = Math.abs(steps - Math.round(steps)) < 1e-6;
  return (
    <input
      {...input}
      type="number"
      min={min}
      step={onStep ? step : "any"}
      value={typed?.value === value ? typed.text : value}
      onChange={(event) => {
        const { value: text, validity } = event.target;
        const next = text !== "" ? Number(text) : validity.badInput ? value : emptyValue;
        setTyped({ text, value: next });
        if (next !== value) onValueChange(next);
      }}
      onBlur={(event) => {
        // Whoever checks the field when it is left finds the number in it.
        flushSync(() => setTyped(null));
        onBlur?.(event);
      }}
    />
  );
}
