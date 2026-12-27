// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import React, { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { NumberInput } from "@/components/ui/number-input";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let container: HTMLDivElement;
let current = 0;
let setOutside: (value: number) => void;
let leftWith: string | null = null;

function Field({ start, step }: { start: number; step?: number }) {
  const [value, setValue] = useState(start);
  current = value;
  setOutside = setValue;
  return (
    <NumberInput
      aria-label="price"
      min={0}
      step={step}
      required
      value={value}
      onValueChange={setValue}
      onBlur={(event) => {
        leftWith = event.currentTarget.value;
      }}
    />
  );
}

const input = () => container.querySelector("input") as HTMLInputElement;
/** As the browser reports it: "3." and "" both read as no number, the first one as bad input. */
async function type(value: string, badInput = false) {
  await act(async () => {
    Object.defineProperty(input(), "validity", { configurable: true, value: { badInput } });
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input(), value);
    input().dispatchEvent(new Event("input", { bubbles: true }));
  });
}

beforeEach(() => {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  leftWith = null;
});
afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

describe("NumberInput", () => {
  it("does not write into the field while a number is being typed", async () => {
    await act(async () => root.render(<Field start={0} />));
    await type("3");
    expect(current).toBe(3);
    // "3.": no number yet. The last one stands, and nothing is put back into the field.
    await type("", true);
    expect(current).toBe(3);
    expect(input().value).toBe("");
    await type("3.3");
    expect(current).toBe(3.3);
  });

  it("lets a field be emptied and typed anew, and shows its number once it is left", async () => {
    await act(async () => root.render(<Field start={60} />));
    await type("");
    expect(current).toBe(0);
    expect(input().value).toBe("");
    await act(async () => input().dispatchEvent(new FocusEvent("focusout", { bubbles: true })));
    expect(input().value).toBe("0");
    // Whoever checks the field when it is left already finds the number.
    expect(leftWith).toBe("0");
  });

  it("takes a value between two steps for what it is", async () => {
    await act(async () => root.render(<Field start={0.7} step={0.1} />));
    expect(input().step).toBe("0.1");
    await type("0.75");
    expect(input().step).toBe("any");
    await type("0.8");
    expect(input().step).toBe("0.1");
    await act(async () => root.render(<Field start={0} />));
    expect(input().step).toBe("any");
    await type("12");
    expect(input().step).toBe("1");
  });

  it("follows a number set from elsewhere", async () => {
    await act(async () => root.render(<Field start={5} />));
    await type("12");
    await act(async () => setOutside(5));
    expect(input().value).toBe("5");
  });
});
