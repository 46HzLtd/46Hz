// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("@/lib/api/endpoints", () => ({ liftStaffCodeBan: vi.fn(), listStaffCodeBans: vi.fn() }));
vi.mock("@/lib/guards", () => ({ useAuthErrorHandler: () => () => false }));

import { StaffCodeBans, chanceText } from "@/components/staff-code-bans";
import { ApiError } from "@/lib/api/client";
import { liftStaffCodeBan, listStaffCodeBans } from "@/lib/api/endpoints";
import type { StaffCodeBanItem, StaffCodeBansResponse } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";
import { formatDate, formatDateWithYear } from "@/lib/utils";

const AT = "2026-12-20T01:02:03Z";
const UNTIL = "2027-01-19T01:02:03Z";
const ban = (kind: StaffCodeBanItem["kind"], id: string, more: Partial<StaffCodeBanItem> = {}): StaffCodeBanItem => ({
  kind,
  id,
  wrong: 3,
  lastAt: AT,
  until: UNTIL,
  mine: false,
  ...more
});
const NONE: StaffCodeBansResponse = {
  enabled: true,
  wrong: 0,
  limit: 10,
  closed: false,
  days: 30,
  accounts: 12,
  yearlyChance: 0.00316,
  items: []
};
const SOME: StaffCodeBansResponse = {
  ...NONE,
  wrong: 6,
  items: [
    ban("ADDRESS", "aa", { mine: true }),
    ban("DEVICE", "bb"),
    ban("ACCOUNT", "acc-mina", { wrong: 10, account: { id: "acc-mina", loginId: "mina", displayName: "Mina", role: "MODERATOR" } })
  ]
};

let root: Root;
let container: HTMLDivElement;

async function render(bans: StaffCodeBansResponse) {
  vi.mocked(listStaffCodeBans).mockResolvedValue(bans);
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(
      <I18nProvider locale="en_US">
        <StaffCodeBans />
      </I18nProvider>
    );
  });
  await act(async () => Promise.resolve());
}

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  vi.clearAllMocks();
});

const tr = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const lifts = () => Array.from(container.querySelectorAll("li button")) as HTMLButtonElement[];

async function click(target: HTMLElement | undefined) {
  expect(target).toBeDefined();
  await act(async () => target!.click());
  await act(async () => Promise.resolve());
}

describe("StaffCodeBans", () => {
  it("says how close it is, what the risk is, and that nothing is blocked", async () => {
    await render(NONE);
    expect(container.textContent).toContain(tr("admin.codeBansTotal", { days: "30", limit: "10", wrong: "0" }));
    expect(container.textContent).toContain(tr("admin.codeBansChance", { accounts: "12", chance: "0.3%" }));
    expect(container.textContent).toContain(tr("admin.codeBansEmpty"));
    expect(container.querySelector("button")).toBeNull();
  });

  it("lists what is blocked, without an address, and lifts one", async () => {
    vi.mocked(liftStaffCodeBan).mockResolvedValueOnce({ ...SOME, items: SOME.items.slice(1) });
    await render(SOME);
    const rows = Array.from(container.querySelectorAll("li")).map((row) => row.textContent ?? "");
    expect(rows).toHaveLength(3);
    expect(rows[0]).toContain(`${tr("admin.codeBanKind.ADDRESS")} ${tr("admin.codeBanMine")}`);
    const line = { wrong: "3", time: formatDate(AT, "en_US"), until: formatDateWithYear(UNTIL, "en_US") };
    expect(rows[0]).toContain(tr("admin.codeBanLine", line));
    expect(rows[1]).not.toContain(tr("admin.codeBanMine"));
    // Mina is not blocked, and the line says so.
    expect(rows[2]).toContain(tr("admin.codeBanKind.ACCOUNT", { displayName: "Mina", loginId: "mina" }));
    expect(rows[2]).toContain(tr("admin.codeBanLineAccount", { ...line, wrong: "10" }));
    // Each button says what it is about. Nobody is freed at Mina's: she only starts counting again.
    expect(lifts().map((button) => button.textContent)).toEqual([tr("admin.codeBanLift"), tr("admin.codeBanLift"), tr("admin.codeBanRestart")]);
    expect(new Set(lifts().map((button) => button.getAttribute("aria-label"))).size).toBe(3);
    expect(lifts()[0].getAttribute("aria-label")).toContain(line.time);
    for (const button of container.querySelectorAll("button")) expect(button.className).toContain("min-h-[44px]");

    await click(lifts()[0]);
    expect(liftStaffCodeBan).toHaveBeenCalledWith({ kind: "ADDRESS", id: "aa" });
    expect(container.querySelectorAll("li")).toHaveLength(2);
    expect(container.querySelector('[role="status"]')?.textContent).toBe(tr("admin.codeBansLifted"));
    expect(document.activeElement).toBe(container.querySelector("h2"));
  });

  it("says when it is closed for everybody unknown, also after somebody was freed", async () => {
    const closed = { ...NONE, wrong: 11, closed: true };
    vi.mocked(liftStaffCodeBan).mockRejectedValueOnce(new ApiError(500, "INTERNAL")).mockResolvedValueOnce(closed);
    await render({ ...closed, items: [ban("DEVICE", "bb")] });
    expect(container.textContent).toContain(tr("admin.codeBansClosed", { days: "30", wrong: "11" }));
    await click(lifts()[0]);
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(tr("error.INTERNAL"));
    await click(lifts()[0]);
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(container.querySelector('[role="status"]')?.textContent).toBe(tr("admin.codeBansLiftedStillClosed", { days: "30" }));
    // Nothing is listed, but nobody is told that nothing is blocked.
    expect(container.textContent).not.toContain(tr("admin.codeBansEmpty"));
  });

  it("lets an admin start the count of a colleague again, but not their own", async () => {
    vi.mocked(liftStaffCodeBan).mockResolvedValueOnce(NONE);
    await render({ ...SOME, items: [SOME.items[2]] });
    await click(lifts()[0]);
    expect(liftStaffCodeBan).toHaveBeenCalledWith({ kind: "ACCOUNT", id: "acc-mina" });
    expect(container.querySelector('[role="status"]')?.textContent).toBe(tr("admin.codeBanRestarted"));
    act(() => root.unmount());
    container.remove();

    await render({ ...SOME, items: [{ ...SOME.items[2], mine: true }] });
    expect(container.querySelectorAll("li")).toHaveLength(1);
    expect(lifts()).toHaveLength(0);
  });

  it("only says that it is off when it is", async () => {
    await render({ ...SOME, enabled: false });
    expect(container.textContent).toContain(tr("admin.codeBansOff"));
    expect(container.querySelector("li, button")).toBeNull();
  });

  it("never calls a chance zero", () => {
    expect(chanceText(0, "en_US")).toBe("0%");
    expect(chanceText(0.00001, "en_US")).toBe("< 0.01%");
    expect(chanceText(0.000264, "en_US")).toBe("0.03%");
    expect(chanceText(0.0026, "en_US")).toBe("0.3%");
    expect(chanceText(0.026, "ko_KR")).toBe("2.6%");
    expect(chanceText(0.234, "en_US")).toBe("23%");
  });
});
