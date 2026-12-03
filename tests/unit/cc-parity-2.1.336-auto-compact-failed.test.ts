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
    expect(isAutoCompactFailure({ compact_result: "failed", compact_error: "exhausted" }, false)).toBe(true);
  });
  test("a tracked manual /compact reports through its result instead", () => {
    expect(isAutoCompactFailure({ compact_result: "failed" }, true)).toBe(false);
  });
  test("a compaction the user stopped is not a failure (the CLI says nothing)", () => {
    expect(isAutoCompactFailure({ compact_result: "failed", compact_error: "aborted" }, false)).toBe(false);
  });
  test("success, absence and junk are not failures", () => {
    expect(isAutoCompactFailure({ compact_result: "success" }, false)).toBe(false);
    expect(isAutoCompactFailure({}, false)).toBe(false);
    expect(isAutoCompactFailure(null, false)).toBe(false);
    expect(isAutoCompactFailure({ compact_result: true }, false)).toBe(false);
  });
});

describe("describeAutoCompactFailure", () => {
  test("the engine's reason codes get the CLI's wording", () => {
    expect(describeAutoCompactFailure("exhausted")).toBe("Could not compact · try /compact");
    expect(describeAutoCompactFailure("too_few_groups")).toBe("Could not compact · try /compact");
    expect(describeAutoCompactFailure("media_unstrippable")).toBe(
      "Could not compact: attached media too large · /clear to start fresh",
    );
  });
  test("an error's text is quoted, without the /compact advice", () => {
    expect(describeAutoCompactFailure("prompt is too long: 210000 tokens > 200000 maximum")).toBe(
      "Could not compact: prompt is too long: 210000 tokens > 200000 maximum",
    );
  });
  test("without a reason it still says what to do", () => {
    expect(describeAutoCompactFailure(undefined)).toBe("Could not compact · try /compact");
    expect(describeAutoCompactFailure("   ")).toBe("Could not compact · try /compact");
    expect(describeAutoCompactFailure(42)).toBe("Could not compact · try /compact");
  });
  test("prototype keys are not reason codes", () => {
    expect(describeAutoCompactFailure("constructor")).toBe("Could not compact: constructor");
  });
  test("multi-line errors collapse to one line and long ones are capped", () => {
    expect(describeAutoCompactFailure("a\n  b\tc")).toBe("Could not compact: a b c");
    const label = describeAutoCompactFailure("x".repeat(1000));
    expect(label.length).toBeLessThan(200);
    expect(label.endsWith("…")).toBe(true);
  });
});
