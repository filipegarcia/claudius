import { describe, expect, test } from "vitest";
import { HOOK_EVENTS, HOOK_EVENT_NAMES } from "@/lib/shared/hook-events";
import { formatPlanUtilization, preciseField } from "@/lib/shared/plan-usage";

describe("Interrupt hook event (SDK 0.3.335)", () => {
  test("is mirrored in HOOK_EVENT_NAMES with a non-blocking session row", () => {
    expect(HOOK_EVENT_NAMES).toContain("Interrupt");
    const spec = HOOK_EVENTS.find((e) => e.name === "Interrupt");
    expect(spec?.category).toBe("session");
    expect(spec?.canBlock).toBeFalsy();
    expect(spec?.description).toMatch(/source/);
  });
});

describe("preciseField", () => {
  test("passes a finite number through as utilizationPrecise", () => {
    expect(preciseField({ utilization_precise: 42.7 })).toEqual({ utilizationPrecise: 42.7 });
    expect(preciseField({ utilization_precise: 0 })).toEqual({ utilizationPrecise: 0 });
  });
  test("omits the key when absent, null or not finite", () => {
    expect(preciseField({})).toEqual({});
    expect(preciseField({ utilization_precise: null })).toEqual({});
    expect(preciseField({ utilization_precise: Number.NaN })).toEqual({});
    expect(preciseField(null)).toEqual({});
    expect(preciseField(undefined)).toEqual({});
  });
});

describe("formatPlanUtilization", () => {
  test("prefers the one-decimal precise value", () => {
    expect(formatPlanUtilization(43, 42.7)).toBe("42.7%");
    expect(formatPlanUtilization(43, 99.95)).toMatch(/^(99\.9|100\.0)%$/);
  });
  test("falls back to the rounded whole utilization", () => {
    expect(formatPlanUtilization(42.6)).toBe("43%");
    expect(formatPlanUtilization(42.6, null)).toBe("43%");
  });
  test("clamps at 0–100 (CC 2.1.299 parity)", () => {
    expect(formatPlanUtilization(112)).toBe("100%");
    expect(formatPlanUtilization(112, 112.4)).toBe("100.0%");
    expect(formatPlanUtilization(-3)).toBe("0%");
  });
  test("no data reads as a dash", () => {
    expect(formatPlanUtilization(null)).toBe("—");
    expect(formatPlanUtilization(undefined, undefined)).toBe("—");
  });
});
