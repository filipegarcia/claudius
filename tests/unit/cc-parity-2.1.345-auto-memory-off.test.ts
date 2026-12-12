import { describe, expect, it } from "vitest";
import { autoMemoryValueFor, isAutoMemoryOn } from "@/lib/shared/auto-memory-setting";
import { applySettingsPatch, diffSettings } from "@/lib/shared/settings-patch";

/**
 * CC 2.1.345 — turning auto-memory off on /settings must actually turn it
 * off. Absent `autoMemoryEnabled` means ON, so the toggle reads absent as on
 * and unchecking writes an explicit `false`.
 */
describe("auto-memory toggle (CC 2.1.345)", () => {
  it("reads an absent key as on", () => {
    expect(isAutoMemoryOn(undefined)).toBe(true);
    expect(isAutoMemoryOn(true)).toBe(true);
    expect(isAutoMemoryOn(false)).toBe(false);
  });

  it("unchecking stores false; checking drops the key", () => {
    expect(autoMemoryValueFor(false)).toBe(false);
    expect(autoMemoryValueFor(true)).toBeUndefined();
  });

  it("unchecking from the default writes autoMemoryEnabled: false to the file", () => {
    const baseline = { model: "opus" };
    const next = { ...baseline, autoMemoryEnabled: autoMemoryValueFor(false) };
    const patch = diffSettings(baseline, next);
    expect(patch).toEqual({ set: { autoMemoryEnabled: false }, unset: [] });
    const written = applySettingsPatch({ model: "opus" }, patch);
    expect(written).toEqual({ model: "opus", autoMemoryEnabled: false });
    expect(isAutoMemoryOn(written.autoMemoryEnabled)).toBe(false);
  });

  it("re-checking removes the explicit false so the default (on) applies", () => {
    const baseline = { autoMemoryEnabled: false };
    const next: Record<string, unknown> = { autoMemoryEnabled: autoMemoryValueFor(true) };
    const patch = diffSettings(baseline, next);
    expect(patch).toEqual({ set: {}, unset: ["autoMemoryEnabled"] });
    const written = applySettingsPatch({ autoMemoryEnabled: false } as Record<string, unknown>, patch);
    expect(written).toEqual({});
    expect(isAutoMemoryOn(written.autoMemoryEnabled)).toBe(true);
  });
});
