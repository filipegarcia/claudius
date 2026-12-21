import { describe, expect, test } from "vitest";
import { findModelEntry, isRepickOfCurrentModel } from "@/lib/shared/model-id";

/**
 * CC 2.1.354 — "Fixed /model re-selecting the current model saving it again."
 * The picker closes without saving only when the clicked row IS the current
 * setting (same value, or the value plus a `[1m]` tag). A row that's checked
 * only because its alias resolves to the pinned id must still switch.
 */
describe("isRepickOfCurrentModel", () => {
  const rows = [
    { value: "default", resolvedModel: "claude-opus-5-6" },
    { value: "opus", resolvedModel: "claude-opus-5-6" },
    { value: "sonnet", resolvedModel: "claude-sonnet-5-6" },
  ];

  test("same row is a no-op", () => {
    expect(isRepickOfCurrentModel("opus", "opus")).toBe(true);
  });

  test("opus[1m] on the opus row is a no-op", () => {
    expect(findModelEntry(rows, "opus[1m]")?.value).toBe("opus");
    expect(isRepickOfCurrentModel("opus", "opus[1m]")).toBe(true);
  });

  test("a pinned id checks the alias row but clicking it still picks the alias", () => {
    expect(findModelEntry(rows, "claude-opus-5-6[1m]")?.value).toBe("opus");
    expect(isRepickOfCurrentModel("opus", "claude-opus-5-6[1m]")).toBe(false);
  });

  test("a different row picks", () => {
    expect(isRepickOfCurrentModel("sonnet", "opus")).toBe(false);
    expect(isRepickOfCurrentModel("opus", null)).toBe(false);
  });
});
