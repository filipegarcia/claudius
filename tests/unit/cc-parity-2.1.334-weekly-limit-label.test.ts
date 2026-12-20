import { describe, expect, test } from "vitest";
import { rateLimitTierLabel } from "@/lib/client/rate-limit-cta";

/**
 * CC 2.1.334 parity — "[VSCode] Fixed the limit-reached banner calling the
 * weekly limit 'weekly Sonnet limit' on Pro and Enterprise plans".
 */
describe("rateLimitTierLabel", () => {
  test("seven_day_sonnet is the weekly limit on Pro and Enterprise", () => {
    expect(rateLimitTierLabel("seven_day_sonnet", "pro")).toBe("weekly limit");
    expect(rateLimitTierLabel("seven_day_sonnet", "enterprise")).toBe("weekly limit");
  });

  test("seven_day_sonnet stays 'weekly Sonnet limit' on Max, Team and unknown plans", () => {
    for (const plan of ["max", "team", undefined, null, ""]) {
      expect(rateLimitTierLabel("seven_day_sonnet", plan)).toBe("weekly Sonnet limit");
    }
  });

  test("capitalized variant for the pill headline", () => {
    expect(rateLimitTierLabel("seven_day_sonnet", "pro", { capitalized: true })).toBe("Weekly limit");
    expect(rateLimitTierLabel("seven_day_sonnet", "max", { capitalized: true })).toBe("Weekly Sonnet limit");
    expect(rateLimitTierLabel("five_hour", "pro", { capitalized: true })).toBe("5-hour limit");
    expect(rateLimitTierLabel("overage", null, { capitalized: true })).toBe("Extra-usage limit");
  });

  test("other tiers are unaffected by the plan", () => {
    for (const plan of ["pro", "enterprise", "max", undefined]) {
      expect(rateLimitTierLabel("seven_day_opus", plan)).toBe("weekly Opus limit");
      expect(rateLimitTierLabel("seven_day", plan)).toBe("weekly limit");
      expect(rateLimitTierLabel("five_hour", plan)).toBe("5-hour limit");
      expect(rateLimitTierLabel("seven_day_overage_included", plan)).toBe("weekly limit (overage incl.)");
    }
  });

  test("missing or unknown type → undefined (callers keep their fallback)", () => {
    expect(rateLimitTierLabel(undefined, "pro")).toBeUndefined();
    expect(rateLimitTierLabel(null, "pro")).toBeUndefined();
    expect(rateLimitTierLabel("future_window", "pro")).toBeUndefined();
  });
});
