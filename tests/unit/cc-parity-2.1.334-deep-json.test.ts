import { describe, expect, test } from "vitest";
import { PRETTY_JSON_MAX_DEPTH, safePrettyJson, tokenizeJsonValue } from "@/lib/shared/json-syntax";

/**
 * CC 2.1.334 parity — "Fixed a freeze when opening the transcript after tool
 * output with very deeply nested JSON". Indented pretty-printing grows with
 * depth², so deep values now render compact.
 */
function nested(depth: number): unknown {
  let v: unknown = 1;
  for (let i = 0; i < depth; i++) v = [v];
  return v;
}

describe("safePrettyJson", () => {
  test("ordinary values are pretty-printed as before", () => {
    expect(safePrettyJson({ a: [1, 2] })).toBe(JSON.stringify({ a: [1, 2] }, null, 2));
  });

  test("a value just past the depth cap renders compact", () => {
    const v = nested(PRETTY_JSON_MAX_DEPTH + 1);
    expect(safePrettyJson(v)).toBe(JSON.stringify(v));
  });

  test("a value at the depth cap still pretty-prints", () => {
    const v = nested(PRETTY_JSON_MAX_DEPTH);
    expect(safePrettyJson(v)).toBe(JSON.stringify(v, null, 2));
  });

  test("brackets inside strings don't count as depth", () => {
    const v = { s: "[".repeat(500) + '\\"' + "{".repeat(500) };
    expect(safePrettyJson(v)).toBe(JSON.stringify(v, null, 2));
  });

  test("depth 3000 stays linear in size and doesn't throw", () => {
    const v = nested(3000);
    const out = safePrettyJson(v);
    expect(out.length).toBeLessThan(10_000); // pretty-printed it would be ~9 MB
    expect(tokenizeJsonValue(v).map((t) => t.text).join("")).toBe(out);
  });

  test("unserializable values fall back to String()", () => {
    const cyclic: Record<string, unknown> = {};
    cyclic.self = cyclic;
    expect(safePrettyJson(cyclic)).toBe("[object Object]");
    expect(safePrettyJson(undefined)).toBe("undefined");
  });
});
