import { describe, expect, test } from "vitest";
import {
  applyModelPickerCuration,
  CURATED_MODEL_DESCRIPTION,
  type CuratedModelInfo,
} from "@/lib/server/model-picker-curation";
import { normalizeModelPicker } from "@/lib/shared/model-picker-settings";
import { filterModels } from "@/lib/shared/model-picker-filter";

/**
 * CC 2.1.345 — "Fixed an opusplan row from the modelPicker setting not
 * showing in /model".
 *
 * Claudius read its own `{mode, entries}` shape, while the SDK's
 * `Settings.modelPicker` is `{options: [{model, label?, description?,
 * behavesAs?}], replaceBuiltInOptions?}` — so a real
 * `{options: [{model: "opusplan"}], replaceBuiltInOptions: true}` passed
 * through curation untouched and no opusplan row showed.
 */

const DEFAULT_ROW: CuratedModelInfo = {
  value: "default",
  displayName: "Default (recommended)",
  description: "Whichever model the SDK currently advertises as default.",
};
const BUILTIN: CuratedModelInfo[] = [
  DEFAULT_ROW,
  { value: "sonnet", displayName: "Sonnet", description: "Latest Sonnet" },
  { value: "opus", displayName: "Opus", description: "Latest Opus" },
];

describe("applyModelPickerCuration — SDK shape (CC 2.1.345)", () => {
  test("replace mode with an opusplan option shows exactly the Default row then opusplan", () => {
    const result = applyModelPickerCuration(BUILTIN, {
      options: [{ model: "opusplan", label: "Opus Plan" }],
      replaceBuiltInOptions: true,
    });
    expect(result).toEqual([
      DEFAULT_ROW,
      { value: "opusplan", displayName: "Opus Plan", description: CURATED_MODEL_DESCRIPTION },
    ]);
  });

  test("append mode adds an opusplan row after the built-in lineup", () => {
    const result = applyModelPickerCuration(BUILTIN, { options: [{ model: "opusplan" }] });
    expect(result.map((m) => m.value)).toEqual(["default", "sonnet", "opus", "opusplan"]);
    // Label defaults to the model name.
    expect(result[3].displayName).toBe("opusplan");
  });

  test("an option's description becomes the row subtitle", () => {
    const result = applyModelPickerCuration(BUILTIN, {
      options: [{ model: "opusplan", label: "Opus Plan", description: "Opus in plan mode, Sonnet otherwise" }],
    });
    expect(result[3]).toMatchObject({ description: "Opus in plan mode, Sonnet otherwise" });
  });

  test("replace mode reuses an existing row for a curated model (keeps SDK metadata), retitled by the label", () => {
    const opusplanRow: CuratedModelInfo = {
      value: "opusplan",
      displayName: "Opus Plan Mode",
      description: "Use Opus in plan mode, Sonnet otherwise",
      supportsEffort: true,
      supportedEffortLevels: ["low", "medium", "high"],
    };
    const result = applyModelPickerCuration([...BUILTIN, opusplanRow], {
      options: [{ model: "opusplan", label: "Opus Plan" }, { model: "sonnet" }],
      replaceBuiltInOptions: true,
    });
    expect(result.map((m) => m.value)).toEqual(["default", "opusplan", "sonnet"]);
    expect(result[1]).toEqual({ ...opusplanRow, displayName: "Opus Plan" });
    expect(result[2]).toEqual(BUILTIN[1]);
  });

  test("replace mode doesn't duplicate the Default row when an option names it", () => {
    const result = applyModelPickerCuration(BUILTIN, {
      options: [{ model: "default" }, { model: "opusplan" }, { model: "opusplan" }],
      replaceBuiltInOptions: true,
    });
    expect(result.map((m) => m.value)).toEqual(["default", "opusplan"]);
  });

  test("replace mode with no options leaves only the Default row", () => {
    expect(applyModelPickerCuration(BUILTIN, { options: [], replaceBuiltInOptions: true })).toEqual([
      DEFAULT_ROW,
    ]);
  });

  test("the opusplan row survives the picker's search filter", () => {
    const result = applyModelPickerCuration(BUILTIN, {
      options: [{ model: "opusplan", label: "Opus Plan" }],
      replaceBuiltInOptions: true,
    });
    expect(filterModels(result, "opusplan").map((m) => m.value)).toEqual(["opusplan"]);
  });
});

describe("legacy {mode, entries} shape is still read", () => {
  test("legacy replace mode maps to options + replaceBuiltInOptions", () => {
    const result = applyModelPickerCuration(BUILTIN, {
      mode: "replace",
      entries: [{ id: "opusplan", label: "Opus Plan" }],
    });
    expect(result.map((m) => [m.value, m.displayName])).toEqual([
      ["default", "Default (recommended)"],
      ["opusplan", "Opus Plan"],
    ]);
  });

  test("legacy append mode appends", () => {
    const result = applyModelPickerCuration(BUILTIN, {
      mode: "append",
      entries: [{ id: "bedrock:anthropic.claude-opus-4-8", label: "Org Opus" }],
    });
    expect(result.map((m) => m.value)).toEqual([
      "default",
      "sonnet",
      "opus",
      "bedrock:anthropic.claude-opus-4-8",
    ]);
  });
});

describe("normalizeModelPicker", () => {
  test("SDK shape wins over legacy fields", () => {
    expect(
      normalizeModelPicker({
        options: [{ model: "opusplan", behavesAs: "claude-opus-4-8" }],
        replaceBuiltInOptions: true,
        mode: "append",
        entries: [{ id: "ignored" }],
      }),
    ).toEqual({ options: [{ model: "opusplan", behavesAs: "claude-opus-4-8" }], replaceBuiltInOptions: true });
  });

  test("legacy entries map id -> model", () => {
    expect(normalizeModelPicker({ mode: "replace", entries: [{ id: "opus", label: "O" }, { id: "haiku" }] })).toEqual({
      options: [{ model: "opus", label: "O" }, { model: "haiku" }],
      replaceBuiltInOptions: true,
    });
  });

  test("legacy replace with no non-blank entries stays an append picker (old no-op)", () => {
    expect(normalizeModelPicker({ mode: "replace" })).toEqual({ options: [], replaceBuiltInOptions: false });
    expect(normalizeModelPicker({ mode: "replace", entries: [] })).toEqual({
      options: [],
      replaceBuiltInOptions: false,
    });
    // Blank rows are kept for the editor, but don't turn replace on.
    expect(normalizeModelPicker({ mode: "replace", entries: [{ id: "" }] })).toEqual({
      options: [{ model: "" }],
      replaceBuiltInOptions: false,
    });
    expect(normalizeModelPicker({ mode: "replace", entries: [{ id: "  " }, { id: "opus" }] })).toEqual({
      options: [{ model: "  " }, { model: "opus" }],
      replaceBuiltInOptions: true,
    });
  });

  test("legacy replace with no entries leaves the built-in lineup untouched", () => {
    expect(applyModelPickerCuration(BUILTIN, { mode: "replace" })).toEqual(BUILTIN);
    expect(applyModelPickerCuration(BUILTIN, { mode: "replace", entries: [{ id: "" }] })).toEqual(BUILTIN);
  });

  test("junk values normalize to an empty append picker", () => {
    for (const v of [undefined, null, "opusplan", 3, [], { options: "nope" }]) {
      expect(normalizeModelPicker(v)).toEqual({ options: [], replaceBuiltInOptions: false });
    }
    expect(normalizeModelPicker({ options: [null, { label: "no model" }, { model: "opus" }] })).toEqual({
      options: [{ model: "opus" }],
      replaceBuiltInOptions: false,
    });
  });
});
