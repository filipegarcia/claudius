import { describe, expect, it } from "vitest";
import { autoMemoryValueFor, effectiveAutoMemory, isAutoMemoryOn } from "@/lib/shared/auto-memory-setting";
import { applySettingsPatch, diffSettings } from "@/lib/shared/settings-patch";

/**
 * CC 2.1.345 — turning auto-memory off on /settings must actually turn it
 * off. Absent `autoMemoryEnabled` means ON (or whatever a lower-precedence
 * file says), so the toggle reads absent as inherited. Unchecking writes
 * `false`; checking removes the key unless it must override an inherited
 * `false`, in which case it writes `true`.
 */
describe("auto-memory toggle (CC 2.1.345)", () => {
  it("reads an absent key as on", () => {
    expect(isAutoMemoryOn(undefined)).toBe(true);
    expect(isAutoMemoryOn(true)).toBe(true);
    expect(isAutoMemoryOn(false)).toBe(false);
  });

  it("unchecking always stores false", () => {
    expect(autoMemoryValueFor(false, true)).toBe(false);
    expect(autoMemoryValueFor(false, false)).toBe(false);
  });

  it("checking removes the key unless it must override an inherited false", () => {
    expect(autoMemoryValueFor(true, true)).toBeUndefined();
    expect(autoMemoryValueFor(true, false)).toBe(true);
  });

  it("unchecking from the default writes autoMemoryEnabled: false to the file", () => {
    const baseline = { model: "opus" };
    const next = { ...baseline, autoMemoryEnabled: autoMemoryValueFor(false, true) };
    const patch = diffSettings(baseline, next);
    expect(patch).toEqual({ set: { autoMemoryEnabled: false }, unset: [] });
    const written = applySettingsPatch<Record<string, unknown>>({ model: "opus" }, patch);
    expect(written).toEqual({ model: "opus", autoMemoryEnabled: false });
    expect(isAutoMemoryOn(written.autoMemoryEnabled)).toBe(false);
  });

  it("re-checking at User scope removes the key instead of writing a no-op true", () => {
    const baseline = { autoMemoryEnabled: false };
    const next = { autoMemoryEnabled: autoMemoryValueFor(true, true) };
    expect(diffSettings(baseline, next)).toEqual({ set: {}, unset: ["autoMemoryEnabled"] });
  });

  it("an off-then-on on the Project tab removes the key when nothing below is false", () => {
    const scopes = [
      { scope: "user" as const, settings: {} },
      { scope: "project" as const, settings: {} },
      { scope: "local" as const, settings: {} },
    ];
    const inherited = effectiveAutoMemory("project", scopes, undefined);
    expect(autoMemoryValueFor(true, inherited)).toBeUndefined();
  });

  it("re-checking on the Project tab writes true over a user-file false", () => {
    const scopes = [
      { scope: "user" as const, settings: { autoMemoryEnabled: false } },
      { scope: "project" as const, settings: { autoMemoryEnabled: false } },
      { scope: "local" as const, settings: {} },
    ];
    const inherited = effectiveAutoMemory("project", scopes, undefined);
    expect(inherited).toBe(false);
    const patch = diffSettings({ autoMemoryEnabled: false }, { autoMemoryEnabled: autoMemoryValueFor(true, inherited) });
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
