// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/admin/moderation-log"
}));
vi.mock("@/lib/api/endpoints", () => ({ getModerationLog: vi.fn() }));
const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: "MODERATOR",
  staff: null,
  isSysAdmin: false,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminModerationLogView, eventActor } from "@/components/views/AdminModerationLogView";
import { getModerationLog } from "@/lib/api/endpoints";
import type { ModerationEventDto } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";

const base = {
  action: "MODERATE",
  createdAt: "2026-11-15T01:00:00Z",
  newStatus: "APPROVED",
  previousStatus: "PENDING",
  reason: null,
  targetId: "letter-1",
  targetType: "LETTER"
} as unknown as Omit<ModerationEventDto, "id" | "actorRole">;

let root: Root;
let container: HTMLDivElement;

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  vi.clearAllMocks();
});

const tr = (key: string) => translate("en_US", key);

describe("moderation log actors", () => {
  it("names the acting account, falls back to the role for older rows and says the system for automatic ones", async () => {
    vi.mocked(getModerationLog).mockResolvedValue({
      items: [
        { ...base, id: "named", actorRole: "ADMIN", actorId: "acc-1", actorName: "Dev admin" },
        { ...base, id: "older", actorRole: "MODERATOR", actorId: null, actorName: null },
        { ...base, id: "pre-account-server", actorRole: "MODERATOR" },
        { ...base, id: "system", actorRole: "SYSTEM", actorId: null, actorName: null }
      ]
    } as never);
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await act(async () => {
      root.render(
        <I18nProvider locale="en_US">
          <AdminModerationLogView />
        </I18nProvider>
      );
    });
    await act(async () => Promise.resolve());
    const articles = Array.from(container.querySelectorAll("article"));
    expect(articles).toHaveLength(4);
    expect(articles[0].textContent).toContain("Dev admin");
    expect(articles[0].textContent).toContain(tr("admin.roleAdmin"));
    expect(articles[1].textContent).toContain(tr("admin.roleModerator"));
    expect(articles[2].textContent).toContain(tr("admin.roleModerator"));
    expect(articles[3].textContent).toContain(tr("admin.actorSystem"));
    for (const article of articles) expect(article.textContent).toContain(tr("admin.logActorLabel"));
  });

  it("never shows a name without an account id", () => {
    expect(eventActor({ actorRole: "ADMIN", actorId: null, actorName: "stale" })).toEqual({ name: null, roleKey: "admin.roleAdmin" });
    expect(eventActor({ actorRole: "SYSTEM", actorId: "x", actorName: "x" }).name).toBeNull();
  });
});
