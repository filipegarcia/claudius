import { describe, expect, it } from "vitest";
import {
  applySlashArg,
  FALLBACK_EFFORT_LEVELS,
  slashArgOptions,
  slashArgTokenBeforeCaret,
} from "@/lib/shared/slash-args";
import { PROMPT_COLOR_NAMES } from "@/lib/shared/prompt-colors";

const tok = (text: string, caret = text.length) => slashArgTokenBeforeCaret(text, caret);
const values = (opts: { value: string }[]) => opts.map((o) => o.value);

describe("slashArgTokenBeforeCaret", () => {
  it("finds the argument of the four covered commands", () => {
    expect(tok("/color r")).toEqual({ command: "color", partial: "r", start: 7 });
    expect(tok("/effort ")).toEqual({ command: "effort", partial: "", start: 8 });
    expect(tok("/advisor op")).toEqual({ command: "advisor", partial: "op", start: 9 });
    expect(tok("/model claude-")).toEqual({ command: "model", partial: "claude-", start: 7 });
  });

  it("keeps spaces inside the argument (`ultracode o`)", () => {
    expect(tok("/effort ultracode o")).toEqual({ command: "effort", partial: "ultracode o", start: 8 });
  });

  it("is case-insensitive on the command name", () => {
    expect(tok("/Color b")?.command).toBe("color");
  });

  it("ignores the bare command (no space yet) — that's the command picker's", () => {
    expect(tok("/color")).toBeNull();
    expect(tok("/model")).toBeNull();
  });

  it("ignores other commands, including ones Claudius doesn't act on (/mcp, /tui)", () => {
    expect(tok("/mcp ")).toBeNull();
    expect(tok("/tui ")).toBeNull();
    expect(tok("/compact foo")).toBeNull();
    expect(tok("/nope x")).toBeNull();
  });

  it("only fires in command mode: whole input, caret at the end of the argument", () => {
    expect(tok("hello /color r")).toBeNull();
    expect(tok(" /color r")).toBeNull();
    expect(tok("/color r\nmore")).toBeNull();
    // Caret in the middle of the argument with text after it.
    expect(tok("/color red", 8)).toBeNull();
    // Trailing whitespace after the caret is fine.
    expect(tok("/color r  ", 8)).toEqual({ command: "color", partial: "r", start: 7 });
  });

  it("rejects an out-of-range caret", () => {
    expect(slashArgTokenBeforeCaret("/color r", 99)).toBeNull();
    expect(slashArgTokenBeforeCaret("/color r", -1)).toBeNull();
  });
});

describe("slashArgOptions", () => {
  it("/color offers the palette names and ONE reset row, filtered by prefix", () => {
    expect(values(slashArgOptions("color", ""))).toEqual([...PROMPT_COLOR_NAMES, "default"]);
    expect(values(slashArgOptions("color", "PU"))).toEqual(["purple"]);
    expect(slashArgOptions("color", "zzz")).toEqual([]);
  });

  it("/color's reset row completes whichever reset word is being typed", () => {
    expect(values(slashArgOptions("color", "r"))).toEqual(["red", "reset"]);
    expect(values(slashArgOptions("color", "of"))).toEqual(["off"]);
    expect(values(slashArgOptions("color", "cle"))).toEqual(["clear"]);
    expect(values(slashArgOptions("color", "non"))).toEqual(["none"]);
    expect(values(slashArgOptions("color", "def"))).toEqual(["default"]);
    // Never more than one reset row.
    const resets = slashArgOptions("color", "").filter((o) => o.description?.startsWith("Reset"));
    expect(resets).toHaveLength(1);
  });

  it("/color checks the current colour, or the reset row when none is set", () => {
    const current = (c: string | null, q = "") =>
      slashArgOptions("color", q, { currentColor: c }).filter((o) => o.current).map((o) => o.value);
    expect(current("red")).toEqual(["red"]);
    expect(current(null)).toEqual(["default"]);
    expect(current(null, "res")).toEqual(["reset"]);
    // Not passed → nothing checked.
    expect(slashArgOptions("color", "").some((o) => o.current)).toBe(false);
  });

  it("/effort falls back to the standard tiers plus auto and ultracode on/off", () => {
    expect(values(slashArgOptions("effort", ""))).toEqual([
      ...FALLBACK_EFFORT_LEVELS,
      "auto",
      "ultracode on",
      "ultracode off",
    ]);
    expect(values(slashArgOptions("effort", "hi"))).toEqual(["high"]);
    expect(values(slashArgOptions("effort", "ultracode o"))).toEqual(["ultracode on", "ultracode off"]);
    expect(values(slashArgOptions("effort", "ultracode of"))).toEqual(["ultracode off"]);
  });

  it("/effort uses the current model's supported levels when the catalog has them", () => {
    const models = [
      { value: "haiku", supportsEffort: true, supportedEffortLevels: ["low", "medium", "high"] },
      { value: "opus", supportsEffort: true, supportedEffortLevels: ["low", "medium", "high", "xhigh", "max"] },
    ];
    // No xhigh → no ultracode rows (same gate as the ModelPicker).
    expect(values(slashArgOptions("effort", "", { models, currentModel: "haiku" }))).toEqual([
      "low",
      "medium",
      "high",
      "auto",
    ]);
    expect(values(slashArgOptions("effort", "", { models, currentModel: "opus" }))).toEqual([
      "low",
      "medium",
      "high",
      "xhigh",
      "max",
      "auto",
      "ultracode on",
      "ultracode off",
    ]);
    // `[1m]`-tagged current model still resolves its row.
    expect(values(slashArgOptions("effort", "x", { models, currentModel: "opus[1m]" }))).toEqual(["xhigh"]);
    // Unknown current model → fallback tiers.
    expect(values(slashArgOptions("effort", "m", { models, currentModel: "mystery" }))).toEqual(["medium", "max"]);
  });

  it("/effort offers nothing for a model without effort support", () => {
    const models = [
      { value: "noeffort", supportsEffort: false, supportedEffortLevels: ["low", "high"] },
      { value: "unflagged", supportedEffortLevels: ["low", "high"] },
      { value: "nolevels", supportsEffort: true, supportedEffortLevels: [] },
    ];
    expect(slashArgOptions("effort", "", { models, currentModel: "noeffort" })).toEqual([]);
    expect(slashArgOptions("effort", "", { models, currentModel: "unflagged" })).toEqual([]);
    expect(slashArgOptions("effort", "", { models, currentModel: "nolevels" })).toEqual([]);
  });

  it("/effort offers auto only when the model can think adaptively", () => {
    const models = [
      { value: "fixed", supportsEffort: true, supportsAdaptiveThinking: false, supportedEffortLevels: ["low", "high"] },
      { value: "adaptive", supportsEffort: true, supportsAdaptiveThinking: true, supportedEffortLevels: ["low", "high"] },
    ];
    expect(values(slashArgOptions("effort", "", { models, currentModel: "fixed" }))).toEqual(["low", "high"]);
    expect(values(slashArgOptions("effort", "", { models, currentModel: "adaptive" }))).toEqual([
      "low",
      "high",
      "auto",
    ]);
  });

  it("/effort caps the tiers at maxEffortLevel, but ultracode follows the model", () => {
    const models = [
      { value: "opus", supportsEffort: true, supportedEffortLevels: ["low", "medium", "high", "xhigh", "max"] },
    ];
    expect(values(slashArgOptions("effort", "", { models, currentModel: "opus", maxEffortLevel: "high" }))).toEqual([
      "low",
      "medium",
      "high",
      "auto",
      "ultracode on",
      "ultracode off",
    ]);
    // `max` (or no cap) leaves the list alone.
    expect(values(slashArgOptions("effort", "x", { models, currentModel: "opus", maxEffortLevel: "max" }))).toEqual([
      "xhigh",
    ]);
    // The fallback tiers are capped too.
    expect(values(slashArgOptions("effort", "", { maxEffortLevel: "medium" }))).toEqual([
      "low",
      "medium",
      "auto",
      "ultracode on",
      "ultracode off",
    ]);
  });

  it("/effort checks the current pick", () => {
    const current = (e: string) =>
      slashArgOptions("effort", "", { currentEffort: e }).filter((o) => o.current).map((o) => o.value);
    expect(current("high")).toEqual(["high"]);
    expect(current("auto")).toEqual(["auto"]);
  });

  it("/advisor offers the picker's advisors and off; matches label and id words", () => {
    expect(values(slashArgOptions("advisor", ""))).toEqual([
      "claude-opus-5-5",
      "claude-opus-4-8",
      "claude-sonnet-5",
      "off",
    ]);
    expect(values(slashArgOptions("advisor", "op"))).toEqual(["claude-opus-5-5", "claude-opus-4-8"]);
    expect(values(slashArgOptions("advisor", "son"))).toEqual(["claude-sonnet-5"]);
    expect(values(slashArgOptions("advisor", "of"))).toEqual(["off"]);
  });

  it("/advisor checks the current advisor, or off when there is none", () => {
    const current = (a: string | null) =>
      slashArgOptions("advisor", "", { currentAdvisor: a }).filter((o) => o.current).map((o) => o.value);
    expect(current("claude-opus-4-8")).toEqual(["claude-opus-4-8"]);
    expect(current(null)).toEqual(["off"]);
  });

  it("/advisor adds Fable only when the catalog advertises it", () => {
    expect(values(slashArgOptions("advisor", "fa"))).toEqual([]);
    expect(values(slashArgOptions("advisor", "fa", { models: [{ value: "fable" }] }))).toEqual(["claude-fable-5"]);
  });

  it("/model lists the catalog: value inserted, displayName shown", () => {
    const models = [
      { value: "default", displayName: "Default (recommended)" },
      { value: "opus", displayName: "Opus 5.5" },
      { value: "claude-sonnet-5", displayName: "Sonnet 5" },
      { value: "haiku", displayName: "" },
    ];
    const all = slashArgOptions("model", "", { models });
    expect(values(all)).toEqual(["default", "opus", "claude-sonnet-5", "haiku"]);
    expect(all.find((o) => o.value === "haiku")?.label).toBe("haiku");
    expect(all.find((o) => o.value === "opus")?.label).toBe("Opus 5.5");
    // Value-prefix matches rank before label/word matches.
    expect(values(slashArgOptions("model", "son", { models }))).toEqual(["claude-sonnet-5"]);
    expect(values(slashArgOptions("model", "o", { models }))).toEqual(["opus"]);
    expect(slashArgOptions("model", "", {})).toEqual([]);
  });

  it("/model ranks an exact match first, so Tab on a typed `sonnet` keeps it", () => {
    const models = [
      { value: "sonnet[1m]", displayName: "Sonnet (1M context)" },
      { value: "sonnet", displayName: "Sonnet 5" },
      { value: "opus", displayName: "Opus 5.5" },
    ];
    expect(values(slashArgOptions("model", "sonnet", { models }))).toEqual(["sonnet", "sonnet[1m]"]);
    expect(values(slashArgOptions("model", "son", { models }))).toEqual(["sonnet[1m]", "sonnet"]);
    // An exact label counts too.
    expect(values(slashArgOptions("model", "opus 5.5", { models }))[0]).toBe("opus");
  });

  it("/model checks the row the current model resolves to", () => {
    const models = [
      { value: "default", resolvedModel: "claude-opus-5-5", displayName: "Default" },
      { value: "opus", resolvedModel: "claude-opus-5-5", displayName: "Opus 5.5" },
      { value: "sonnet", resolvedModel: "claude-sonnet-5", displayName: "Sonnet 5" },
    ];
    const checked = (m: string) =>
      slashArgOptions("model", "", { models, currentModel: m }).filter((o) => o.current).map((o) => o.value);
    expect(checked("sonnet")).toEqual(["sonnet"]);
    expect(checked("claude-opus-5-5[1m]")).toEqual(["opus"]);
    expect(checked("mystery")).toEqual([]);
  });
});

describe("applySlashArg", () => {
  it("replaces the whole argument span", () => {
    const t = tok("/effort ultracode o")!;
    expect(applySlashArg("/effort ultracode o", t, "ultracode on")).toBe("/effort ultracode on");
    const c = tok("/color r")!;
    expect(applySlashArg("/color r", c, "red")).toBe("/color red");
  });
});
