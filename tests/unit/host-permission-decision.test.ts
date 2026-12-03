import { describe, expect, test } from "vitest";
import { hostDecided } from "@/lib/shared/host-permission-decision";

describe("hostDecided (SDK 0.3.336 decisionClassification: config)", () => {
  test("tags an allow without dropping updatedInput", () => {
    expect(hostDecided({ behavior: "allow", updatedInput: { a: 1 } })).toEqual({
      behavior: "allow",
      updatedInput: { a: 1 },
      decisionClassification: "config",
    });
  });
  test("tags a deny without dropping message", () => {
    expect(hostDecided({ behavior: "deny", message: "nope" })).toEqual({
      behavior: "deny",
      message: "nope",
      decisionClassification: "config",
    });
  });
});
