/**
 * CC 2.1.334 parity — "Changed auto-compact's per-model auto setting to near
 * 400K on most current 1M models, `-p` and SDK runs too".
 *
 * The context-warning nudge used to measure against the full window, so on a
 * 1M model compacting near 400K (~40% of the window) a 90% nudge never came
 * before auto-compact. It now measures toward `autoCompactThreshold` when
 * auto-compact is on, like the CLI's "Context left until auto-compact: N%".
 */
import { describe, expect, it } from "vitest";
import {
  contextWarningReading,
  percentLeftUntilAutoCompact,
} from "@/lib/shared/context-warning-reading";
import { shouldShowContextWarning } from "@/lib/client/useContextWarning";

describe("contextWarningReading", () => {
  it("measures toward the auto-compact threshold when auto-compact is on", () => {
    // 1M window, auto near 400K: threshold = 400K − 20K output − 13K buffer.
    const r = contextWarningReading({
      totalTokens: 330_300,
      percentage: 33.03,
      autoCompactThreshold: 367_000,
      isAutoCompactEnabled: true,
    });
    expect(r?.basis).toBe("auto-compact");
    expect(r?.nudgePct).toBeCloseTo(90, 5);
    expect(r?.windowPct).toBe(33.03);
    expect(r?.autoCompactEnabled).toBe(true);
  });

  it("the default 90% nudge now fires before auto-compact on a 1M model", () => {
    const at = (totalTokens: number) =>
      contextWarningReading({
        totalTokens,
        percentage: (totalTokens / 1_000_000) * 100,
        autoCompactThreshold: 367_000,
        isAutoCompactEnabled: true,
      });
    // Before: 90% of the window is 900K, far past the 367K compaction point.
    expect(shouldShowContextWarning(at(340_000), 90)).toBe(true);
    expect(shouldShowContextWarning(at(300_000), 90)).toBe(false);
  });

  it("measures toward the window when auto-compact is off", () => {
    const r = contextWarningReading({
      totalTokens: 180_000,
      percentage: 90,
      autoCompactThreshold: undefined,
      isAutoCompactEnabled: false,
    });
    expect(r).toEqual({ nudgePct: 90, windowPct: 90, basis: "window", autoCompactEnabled: false });
  });

  it("falls back to the window when the engine sends no threshold (older engine)", () => {
    const r = contextWarningReading({ totalTokens: 1000, percentage: 0.5 });
    expect(r).toEqual({ nudgePct: 0.5, windowPct: 0.5, basis: "window", autoCompactEnabled: null });
    // Enabled but no usable threshold: still the window.
    expect(
      contextWarningReading({ totalTokens: 1000, percentage: 0.5, isAutoCompactEnabled: true, autoCompactThreshold: 0 })
        ?.basis,
    ).toBe("window");
  });

  it("returns null without a usable window percentage", () => {
    expect(contextWarningReading(null)).toBeNull();
    expect(contextWarningReading({ totalTokens: 5 })).toBeNull();
    expect(contextWarningReading({ percentage: Number.NaN })).toBeNull();
  });
});

describe("percentLeftUntilAutoCompact", () => {
  it("is the CLI's whole-percent countdown, clamped to 0–100", () => {
    expect(percentLeftUntilAutoCompact(90)).toBe(10);
    expect(percentLeftUntilAutoCompact(91.6)).toBe(8);
    expect(percentLeftUntilAutoCompact(104)).toBe(0);
    expect(percentLeftUntilAutoCompact(-3)).toBe(100);
    expect(percentLeftUntilAutoCompact(Number.NaN)).toBe(0);
  });
});
