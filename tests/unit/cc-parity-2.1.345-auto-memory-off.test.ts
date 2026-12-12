import { describe, expect, it } from "vitest";
import { autoMemoryValueFor, effectiveAutoMemory, isAutoMemoryOn } from "@/lib/shared/auto-memory-setting";
import { applySettingsPatch, diffSettings } from "@/lib/shared/settings-patch";

/**
 * CC 2.1.345 — turning auto-memory off on /settings must actually turn it
 * off. Absent `autoMemoryEnabled` means ON (or whatever a lower-precedence
 * file says), so the toggle reads absent as inherited and writes an explicit
 * boolean either way.
 */
describe("auto-memory toggle (CC 2.1.345)", () => {
  it("reads an absent key as on", () => {
    expect(isAutoMemoryOn(undefined)).toBe(true);
    expect(isAutoMemoryOn(true)).toBe(true);
    expect(isAutoMemoryOn(false)).toBe(false);
  });

  it("stores an explicit boolean for both states", () => {
    expect(autoMemoryValueFor(false)).toBe(false);
    expect(autoMemoryValueFor(true)).toBe(true);
  });

  it("unchecking from the default writes autoMemoryEnabled: false to the file", () => {
    const baseline = { model: "opus" };
    const next = { ...baseline, autoMemoryEnabled: autoMemoryValueFor(false) };
    const patch = diffSettings(baseline, next);
    expect(patch).toEqual({ set: { autoMemoryEnabled: false }, unset: [] });
    const written = applySettingsPatch<Record<string, unknown>>({ model: "opus" }, patch);
    expect(written).toEqual({ model: "opus", autoMemoryEnabled: false });
    expect(isAutoMemoryOn(written.autoMemoryEnabled)).toBe(false);
  });

  it("re-checking writes true", () => {
    const baseline = { autoMemoryEnabled: false };
    const patch = diffSettings(baseline, { autoMemoryEnabled: autoMemoryValueFor(true) });
    expect(patch).toEqual({ set: { autoMemoryEnabled: true }, unset: [] });
  });

  describe("effectiveAutoMemory", () => {
    const scopes = (user: object, project: object, local: object) => [
      { scope: "user" as const, settings: user },
      { scope: "project" as const, settings: project },
      { scope: "local" as const, settings: local },
    ];

    it("defaults to on when no file sets the key", () => {
      for (const s of ["user", "project", "local"] as const) {
        expect(effectiveAutoMemory(s, scopes({}, {}, {}), undefined)).toBe(true);
      }
    });

    it("uses the tab's own draft value when set", () => {
      expect(effectiveAutoMemory("user", scopes({}, {}, {}), false)).toBe(false);
      expect(effectiveAutoMemory("project", scopes({ autoMemoryEnabled: false }, {}, {}), true)).toBe(true);
    });

    it("a Project tab with no key inherits the user file's false", () => {
      expect(effectiveAutoMemory("project", scopes({ autoMemoryEnabled: false }, {}, {}), undefined)).toBe(false);
    });

    it("a Local tab inherits the nearest lower file (project before user)", () => {
      expect(
        effectiveAutoMemory("local", scopes({ autoMemoryEnabled: false }, { autoMemoryEnabled: true }, {}), undefined),
      ).toBe(true);
      expect(effectiveAutoMemory("local", scopes({ autoMemoryEnabled: false }, {}, {}), undefined)).toBe(false);
    });

    it("ignores higher-precedence files (the override note covers those)", () => {
      expect(effectiveAutoMemory("user", scopes({}, { autoMemoryEnabled: false }, {}), undefined)).toBe(true);
    });
  });
});
