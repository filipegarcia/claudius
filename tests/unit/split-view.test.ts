/**
 * Pure rules behind the split view (lib/client/split-view.ts): how a tab click
 * routes between the two panes, which tab a freshly opened split shows, and
 * the divider ratio clamp.
 */
import { describe, expect, test } from "vitest";
import {
  clampSplitRatio,
  pickSplitCandidate,
  ratioFromPointer,
  resolveTabSelect,
  SPLIT_RATIO_DEFAULT,
  SPLIT_RATIO_MAX,
  SPLIT_RATIO_MIN,
} from "@/lib/client/split-view";

describe("resolveTabSelect", () => {
  test("no split open → the main pane switches, as before", () => {
    expect(resolveTabSelect({ id: "b", primaryId: "a", splitId: null, focused: "primary" })).toEqual({
      kind: "switch",
      pane: "primary",
    });
  });

  test("a tab already on screen only moves focus to its pane", () => {
    const base = { primaryId: "a", splitId: "b" } as const;
    expect(resolveTabSelect({ ...base, id: "b", focused: "primary" })).toEqual({
      kind: "focus",
      pane: "split",
    });
    expect(resolveTabSelect({ ...base, id: "a", focused: "split" })).toEqual({
      kind: "focus",
      pane: "primary",
    });
  });

  test("any other tab opens in the focused pane", () => {
    const base = { id: "c", primaryId: "a", splitId: "b" } as const;
    expect(resolveTabSelect({ ...base, focused: "primary" })).toEqual({
      kind: "switch",
      pane: "primary",
    });
    expect(resolveTabSelect({ ...base, focused: "split" })).toEqual({
      kind: "switch",
      pane: "split",
    });
  });
});

describe("pickSplitCandidate", () => {
  test("prefers the tab right after the main pane's", () => {
    expect(pickSplitCandidate(["a", "b", "c"], "b")).toBe("c");
  });

  test("falls back to the tab before it at the end of the strip", () => {
    expect(pickSplitCandidate(["a", "b", "c"], "c")).toBe("b");
  });

  test("any other tab when the main pane's isn't in the strip", () => {
    expect(pickSplitCandidate(["a", "b"], "zzz")).toBe("a");
    expect(pickSplitCandidate(["a", "b"], null)).toBe("a");
  });

  test("null when nothing else is open (caller starts a new session)", () => {
    expect(pickSplitCandidate(["a"], "a")).toBeNull();
    expect(pickSplitCandidate([], null)).toBeNull();
  });
});

describe("split ratio", () => {
  test("clamps into the allowed band; junk resets to 50/50", () => {
    expect(clampSplitRatio(0.05)).toBe(SPLIT_RATIO_MIN);
    expect(clampSplitRatio(0.95)).toBe(SPLIT_RATIO_MAX);
    expect(clampSplitRatio(0.42)).toBe(0.42);
    expect(clampSplitRatio(Number.NaN)).toBe(SPLIT_RATIO_DEFAULT);
    expect(clampSplitRatio(Number.POSITIVE_INFINITY)).toBe(SPLIT_RATIO_DEFAULT);
  });

  test("ratioFromPointer measures against the split area", () => {
    expect(ratioFromPointer(300, 100, 400)).toBe(0.5);
    expect(ratioFromPointer(180, 100, 400)).toBe(0.2);
    // Dragged past either edge → clamped.
    expect(ratioFromPointer(0, 100, 400)).toBe(SPLIT_RATIO_MIN);
    expect(ratioFromPointer(900, 100, 400)).toBe(SPLIT_RATIO_MAX);
    // Degenerate area (not laid out yet) keeps the default.
    expect(ratioFromPointer(50, 0, 0)).toBe(SPLIT_RATIO_DEFAULT);
  });
});
