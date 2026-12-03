import { describe, expect, test } from "vitest";
import { describeAutoCompactFailure, isAutoCompactFailure } from "@/lib/shared/compaction-stall";

/**
 * CC 2.1.336 — "Added a line that says when automatic compaction gives up".
 * An SDK host learns the outcome from the `status` message's
 * `compact_result` / `compact_error`.
 */
describe("isAutoCompactFailure", () => {
  test("a failed compaction with no tracked /compact is announced", () => {
    expect(isAutoCompactFailure({ compact_result: "failed" }, false)).toBe(true);
  });
  test("a tracked manual /compact reports through its result instead", () => {
    expect(isAutoCompactFailure({ compact_result: "failed" }, true)).toBe(false);
  });
  test("success, absence and junk are not failures", () => {
    expect(isAutoCompactFailure({ compact_result: "success" }, false)).toBe(false);
    expect(isAutoCompactFailure({}, false)).toBe(false);
    expect(isAutoCompactFailure(null, false)).toBe(false);
    expect(isAutoCompactFailure({ compact_result: true }, false)).toBe(false);
  });
});

describe("describeAutoCompactFailure", () => {
  test("quotes the engine's error and points at /compact", () => {
    expect(describeAutoCompactFailure("Conversation too long")).toBe(
      "Automatic compaction failed: Conversation too long · try /compact",
    );
  });
  test("without an error it still says what to do", () => {
    expect(describeAutoCompactFailure(undefined)).toBe("Automatic compaction failed · try /compact");
    expect(describeAutoCompactFailure("   ")).toBe("Automatic compaction failed · try /compact");
    expect(describeAutoCompactFailure(42)).toBe("Automatic compaction failed · try /compact");
  });
  test("multi-line errors collapse to one line and long ones are capped", () => {
    expect(describeAutoCompactFailure("a\n  b\tc")).toBe("Automatic compaction failed: a b c · try /compact");
    const label = describeAutoCompactFailure("x".repeat(1000));
    expect(label.length).toBeLessThan(220);
    expect(label).toContain("…");
    expect(label.endsWith("· try /compact")).toBe(true);
  });
});
