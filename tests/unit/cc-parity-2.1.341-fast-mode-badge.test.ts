import { describe, expect, test } from "vitest";
import { effectiveFastMode } from "@/lib/shared/fast-mode";

/**
 * CC 2.1.341 parity — "Fixed `/model` and `/fast` sometimes saying that fast
 * mode is on when it isn't". The session card's "fast" badge and the
 * picker's toggle followed the last click only.
 */
describe("effectiveFastMode", () => {
  test("before the engine reports anything, the click shows", () => {
    expect(effectiveFastMode(true, null, false)).toBe(true);
    expect(effectiveFastMode(false, null, false)).toBe(false);
  });

  test("right after a toggle the click shows until the engine answers", () => {
    expect(effectiveFastMode(true, "off", true)).toBe(true);
    expect(effectiveFastMode(false, "on", true)).toBe(false);
  });

  test("once the engine reports off, the badge is off even if the user asked for fast", () => {
    // e.g. switched to a model without fast mode, or the plan refused it.
    expect(effectiveFastMode(true, "off", false)).toBe(false);
  });

  test("engine on is on", () => {
    expect(effectiveFastMode(true, "on", false)).toBe(true);
    expect(effectiveFastMode(false, "on", false)).toBe(true);
  });

  test("cooldown keeps the badge only while the user wants fast mode", () => {
    expect(effectiveFastMode(true, "cooldown", false)).toBe(true);
    expect(effectiveFastMode(false, "cooldown", false)).toBe(false);
  });
});
