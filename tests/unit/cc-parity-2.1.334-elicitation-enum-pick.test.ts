import { describe, expect, test } from "vitest";
import { buildElicitationContent, initialFormValues, parseElicitationSchema } from "@/lib/shared/elicitation";

/**
 * CC 2.1.334 parity — "Fixed MCP forms blocking Accept after a valid pick".
 * Claudius trimmed every value before checking it against the enum, so an
 * option whose value has surrounding whitespace could be picked from the
 * <select> but never validated.
 */
describe("buildElicitationContent — enum picks", () => {
  const fields = parseElicitationSchema({
    properties: { size: { type: "string", enum: [" small", "large "] } },
    required: ["size"],
  });

  test("a picked option with surrounding whitespace is accepted verbatim", () => {
    expect(buildElicitationContent(fields, { ...initialFormValues(fields), size: " small" })).toEqual({
      ok: true,
      content: { size: " small" },
    });
    expect(buildElicitationContent(fields, { ...initialFormValues(fields), size: "large " })).toEqual({
      ok: true,
      content: { size: "large " },
    });
  });

  test("a value that is not an option is still refused", () => {
    const out = buildElicitationContent(fields, { ...initialFormValues(fields), size: "small" });
    expect(out).toEqual({ ok: false, errors: { size: "Pick an option" } });
  });

  test("an empty required pick is still Required", () => {
    const out = buildElicitationContent(fields, { ...initialFormValues(fields), size: "" });
    expect(out).toEqual({ ok: false, errors: { size: "Required" } });
  });
});
