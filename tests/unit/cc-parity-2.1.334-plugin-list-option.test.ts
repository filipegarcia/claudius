/**
 * CC 2.1.334 parity — "Fixed saving a plugin's options turning an untouched
 * list option into one string". The plugin options form edits an `array`
 * option as one comma-separated field; these helpers are its round trip.
 */
import { describe, expect, it } from "vitest";
import { formatArrayOption, parseArrayOptionInput } from "@/lib/shared/plugin-config";

describe("formatArrayOption", () => {
  it("joins a string list with comma + space", () => {
    expect(formatArrayOption(["a", "b"])).toBe("a, b");
    expect(formatArrayOption(["solo"])).toBe("solo");
  });

  it("renders an empty list as blank", () => {
    expect(formatArrayOption([])).toBe("");
  });

  it("renders non-lists (unset, legacy string, mixed arrays) as blank", () => {
    expect(formatArrayOption(undefined)).toBe("");
    expect(formatArrayOption("a, b")).toBe("");
    expect(formatArrayOption(3)).toBe("");
    expect(formatArrayOption(true)).toBe("");
    expect(formatArrayOption(["a", 1])).toBe("");
  });
});

describe("parseArrayOptionInput", () => {
  it("splits on commas, trims, and drops empty items", () => {
    expect(parseArrayOptionInput("a, b, c")).toEqual(["a", "b", "c"]);
    expect(parseArrayOptionInput(" a , ,b ")).toEqual(["a", "b"]);
    expect(parseArrayOptionInput("a,b,")).toEqual(["a", "b"]);
  });

  it("never returns the whole input as one string", () => {
    const out = parseArrayOptionInput("a, b");
    expect(Array.isArray(out)).toBe(true);
    expect(out).not.toEqual(["a, b"]);
  });

  it("returns undefined when nothing is left (clears the option)", () => {
    expect(parseArrayOptionInput("")).toBeUndefined();
    expect(parseArrayOptionInput(" , ")).toBeUndefined();
    expect(parseArrayOptionInput("   ")).toBeUndefined();
  });
});

describe("round trip", () => {
  it("parse(format(list)) returns the list unchanged", () => {
    for (const list of [["a"], ["a", "b"], ["x-1", "y z", "w"]]) {
      expect(parseArrayOptionInput(formatArrayOption(list))).toEqual(list);
    }
  });

  it("re-typing the same list with different spacing parses to the same list", () => {
    expect(parseArrayOptionInput("a,b")).toEqual(parseArrayOptionInput(formatArrayOption(["a", "b"])));
  });
});
