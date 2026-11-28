import { describe, expect, it } from "vitest";
import { dictionaries } from "@/locales";
import { CRISIS_HOTLINES, primaryHotline, visibleHotlines } from "@/lib/resources/hotlines";

describe("bundled crisis hotlines", () => {
  it("contain exactly the Korean and Mainland China numbers, in order", () => {
    expect(CRISIS_HOTLINES.map((entry) => `${entry.region} ${entry.number}`)).toEqual([
      "KR 109",
      "KR 1393",
      "KR 1577-0199",
      "KR 1388",
      "KR 1588-9191",
      "KR 1588-5644",
      "CN 400-161-9995",
      "CN 12355",
      "CN 010-82951332"
    ]);
    for (const entry of CRISIS_HOTLINES) expect(entry.tel).toBe(entry.number.replace(/-/g, ""));
  });

  it("use locale keys that exist in every catalog", () => {
    for (const entry of CRISIS_HOTLINES) {
      for (const key of [entry.titleKey, entry.subtitleKey, entry.hoursKey, entry.descriptionKey, entry.regionLabelKey]) {
        for (const dictionary of Object.values(dictionaries)) {
          expect(dictionary as Record<string, string>, `${entry.id} ${key}`).toHaveProperty([key]);
        }
      }
    }
  });

  it("hide China unless enabled and expose one primary per region", () => {
    expect(visibleHotlines(false).every((entry) => entry.region === "KR")).toBe(true);
    expect(visibleHotlines(true)).toHaveLength(9);
    expect(visibleHotlines(true, "CN")).toHaveLength(3);
    expect(primaryHotline("KR").number).toBe("109");
    expect(primaryHotline("CN").number).toBe("400-161-9995");
  });
});
