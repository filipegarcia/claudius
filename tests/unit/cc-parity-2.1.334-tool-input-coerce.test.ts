import { describe, expect, test } from "vitest";
import { coerceToolInput } from "@/lib/shared/tool-input";
import { buildSubagentMessages } from "@/lib/client/use-session";

/**
 * CC 2.1.334 parity — "Fixed a session failing on every request after Claude
 * called a tool with an input that is not an object" (and "/insights failing
 * when a saved session contains a tool call with no name"). Claudius's render
 * model now always gets an object `input`, keeping the raw value visible.
 */
describe("coerceToolInput", () => {
  test("objects pass through untouched", () => {
    const obj = { pattern: "x" };
    expect(coerceToolInput(obj)).toBe(obj);
  });

  test("null and undefined become an empty object", () => {
    expect(coerceToolInput(null)).toEqual({});
    expect(coerceToolInput(undefined)).toEqual({});
  });

  test("strings, numbers and arrays are wrapped, not dropped", () => {
    expect(coerceToolInput("ls -la")).toEqual({ input: "ls -la" });
    expect(coerceToolInput(42)).toEqual({ input: 42 });
    expect(coerceToolInput(["a", "b"])).toEqual({ input: ["a", "b"] });
  });
});

describe("replayed tool calls with odd inputs", () => {
  test("a tool_use with a string input and no name still builds a row", () => {
    const out = buildSubagentMessages(
      [{ message: { type: "assistant", uuid: "u1", message: { id: "m1", content: [{ type: "tool_use", id: "t1", input: "raw" }] } } }],
      "toolu_parent",
    );
    expect(out[0].blocks[0]).toMatchObject({ kind: "tool_use", id: "t1", input: { input: "raw" } });
  });

  test("a tool_use with a null input gets an empty object", () => {
    const out = buildSubagentMessages(
      [{ message: { type: "assistant", uuid: "u1", message: { id: "m1", content: [{ type: "tool_use", id: "t1", name: "Bash", input: null }] } } }],
      "toolu_parent",
    );
    expect(out[0].blocks[0]).toMatchObject({ kind: "tool_use", name: "Bash", input: {} });
  });
});
