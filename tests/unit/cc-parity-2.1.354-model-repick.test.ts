import { describe, expect, test } from "vitest";
import { findModelEntry, isRepickOfCurrentModel } from "@/lib/shared/model-id";
import { slashArgOptions } from "@/lib/shared/slash-args";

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

/**
 * Same fix on the `/model ` argument menu: Enter on the checked row of an
 * `opus[1m]` session re-submits `opus[1m]`, not the plain `opus` alias.
 */
describe("/model argument menu keeps a tagged current model", () => {
  const models = [
    { value: "opus", displayName: "Opus", resolvedModel: "claude-opus-5-6" },
    { value: "sonnet", displayName: "Sonnet", resolvedModel: "claude-sonnet-5-6" },
  ];

  test("the checked opus row carries opus[1m]", () => {
    const rows = slashArgOptions("model", "", { models, currentModel: "opus[1m]" });
    const opus = rows.find((r) => r.current);
    expect(opus).toMatchObject({ value: "opus[1m]", label: "Opus", current: true });
    expect(rows.find((r) => r.label === "Sonnet")?.value).toBe("sonnet");
  });

  test("a plain current model is unchanged", () => {
    const rows = slashArgOptions("model", "", { models, currentModel: "opus" });
    expect(rows.find((r) => r.current)?.value).toBe("opus");
  });

  test("a pinned id that only resolves to the alias row still picks the alias", () => {
    const rows = slashArgOptions("model", "", { models, currentModel: "claude-opus-5-6[1m]" });
    expect(rows.find((r) => r.current)?.value).toBe("opus");
  });
});
