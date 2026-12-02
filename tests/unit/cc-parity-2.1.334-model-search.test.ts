import { describe, expect, test } from "vitest";

import {
  MODEL_SEARCH_THRESHOLD,
  filterModels,
  needsModelSearch,
} from "@/lib/shared/model-picker-filter";

/**
 * CC 2.1.334 parity — "Added a search box to /model when the list has more
 * than 25 models, matching names and model IDs."
 */
const MODELS = [
  { value: "opus", displayName: "Opus 5.5" },
  { value: "sonnet", displayName: "Sonnet 5.5" },
  { value: "us.anthropic.claude-haiku-4-5-v1:0", displayName: "Gateway Haiku" },
  { value: "gpt-oss-120b", displayName: "" },
];

describe("filterModels (CC 2.1.334)", () => {
  test("empty or whitespace query returns the input unchanged", () => {
    expect(filterModels(MODELS, "")).toBe(MODELS);
    expect(filterModels(MODELS, "   ")).toBe(MODELS);
  });

  test("matches display names case-insensitively", () => {
    expect(filterModels(MODELS, "SONNET 5").map((m) => m.value)).toEqual(["sonnet"]);
    expect(filterModels(MODELS, "gateway").map((m) => m.value)).toEqual([
      "us.anthropic.claude-haiku-4-5-v1:0",
    ]);
  });

  test("matches model ids, including rows with no display name", () => {
    expect(filterModels(MODELS, "haiku-4-5").map((m) => m.value)).toEqual([
      "us.anthropic.claude-haiku-4-5-v1:0",
    ]);
    expect(filterModels(MODELS, "oss").map((m) => m.value)).toEqual(["gpt-oss-120b"]);
  });

  test("trims the query and returns [] when nothing matches", () => {
    expect(filterModels(MODELS, "  opus  ").map((m) => m.value)).toEqual(["opus"]);
    expect(filterModels(MODELS, "mythos")).toEqual([]);
  });

  test("regex metacharacters are matched literally", () => {
    expect(filterModels(MODELS, "(a+)+$")).toEqual([]);
    expect(filterModels(MODELS, "v1:0").map((m) => m.value)).toEqual([
      "us.anthropic.claude-haiku-4-5-v1:0",
    ]);
  });
});

describe("filterModels — alias rows", () => {
  test("an alias row matches the full model id it resolves to", () => {
    const rows = [
      { value: "opus", displayName: "Opus", resolvedModel: "claude-opus-5-5" },
      { value: "sonnet", displayName: "Sonnet", resolvedModel: "claude-sonnet-4-6" },
    ];
    expect(filterModels(rows, "claude-opus").map((m) => m.value)).toEqual(["opus"]);
    expect(filterModels(rows, "4-6").map((m) => m.value)).toEqual(["sonnet"]);
  });
});

describe("needsModelSearch (CC 2.1.334)", () => {
  test("only lists of more than 25 models get a search box", () => {
    expect(MODEL_SEARCH_THRESHOLD).toBe(25);
    expect(needsModelSearch(25)).toBe(false);
    expect(needsModelSearch(26)).toBe(true);
    expect(needsModelSearch(0)).toBe(false);
  });
});
