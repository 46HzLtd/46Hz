// @vitest-environment jsdom
import { describe, it, expect } from "vitest";
import React, { act } from "react";
import { createRoot } from "react-dom/client";
import {
  TactileIcon,
  StatusBadge,
  Button,
  SubmitButton,
  TactileSelect,
  ICON_REGISTRY
} from "@/components/ui";

describe("Unified UI Assets", () => {
  it("exports all expected design-system primitives", () => {
    expect(Button).toBeDefined();
    expect(SubmitButton).toBeDefined();
    expect(TactileSelect).toBeDefined();
    expect(TactileIcon).toBeDefined();
    expect(StatusBadge).toBeDefined();
    expect(ICON_REGISTRY).toBeDefined();
  });

  it("renders TactileIcon by name", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);

    await act(async () => {
      root.render(<TactileIcon name="languages" className="custom-icon" />);
    });

    const svg = container.querySelector("svg");
    expect(svg).not.toBeNull();
    expect(svg?.classList.contains("custom-icon")).toBe(true);
  });

  it("renders StatusBadge with tone classes", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container);

    await act(async () => {
      root.render(<StatusBadge tone="good">승인됨</StatusBadge>);
    });

    const badge = container.querySelector("span");
    expect(badge).not.toBeNull();
    expect(badge?.textContent).toBe("승인됨");
    expect(badge?.className).toContain("text-emerald-700");
  });
});
