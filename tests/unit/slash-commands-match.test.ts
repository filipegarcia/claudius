import { describe, expect, test } from "vitest";
import { fuzzyScore, matchedIndices } from "@/lib/shared/slash-commands";

/**
 * Coverage for the slash-command picker's fuzzy matcher (`fuzzyScore`) and
 * its match-highlight companion (`matchedIndices`). CC 2.1.227 parity:
 * upstream's slash-command menu now bolds matched characters instead of
 * recoloring them. `matchedIndices` must always identify the same
 * characters `fuzzyScore` used to award a positive score, so the highlight
 * shown to the user matches the ranking that put the row on screen.
 */
describe("fuzzyScore", () => {
  test("prefix match scores highest", () => {
    expect(fuzzyScore("co", "compact")).toBe(100);
  });

  test("later substring match scores lower than a prefix match, by position", () => {
    const score = fuzzyScore("act", "compact");
    expect(score).toBeGreaterThan(0);
    expect(score).toBeLessThan(100);
  });

  test("subsequence match (non-contiguous) still scores positive", () => {
    expect(fuzzyScore("cpt", "compact")).toBeGreaterThan(0);
  });

  test("no match returns -1", () => {
    expect(fuzzyScore("xyz", "compact")).toBe(-1);
  });

  test("empty needle scores 0 (matches everything, ranks lowest)", () => {
    expect(fuzzyScore("", "compact")).toBe(0);
  });
});

describe("matchedIndices", () => {
  test("prefix match highlights the leading characters", () => {
    expect(matchedIndices("co", "compact")).toEqual([0, 1]);
  });

  test("substring match highlights the exact run, wherever it starts", () => {
    expect(matchedIndices("act", "compact")).toEqual([4, 5, 6]);
  });

  test("subsequence match highlights each matched character in order", () => {
    // c-o-m-p-a-c-t, needle "cpt" -> c(0), p(3), t(6)
    expect(matchedIndices("cpt", "compact")).toEqual([0, 3, 6]);
  });

  test("no match returns an empty array", () => {
    expect(matchedIndices("xyz", "compact")).toEqual([]);
  });

  test("empty needle returns an empty array (nothing to bold)", () => {
    expect(matchedIndices("", "compact")).toEqual([]);
  });

  test("indexes by Unicode codepoint, not UTF-16 code unit — an astral emoji stays one index", () => {
    // "🎉" (U+1F389) is a surrogate pair in UTF-16 (`"🎉".length === 2`) but a
    // single codepoint. A prefix match on "fire-🎉" for "fire-" must not
    // include either half of the emoji, and the emoji itself must count as
    // exactly one matched index if matched — never two, which would mean a
    // renderer walking these indices split the surrogate pair in half (CC
    // 2.1.227: "emoji ... names keep their glyphs").
    const hay = "fire-\u{1F389}"; // "fire-🎉"
    expect(Array.from(hay).length).toBe(6); // f,i,r,e,-,🎉 — 6 codepoints
    expect(hay.length).toBe(7); // 7 UTF-16 code units — the trap this guards against

    const indices = matchedIndices("fire-", hay);
    expect(indices).toEqual([0, 1, 2, 3, 4]);
    expect(indices).not.toContain(5); // the emoji's codepoint index — must stay untouched
  });

  test("agrees with fuzzyScore on whether a match exists", () => {
    const cases = [
      ["co", "compact"],
      ["act", "compact"],
      ["cpt", "compact"],
      ["xyz", "compact"],
      ["mpc", "compact"],
    ] as const;
    for (const [needle, hay] of cases) {
      const hasScore = fuzzyScore(needle, hay) > 0;
      const hasIndices = matchedIndices(needle, hay).length > 0;
      expect(hasIndices).toBe(hasScore);
    }
  });
});
