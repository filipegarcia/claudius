import { describe, expect, it } from "vitest";
import { shouldShowContextWarning } from "@/lib/client/useContextWarning";

/** A window-basis reading: the nudge and the window share one percentage. */
const win = (pct: number) => ({ nudgePct: pct, windowPct: pct });

describe("shouldShowContextWarning", () => {
  it("gates on the threshold below 100% usage (the tunable soft nudge)", () => {
    expect(shouldShowContextWarning(win(85), 90)).toBe(false);
    expect(shouldShowContextWarning(win(90), 90)).toBe(true);
    expect(shouldShowContextWarning(win(95), 90)).toBe(true);
  });

  it('threshold 100 ("Never") silences the soft nudge below 100% usage', () => {
    expect(shouldShowContextWarning(win(99), 100)).toBe(false);
    expect(shouldShowContextWarning(win(100), 100)).toBe(false);
  });

  it("always shows once usage genuinely exceeds the window, even with threshold 100 (CC 2.1.216)", () => {
    // percentage > 100 means the conversation is over the model's context
    // limit, not just close to it — that's not something the "Never nudge
    // me early" preference should be able to hide.
    expect(shouldShowContextWarning(win(100.5), 100)).toBe(true);
    expect(shouldShowContextWarning(win(120), 100)).toBe(true);
    expect(shouldShowContextWarning(win(120), 75)).toBe(true);
  });

  it("ignores missing/non-finite readings", () => {
    expect(shouldShowContextWarning(null, 90)).toBe(false);
    expect(shouldShowContextWarning(undefined, 90)).toBe(false);
    expect(shouldShowContextWarning(win(Number.NaN), 90)).toBe(false);
  });

  it("CC 2.1.334: the soft nudge reads nudgePct, the exceeded override reads windowPct", () => {
    // 380K of a 400K auto-compact threshold on a 1M window: 95% toward
    // auto-compact, 38% of the window.
    expect(shouldShowContextWarning({ nudgePct: 95, windowPct: 38 }, 90)).toBe(true);
    // Past the threshold but not over the window is still only the soft
    // nudge, so "Never" keeps it hidden.
    expect(shouldShowContextWarning({ nudgePct: 104, windowPct: 41.6 }, 100)).toBe(false);
  });
});
