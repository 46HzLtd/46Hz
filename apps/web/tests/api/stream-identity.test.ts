import { describe, expect, it } from "vitest";
import { streamIdentity } from "@/lib/events/provider";

describe("event stream identity", () => {
  it("is null until a session exists", () => {
    expect(streamIdentity({ status: "loading", user: { id: "u1" }, staffRole: null })).toBeNull();
    expect(streamIdentity({ status: "ready", user: null, staffRole: null })).toBeNull();
  });

  it("changes when another staff account with the same role signs in, so the old account's stream ends", () => {
    const first = streamIdentity({ status: "ready", user: null, staffRole: "ADMIN", staff: { id: "acc-1" } });
    const second = streamIdentity({ status: "ready", user: null, staffRole: "ADMIN", staff: { id: "acc-2" } });
    expect(first).not.toBeNull();
    expect(second).not.toBe(first);
  });

  it("changes with the role, and ignores an account without a staff role", () => {
    const admin = streamIdentity({ status: "ready", user: { id: "u1" }, staffRole: "ADMIN", staff: { id: "acc-1" } });
    const moderator = streamIdentity({ status: "ready", user: { id: "u1" }, staffRole: "MODERATOR", staff: { id: "acc-1" } });
    expect(moderator).not.toBe(admin);
    expect(streamIdentity({ status: "ready", user: { id: "u1" }, staffRole: null, staff: { id: "acc-1" } })).toBe(
      streamIdentity({ status: "ready", user: { id: "u1" }, staffRole: null, staff: null })
    );
  });
});
